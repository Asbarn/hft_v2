//! Hot-path data types and strategy thread entry point.
//!
//! Defines the SPSC ring buffer event types that flow between the I/O thread
//! (tokio runtime) and the dedicated strategy `std::thread`. All types are
//! `Copy` to enable zero-allocation transfer through the rtrb ring buffer.
//!
//! Data flow:
//! - Feed (I/O) -> SPSC -> strategy_hot_loop: `HotPathEvent` (BookUpdate, TickerUpdate, Shutdown)
//! - Execution consumer -> feedback SPSC -> strategy_hot_loop: `HotPathEvent` (FillUpdate, WalletUpdate)
//! - strategy_hot_loop -> SPSC -> execution consumer: `QuoteCommand`

/// Compact event struct carrying pre-extracted data from the I/O thread.
///
/// Uses a flat layout where all fields are always present; `event_type` determines
/// which fields are meaningful. This avoids enum overhead and keeps the struct `Copy`.
/// The struct is sized to fit within 4 cache lines (256 bytes max).
#[derive(Clone, Copy, Debug)]
pub struct HotPathEvent {
    pub event_type: HotPathEventType,
    /// Nanoseconds since process-start epoch (for latency tracking).
    pub timestamp_ns: u64,

    // === Book data (meaningful when event_type == BookUpdate) ===
    pub mid_ticks: i64,
    pub bid_price_ticks: i64,
    pub bid_qty: u64,
    pub ask_price_ticks: i64,
    pub ask_qty: u64,
    pub spread_ticks: i64,
    pub microprice: f64,
    pub imbalance_5: f64,
    pub imbalance_10: f64,
    pub book_initialized: bool,

    // === Trade volume (meaningful when event_type == BookUpdate) ===
    /// Cumulative trade volume delta since the last BookUpdate event.
    /// I/O thread tracks running total from TradeBuffer and computes delta per push.
    /// Paper fill simulation uses this as a proxy for fill probability.
    pub trade_volume_since_last: u64,

    // === Ticker data (meaningful when event_type == TickerUpdate) ===
    pub funding_rate: f64,      // f64::NAN if not available
    pub next_funding_time: u64, // 0 if not available

    // === Wallet data (meaningful when event_type == WalletUpdate) ===
    pub im_rate: f64, // account IM rate (0.0 when not a WalletUpdate)
    pub mm_rate: f64, // account MM rate (0.0 when not a WalletUpdate)

    // === Fill data (meaningful when event_type == FillUpdate) ===
    pub fill_side: u8,         // 0 = Buy, 1 = Sell (only when FillUpdate)
    pub fill_qty_lots: u64,    // filled quantity in lots (only when FillUpdate)
    pub fill_price_ticks: i64, // fill execution price in ticks (only when FillUpdate)
}

/// Event type discriminant for HotPathEvent.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u8)]
pub enum HotPathEventType {
    BookUpdate = 0,
    TickerUpdate = 1,
    WalletUpdate = 2,
    FillUpdate = 3,
    Shutdown = 255,
}

impl Default for HotPathEvent {
    fn default() -> Self {
        Self {
            event_type: HotPathEventType::BookUpdate,
            timestamp_ns: 0,
            mid_ticks: 0,
            bid_price_ticks: 0,
            bid_qty: 0,
            ask_price_ticks: 0,
            ask_qty: 0,
            spread_ticks: 0,
            microprice: 0.0,
            imbalance_5: 0.0,
            imbalance_10: 0.0,
            book_initialized: false,
            trade_volume_since_last: 0,
            funding_rate: f64::NAN,
            next_funding_time: 0,
            im_rate: 0.0,
            mm_rate: 0.0,
            fill_side: 0,
            fill_qty_lots: 0,
            fill_price_ticks: 0,
        }
    }
}

/// Command from strategy thread back to I/O/execution thread.
#[derive(Clone, Copy, Debug)]
pub struct QuoteCommand {
    pub command_type: QuoteCommandType,
    pub bid_price_ticks: i64, // 0 = no bid
    pub bid_qty_lots: u64,
    pub ask_price_ticks: i64, // 0 = no ask
    pub ask_qty_lots: u64,
    pub timestamp_ns: u64, // for latency tracking
}

/// Command type discriminant for QuoteCommand.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u8)]
pub enum QuoteCommandType {
    UpdateQuotes = 0,
    CancelAll = 1,
}

impl Default for QuoteCommand {
    fn default() -> Self {
        Self {
            command_type: QuoteCommandType::CancelAll,
            bid_price_ticks: 0,
            bid_qty_lots: 0,
            ask_price_ticks: 0,
            ask_qty_lots: 0,
            timestamp_ns: 0,
        }
    }
}

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::book::book::ArrayOrderBook;
use crate::book::metrics::BookMetrics;
use crate::config::settings::Config;
use crate::core::types::{Price, Quantity, Side};
use crate::engine::latency::LatencyHistograms;
use crate::engine::state::{PersistedState, StateGuard};
use crate::paper::PaperExecutionEngine;
use crate::paper::trade_log::{TradeLogEntry, TradeLogger};
use crate::risk::kill_switch::KillSwitch;
use crate::risk::margin_monitor::{MarginAction, MarginMonitor};
use crate::risk::pre_trade::RiskManager;
use crate::signals::SignalEngine;
use crate::signals::adverse_selection::AdverseSelectionDetector;
use crate::strategy::{AvellanedaStoikovState, FixedSpreadState, QuoteIntent, Strategy};

/// Run the strategy hot loop on a dedicated `std::thread`.
///
/// This is the zero-allocation hot path. All data arrives via SPSC ring buffers:
/// - `event_consumer`: BookUpdate, TickerUpdate, Shutdown from the feed I/O thread
/// - `feedback_consumer`: FillUpdate, WalletUpdate from the execution consumer
/// - `command_producer`: QuoteCommand back to the I/O/execution thread
///
/// The only shared mutable state is `kill_switch_active` (AtomicBool).
/// All strategy-owned state (SignalEngine, Strategy, RiskManager, PaperExecutionEngine)
/// lives entirely on this thread with no locking.
#[allow(clippy::too_many_arguments)]
pub fn strategy_hot_loop(
    mut event_consumer: rtrb::Consumer<HotPathEvent>,
    mut feedback_consumer: rtrb::Consumer<HotPathEvent>,
    mut command_producer: rtrb::Producer<QuoteCommand>,
    kill_switch_active: Arc<AtomicBool>,
    config: Config,
    epoch: std::time::Instant,
    initial_state: PersistedState,
) {
    tracing::info!("Strategy hot loop started on dedicated thread");

    // CPU core pinning (Phase 6 Plan 2)
    if config.performance.strategy_core_id >= 0 {
        let core_id = core_affinity::CoreId {
            id: config.performance.strategy_core_id as usize,
        };
        if core_affinity::set_for_current(core_id) {
            tracing::info!(
                core_id = config.performance.strategy_core_id,
                "Strategy thread pinned to core"
            );
        } else {
            tracing::warn!(
                core_id = config.performance.strategy_core_id,
                "Failed to pin strategy thread to core"
            );
        }
    } else {
        tracing::info!("Strategy thread CPU pinning disabled (strategy_core_id = -1)");
    }

    let is_paper_mode = config.paper.mode == "paper";
    let tick_size = config.symbol.tick_size;

    // Initialize signal engine
    let mut signal_engine = SignalEngine::new(&config.signals);

    // Initialize adverse selection detector
    let mut adverse_detector = AdverseSelectionDetector::new();

    // Initialize strategy based on config
    let mut strategy = match config.strategy.strategy_type.as_str() {
        "avellaneda_stoikov" => {
            tracing::info!("[hot] Initializing Avellaneda-Stoikov strategy");
            Strategy::AvellanedaStoikov(AvellanedaStoikovState::new())
        }
        _ => {
            tracing::info!("[hot] Initializing fixed-spread strategy");
            Strategy::FixedSpread(FixedSpreadState::new())
        }
    };

    // Initialize risk manager (uses a dummy KillSwitch for triggering from this thread)
    let kill_switch_for_risk = KillSwitch::new();
    let mut risk_manager = RiskManager::new(
        &config.risk,
        &config.strategy,
        &config.book,
        kill_switch_for_risk.clone_ref(),
    );

    // Initialize margin monitor (RISK-11)
    let mut margin_monitor: Option<MarginMonitor> = config.risk.margin.as_ref().map(|mc| {
        tracing::info!(
            reduce_limits = mc.reduce_limits_im_rate,
            cancel_unwind = mc.cancel_unwind_im_rate,
            emergency_flatten = mc.emergency_flatten_im_rate,
            "[hot] Margin monitor initialized"
        );
        MarginMonitor::new(mc)
    });

    let base_max_position_lots = config.strategy.max_position_lots;

    // Paper mode initialization
    let mut paper_engine: Option<PaperExecutionEngine> = None;
    let mut trade_logger: Option<TradeLogger> = None;

    if is_paper_mode {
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
                tracing::info!(path = %log_path, "[hot] Paper trade logger initialized");
                trade_logger = Some(logger);
            }
            Err(e) => {
                tracing::error!(error = %e, path = %log_path, "[hot] Failed to create paper trade logger");
            }
        }

        tracing::info!(
            fill_probability = config.paper.fill_probability,
            latency_ms = config.paper.latency_ms,
            "[hot] Paper execution engine initialized"
        );
    }

    // State persistence: initialize from recovered state
    // Wrap in StateGuard for panic safety -- Drop impl saves state during stack unwinding
    let state_dir = config.persistence.state_dir.clone();
    let heartbeat_secs = config.persistence.heartbeat_secs;
    let mut guard = StateGuard {
        state: initial_state,
        dir: state_dir.clone(),
    };
    let mut last_state_save = std::time::Instant::now();

    // Alias for convenience (guard.state is the canonical PersistedState)
    #[allow(unused_macros)]
    macro_rules! persisted_state {
        () => {
            guard.state
        };
    }

    tracing::info!(
        position = guard.state.position_lots,
        pnl = guard.state.realized_pnl_ticks,
        fills = guard.state.fill_count,
        "[hot] Initial state loaded (position/pnl from recovery)"
    );

    // Stale feed detection (tracked on strategy thread, no Mutex needed)
    let stale_threshold = std::time::Duration::from_secs(config.book.stale_threshold_secs);
    let mut last_book_update = epoch; // will be set on first BookUpdate

    // Tracking state
    let mut last_mid_price: Option<Price> = None;
    let mut last_mid_ticks: i64 = 0; // for adverse selection detector
    let mut last_spread_ticks: i64 = 0;
    let mut last_signals: Option<crate::signals::BookSignals> = None;
    let mut last_intent: Option<QuoteIntent> = None;
    let mut last_warmup_log = std::time::Instant::now();
    let mut warmup_logged_once = false;

    // Position tracking (owned by this thread)
    // In paper mode, position comes from PaperExecutionEngine.
    // In live mode, position comes from fill events (FillUpdate).
    // Initialize from persisted state for continuity across restarts.
    let mut live_position: i64 = guard.state.position_lots;

    // Stats timing
    let mut last_stats_time = std::time::Instant::now();
    let stats_interval_secs = config.observability.stats_interval_secs;

    // HDR histogram latency tracking (Phase 6 Plan 2)
    let mut histograms = LatencyHistograms::new();
    let mut last_latency_report = std::time::Instant::now();
    let mut housekeeping_counter: u64 = 0;
    let mut latency_summary_counter: u64 = 0;

    // Event counter for periodic Instant::now() checks

    // Funding rate state (updated by TickerUpdate events)
    let mut current_funding_rate: Option<f64> = None;
    let mut current_next_funding_time: Option<u64> = None;

    // Main spin loop
    loop {
        // 1. Check kill switch (fast path: single atomic load)
        if kill_switch_active.load(Ordering::Acquire) {
            tracing::info!("[hot] Kill switch detected, exiting hot loop");
            // Send CancelAll command before exiting
            let _ = command_producer.push(QuoteCommand {
                command_type: QuoteCommandType::CancelAll,
                timestamp_ns: epoch.elapsed().as_nanos() as u64,
                ..Default::default()
            });
            break;
        }

        // 2. Periodic housekeeping -- stats, heartbeat state save, latency reporting.
        //
        //    This runs BEFORE event processing on purpose. The handlers below `continue`
        //    on several paths (warmup, no quote refresh, risk rejection), so housekeeping
        //    placed after them is starved exactly when the engine is busy: in a live run
        //    that produced one STATS line in 160s instead of one every 5s, and no latency
        //    report at all. The counter gate keeps `Instant::now()` off the spin path.
        housekeeping_counter += 1;
        if housekeeping_counter >= 100 {
            housekeeping_counter = 0;
            let now = std::time::Instant::now();

            if now.duration_since(last_stats_time).as_secs() >= stats_interval_secs {
                last_stats_time = now;
                emit_stats(
                    is_paper_mode,
                    &paper_engine,
                    live_position,
                    &risk_manager,
                    last_mid_price,
                    last_spread_ticks,
                    &last_signals,
                    &last_intent,
                    &margin_monitor,
                    tick_size,
                    kill_switch_active.load(Ordering::Relaxed),
                );
            }

            if heartbeat_secs > 0 && now.duration_since(last_state_save).as_secs() >= heartbeat_secs
            {
                if let Err(e) = guard.state.save(&state_dir) {
                    tracing::error!(error = %e, "[hot] Failed heartbeat state save");
                }
                last_state_save = now;
            }

            if now.duration_since(last_latency_report).as_secs() >= 5 {
                histograms.report();
                histograms.reset();
                last_latency_report = now;

                // Roughly once a minute, also emit the since-start distribution. A market
                // maker is usually killed by a supervisor rather than exiting cleanly, so
                // the whole-run summary must not depend on reaching shutdown.
                latency_summary_counter += 1;
                if latency_summary_counter >= 12 {
                    latency_summary_counter = 0;
                    histograms.report_final();
                }
            }
        }

        // 3. Check feedback consumer first (fills/wallet are higher priority)
        while let Ok(fb_event) = feedback_consumer.pop() {
            match fb_event.event_type {
                HotPathEventType::FillUpdate => {
                    let side = if fb_event.fill_side == 0 {
                        Side::Buy
                    } else {
                        Side::Sell
                    };
                    let signed_qty = match side {
                        Side::Buy => fb_event.fill_qty_lots as i64,
                        Side::Sell => -(fb_event.fill_qty_lots as i64),
                    };
                    live_position += signed_qty;
                    // Persist state on fill (P&L computed internally)
                    let pnl_delta = guard.state.update_on_fill(
                        side,
                        fb_event.fill_qty_lots,
                        fb_event.fill_price_ticks,
                    );
                    if pnl_delta != 0 {
                        risk_manager.record_fill_pnl(pnl_delta);
                    }
                    // Record fill for adverse selection tracking
                    adverse_detector.on_fill(fb_event.fill_side, last_mid_ticks);
                    if let Err(e) = guard.state.save(&state_dir) {
                        tracing::error!(error = %e, "[hot] Failed to persist state on fill");
                    }
                    tracing::info!(
                        side = ?side,
                        qty_lots = fb_event.fill_qty_lots,
                        fill_price_ticks = fb_event.fill_price_ticks,
                        pnl_delta = pnl_delta,
                        position = live_position,
                        "[hot] Fill received on strategy thread"
                    );
                }
                HotPathEventType::WalletUpdate => {
                    if let Some(ref mut mm) = margin_monitor {
                        mm.update_rates(fb_event.im_rate, fb_event.mm_rate);
                        tracing::debug!(
                            im_rate = fb_event.im_rate,
                            mm_rate = fb_event.mm_rate,
                            "[hot] Wallet margin update"
                        );
                    }
                }
                _ => {}
            }
        }

        // 4. Check feed event consumer
        let event = match event_consumer.pop() {
            Ok(event) => event,
            Err(_) => {
                std::hint::spin_loop();
                continue;
            }
        };

        match event.event_type {
            HotPathEventType::Shutdown => {
                tracing::info!("[hot] Shutdown event received, exiting hot loop");
                break;
            }

            HotPathEventType::TickerUpdate => {
                // Update funding rate state
                if !event.funding_rate.is_nan() {
                    current_funding_rate = Some(event.funding_rate);
                }
                if event.next_funding_time != 0 {
                    current_next_funding_time = Some(event.next_funding_time);
                }
            }

            HotPathEventType::WalletUpdate => {
                // WalletUpdate can also come through the feed SPSC in some configurations
                if let Some(ref mut mm) = margin_monitor {
                    mm.update_rates(event.im_rate, event.mm_rate);
                }
            }

            HotPathEventType::FillUpdate => {
                // FillUpdate can also come through the feed SPSC in some configurations
                let side = if event.fill_side == 0 {
                    Side::Buy
                } else {
                    Side::Sell
                };
                let signed_qty = match side {
                    Side::Buy => event.fill_qty_lots as i64,
                    Side::Sell => -(event.fill_qty_lots as i64),
                };
                live_position += signed_qty;
                // Persist state on fill (P&L computed internally)
                let pnl_delta =
                    guard
                        .state
                        .update_on_fill(side, event.fill_qty_lots, event.fill_price_ticks);
                if pnl_delta != 0 {
                    risk_manager.record_fill_pnl(pnl_delta);
                }
                // Record fill for adverse selection tracking
                adverse_detector.on_fill(event.fill_side, last_mid_ticks);
                if let Err(e) = guard.state.save(&state_dir) {
                    tracing::error!(error = %e, "[hot] Failed to persist state on fill (feed path)");
                }
            }

            HotPathEventType::BookUpdate => {
                if !event.book_initialized {
                    continue; // Book not ready yet
                }

                // Timestamp: start of processing (after SPSC pop)
                let pop_time = std::time::Instant::now();

                // Check feed staleness BEFORE updating timestamp
                let feed_stale = last_book_update.elapsed() > stale_threshold;

                // Track last book update for stale feed detection
                last_book_update = pop_time;
                let now_ns = pop_time.duration_since(epoch).as_nanos() as u64;
                let event_age_ns = now_ns.saturating_sub(event.timestamp_ns);
                histograms.record_io_to_strategy(event_age_ns.max(1));

                // Track mid-price for adverse selection detector
                last_mid_ticks = event.mid_ticks;

                // a. Update signal engine from pre-extracted data
                let mut signals = signal_engine.update_from_data(
                    event.microprice,
                    event.mid_ticks,
                    event.bid_price_ticks,
                    event.bid_qty,
                    event.ask_price_ticks,
                    event.ask_qty,
                    event.imbalance_5,
                    event.imbalance_10,
                    current_funding_rate,
                    current_next_funding_time,
                );

                // a2. Update adverse selection detector and inject toxicity into signals
                signals.toxicity = adverse_detector.on_book_update(event.mid_ticks);

                // Timestamp: signal computation done
                let signal_done = std::time::Instant::now();
                histograms
                    .record_signal_compute(signal_done.duration_since(pop_time).as_nanos() as u64);

                // b. Warmup gate
                if !signals.all_warm {
                    if !warmup_logged_once || last_warmup_log.elapsed().as_secs() >= 5 {
                        tracing::info!(
                            vol_fast_warm = signal_engine.is_vol_fast_warm(),
                            vol_slow_warm = signal_engine.is_vol_slow_warm(),
                            "[hot] Warming up signal estimators -- skipping strategy tick"
                        );
                        last_warmup_log = std::time::Instant::now();
                        warmup_logged_once = true;
                    }
                    last_signals = Some(signals);
                    last_mid_price = Some(Price::from_ticks(event.mid_ticks));
                    last_spread_ticks = event.spread_ticks;
                    continue;
                }

                // c. Construct BookMetrics for strategy compatibility
                let metrics = BookMetrics {
                    mid_price: Price::from_ticks(event.mid_ticks),
                    microprice: event.microprice,
                    spread_ticks: event.spread_ticks,
                    imbalance: event.imbalance_5, // BBO imbalance
                };

                // d. Check if strategy should refresh (MM-08)
                if !strategy.should_refresh(metrics.mid_price) {
                    last_signals = Some(signals);
                    last_mid_price = Some(metrics.mid_price);
                    last_spread_ticks = metrics.spread_ticks;
                    continue;
                }

                // e. Update margin state on risk manager (RISK-11)
                if let Some(ref mm) = margin_monitor {
                    let action = mm.action();
                    risk_manager.set_margin_action(action, mm.account_im_rate());
                    match action {
                        MarginAction::ReduceLimits => {
                            let effective_max = mm.effective_max_position(base_max_position_lots);
                            risk_manager.set_effective_max_position(effective_max);
                        }
                        MarginAction::Normal => {
                            risk_manager.set_effective_max_position(base_max_position_lots);
                        }
                        _ => {}
                    }
                }

                // f. Get position
                let position = if is_paper_mode {
                    paper_engine.as_ref().unwrap().pnl().position()
                } else {
                    live_position
                };

                // g. Call strategy.on_tick -> QuoteIntent
                let intent = strategy.on_tick(&metrics, &signals, position, &config.strategy);
                last_intent = Some(intent.clone());

                // Timestamp: strategy computation done
                let strategy_done = std::time::Instant::now();
                histograms.record_strategy_compute(
                    strategy_done.duration_since(signal_done).as_nanos() as u64,
                );

                // h. Risk gate (feed_stale computed at top of BookUpdate handler)
                let risk_result =
                    risk_manager.check_quote(&intent, metrics.mid_price, position, feed_stale);

                // Timestamp: risk check done
                let risk_done = std::time::Instant::now();
                histograms
                    .record_risk_check(risk_done.duration_since(strategy_done).as_nanos() as u64);
                histograms
                    .record_tick_to_order(risk_done.duration_since(pop_time).as_nanos() as u64);

                if let Err(rejection) = risk_result {
                    tracing::warn!(
                        rejection = %rejection,
                        "[hot] Risk gate rejected quote"
                    );
                    last_signals = Some(signals);
                    last_mid_price = Some(metrics.mid_price);
                    last_spread_ticks = metrics.spread_ticks;
                    continue;
                }

                // i. Paper mode: handle fill simulation internally
                if is_paper_mode {
                    let pe = paper_engine.as_mut().unwrap();

                    // Build a minimal book for reconcile_quotes (just BBO for queue-ahead)
                    let mini_book = ArrayOrderBook::new(tick_size, config.symbol.lot_size);
                    // Note: queue_ahead will be 0 since mini_book is empty.
                    // This is acceptable -- paper fills use trade_volume_since_last instead.

                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as u64;

                    pe.reconcile_quotes(&intent, &mini_book, now_ms);

                    // Simulate fills using trade_volume_since_last as volume proxy
                    if event.trade_volume_since_last > 0 {
                        // Create synthetic trades at BBO prices for fill simulation
                        let mut synthetic_trades = Vec::new();
                        if event.trade_volume_since_last > 0 {
                            // Split volume between buy and sell sides equally
                            let half_vol = event.trade_volume_since_last / 2;
                            if half_vol > 0 {
                                synthetic_trades.push(crate::feed::trade_buffer::Trade {
                                    timestamp: now_ms,
                                    price: Price::from_ticks(event.bid_price_ticks),
                                    qty: Quantity::from_raw(half_vol),
                                    side: Side::Sell,
                                });
                                synthetic_trades.push(crate::feed::trade_buffer::Trade {
                                    timestamp: now_ms,
                                    price: Price::from_ticks(event.ask_price_ticks),
                                    qty: Quantity::from_raw(
                                        event.trade_volume_since_last - half_vol,
                                    ),
                                    side: Side::Buy,
                                });
                            }
                        }

                        let fills = pe.simulate_fills(&synthetic_trades, now_ms);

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
                                        unrealized_pnl_ticks: pe
                                            .pnl()
                                            .unrealized_pnl_ticks(event.mid_ticks),
                                        microprice: signals.microprice,
                                        raw_ofi: signals.raw_ofi,
                                        vol_fast: signals.vol_fast,
                                        vol_slow: signals.vol_slow,
                                    };
                                    if let Err(e) = logger.log(&entry) {
                                        tracing::error!(error = %e, "[hot] Failed to log paper trade");
                                    }
                                }
                            }

                            tracing::info!(
                                fill_count = fills.len(),
                                position = pe.pnl().position(),
                                realized_pnl = pe.pnl().realized_pnl_ticks(),
                                "[hot] Paper fills simulated"
                            );
                        }
                    }
                }

                // j. Push QuoteCommand to execution consumer (live mode)
                // In paper mode we still push so the execution consumer can track state,
                // but the paper engine handles fills internally.
                let cmd = if intent.bid_price.is_none() && intent.ask_price.is_none() {
                    QuoteCommand {
                        command_type: QuoteCommandType::CancelAll,
                        timestamp_ns: epoch.elapsed().as_nanos() as u64,
                        ..Default::default()
                    }
                } else {
                    QuoteCommand {
                        command_type: QuoteCommandType::UpdateQuotes,
                        bid_price_ticks: intent.bid_price.map(|p| p.as_ticks()).unwrap_or(0),
                        bid_qty_lots: intent.bid_qty.as_raw(),
                        ask_price_ticks: intent.ask_price.map(|p| p.as_ticks()).unwrap_or(0),
                        ask_qty_lots: intent.ask_qty.as_raw(),
                        timestamp_ns: epoch.elapsed().as_nanos() as u64,
                    }
                };
                if command_producer.push(cmd).is_err() {
                    // Command buffer full -- execution consumer falling behind
                    tracing::warn!("[hot] Command SPSC full, dropping QuoteCommand");
                }

                // Update tracked state for stats
                last_signals = Some(signals);
                last_mid_price = Some(metrics.mid_price);
                last_spread_ticks = metrics.spread_ticks;
            }
        }
    }

    // Final state save on clean exit (guard.drop() will also save, idempotent)
    if let Err(e) = guard.state.save(&state_dir) {
        tracing::error!(error = %e, "[hot] Failed to save state on shutdown");
    } else {
        tracing::info!(
            position = guard.state.position_lots,
            pnl = guard.state.realized_pnl_ticks,
            fills = guard.state.fill_count,
            "[hot] State persisted on shutdown"
        );
    }

    // Flush trade logger on shutdown
    if let Some(ref mut logger) = trade_logger {
        let _ = logger.flush();
    }

    // Whole-run latency summary (lifetime histograms, never reset)
    histograms.report_final();

    tracing::info!("[hot] Strategy hot loop shutdown complete");
}

/// Emit periodic stats from the hot loop (allowed to allocate -- runs infrequently).
#[allow(clippy::too_many_arguments)]
fn emit_stats(
    is_paper_mode: bool,
    paper_engine: &Option<PaperExecutionEngine>,
    live_position: i64,
    risk_manager: &RiskManager,
    last_mid_price: Option<Price>,
    last_spread_ticks: i64,
    last_signals: &Option<crate::signals::BookSignals>,
    last_intent: &Option<QuoteIntent>,
    margin_monitor: &Option<MarginMonitor>,
    tick_size: f64,
    ks_active: bool,
) {
    let (position, rpnl, upnl) = if is_paper_mode {
        let pe = paper_engine.as_ref().unwrap();
        let mid = last_mid_price.map(|p| p.as_ticks()).unwrap_or(0);
        (
            pe.pnl().position(),
            pe.pnl().realized_pnl_ticks(),
            pe.pnl().unrealized_pnl_ticks(mid),
        )
    } else {
        (live_position, risk_manager.daily_pnl_ticks(), 0i64)
    };

    let mid_str = last_mid_price
        .map(|p| format!("{:.2}", p.to_f64(tick_size)))
        .unwrap_or_else(|| "N/A".to_string());
    let ks_status = if ks_active { "ACTIVE" } else { "ok" };

    let (microprice_str, ofi_str, vol_f_str, vol_s_str, imb5_str, warm_str) =
        if let Some(sig) = last_signals {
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

    let im_rate_str = if let Some(mm) = margin_monitor {
        format!("{:.4}", mm.account_im_rate())
    } else {
        "N/A".to_string()
    };

    let (bid_str, ask_str) = if let Some(li) = last_intent {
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

/// Generate a date string for trade log filenames (YYYYMMDD format).
fn chrono_date_string() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let days = secs / 86400;
    let (year, month, day) = days_to_ymd(days);
    format!("{:04}{:02}{:02}", year, month, day)
}

/// Convert days since Unix epoch to (year, month, day).
fn days_to_ymd(days: u64) -> (u64, u64, u64) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hot_path_event_is_copy() {
        let event = HotPathEvent {
            event_type: HotPathEventType::BookUpdate,
            mid_ticks: 100_000,
            bid_price_ticks: 99_995,
            ask_price_ticks: 100_005,
            ..Default::default()
        };
        let copy = event; // Copy, not move
        assert_eq!(copy.mid_ticks, 100_000);
        assert_eq!(event.mid_ticks, 100_000); // original still valid
    }

    #[test]
    fn test_quote_command_is_copy() {
        let cmd = QuoteCommand {
            command_type: QuoteCommandType::UpdateQuotes,
            bid_price_ticks: 99_995,
            bid_qty_lots: 10,
            ask_price_ticks: 100_005,
            ask_qty_lots: 10,
            timestamp_ns: 12345,
        };
        let copy = cmd; // Copy, not move
        assert_eq!(copy.bid_price_ticks, 99_995);
        assert_eq!(cmd.bid_price_ticks, 99_995); // original still valid
    }

    #[test]
    fn test_hot_path_event_default() {
        let event = HotPathEvent::default();
        assert_eq!(event.event_type, HotPathEventType::BookUpdate);
        assert_eq!(event.timestamp_ns, 0);
        assert_eq!(event.mid_ticks, 0);
        assert_eq!(event.bid_price_ticks, 0);
        assert_eq!(event.ask_price_ticks, 0);
        assert_eq!(event.bid_qty, 0);
        assert_eq!(event.ask_qty, 0);
        assert_eq!(event.spread_ticks, 0);
        assert_eq!(event.microprice, 0.0);
        assert_eq!(event.imbalance_5, 0.0);
        assert_eq!(event.imbalance_10, 0.0);
        assert!(!event.book_initialized);
        assert_eq!(event.trade_volume_since_last, 0);
        assert!(event.funding_rate.is_nan());
        assert_eq!(event.next_funding_time, 0);
        assert_eq!(event.im_rate, 0.0);
        assert_eq!(event.mm_rate, 0.0);
        assert_eq!(event.fill_side, 0);
        assert_eq!(event.fill_qty_lots, 0);
        assert_eq!(event.fill_price_ticks, 0);
    }

    #[test]
    fn test_hot_path_event_size() {
        assert!(
            std::mem::size_of::<HotPathEvent>() <= 256,
            "HotPathEvent is {} bytes, exceeds 256-byte cache line budget",
            std::mem::size_of::<HotPathEvent>()
        );
    }

    #[test]
    fn test_shutdown_event_construction() {
        let event = HotPathEvent {
            event_type: HotPathEventType::Shutdown,
            ..Default::default()
        };
        assert_eq!(event.event_type, HotPathEventType::Shutdown);
    }

    #[test]
    fn test_all_event_types() {
        assert_eq!(HotPathEventType::BookUpdate as u8, 0);
        assert_eq!(HotPathEventType::TickerUpdate as u8, 1);
        assert_eq!(HotPathEventType::WalletUpdate as u8, 2);
        assert_eq!(HotPathEventType::FillUpdate as u8, 3);
        assert_eq!(HotPathEventType::Shutdown as u8, 255);
    }

    /// Verify that the hot-path computation (signal -> strategy -> risk) makes
    /// zero heap allocations. This is the core performance guarantee of the
    /// SPSC architecture: all data flows through Copy types on pre-allocated
    /// buffers with no dynamic allocation.
    ///
    /// Run with: `cargo test --features count-alloc test_hot_path_zero_allocation`
    #[test]
    #[cfg(feature = "count-alloc")]
    fn test_hot_path_zero_allocation() {
        use crate::config::settings::{BookConfig, RiskConfig, SignalsConfig, StrategyConfig};

        // 1. Pre-initialize all components (allocation allowed during setup)
        let signals_config = SignalsConfig {
            ewma_fast_lambda: 0.86,
            ewma_slow_lambda: 0.94,
        };
        let strategy_config = StrategyConfig {
            strategy_type: "fixed_spread".to_string(),
            half_spread_ticks: 5,
            min_spread_ticks: 3,
            maker_fee_bps: 0.0,
            order_qty_lots: 1,
            max_position_lots: 100,
            skew_factor: 0.5,
            tick_interval_ms: 100,
            avellaneda_stoikov: None,
        };
        let risk_config = RiskConfig {
            aggregate_max_position_lots: 100,
            max_daily_loss_ticks: 10000,
            max_order_size_lots: 10,
            max_price_deviation_ticks: 100,
            price_velocity_window: 50,
            price_velocity_sigma: 5.0,
            margin: None,
        };
        let book_config = BookConfig {
            stale_threshold_secs: 5,
            comparison_interval_secs: 30,
        };

        let mut signal_engine = SignalEngine::new(&signals_config);
        let mut strategy = Strategy::FixedSpread(FixedSpreadState::new());
        let mut risk_manager = RiskManager::new(
            &risk_config,
            &strategy_config,
            &book_config,
            KillSwitch::new(),
        );

        // 2. Warm up signal engine (EWMA needs warmup: slow lambda=0.94 needs 17 returns = 18 observations)
        for i in 0..20 {
            let _ = signal_engine.update_from_data(
                100000.0 + i as f64, // microprice
                1000000 + i,         // mid_ticks
                999999 + i,          // bid_price_ticks
                100,                 // bid_qty
                1000001 + i,         // ask_price_ticks
                100,                 // ask_qty
                0.1,                 // imbalance_5
                0.05,                // imbalance_10
                Some(0.0001),        // funding_rate
                Some(1700000000000), // next_funding_time
            );
        }

        // 3. Create test data (on the stack, no allocation)
        let mid_ticks: i64 = 1000010;
        let bid_price_ticks: i64 = 1000009;
        let ask_price_ticks: i64 = 1000011;
        let bid_qty: u64 = 100;
        let ask_qty: u64 = 100;
        let microprice: f64 = 100001.0;
        let spread_ticks: i64 = 2;
        let imbalance_5: f64 = 0.1;
        let imbalance_10: f64 = 0.05;

        // 4. Measure allocations during the hot-path computation
        let (counts, _) = alloc_counter::count_alloc(|| {
            // Signal computation
            let signals = signal_engine.update_from_data(
                microprice,
                mid_ticks,
                bid_price_ticks,
                bid_qty,
                ask_price_ticks,
                ask_qty,
                imbalance_5,
                imbalance_10,
                None, // no funding update on this tick
                None,
            );

            // Construct BookMetrics (stack-only)
            let metrics = BookMetrics {
                mid_price: Price::from_ticks(mid_ticks),
                microprice,
                spread_ticks,
                imbalance: imbalance_5,
            };

            // Strategy tick
            let intent = strategy.on_tick(&metrics, &signals, 0, &strategy_config);

            // Risk check
            let _ = risk_manager.check_quote(&intent, metrics.mid_price, 0, false);

            // Prevent optimizer elision
            std::hint::black_box(&intent);
        });

        assert_eq!(
            counts.0, 0,
            "Hot path allocated {} times on the heap (expected 0). \
             Check for format!(), String, Vec, Box, or tracing string interpolation.",
            counts.0
        );
    }
}
