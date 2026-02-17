use crate::book::metrics::BookMetrics;
use crate::config::settings::StrategyConfig;
use crate::core::types::{Price, Quantity};

use super::avellaneda_stoikov::fee_floor_ticks;
use super::quote_intent::QuoteIntent;

/// State for the fixed-spread quoting strategy.
///
/// Computes symmetric bid/ask quotes around mid-price with:
/// - Configurable fixed half-spread
/// - Inventory skew proportional to position ratio
/// - Hard position limits (suppress side that increases exposure)
/// - Minimum spread floor enforcement
pub struct FixedSpreadState {
    /// Last mid-price seen, for MM-08 quote refresh detection.
    last_mid_price: Option<Price>,
}

impl Default for FixedSpreadState {
    fn default() -> Self {
        Self::new()
    }
}

impl FixedSpreadState {
    /// Create a new FixedSpreadState with no prior mid-price.
    pub fn new() -> Self {
        FixedSpreadState {
            last_mid_price: None,
        }
    }

    /// Compute a QuoteIntent from current book metrics, position, and config.
    ///
    /// The algorithm:
    /// 1. Start with symmetric half-spread offsets around mid-price.
    /// 2. Apply inventory skew: shift quotes away from the overweight side.
    /// 3. Enforce minimum spread floor (MM-07).
    /// 4. Apply hard position limits: suppress the side that would increase exposure (MM-05).
    pub fn compute(
        &mut self,
        metrics: &BookMetrics,
        position: i64,
        config: &StrategyConfig,
    ) -> QuoteIntent {
        let mid_price = metrics.mid_price.as_ticks();

        // Compute inventory skew in ticks.
        // Negative position (short) -> positive skew -> bid closer, ask further (favor buying)
        // Positive position (long)  -> negative skew -> bid further, ask closer (favor selling)
        let skew_ticks = if config.max_position_lots == 0 {
            0i64
        } else {
            let ratio = position as f64 / config.max_position_lots as f64;
            (-(ratio * config.skew_factor * config.half_spread_ticks as f64)).round() as i64
        };

        // Fee-aware spread floor: max of config floor and round-trip fee cost
        let fee_floor = fee_floor_ticks(config.maker_fee_bps, mid_price);
        let spread_floor = config.min_spread_ticks.max(fee_floor);

        // Base offset: at least half_spread_ticks, but also at least spread_floor/2
        let base_offset = config
            .half_spread_ticks
            .max(spread_floor / 2);

        // Apply skew to each side
        let mut bid_offset = base_offset - skew_ticks;
        let mut ask_offset = base_offset + skew_ticks;

        // Ensure effective spread (bid_offset + ask_offset) >= spread_floor (MM-07).
        let effective_spread = bid_offset + ask_offset;
        if effective_spread < spread_floor {
            // Scale both offsets proportionally to meet the floor.
            let deficit = spread_floor - effective_spread;
            // Add half the deficit to each side (rounding extra tick to bid side)
            bid_offset += (deficit + 1) / 2;
            ask_offset += deficit / 2;
        }

        // Compute prices
        let bid_price = Price::from_ticks(mid_price - bid_offset);
        let ask_price = Price::from_ticks(mid_price + ask_offset);

        // Apply hard position limits (MM-05)
        let bid_price = if position >= config.max_position_lots {
            None // At max long, suppress buying
        } else {
            Some(bid_price)
        };

        let ask_price = if position <= -config.max_position_lots {
            None // At max short, suppress selling
        } else {
            Some(ask_price)
        };

        // Update last_mid_price for MM-08 refresh detection
        self.last_mid_price = Some(metrics.mid_price);

        let order_qty = Quantity::from_raw(config.order_qty_lots);

        QuoteIntent {
            bid_price,
            bid_qty: order_qty,
            ask_price,
            ask_qty: order_qty,
        }
    }

    /// Returns true if quotes should be refreshed based on mid-price change.
    ///
    /// Refresh when:
    /// - No previous mid-price (first tick)
    /// - Mid-price changed by >= 1 tick from last computation
    pub fn should_refresh(&self, new_mid: Price) -> bool {
        match self.last_mid_price {
            None => true,
            Some(last) => {
                let diff = (new_mid.as_ticks() - last.as_ticks()).abs();
                diff >= 1
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper to create a StrategyConfig for testing.
    fn test_config() -> StrategyConfig {
        StrategyConfig {
            strategy_type: "fixed_spread".to_string(),
            half_spread_ticks: 5,
            min_spread_ticks: 3,
            order_qty_lots: 1,
            max_position_lots: 100,
            skew_factor: 0.5,
            maker_fee_bps: 0.0,
            tick_interval_ms: 100,
            avellaneda_stoikov: None,
        }
    }

    /// Helper to create BookMetrics with a given mid-price (in ticks).
    fn metrics_at(mid_ticks: i64) -> BookMetrics {
        BookMetrics {
            mid_price: Price::from_ticks(mid_ticks),
            microprice: mid_ticks as f64,
            spread_ticks: 1,
            imbalance: 0.0,
        }
    }

    #[test]
    fn test_symmetric_quotes_at_zero_position() {
        let mut state = FixedSpreadState::new();
        let config = test_config();
        let metrics = metrics_at(1000);

        let intent = state.compute(&metrics, 0, &config);

        // At zero position, skew=0, so bid and ask are symmetric around mid
        assert_eq!(intent.bid_price.unwrap().as_ticks(), 1000 - 5);
        assert_eq!(intent.ask_price.unwrap().as_ticks(), 1000 + 5);
        assert_eq!(intent.bid_qty.as_raw(), 1);
        assert_eq!(intent.ask_qty.as_raw(), 1);
    }

    #[test]
    fn test_skew_when_long() {
        let mut state = FixedSpreadState::new();
        let config = test_config();
        let metrics = metrics_at(1000);

        // Position = 50 (half of max 100)
        let intent = state.compute(&metrics, 50, &config);

        // Skew = -(50/100 * 0.5 * 5) = -1.25, rounded to -1
        // bid_offset = 5 - (-1) = 6 (further from mid -> less eager to buy)
        // ask_offset = 5 + (-1) = 4 (closer to mid -> more eager to sell)
        let bid = intent.bid_price.unwrap().as_ticks();
        let ask = intent.ask_price.unwrap().as_ticks();

        // When long, bid should be further from mid than ask
        assert!(
            (1000 - bid) > (ask - 1000),
            "Long position: bid should be further from mid. bid_offset={}, ask_offset={}",
            1000 - bid,
            ask - 1000
        );
    }

    #[test]
    fn test_skew_when_short() {
        let mut state = FixedSpreadState::new();
        let config = test_config();
        let metrics = metrics_at(1000);

        // Position = -50 (half of max short)
        let intent = state.compute(&metrics, -50, &config);

        let bid = intent.bid_price.unwrap().as_ticks();
        let ask = intent.ask_price.unwrap().as_ticks();

        // When short, ask should be further from mid than bid (favor buying)
        assert!(
            (ask - 1000) > (1000 - bid),
            "Short position: ask should be further from mid. bid_offset={}, ask_offset={}",
            1000 - bid,
            ask - 1000
        );
    }

    #[test]
    fn test_hard_limit_max_long() {
        let mut state = FixedSpreadState::new();
        let config = test_config();
        let metrics = metrics_at(1000);

        // At max long position
        let intent = state.compute(&metrics, 100, &config);

        assert!(
            intent.bid_price.is_none(),
            "At max long, bid should be None (suppress buying)"
        );
        assert!(
            intent.ask_price.is_some(),
            "At max long, ask should still be present"
        );
    }

    #[test]
    fn test_hard_limit_max_short() {
        let mut state = FixedSpreadState::new();
        let config = test_config();
        let metrics = metrics_at(1000);

        // At max short position
        let intent = state.compute(&metrics, -100, &config);

        assert!(
            intent.bid_price.is_some(),
            "At max short, bid should still be present"
        );
        assert!(
            intent.ask_price.is_none(),
            "At max short, ask should be None (suppress selling)"
        );
    }

    #[test]
    fn test_min_spread_floor() {
        let mut state = FixedSpreadState::new();
        let mut config = test_config();
        // Set min_spread to be large relative to half_spread
        config.min_spread_ticks = 12;
        config.half_spread_ticks = 5;
        let metrics = metrics_at(1000);

        // Even with extreme skew, spread should not go below min_spread_ticks
        // Use max position to get maximum skew
        let intent = state.compute(&metrics, 90, &config);

        if let (Some(bid), Some(ask)) = (intent.bid_price, intent.ask_price) {
            let effective_spread = ask.as_ticks() - bid.as_ticks();
            assert!(
                effective_spread >= config.min_spread_ticks,
                "Spread {} should be >= min_spread_ticks {}",
                effective_spread,
                config.min_spread_ticks
            );
        }
        // If one side is None, the floor is trivially satisfied
    }

    #[test]
    fn test_min_spread_floor_at_zero_position() {
        let mut state = FixedSpreadState::new();
        let mut config = test_config();
        // half_spread=2, min_spread=6 -> base_offset should be at least 3
        config.half_spread_ticks = 2;
        config.min_spread_ticks = 6;
        let metrics = metrics_at(1000);

        let intent = state.compute(&metrics, 0, &config);

        let bid = intent.bid_price.unwrap().as_ticks();
        let ask = intent.ask_price.unwrap().as_ticks();
        let effective_spread = ask - bid;

        assert!(
            effective_spread >= 6,
            "Spread {} should be >= min_spread_ticks 6",
            effective_spread
        );
    }

    #[test]
    fn test_should_refresh_on_first_tick() {
        let state = FixedSpreadState::new();
        assert!(
            state.should_refresh(Price::from_ticks(1000)),
            "Should refresh on first tick (no prior mid)"
        );
    }

    #[test]
    fn test_should_refresh_on_price_change() {
        let mut state = FixedSpreadState::new();
        let config = test_config();
        let metrics = metrics_at(1000);

        // First compute sets last_mid_price
        let _ = state.compute(&metrics, 0, &config);

        // Same price -> no refresh
        assert!(
            !state.should_refresh(Price::from_ticks(1000)),
            "Should NOT refresh when price unchanged"
        );

        // Price changed by 1 tick -> refresh
        assert!(
            state.should_refresh(Price::from_ticks(1001)),
            "Should refresh when price changes by 1 tick"
        );

        // Price changed by -1 tick -> refresh
        assert!(
            state.should_refresh(Price::from_ticks(999)),
            "Should refresh when price decreases by 1 tick"
        );
    }

    #[test]
    fn test_zero_max_position_no_panic() {
        let mut state = FixedSpreadState::new();
        let mut config = test_config();
        config.max_position_lots = 0;
        let metrics = metrics_at(1000);

        // Should not panic, skew should be 0
        let intent = state.compute(&metrics, 50, &config);

        // With zero max_position, skew is 0, so quotes are symmetric
        // Also, position (50) >= max_position_lots (0), so bid is None
        assert!(
            intent.bid_price.is_none(),
            "With max_position=0, position 50 >= 0, bid should be None"
        );
    }
}
