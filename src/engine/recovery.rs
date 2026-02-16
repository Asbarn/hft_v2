//! Crash recovery: load persisted state, reconcile against exchange, cancel stale orders.
//!
//! On startup, the engine calls `recover_state()` to either load a previous session's
//! state from disk or create a fresh one. In live mode, the recovered state is reconciled
//! against the exchange's actual position and open orders. Any stale resting orders from
//! a previous session are cancelled.

use crate::config::settings::Config;
use crate::execution::rest_client::BybitRestClient;

use super::state::PersistedState;

/// Recover engine state from disk and reconcile against the exchange.
///
/// Recovery sequence:
/// 1. Try to load persisted state from `{config.persistence.state_dir}/engine.bin`
/// 2. If loaded: query exchange position and open orders, reconcile, cancel stale orders
/// 3. If no persisted state: start fresh, query exchange for current position
/// 4. Return the reconciled PersistedState
pub async fn recover_state(
    config: &Config,
    rest_client: &BybitRestClient,
    symbol: &str,
) -> anyhow::Result<PersistedState> {
    let state_dir = &config.persistence.state_dir;

    // Try to load persisted state
    let mut state = match PersistedState::load(state_dir) {
        Ok(loaded) => {
            tracing::info!(
                position = loaded.position_lots,
                pnl = loaded.realized_pnl_ticks,
                fills = loaded.fill_count,
                symbol = loaded.symbol_str(),
                timestamp_ms = loaded.timestamp_ms,
                "[recovery] Loaded persisted state from disk"
            );

            // Verify symbol matches
            if loaded.symbol_str() != symbol {
                tracing::warn!(
                    persisted_symbol = loaded.symbol_str(),
                    current_symbol = symbol,
                    "[recovery] Symbol mismatch, starting fresh"
                );
                PersistedState::new(symbol)
            } else {
                loaded
            }
        }
        Err(e) => {
            tracing::info!(
                error = %e,
                "[recovery] No persisted state found, starting fresh"
            );
            PersistedState::new(symbol)
        }
    };

    // Query exchange position
    let exchange_position = match rest_client.get_positions(symbol).await {
        Ok(positions) => {
            let pos = parse_exchange_position(&positions, symbol);
            tracing::info!(
                position = pos,
                "[recovery] Exchange position queried"
            );
            pos
        }
        Err(e) => {
            tracing::warn!(
                error = %e,
                "[recovery] Failed to query exchange position, using persisted"
            );
            state.position_lots
        }
    };

    // Reconcile position
    if state.position_lots != exchange_position {
        tracing::warn!(
            persisted = state.position_lots,
            exchange = exchange_position,
            "[recovery] Position mismatch -- using exchange as source of truth"
        );
        state.position_lots = exchange_position;
    }

    // Query and cancel stale orders
    match rest_client.get_open_orders(symbol).await {
        Ok(orders) => {
            if !orders.is_empty() {
                tracing::info!(
                    count = orders.len(),
                    "[recovery] Found stale resting orders, cancelling all"
                );
                if let Err(e) = rest_client.cancel_all_orders(symbol).await {
                    tracing::error!(
                        error = %e,
                        "[recovery] Failed to cancel stale orders"
                    );
                }
            } else {
                tracing::info!("[recovery] No stale orders found");
            }
        }
        Err(e) => {
            tracing::warn!(
                error = %e,
                "[recovery] Failed to query open orders"
            );
        }
    }

    Ok(state)
}

/// Parse exchange position from API response.
/// Returns signed position in lots: positive = long, negative = short, 0 = flat.
fn parse_exchange_position(
    positions: &[crate::execution::rest_client::PositionInfo],
    symbol: &str,
) -> i64 {
    for pos in positions {
        if pos.symbol == symbol {
            let size: f64 = pos.size.parse().unwrap_or(0.0);
            return match pos.side.as_str() {
                "Buy" => (size * 1000.0).round() as i64,
                "Sell" => -((size * 1000.0).round() as i64),
                _ => 0,
            };
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::rest_client::PositionInfo;

    #[test]
    fn test_parse_exchange_position_buy() {
        let positions = vec![PositionInfo {
            symbol: "BTCUSDT".to_string(),
            side: "Buy".to_string(),
            size: "0.005".to_string(),
            avg_price: "69000.00".to_string(),
            position_value: "345.00".to_string(),
            unrealised_pnl: "0.50".to_string(),
            leverage: "10".to_string(),
        }];
        assert_eq!(parse_exchange_position(&positions, "BTCUSDT"), 5);
    }

    #[test]
    fn test_parse_exchange_position_sell() {
        let positions = vec![PositionInfo {
            symbol: "BTCUSDT".to_string(),
            side: "Sell".to_string(),
            size: "0.003".to_string(),
            avg_price: "69000.00".to_string(),
            position_value: "207.00".to_string(),
            unrealised_pnl: "-0.30".to_string(),
            leverage: "10".to_string(),
        }];
        assert_eq!(parse_exchange_position(&positions, "BTCUSDT"), -3);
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
        assert_eq!(parse_exchange_position(&positions, "BTCUSDT"), 0);
    }

    #[test]
    fn test_parse_exchange_position_wrong_symbol() {
        let positions = vec![PositionInfo {
            symbol: "ETHUSDT".to_string(),
            side: "Buy".to_string(),
            size: "1.0".to_string(),
            avg_price: "3000.00".to_string(),
            position_value: "3000.00".to_string(),
            unrealised_pnl: "0".to_string(),
            leverage: "10".to_string(),
        }];
        assert_eq!(parse_exchange_position(&positions, "BTCUSDT"), 0);
    }

    #[test]
    fn test_parse_exchange_position_empty() {
        let positions: Vec<PositionInfo> = vec![];
        assert_eq!(parse_exchange_position(&positions, "BTCUSDT"), 0);
    }
}
