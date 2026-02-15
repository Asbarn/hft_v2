pub mod quote_manager;

pub use quote_manager::QuoteManager;

use std::sync::{Arc, Mutex};

use anyhow::Result;
use tokio::time::{interval, Duration};

use crate::book::book::ArrayOrderBook;
use crate::book::metrics::BookMetrics;
use crate::config::settings::Config;
use crate::config::Credentials;
use crate::core::types::{Price, Quantity, Side};
use crate::execution::engine::ExecutionEngine;
use crate::execution::reconciliation::Reconciler;
use crate::execution::rest_client::BybitRestClient;
use crate::feed::health::FeedHealthMonitor;
use crate::feed::private_ws::OrderUpdate;
use crate::risk::kill_switch::KillSwitch;
use crate::risk::pre_trade::RiskManager;
use crate::strategy::{FixedSpreadState, Strategy};

/// Run the main strategy event loop.
///
/// Wires together: feed (shared book) -> strategy -> risk gate -> quote manager -> execution.
/// Also handles private WebSocket order updates (fills, cancellations) and periodic stats output.
///
/// This function runs until the kill switch fires (from any source: SIGINT, stale data,
/// daily loss, price velocity) or an unrecoverable error occurs.
pub async fn run_strategy_loop(
    config: &Config,
    book: Arc<Mutex<ArrayOrderBook>>,
    health_monitor: Arc<Mutex<FeedHealthMonitor>>,
    kill_switch: KillSwitch,
    mut order_rx: tokio::sync::mpsc::UnboundedReceiver<OrderUpdate>,
    creds: &Credentials,
) -> Result<()> {
    let api_key = creds.api_key.as_deref().unwrap_or("");
    let api_secret = creds.api_secret.as_deref().unwrap_or("");

    // 1. Initialize components
    let rest_client = BybitRestClient::new(
        config.exchange.rest_url.clone(),
        api_key.to_string(),
        api_secret.to_string(),
        config.exchange.recv_window_ms,
    );

    let symbol = config.symbol.name.clone();
    let tick_size = config.symbol.tick_size;
    let lot_size = config.symbol.lot_size;

    let mut execution_engine = ExecutionEngine::new(
        BybitRestClient::new(
            config.exchange.rest_url.clone(),
            api_key.to_string(),
            api_secret.to_string(),
            config.exchange.recv_window_ms,
        ),
        symbol.clone(),
        tick_size,
        lot_size,
        config.execution.create_rate_limit,
        config.execution.amend_rate_limit,
        config.execution.cancel_rate_limit,
    );

    let mut quote_manager = QuoteManager::new(symbol.clone(), tick_size, lot_size);

    let mut strategy = Strategy::FixedSpread(FixedSpreadState::new());

    let mut risk_manager = RiskManager::new(
        &config.risk,
        &config.strategy,
        &config.book,
        kill_switch.clone_ref(),
    );

    let mut reconciler = Reconciler::new(config.execution.reconciliation_interval_secs);

    // Query initial position from exchange
    match rest_client.get_positions(&symbol).await {
        Ok(positions) => {
            let initial_pos = parse_exchange_position(&positions, &symbol);
            reconciler.reset_position(initial_pos);
            tracing::info!(
                position = initial_pos,
                symbol = %symbol,
                "Initial position loaded from exchange"
            );
        }
        Err(e) => {
            tracing::warn!(
                error = %e,
                "Failed to query initial position, starting at 0"
            );
        }
    }

    // 2. Set up intervals
    let mut tick_interval = interval(Duration::from_millis(config.strategy.tick_interval_ms));
    let mut stats_interval = interval(Duration::from_secs(config.observability.stats_interval_secs));

    // Track last metrics for stats display
    let mut last_mid_price: Option<Price> = None;
    let mut last_spread_ticks: i64 = 0;

    tracing::info!(
        symbol = %symbol,
        tick_interval_ms = config.strategy.tick_interval_ms,
        stats_interval_secs = config.observability.stats_interval_secs,
        "Strategy loop started"
    );

    // 3. Main select! loop
    let cancel_token = kill_switch.cancel_token();
    loop {
        tokio::select! {
            _ = cancel_token.cancelled() => {
                // Emergency shutdown path
                tracing::info!("Kill switch cancellation received, cancelling all orders");
                if let Err(e) = rest_client.cancel_all_orders(&symbol).await {
                    tracing::error!(error = %e, "Failed to cancel all orders during shutdown");
                }
                break;
            }

            _ = tick_interval.tick() => {
                // Strategy tick
                // a. Lock book, compute BookMetrics
                let metrics = {
                    let book_guard = book.lock().unwrap();
                    if !book_guard.is_initialized() {
                        continue; // Book not ready yet, skip tick
                    }
                    match BookMetrics::compute(&book_guard) {
                        Some(m) => m,
                        None => continue, // No BBO, skip tick
                    }
                };

                // b. Check feed health
                let feed_stale = {
                    health_monitor.lock().unwrap().check_stale()
                };

                // c. Check if strategy should refresh (MM-08)
                if !strategy.should_refresh(metrics.mid_price) {
                    continue;
                }

                // d. Call strategy.on_tick -> QuoteIntent
                let position = reconciler.position();
                let intent = strategy.on_tick(&metrics, position, &config.strategy);

                // e. Risk gate
                if let Err(rejection) = risk_manager.check_quote(
                    &intent,
                    metrics.mid_price,
                    position,
                    feed_stale,
                ) {
                    tracing::warn!(
                        rejection = %rejection,
                        "Risk gate rejected quote"
                    );
                    // If kill switch was triggered by the check, next iteration
                    // will catch the cancellation token.
                    continue;
                }

                // f. Quote Manager reconcile
                let best_bid = {
                    let book_guard = book.lock().unwrap();
                    book_guard.best_bid()
                };
                let best_ask = {
                    let book_guard = book.lock().unwrap();
                    book_guard.best_ask()
                };

                if let Err(e) = quote_manager.reconcile(
                    &intent,
                    &mut execution_engine,
                    best_bid,
                    best_ask,
                ).await {
                    tracing::warn!(error = %e, "Quote reconciliation error");
                }

                // g. Periodic reconciliation (self-throttled)
                if let Err(e) = reconciler.reconcile(&rest_client, &symbol).await {
                    tracing::warn!(error = %e, "Position reconciliation error");
                }

                // Update tracked metrics for stats
                last_mid_price = Some(metrics.mid_price);
                last_spread_ticks = metrics.spread_ticks;
            }

            Some(order_update) = order_rx.recv() => {
                // Private WS order/fill update
                // a. Update QuoteManager resting state
                quote_manager.on_order_update(
                    &order_update.order_link_id,
                    &order_update.order_status,
                );

                // b. Process fills
                if order_update.order_status == "Filled"
                    || order_update.order_status == "PartiallyFilled"
                {
                    // Parse fill quantity
                    let cum_exec_qty: f64 = order_update.cum_exec_qty.parse().unwrap_or(0.0);
                    let fill_qty_lots = (cum_exec_qty / lot_size).round() as u64;

                    if fill_qty_lots > 0 {
                        let side = if order_update.side == "Buy" {
                            Side::Buy
                        } else {
                            Side::Sell
                        };

                        // Update reconciler position
                        // Note: for PartiallyFilled, this is cumulative -- we only track
                        // the latest cumulative position. For simplicity, we reset on each update.
                        // A more sophisticated approach would track per-order fills.

                        let avg_price: f64 = order_update.avg_price.parse().unwrap_or(0.0);

                        tracing::info!(
                            order_link_id = %order_update.order_link_id,
                            side = %order_update.side,
                            status = %order_update.order_status,
                            cum_exec_qty = cum_exec_qty,
                            avg_price = avg_price,
                            "Fill received"
                        );

                        if order_update.order_status == "Filled" {
                            // Full fill: update position by the full quantity
                            reconciler.update_position(side, Quantity::from_raw(fill_qty_lots));
                        }
                    }
                } else if order_update.order_status == "Rejected" {
                    tracing::warn!(
                        order_link_id = %order_update.order_link_id,
                        "Order rejected by exchange"
                    );
                }
            }

            _ = stats_interval.tick() => {
                // OBS-02: Periodic stats output
                let position = reconciler.position();
                let daily_pnl = risk_manager.daily_pnl_ticks();
                let bid_price = quote_manager.resting_bid_price();
                let ask_price = quote_manager.resting_ask_price();
                let mid_str = last_mid_price
                    .map(|p| format!("{:.2}", p.to_f64(tick_size)))
                    .unwrap_or_else(|| "N/A".to_string());
                let bid_str = bid_price
                    .map(|p| format!("{:.2}", p.to_f64(tick_size)))
                    .unwrap_or_else(|| "N/A".to_string());
                let ask_str = ask_price
                    .map(|p| format!("{:.2}", p.to_f64(tick_size)))
                    .unwrap_or_else(|| "N/A".to_string());
                let ks_status = if kill_switch.is_active() { "ACTIVE" } else { "ok" };

                tracing::info!(
                    "STATS | pos={pos} | pnl={pnl}t | spread={spread}t | bid={bid} | ask={ask} | mid={mid} | ks={ks}",
                    pos = position,
                    pnl = daily_pnl,
                    spread = last_spread_ticks,
                    bid = bid_str,
                    ask = ask_str,
                    mid = mid_str,
                    ks = ks_status,
                );
            }
        }
    }

    tracing::info!("Strategy loop shutdown complete");
    Ok(())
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
