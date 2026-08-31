pub mod hot_path;
pub mod latency;
pub mod quote_manager;
pub mod recovery;
pub mod state;

pub use quote_manager::QuoteManager;

use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use tokio::time::{Duration, interval};

use crate::book::book::ArrayOrderBook;
use crate::book::metrics::BookMetrics;
use crate::config::Credentials;
use crate::config::settings::Config;
use crate::core::types::{Price, Quantity, Side};
use crate::execution::engine::ExecutionEngine;
use crate::execution::reconciliation::Reconciler;
use crate::execution::rest_client::BybitRestClient;
use crate::feed::health::FeedHealthMonitor;
use crate::feed::private_ws::OrderUpdate;
use crate::feed::ticker_state::TickerState;
use crate::feed::trade_buffer::{Trade, TradeBuffer};
use crate::paper::PaperExecutionEngine;
use crate::paper::trade_log::{TradeLogEntry, TradeLogger};
use crate::risk::kill_switch::KillSwitch;
use crate::risk::margin_monitor::{MarginAction, MarginMonitor, WalletData};
use crate::risk::pre_trade::RiskManager;
use crate::signals::book_imbalance::compute_imbalance_n;
use crate::signals::{BookSignals, SignalEngine};
use crate::strategy::{AvellanedaStoikovState, FixedSpreadState, Strategy};

/// Run the execution consumer on the tokio runtime (Phase 6 SPSC architecture).
///
/// Polls the QuoteCommand SPSC for commands from the strategy thread, dispatches
/// them to the exchange via QuoteManager + ExecutionEngine (live mode), and pushes
/// FillUpdate/WalletUpdate events back to the strategy thread via the feedback SPSC.
///
/// In paper mode, this function simply drains commands without sending to exchange
/// (the strategy thread handles paper fills internally).
#[allow(clippy::too_many_arguments)]
pub async fn run_execution_consumer(
    mut command_consumer: rtrb::Consumer<hot_path::QuoteCommand>,
    mut feedback_producer: rtrb::Producer<hot_path::HotPathEvent>,
    config: &Config,
    creds: &Credentials,
    symbol: String,
    kill_switch: KillSwitch,
    mut order_rx: Option<tokio::sync::mpsc::UnboundedReceiver<OrderUpdate>>,
    mut wallet_rx: Option<tokio::sync::mpsc::UnboundedReceiver<WalletData>>,
    epoch: std::time::Instant,
) -> Result<()> {
    let is_paper_mode = config.paper.mode == "paper";
    let api_key = creds.api_key.as_deref().unwrap_or("");
    let api_secret = creds.api_secret.as_deref().unwrap_or("");
    let tick_size = config.symbol.tick_size;
    let lot_size = config.symbol.lot_size;

    // Live mode components
    let mut rest_client: Option<BybitRestClient> = None;
    let mut execution_engine: Option<ExecutionEngine> = None;
    let mut quote_manager: Option<QuoteManager> = None;
    let mut reconciler: Option<Reconciler> = None;

    if !is_paper_mode {
        let rc = BybitRestClient::new(
            config.exchange.rest_url.clone(),
            api_key.to_string(),
            api_secret.to_string(),
            config.exchange.recv_window_ms,
        );

        execution_engine = Some(ExecutionEngine::new(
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
        ));

        quote_manager = Some(QuoteManager::new(
            symbol.clone(),
            tick_size,
            lot_size,
            config.symbol.min_order_notional,
        ));

        let mut recon = Reconciler::new(config.execution.reconciliation_interval_secs, lot_size);

        // Query initial position from exchange
        match rc.get_positions(&symbol).await {
            Ok(positions) => {
                let initial_pos = parse_exchange_position(&positions, &symbol, lot_size);
                recon.reset_position(initial_pos);
                tracing::info!(
                    position = initial_pos,
                    symbol = %symbol,
                    "[exec] Initial position loaded from exchange"
                );
            }
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "[exec] Failed to query initial position, starting at 0"
                );
            }
        }

        reconciler = Some(recon);
        rest_client = Some(rc);
    }

    // Create dummy receivers for modes that don't need them (never yields)
    let (_, mut dummy_rx) = tokio::sync::mpsc::unbounded_channel::<OrderUpdate>();
    let (_, mut dummy_wallet_rx) = tokio::sync::mpsc::unbounded_channel::<WalletData>();

    let mode_str = if is_paper_mode { "PAPER" } else { "LIVE" };
    tracing::info!(
        symbol = %symbol,
        mode = mode_str,
        "[exec] Execution consumer started"
    );

    let cancel_token = kill_switch.cancel_token();
    let mut poll_interval = interval(Duration::from_millis(1));

    loop {
        let rx = if let Some(ref mut real_rx) = order_rx {
            real_rx
        } else {
            &mut dummy_rx
        };

        let wrx = if let Some(ref mut real_wrx) = wallet_rx {
            real_wrx
        } else {
            &mut dummy_wallet_rx
        };

        tokio::select! {
            _ = cancel_token.cancelled() => {
                tracing::info!("[exec] Kill switch cancellation received");
                if !is_paper_mode
                    && let Some(ref rc) = rest_client {
                        tracing::info!("[exec] Cancelling all orders");
                        if let Err(e) = rc.cancel_all_orders(&symbol).await {
                            tracing::error!(error = %e, "[exec] Failed to cancel all orders during shutdown");
                        }
                    }
                break;
            }

            _ = poll_interval.tick() => {
                // Poll command SPSC for QuoteCommands from strategy thread
                while let Ok(cmd) = command_consumer.pop() {
                    if is_paper_mode {
                        // Paper mode: commands are consumed but not sent to exchange
                        // (strategy thread handles paper fills internally)
                        continue;
                    }

                    match cmd.command_type {
                        hot_path::QuoteCommandType::UpdateQuotes => {
                            // Convert ticks back to Price for QuoteIntent
                            let bid_price = if cmd.bid_price_ticks != 0 {
                                Some(Price::from_ticks(cmd.bid_price_ticks))
                            } else {
                                None
                            };
                            let ask_price = if cmd.ask_price_ticks != 0 {
                                Some(Price::from_ticks(cmd.ask_price_ticks))
                            } else {
                                None
                            };

                            let intent = crate::strategy::QuoteIntent {
                                bid_price,
                                bid_qty: Quantity::from_raw(cmd.bid_qty_lots),
                                ask_price,
                                ask_qty: Quantity::from_raw(cmd.ask_qty_lots),
                            };

                            let qm = quote_manager.as_mut().unwrap();
                            let ee = execution_engine.as_mut().unwrap();

                            // Get current BBO for reconciliation
                            // Note: We don't have the book reference here anymore.
                            // Use the intent prices as best estimate for bid/ask.
                            if let Err(e) = qm.reconcile(&intent, ee, bid_price, ask_price).await {
                                tracing::warn!(error = %e, "[exec] Quote reconciliation error");
                            }

                            // Periodic position reconciliation (self-throttled)
                            let recon = reconciler.as_mut().unwrap();
                            let rc = rest_client.as_ref().unwrap();
                            if let Err(e) = recon.reconcile(rc, &symbol).await {
                                tracing::warn!(error = %e, "[exec] Position reconciliation error");
                            }
                        }
                        hot_path::QuoteCommandType::CancelAll => {
                            if let Some(ref rc) = rest_client
                                && let Err(e) = rc.cancel_all_orders(&symbol).await {
                                    tracing::error!(error = %e, "[exec] Failed to cancel all orders");
                                }
                        }
                    }
                }
            }

            Some(order_update) = rx.recv() => {
                // Private WS order/fill update (live mode only)
                if is_paper_mode {
                    continue;
                }

                let qm = quote_manager.as_mut().unwrap();

                // Update QuoteManager resting state
                qm.on_order_update(
                    &order_update.order_link_id,
                    &order_update.order_status,
                );

                // Process fills
                if order_update.order_status == "Filled"
                    || order_update.order_status == "PartiallyFilled"
                {
                    let cum_exec_qty: f64 = order_update.cum_exec_qty.parse().unwrap_or(0.0);
                    let fill_qty_lots = (cum_exec_qty / lot_size).round() as u64;

                    if fill_qty_lots > 0 {
                        let side = if order_update.side == "Buy" {
                            Side::Buy
                        } else {
                            Side::Sell
                        };

                        let avg_price: f64 = order_update.avg_price.parse().unwrap_or(0.0);

                        tracing::info!(
                            order_link_id = %order_update.order_link_id,
                            side = %order_update.side,
                            status = %order_update.order_status,
                            cum_exec_qty = cum_exec_qty,
                            avg_price = avg_price,
                            "[exec] Fill received"
                        );

                        if order_update.order_status == "Filled" {
                            reconciler.as_mut().unwrap().update_position(side, Quantity::from_raw(fill_qty_lots));
                        }

                        // Push FillUpdate back to strategy thread via feedback SPSC
                        let fill_price_ticks = if avg_price > 0.0 {
                            (avg_price / tick_size).round() as i64
                        } else {
                            0
                        };
                        let fill_event = hot_path::HotPathEvent {
                            event_type: hot_path::HotPathEventType::FillUpdate,
                            timestamp_ns: epoch.elapsed().as_nanos() as u64,
                            fill_side: if side == Side::Buy { 0 } else { 1 },
                            fill_qty_lots,
                            fill_price_ticks,
                            ..Default::default()
                        };
                        let _ = feedback_producer.push(fill_event);
                    }
                } else if order_update.order_status == "Rejected" {
                    tracing::warn!(
                        order_link_id = %order_update.order_link_id,
                        "[exec] Order rejected by exchange"
                    );
                }
            }

            Some(wallet_data) = wrx.recv() => {
                // Wallet margin update from private WS -- push to strategy thread
                let im_rate: f64 = wallet_data.account_im_rate.parse().unwrap_or(0.0);
                let mm_rate: f64 = wallet_data.account_mm_rate.parse().unwrap_or(0.0);

                tracing::debug!(
                    im_rate = im_rate,
                    mm_rate = mm_rate,
                    "[exec] Wallet margin update, forwarding to strategy"
                );

                let wallet_event = hot_path::HotPathEvent {
                    event_type: hot_path::HotPathEventType::WalletUpdate,
                    timestamp_ns: epoch.elapsed().as_nanos() as u64,
                    im_rate,
                    mm_rate,
                    ..Default::default()
                };
                let _ = feedback_producer.push(wallet_event);
            }
        }
    }

    tracing::info!("[exec] Execution consumer shutdown complete");
    Ok(())
}

/// Run the main strategy event loop (legacy, pre-Phase 6).
///
/// Wires together: feed (shared book) -> signals -> strategy -> risk gate -> execution.
/// Supports both paper and live modes:
/// - Paper mode: uses PaperExecutionEngine for fill simulation, no exchange API calls
/// - Live mode: uses QuoteManager + ExecutionEngine for real order management
///
/// This function runs until the kill switch fires (from any source: SIGINT, stale data,
/// daily loss, price velocity) or an unrecoverable error occurs.
///
/// DEPRECATED: Use strategy_hot_loop + run_execution_consumer for Phase 6+ architecture.
#[deprecated(
    note = "Use strategy_hot_loop + run_execution_consumer for Phase 6+ SPSC architecture"
)]
#[allow(clippy::too_many_arguments)]
pub async fn run_strategy_loop(
    config: &Config,
    book: Arc<Mutex<ArrayOrderBook>>,
    trade_buffer: Arc<Mutex<TradeBuffer>>,
    ticker_state: Arc<Mutex<TickerState>>,
    health_monitor: Arc<Mutex<FeedHealthMonitor>>,
    kill_switch: KillSwitch,
    mut order_rx: Option<tokio::sync::mpsc::UnboundedReceiver<OrderUpdate>>,
    mut wallet_rx: Option<tokio::sync::mpsc::UnboundedReceiver<WalletData>>,
    creds: &Credentials,
) -> Result<()> {
    let is_paper_mode = config.paper.mode == "paper";

    let api_key = creds.api_key.as_deref().unwrap_or("");
    let api_secret = creds.api_secret.as_deref().unwrap_or("");

    let symbol = config.symbol.name.clone();
    let tick_size = config.symbol.tick_size;
    let lot_size = config.symbol.lot_size;

    // Initialize signal engine
    let mut signal_engine = SignalEngine::new(&config.signals);

    // Initialize strategy based on config
    let mut strategy = match config.strategy.strategy_type.as_str() {
        "avellaneda_stoikov" => {
            tracing::info!("Initializing Avellaneda-Stoikov strategy");
            Strategy::AvellanedaStoikov(AvellanedaStoikovState::new())
        }
        _ => {
            tracing::info!("Initializing fixed-spread strategy");
            Strategy::FixedSpread(FixedSpreadState::new())
        }
    };

    // Initialize risk manager
    let mut risk_manager = RiskManager::new(
        &config.risk,
        &config.strategy,
        &config.book,
        kill_switch.clone_ref(),
    );

    // Initialize margin monitor (RISK-11) -- only when margin config is present
    let mut margin_monitor: Option<MarginMonitor> = config.risk.margin.as_ref().map(|mc| {
        tracing::info!(
            reduce_limits = mc.reduce_limits_im_rate,
            cancel_unwind = mc.cancel_unwind_im_rate,
            emergency_flatten = mc.emergency_flatten_im_rate,
            "Margin monitor initialized"
        );
        MarginMonitor::new(mc)
    });

    // Base max position lots (for restoring after margin action changes)
    let base_max_position_lots = config.strategy.max_position_lots;

    // Mode-specific initialization
    let mut paper_engine: Option<PaperExecutionEngine> = None;
    let mut trade_logger: Option<TradeLogger> = None;
    let mut rest_client: Option<BybitRestClient> = None;
    let mut execution_engine: Option<ExecutionEngine> = None;
    let mut quote_manager: Option<QuoteManager> = None;
    let mut reconciler: Option<Reconciler> = None;

    if is_paper_mode {
        // Paper mode: create paper execution engine and trade logger
        paper_engine = Some(PaperExecutionEngine::new(
            config.paper.fill_probability,
            config.paper.latency_ms,
        ));

        let date_str = chrono_date_string();
        let log_path = format!(
            "{}/paper_trades_{}.jsonl",
            config.paper.trade_log_dir, date_str
        );
        match TradeLogger::new(Path::new(&log_path)) {
            Ok(logger) => {
                tracing::info!(path = %log_path, "Paper trade logger initialized");
                trade_logger = Some(logger);
            }
            Err(e) => {
                tracing::error!(error = %e, path = %log_path, "Failed to create paper trade logger");
            }
        }

        tracing::info!(
            fill_probability = config.paper.fill_probability,
            latency_ms = config.paper.latency_ms,
            "Paper execution engine initialized"
        );
    } else {
        // Live mode: create execution components
        let rc = BybitRestClient::new(
            config.exchange.rest_url.clone(),
            api_key.to_string(),
            api_secret.to_string(),
            config.exchange.recv_window_ms,
        );

        execution_engine = Some(ExecutionEngine::new(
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
        ));

        quote_manager = Some(QuoteManager::new(
            symbol.clone(),
            tick_size,
            lot_size,
            config.symbol.min_order_notional,
        ));

        let mut recon = Reconciler::new(config.execution.reconciliation_interval_secs, lot_size);

        // Query initial position from exchange
        match rc.get_positions(&symbol).await {
            Ok(positions) => {
                let initial_pos = parse_exchange_position(&positions, &symbol, lot_size);
                recon.reset_position(initial_pos);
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

        // Seed margin monitor from REST (best-effort, don't crash on failure)
        if let Some(ref mut mm) = margin_monitor {
            match rc.get_wallet_balance().await {
                Ok(balance) => {
                    mm.update_from_rest(balance.im_rate, balance.mm_rate, balance.equity);
                    tracing::info!(
                        im_rate = balance.im_rate,
                        mm_rate = balance.mm_rate,
                        equity = balance.equity,
                        "Initial margin state loaded from REST"
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        "Failed to seed margin state from REST, starting with zeros"
                    );
                }
            }
        }

        reconciler = Some(recon);
        rest_client = Some(rc);
    }

    // Set up intervals
    let mut tick_interval = interval(Duration::from_millis(config.strategy.tick_interval_ms));
    let mut stats_interval = interval(Duration::from_secs(
        config.observability.stats_interval_secs,
    ));

    // Track state for stats display
    let mut last_mid_price: Option<Price> = None;
    let mut last_spread_ticks: i64 = 0;
    let mut last_signals: Option<BookSignals> = None;
    let mut last_intent: Option<crate::strategy::QuoteIntent> = None;
    let mut last_trade_check_ms: u64 = 0;
    let mut last_warmup_log = std::time::Instant::now();
    let mut warmup_logged_once = false;

    // Create dummy receivers for modes that don't need them (never yields)
    let (_, mut dummy_rx) = tokio::sync::mpsc::unbounded_channel::<OrderUpdate>();
    let (_, mut dummy_wallet_rx) = tokio::sync::mpsc::unbounded_channel::<WalletData>();

    let mode_str = if is_paper_mode { "PAPER" } else { "LIVE" };
    tracing::info!(
        symbol = %symbol,
        mode = mode_str,
        tick_interval_ms = config.strategy.tick_interval_ms,
        stats_interval_secs = config.observability.stats_interval_secs,
        "Strategy loop started"
    );

    // Main select! loop
    let cancel_token = kill_switch.cancel_token();
    loop {
        // Choose which order_rx to use based on mode
        let rx = if let Some(ref mut real_rx) = order_rx {
            real_rx
        } else {
            &mut dummy_rx
        };

        // Choose which wallet_rx to use
        let wrx = if let Some(ref mut real_wrx) = wallet_rx {
            real_wrx
        } else {
            &mut dummy_wallet_rx
        };

        tokio::select! {
            _ = cancel_token.cancelled() => {
                // Emergency shutdown path
                tracing::info!("Kill switch cancellation received");
                if !is_paper_mode
                    && let Some(ref rc) = rest_client {
                        tracing::info!("Cancelling all orders");
                        if let Err(e) = rc.cancel_all_orders(&symbol).await {
                            tracing::error!(error = %e, "Failed to cancel all orders during shutdown");
                        }
                    }
                break;
            }

            _ = tick_interval.tick() => {
                // Strategy tick

                // a. Lock book, compute BookMetrics and extract data for signals
                let (metrics, bid_price_ticks, bid_qty, ask_price_ticks, ask_qty, imb5, imb10) = {
                    let book_guard = book.lock().unwrap();
                    if !book_guard.is_initialized() {
                        continue; // Book not ready yet, skip tick
                    }
                    let m = match BookMetrics::compute(&book_guard) {
                        Some(m) => m,
                        None => continue, // No BBO, skip tick
                    };
                    let bb = match book_guard.best_bid() {
                        Some(p) => p.as_ticks(),
                        None => continue,
                    };
                    let ba = match book_guard.best_ask() {
                        Some(p) => p.as_ticks(),
                        None => continue,
                    };
                    let bq = book_guard.best_bid_qty().as_raw();
                    let aq = book_guard.best_ask_qty().as_raw();
                    let i5 = compute_imbalance_n(&book_guard, 5);
                    let i10 = compute_imbalance_n(&book_guard, 10);
                    (m, bb, bq, ba, aq, i5, i10)
                };

                // b. Lock ticker_state briefly, read funding data
                let (funding_rate, next_funding_time) = {
                    let ts = ticker_state.lock().unwrap();
                    (
                        ts.funding_rate_f64(),
                        ts.next_funding_time.as_ref().and_then(|s| s.parse::<u64>().ok()),
                    )
                };

                // c. Update signal engine (no locks held during computation)
                let mid_ticks = (bid_price_ticks + ask_price_ticks) / 2;
                let signals = signal_engine.update_from_data(
                    metrics.microprice,
                    mid_ticks,
                    bid_price_ticks,
                    bid_qty,
                    ask_price_ticks,
                    ask_qty,
                    imb5,
                    imb10,
                    funding_rate,
                    next_funding_time,
                );

                // d. Warmup gate: skip strategy tick if signals not warm
                if !signals.all_warm {
                    if !warmup_logged_once || last_warmup_log.elapsed().as_secs() >= 5 {
                        tracing::info!(
                            vol_fast_warm = signal_engine.is_vol_fast_warm(),
                            vol_slow_warm = signal_engine.is_vol_slow_warm(),
                            "Warming up signal estimators -- skipping strategy tick"
                        );
                        last_warmup_log = std::time::Instant::now();
                        warmup_logged_once = true;
                    }
                    last_signals = Some(signals);
                    last_mid_price = Some(metrics.mid_price);
                    last_spread_ticks = metrics.spread_ticks;
                    continue;
                }

                // e. Check feed health
                let _feed_stale = {
                    health_monitor.lock().unwrap().check_stale()
                };

                // f. Check if strategy should refresh (MM-08)
                if !strategy.should_refresh(metrics.mid_price) {
                    last_signals = Some(signals);
                    last_mid_price = Some(metrics.mid_price);
                    last_spread_ticks = metrics.spread_ticks;
                    continue;
                }

                // f2. Update margin state on risk manager (RISK-11)
                if let Some(ref mm) = margin_monitor {
                    let action = mm.action();
                    risk_manager.set_margin_action(action, mm.account_im_rate());
                    match action {
                        MarginAction::ReduceLimits => {
                            let effective_max = mm.effective_max_position(base_max_position_lots);
                            risk_manager.set_effective_max_position(effective_max);
                        }
                        MarginAction::Normal => {
                            // Restore base position limits
                            risk_manager.set_effective_max_position(base_max_position_lots);
                        }
                        _ => {
                            // CancelAndUnwind / EmergencyFlatten: risk gate will reject
                        }
                    }
                }

                // g. Call strategy.on_tick -> QuoteIntent (still uses BookMetrics)
                let position = if is_paper_mode {
                    paper_engine.as_ref().unwrap().pnl().position()
                } else {
                    reconciler.as_ref().unwrap().position()
                };
                let intent = strategy.on_tick(&metrics, &signals, position, &config.strategy);
                last_intent = Some(intent.clone());

                // h. Risk gate
                if let Err(rejection) = risk_manager.check_quote(
                    &intent,
                    metrics.mid_price,
                    position,
                    _feed_stale,
                ) {
                    tracing::warn!(
                        rejection = %rejection,
                        "Risk gate rejected quote"
                    );
                    last_signals = Some(signals);
                    last_mid_price = Some(metrics.mid_price);
                    last_spread_ticks = metrics.spread_ticks;
                    continue;
                }

                // i. Mode branch: paper vs live execution
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_millis() as u64;

                if is_paper_mode {
                    let pe = paper_engine.as_mut().unwrap();

                    // Reconcile quotes with shadow order book
                    {
                        let book_guard = book.lock().unwrap();
                        pe.reconcile_quotes(&intent, &book_guard, now_ms);
                    }

                    // Get recent trades for fill simulation
                    let recent_trades: Vec<Trade> = {
                        let tb = trade_buffer.lock().unwrap();
                        tb.iter().filter(|t| t.timestamp > last_trade_check_ms).cloned().collect()
                    };
                    last_trade_check_ms = now_ms;

                    // Simulate fills
                    let fills = pe.simulate_fills(&recent_trades, now_ms);

                    // Log fills
                    if !fills.is_empty() {
                        if let Some(ref mut logger) = trade_logger {
                            for fill in &fills {
                                let entry = TradeLogEntry {
                                    timestamp_ms: fill.fill_time,
                                    event_type: "FILL".to_string(),
                                    order_id: fill.order_id.clone(),
                                    side: match fill.side {
                                        Side::Buy => "Buy".to_string(),
                                        Side::Sell => "Sell".to_string(),
                                    },
                                    price_ticks: fill.price.as_ticks(),
                                    qty_lots: fill.qty.as_raw(),
                                    position_after: pe.pnl().position(),
                                    realized_pnl_ticks: pe.pnl().realized_pnl_ticks(),
                                    unrealized_pnl_ticks: pe.pnl().unrealized_pnl_ticks(mid_ticks),
                                    microprice: signals.microprice,
                                    raw_ofi: signals.raw_ofi,
                                    vol_fast: signals.vol_fast,
                                    vol_slow: signals.vol_slow,
                                };
                                if let Err(e) = logger.log(&entry) {
                                    tracing::error!(error = %e, "Failed to log paper trade");
                                }
                            }
                        }

                        tracing::info!(
                            fill_count = fills.len(),
                            position = pe.pnl().position(),
                            realized_pnl = pe.pnl().realized_pnl_ticks(),
                            "Paper fills simulated"
                        );
                    }
                } else {
                    // Live mode: quote manager reconcile
                    let best_bid = {
                        let book_guard = book.lock().unwrap();
                        book_guard.best_bid()
                    };
                    let best_ask = {
                        let book_guard = book.lock().unwrap();
                        book_guard.best_ask()
                    };

                    let qm = quote_manager.as_mut().unwrap();
                    let ee = execution_engine.as_mut().unwrap();
                    if let Err(e) = qm.reconcile(&intent, ee, best_bid, best_ask).await {
                        tracing::warn!(error = %e, "Quote reconciliation error");
                    }

                    // Periodic reconciliation (self-throttled)
                    let recon = reconciler.as_mut().unwrap();
                    let rc = rest_client.as_ref().unwrap();
                    if let Err(e) = recon.reconcile(rc, &symbol).await {
                        tracing::warn!(error = %e, "Position reconciliation error");
                    }
                }

                // Update tracked state for stats
                last_signals = Some(signals);
                last_mid_price = Some(metrics.mid_price);
                last_spread_ticks = metrics.spread_ticks;
            }

            Some(order_update) = rx.recv() => {
                // Private WS order/fill update (live mode only)
                if is_paper_mode {
                    continue; // Should never happen, but guard anyway
                }

                let qm = quote_manager.as_mut().unwrap();

                // Update QuoteManager resting state
                qm.on_order_update(
                    &order_update.order_link_id,
                    &order_update.order_status,
                );

                // Process fills
                if order_update.order_status == "Filled"
                    || order_update.order_status == "PartiallyFilled"
                {
                    let cum_exec_qty: f64 = order_update.cum_exec_qty.parse().unwrap_or(0.0);
                    let fill_qty_lots = (cum_exec_qty / lot_size).round() as u64;

                    if fill_qty_lots > 0 {
                        let side = if order_update.side == "Buy" {
                            Side::Buy
                        } else {
                            Side::Sell
                        };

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
                            reconciler.as_mut().unwrap().update_position(side, Quantity::from_raw(fill_qty_lots));
                        }
                    }
                } else if order_update.order_status == "Rejected" {
                    tracing::warn!(
                        order_link_id = %order_update.order_link_id,
                        "Order rejected by exchange"
                    );
                }
            }

            Some(wallet_data) = wrx.recv() => {
                // Wallet margin update from private WS (RISK-11)
                if let Some(ref mut mm) = margin_monitor {
                    tracing::debug!(
                        im_rate = %wallet_data.account_im_rate,
                        mm_rate = %wallet_data.account_mm_rate,
                        "Wallet margin update"
                    );
                    mm.update(&wallet_data);
                }
            }

            _ = stats_interval.tick() => {
                // OBS-02: Periodic stats output with signal values
                let position: i64;
                let rpnl: i64;
                let upnl: i64;

                if is_paper_mode {
                    let pe = paper_engine.as_ref().unwrap();
                    position = pe.pnl().position();
                    rpnl = pe.pnl().realized_pnl_ticks();
                    let mid = last_mid_price.map(|p| p.as_ticks()).unwrap_or(0);
                    upnl = pe.pnl().unrealized_pnl_ticks(mid);
                } else {
                    position = reconciler.as_ref().unwrap().position();
                    rpnl = risk_manager.daily_pnl_ticks();
                    upnl = 0; // Live mode doesn't track unrealized in this simple display
                };

                let mid_str = last_mid_price
                    .map(|p| format!("{:.2}", p.to_f64(tick_size)))
                    .unwrap_or_else(|| "N/A".to_string());
                let ks_status = if kill_switch.is_active() { "ACTIVE" } else { "ok" };

                // Build signal portion of stats
                let (microprice_str, ofi_str, vol_f_str, vol_s_str, imb5_str, warm_str) =
                    if let Some(ref sig) = last_signals {
                        (
                            format!("{:.1}", sig.microprice),
                            format!("{:.4}", sig.raw_ofi),
                            format!("{:.4}", sig.vol_fast),
                            format!("{:.4}", sig.vol_slow),
                            format!("{:.3}", sig.imbalance_5),
                            if sig.all_warm { "yes" } else { "no" },
                        )
                    } else {
                        (
                            "N/A".to_string(),
                            "N/A".to_string(),
                            "N/A".to_string(),
                            "N/A".to_string(),
                            "N/A".to_string(),
                            "no",
                        )
                    };

                // Build margin portion of stats
                let im_rate_str = if let Some(ref mm) = margin_monitor {
                    format!("{:.4}", mm.account_im_rate())
                } else {
                    "N/A".to_string()
                };

                // Build quote intent portion of stats (bid/ask from last QuoteIntent)
                let (bid_str, ask_str) = if let Some(ref li) = last_intent {
                    (
                        li.bid_price
                            .map(|p| format!("{:.2}", p.to_f64(tick_size)))
                            .unwrap_or_else(|| "---".to_string()),
                        li.ask_price
                            .map(|p| format!("{:.2}", p.to_f64(tick_size)))
                            .unwrap_or_else(|| "---".to_string()),
                    )
                } else {
                    ("N/A".to_string(), "N/A".to_string())
                };

                tracing::info!(
                    "STATS | pos={pos} | rpnl={rpnl}t | upnl={upnl}t | spread={spread}t | mid={mid} | bid={bid} | ask={ask} | microprice={mp} | ofi={ofi} | vol_f={vf} | vol_s={vs} | imb5={imb5} | im_rate={im} | warm={warm} | ks={ks}",
                    pos = position,
                    rpnl = rpnl,
                    upnl = upnl,
                    spread = last_spread_ticks,
                    mid = mid_str,
                    bid = bid_str,
                    ask = ask_str,
                    mp = microprice_str,
                    ofi = ofi_str,
                    vf = vol_f_str,
                    vs = vol_s_str,
                    imb5 = imb5_str,
                    im = im_rate_str,
                    warm = warm_str,
                    ks = ks_status,
                );
            }
        }
    }

    // Flush trade logger on shutdown
    if let Some(ref mut logger) = trade_logger {
        let _ = logger.flush();
    }

    tracing::info!("Strategy loop shutdown complete");
    Ok(())
}

/// Generate a date string for trade log filenames (YYYYMMDD format).
fn chrono_date_string() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    // Simple date computation without chrono dependency
    let days = secs / 86400;
    // Unix epoch is 1970-01-01
    let (year, month, day) = days_to_ymd(days);
    format!("{:04}{:02}{:02}", year, month, day)
}

/// Convert days since Unix epoch to (year, month, day).
fn days_to_ymd(days: u64) -> (u64, u64, u64) {
    // Civil calendar algorithm from Howard Hinnant
    let z = days + 719468;
    let era = z / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

/// Parse exchange position from API response.
/// Returns signed position in lots: positive = long, negative = short, 0 = flat.
fn parse_exchange_position(
    positions: &[crate::execution::rest_client::PositionInfo],
    symbol: &str,
    lot_size: f64,
) -> i64 {
    for pos in positions {
        if pos.symbol == symbol {
            let size: f64 = pos.size.parse().unwrap_or(0.0);
            let lots = (size / lot_size).round() as i64;
            return match pos.side.as_str() {
                "Buy" => lots,
                "Sell" => -lots,
                _ => 0,
            };
        }
    }
    0
}
