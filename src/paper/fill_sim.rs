use crate::core::types::{Price, Quantity, Side};
use crate::feed::trade_buffer::Trade;

use super::shadow_order::ShadowOrderBook;

/// A simulated fill produced when a shadow order's queue is consumed.
#[derive(Debug, Clone)]
pub struct SimulatedFill {
    /// ID of the shadow order that was filled
    pub order_id: String,
    /// Fill side (matches the shadow order's side)
    pub side: Side,
    /// Fill price in ticks
    pub price: Price,
    /// Fill quantity in lots
    pub qty: Quantity,
    /// Timestamp when the fill was determined
    pub fill_time: u64,
}

/// Deterministic fill simulator using queue-based model.
///
/// Fill condition: `cum_traded_at_level > queue_ahead_lots / fill_probability`
///
/// With fill_probability=0.5, this requires 2x the queue-ahead volume to trade
/// through before filling -- modeling non-adverse selection where only a fraction
/// of trades represent genuine liquidity consumption that would fill our order.
///
/// This is conservative by design: paper trading should underperform live.
pub struct FillSimulator {
    /// Non-adverse fill probability (0.1-1.0, typically 0.3-0.5)
    fill_probability: f64,
    /// Simulated latency in milliseconds (stored for reference)
    #[allow(dead_code)]
    latency_ms: u64,
}

impl FillSimulator {
    /// Create a new fill simulator with the given parameters.
    pub fn new(fill_probability: f64, latency_ms: u64) -> Self {
        Self {
            fill_probability,
            latency_ms,
        }
    }

    /// Check shadow orders against recent trades for fill eligibility.
    ///
    /// For each trade at a matching price level:
    /// 1. Skip if latency has not elapsed (now_ms < eligible_at)
    /// 2. Accumulate trade volume into cum_traded_at_level
    /// 3. Fill if cum_traded > queue_ahead / fill_probability
    ///
    /// Uses exact price matching (most conservative for L2 data).
    /// Filled orders are removed from the shadow order book.
    pub fn check_fills(
        &self,
        orders: &mut ShadowOrderBook,
        trades: &[Trade],
        now_ms: u64,
    ) -> Vec<SimulatedFill> {
        let mut fills = Vec::new();
        let mut filled_ids = Vec::new();

        for trade in trades {
            let order_list = orders.orders_mut();
            for order in order_list.iter_mut() {
                // Skip if already marked for removal
                if filled_ids.contains(&order.id) {
                    continue;
                }

                // Check price match: exact price level matching (conservative)
                if trade.price != order.price {
                    continue;
                }

                // Check side match: buy orders fill on sell trades, sell orders fill on buy trades
                let side_matches = match order.side {
                    Side::Buy => trade.side == Side::Sell,
                    Side::Sell => trade.side == Side::Buy,
                };
                if !side_matches {
                    continue;
                }

                // SIM-04: Skip if latency has not elapsed
                if now_ms < order.eligible_at {
                    continue;
                }

                // Accumulate traded volume at this price level
                order.cum_traded_at_level += trade.qty.as_raw();

                // SIM-02: Check fill condition with fill probability scaling
                let threshold = (order.queue_ahead_lots as f64 / self.fill_probability) as u64;
                if order.cum_traded_at_level > threshold {
                    fills.push(SimulatedFill {
                        order_id: order.id.clone(),
                        side: order.side,
                        price: order.price,
                        qty: order.qty,
                        fill_time: now_ms,
                    });
                    filled_ids.push(order.id.clone());
                }
            }
        }

        // Remove filled orders from the book
        if !filled_ids.is_empty() {
            orders.remove_by_ids(&filled_ids);
        }

        fills
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_trade(price_ticks: i64, qty_lots: u64, side: Side, timestamp: u64) -> Trade {
        Trade {
            timestamp,
            price: Price::from_ticks(price_ticks),
            qty: Quantity::from_raw(qty_lots),
            side,
        }
    }

    #[test]
    fn test_no_fill_before_latency_elapsed() {
        let sim = FillSimulator::new(0.5, 100);
        let mut book = ShadowOrderBook::new();

        // Place buy order at tick 1000, now=500, latency=100 -> eligible_at=600
        book.place_order(
            "p0".into(),
            Side::Buy,
            Price::from_ticks(1000),
            Quantity::from_raw(10),
            0,
            500,
            100,
        );

        // Trade at matching price, but now_ms=550 < eligible_at=600
        let trades = vec![make_trade(1000, 1000, Side::Sell, 550)];
        let fills = sim.check_fills(&mut book, &trades, 550);

        assert!(fills.is_empty(), "Should not fill before latency elapsed");
        assert_eq!(book.orders().len(), 1, "Order should remain");
    }

    #[test]
    fn test_fill_when_volume_exceeds_queue() {
        let sim = FillSimulator::new(0.5, 100);
        let mut book = ShadowOrderBook::new();

        // Place buy order with queue_ahead=100, fill_prob=0.5 -> threshold=200
        book.place_order(
            "p0".into(),
            Side::Buy,
            Price::from_ticks(1000),
            Quantity::from_raw(10),
            100,
            0,
            100,
        );

        // Trade enough volume to exceed threshold (201 > 200)
        let trades = vec![make_trade(1000, 201, Side::Sell, 200)];
        let fills = sim.check_fills(&mut book, &trades, 200);

        assert_eq!(fills.len(), 1);
        assert_eq!(fills[0].order_id, "p0");
        assert_eq!(fills[0].side, Side::Buy);
        assert_eq!(fills[0].price, Price::from_ticks(1000));
        assert_eq!(fills[0].qty, Quantity::from_raw(10));
        assert!(book.orders().is_empty(), "Filled order should be removed");
    }

    #[test]
    fn test_no_fill_insufficient_volume() {
        let sim = FillSimulator::new(0.5, 100);
        let mut book = ShadowOrderBook::new();

        // Place buy order with queue_ahead=100, threshold=200
        book.place_order(
            "p0".into(),
            Side::Buy,
            Price::from_ticks(1000),
            Quantity::from_raw(10),
            100,
            0,
            100,
        );

        // Trade only 150 lots -- not enough (150 <= 200)
        let trades = vec![make_trade(1000, 150, Side::Sell, 200)];
        let fills = sim.check_fills(&mut book, &trades, 200);

        assert!(fills.is_empty());
        assert_eq!(book.orders().len(), 1, "Order should remain");
        assert_eq!(book.orders()[0].cum_traded_at_level, 150);
    }

    #[test]
    fn test_fill_probability_scales_threshold() {
        // p=0.5 requires 2x volume
        let sim_half = FillSimulator::new(0.5, 0);
        let mut book = ShadowOrderBook::new();
        book.place_order(
            "p0".into(),
            Side::Buy,
            Price::from_ticks(1000),
            Quantity::from_raw(1),
            100,
            0,
            0,
        );
        let trades = vec![make_trade(1000, 201, Side::Sell, 1)];
        let fills = sim_half.check_fills(&mut book, &trades, 1);
        assert_eq!(fills.len(), 1, "p=0.5 should fill at 201 > 200");

        // p=0.33 requires ~3x volume (threshold = 100/0.33 = 303)
        let sim_third = FillSimulator::new(0.33, 0);
        let mut book2 = ShadowOrderBook::new();
        book2.place_order(
            "p1".into(),
            Side::Buy,
            Price::from_ticks(1000),
            Quantity::from_raw(1),
            100,
            0,
            0,
        );

        // 300 should NOT fill (300 <= 303)
        let trades2 = vec![make_trade(1000, 300, Side::Sell, 1)];
        let fills2 = sim_third.check_fills(&mut book2, &trades2, 1);
        assert!(fills2.is_empty(), "p=0.33 should not fill at 300 <= 303");

        // 304 should fill
        let trades3 = vec![make_trade(1000, 4, Side::Sell, 2)];
        let fills3 = sim_third.check_fills(&mut book2, &trades3, 2);
        assert_eq!(
            fills3.len(),
            1,
            "p=0.33 should fill at cumulative 304 > 303"
        );
    }

    #[test]
    fn test_multiple_orders_independent_tracking() {
        let sim = FillSimulator::new(1.0, 0);
        let mut book = ShadowOrderBook::new();

        // Two orders at different prices
        book.place_order(
            "b0".into(),
            Side::Buy,
            Price::from_ticks(100),
            Quantity::from_raw(1),
            50,
            0,
            0,
        );
        book.place_order(
            "b1".into(),
            Side::Buy,
            Price::from_ticks(99),
            Quantity::from_raw(1),
            30,
            0,
            0,
        );

        // Trade at price 100 -- only affects b0
        let trades = vec![make_trade(100, 51, Side::Sell, 1)];
        let fills = sim.check_fills(&mut book, &trades, 1);

        assert_eq!(fills.len(), 1);
        assert_eq!(fills[0].order_id, "b0");
        assert_eq!(book.orders().len(), 1, "Only b1 should remain");
        assert_eq!(book.orders()[0].id, "b1");
        assert_eq!(
            book.orders()[0].cum_traded_at_level,
            0,
            "b1 should be unaffected"
        );
    }

    #[test]
    fn test_sell_order_fills_on_buy_trades() {
        let sim = FillSimulator::new(1.0, 0);
        let mut book = ShadowOrderBook::new();

        book.place_order(
            "s0".into(),
            Side::Sell,
            Price::from_ticks(110),
            Quantity::from_raw(5),
            20,
            0,
            0,
        );

        // Buy trade at the sell order's price
        let trades = vec![make_trade(110, 21, Side::Buy, 1)];
        let fills = sim.check_fills(&mut book, &trades, 1);

        assert_eq!(fills.len(), 1);
        assert_eq!(fills[0].side, Side::Sell);
    }

    #[test]
    fn test_cumulative_volume_across_trades() {
        let sim = FillSimulator::new(1.0, 0);
        let mut book = ShadowOrderBook::new();

        book.place_order(
            "b0".into(),
            Side::Buy,
            Price::from_ticks(100),
            Quantity::from_raw(1),
            100,
            0,
            0,
        );

        // First batch: 60 lots (not enough)
        let trades1 = vec![make_trade(100, 60, Side::Sell, 1)];
        let fills1 = sim.check_fills(&mut book, &trades1, 1);
        assert!(fills1.is_empty());

        // Second batch: 50 more lots (cumulative 110 > 100)
        let trades2 = vec![make_trade(100, 50, Side::Sell, 2)];
        let fills2 = sim.check_fills(&mut book, &trades2, 2);
        assert_eq!(fills2.len(), 1);
    }
}
