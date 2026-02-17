use std::time::{Duration, Instant};

use anyhow::Result;

use crate::core::types::{Quantity, Side};

use super::rest_client::BybitRestClient;

/// Position reconciliation between internal tracking and exchange-reported state.
///
/// Phase 2 delivers: the struct, reconciliation logic, and unit tests.
/// Phase 3 delivers: periodic calling from the strategy loop.
///
/// The `reconcile()` method is self-throttled: callers can invoke it freely,
/// and it will only actually query the exchange if enough time has passed
/// since the last reconciliation.
pub struct Reconciler {
    last_reconcile_time: Instant,
    interval: Duration,
    internal_position: i64,
    consecutive_mismatches: u32,
    lot_size: f64,
}

impl Reconciler {
    /// Create a new reconciler.
    ///
    /// `interval_secs` controls how often reconciliation actually queries the exchange.
    pub fn new(interval_secs: u64, lot_size: f64) -> Self {
        Self {
            // Set to past so first call always reconciles
            last_reconcile_time: Instant::now() - Duration::from_secs(interval_secs + 1),
            interval: Duration::from_secs(interval_secs),
            internal_position: 0,
            consecutive_mismatches: 0,
            lot_size,
        }
    }

    /// Update internal position tracking based on a fill.
    ///
    /// Positive = long, negative = short (in lots).
    pub fn update_position(&mut self, side: Side, filled_qty: Quantity) {
        let qty = filled_qty.as_raw() as i64;
        match side {
            Side::Buy => self.internal_position += qty,
            Side::Sell => self.internal_position -= qty,
        }
    }

    /// Reconcile internal position with exchange-reported position.
    ///
    /// Self-throttled: only queries the exchange if `interval` has elapsed
    /// since the last reconciliation. Safe to call on every iteration.
    ///
    /// On mismatch:
    /// - First occurrence: log warning, increment counter
    /// - 2+ consecutive: log error, reset internal state to match exchange
    pub async fn reconcile(
        &mut self,
        rest_client: &BybitRestClient,
        symbol: &str,
    ) -> Result<()> {
        // Self-throttle: skip if not enough time has passed
        if self.last_reconcile_time.elapsed() < self.interval {
            return Ok(());
        }

        self.last_reconcile_time = Instant::now();

        // Query exchange position
        let positions = rest_client.get_positions(symbol).await?;

        // Parse exchange position
        let exchange_position = parse_exchange_position(&positions, symbol, self.lot_size);

        // Compare
        if self.internal_position != exchange_position {
            self.consecutive_mismatches += 1;

            if self.consecutive_mismatches >= 2 {
                tracing::error!(
                    internal = self.internal_position,
                    exchange = exchange_position,
                    consecutive_mismatches = self.consecutive_mismatches,
                    symbol = symbol,
                    "Position mismatch persisted for 2+ cycles, resetting internal state"
                );
                self.internal_position = exchange_position;
                self.consecutive_mismatches = 0;
            } else {
                tracing::warn!(
                    internal = self.internal_position,
                    exchange = exchange_position,
                    symbol = symbol,
                    "Position mismatch detected"
                );
            }
        } else {
            if self.consecutive_mismatches > 0 {
                tracing::info!(
                    symbol = symbol,
                    position = self.internal_position,
                    "Position reconciliation: mismatch resolved"
                );
            }
            self.consecutive_mismatches = 0;
        }

        Ok(())
    }

    /// Current internal position (positive = long, negative = short, in lots).
    pub fn position(&self) -> i64 {
        self.internal_position
    }

    /// Number of consecutive reconciliation mismatches.
    pub fn consecutive_mismatches(&self) -> u32 {
        self.consecutive_mismatches
    }

    /// Reset internal position to a specific value (e.g., from exchange query at startup).
    pub fn reset_position(&mut self, position: i64) {
        self.internal_position = position;
        self.consecutive_mismatches = 0;
    }
}

/// Parse exchange position from API response.
///
/// Returns signed position in lots: positive = long, negative = short, 0 = flat.
/// Converts exchange size (raw units) to lots by dividing by `lot_size`.
fn parse_exchange_position(
    positions: &[super::rest_client::PositionInfo],
    symbol: &str,
    lot_size: f64,
) -> i64 {
    for pos in positions {
        if pos.symbol == symbol {
            let size: f64 = pos.size.parse().unwrap_or(0.0);
            let lots = (size / lot_size).round() as i64;
            // Bybit: side="Buy" means long, side="Sell" means short, side="None" means flat
            return match pos.side.as_str() {
                "Buy" => lots,
                "Sell" => -lots,
                _ => 0,
            };
        }
    }
    0 // No position found = flat
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::rest_client::PositionInfo;

    #[test]
    fn test_update_position_buy() {
        let mut reconciler = Reconciler::new(30, 0.001);
        assert_eq!(reconciler.position(), 0);

        reconciler.update_position(Side::Buy, Quantity::from_raw(100));
        assert_eq!(reconciler.position(), 100);
    }

    #[test]
    fn test_update_position_sell() {
        let mut reconciler = Reconciler::new(30, 0.001);
        reconciler.update_position(Side::Sell, Quantity::from_raw(50));
        assert_eq!(reconciler.position(), -50);
    }

    #[test]
    fn test_update_position_net_flat() {
        let mut reconciler = Reconciler::new(30, 0.001);
        reconciler.update_position(Side::Buy, Quantity::from_raw(100));
        reconciler.update_position(Side::Sell, Quantity::from_raw(100));
        assert_eq!(reconciler.position(), 0);
    }

    #[test]
    fn test_update_position_net_short() {
        let mut reconciler = Reconciler::new(30, 0.001);
        reconciler.update_position(Side::Buy, Quantity::from_raw(50));
        reconciler.update_position(Side::Sell, Quantity::from_raw(150));
        assert_eq!(reconciler.position(), -100);
    }

    #[test]
    fn test_parse_exchange_position_long() {
        let positions = vec![PositionInfo {
            symbol: "BTCUSDT".to_string(),
            side: "Buy".to_string(),
            size: "0.100".to_string(),
            avg_price: "69000.00".to_string(),
            position_value: "6900.00".to_string(),
            unrealised_pnl: "0.50".to_string(),
            leverage: "10".to_string(),
        }];
        let result = parse_exchange_position(&positions, "BTCUSDT", 0.001);
        assert_eq!(result, 100); // 0.100 / 0.001 = 100 lots
    }

    #[test]
    fn test_parse_exchange_position_short() {
        let positions = vec![PositionInfo {
            symbol: "BTCUSDT".to_string(),
            side: "Sell".to_string(),
            size: "0.050".to_string(),
            avg_price: "69000.00".to_string(),
            position_value: "3450.00".to_string(),
            unrealised_pnl: "-1.00".to_string(),
            leverage: "10".to_string(),
        }];
        let result = parse_exchange_position(&positions, "BTCUSDT", 0.001);
        assert_eq!(result, -50); // 0.050 / 0.001 = 50 lots
    }

    #[test]
    fn test_parse_exchange_position_flat() {
        let positions = vec![PositionInfo {
            symbol: "BTCUSDT".to_string(),
            side: "None".to_string(),
            size: "0".to_string(),
            avg_price: "0".to_string(),
            position_value: "0".to_string(),
            unrealised_pnl: "0".to_string(),
            leverage: "10".to_string(),
        }];
        let result = parse_exchange_position(&positions, "BTCUSDT", 0.001);
        assert_eq!(result, 0);
    }

    #[test]
    fn test_parse_exchange_position_wrong_symbol() {
        let positions = vec![PositionInfo {
            symbol: "ETHUSDT".to_string(),
            side: "Buy".to_string(),
            size: "1.000".to_string(),
            avg_price: "3000.00".to_string(),
            position_value: "3000.00".to_string(),
            unrealised_pnl: "0.00".to_string(),
            leverage: "10".to_string(),
        }];
        let result = parse_exchange_position(&positions, "BTCUSDT", 0.001);
        assert_eq!(result, 0); // Different symbol = flat for our symbol
    }

    #[test]
    fn test_parse_exchange_position_empty() {
        let positions: Vec<PositionInfo> = vec![];
        let result = parse_exchange_position(&positions, "BTCUSDT", 0.001);
        assert_eq!(result, 0);
    }

    #[test]
    fn test_parse_exchange_position_1000pepe() {
        // 1000PEPEUSDT: lot_size=100, exchange returns raw units
        let positions = vec![PositionInfo {
            symbol: "1000PEPEUSDT".to_string(),
            side: "Buy".to_string(),
            size: "1500".to_string(),
            avg_price: "0.00444".to_string(),
            position_value: "6.66".to_string(),
            unrealised_pnl: "0.01".to_string(),
            leverage: "10".to_string(),
        }];
        let result = parse_exchange_position(&positions, "1000PEPEUSDT", 100.0);
        assert_eq!(result, 15); // 1500 / 100 = 15 lots
    }

    #[test]
    fn test_reset_position() {
        let mut reconciler = Reconciler::new(30, 0.001);
        reconciler.update_position(Side::Buy, Quantity::from_raw(100));
        assert_eq!(reconciler.position(), 100);

        reconciler.reset_position(-50);
        assert_eq!(reconciler.position(), -50);
        assert_eq!(reconciler.consecutive_mismatches(), 0);
    }
}
