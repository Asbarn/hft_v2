use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use tokio::time::{Duration, sleep};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::protocol::Message;

use super::health::FeedHealthMonitor;
use super::heartbeat::heartbeat_loop;
use super::messages::WsMessage;
use super::raw_log::RawMessageLogger;
use super::ticker_state::TickerState;
use super::trade_buffer::TradeBuffer;
use crate::book::book::ArrayOrderBook;
use crate::book::maintenance::BookMaintainer;
use crate::book::metrics::BookMetrics;
use crate::config::Config;
use crate::engine::hot_path::{HotPathEvent, HotPathEventType};
use crate::signals::book_imbalance::compute_imbalance_n;

/// Maximum backoff between reconnection attempts.
const MAX_BACKOFF_SECS: u64 = 30;
/// Initial backoff between reconnection attempts.
const INITIAL_BACKOFF_SECS: u64 = 1;
/// Number of raw log messages between flushes.
const RAW_LOG_FLUSH_INTERVAL: u64 = 1000;

/// Run the WebSocket feed with automatic reconnection.
///
/// Creates the BookMaintainer, FeedHealthMonitor, TradeBuffer, TickerState,
/// and RawMessageLogger, then enters the reconnection loop. All state persists
/// across reconnections (the exchange sends a fresh snapshot on each new subscription).
///
/// Backoff resets after a successful connection that lasted more than 60 seconds.
pub async fn run_feed(config: &Config) -> Result<()> {
    let mut maintainer = BookMaintainer::new(
        config.symbol.tick_size,
        config.symbol.lot_size,
        config.exchange.rest_url.clone(),
        config.symbol.name.clone(),
        config.book.comparison_interval_secs,
    );
    let mut health = FeedHealthMonitor::new(config.book.stale_threshold_secs);
    let mut trade_buffer = TradeBuffer::new(1024);
    let mut ticker_state = TickerState::new(&config.symbol.name);

    run_feed_inner(
        config,
        &mut maintainer,
        &mut health,
        &mut trade_buffer,
        &mut ticker_state,
    )
    .await
}

/// Run the WebSocket feed with shared book, health monitor, trade buffer, and ticker state (Phase 4+).
///
/// The shared `Arc<Mutex<...>>` parameters allow the strategy loop to concurrently
/// read book metrics, health state, trade data, and ticker state.
pub async fn run_feed_shared(
    config: &Config,
    book: Arc<Mutex<ArrayOrderBook>>,
    health_monitor: Arc<Mutex<FeedHealthMonitor>>,
    trade_buffer: Arc<Mutex<TradeBuffer>>,
    ticker_state: Arc<Mutex<TickerState>>,
) -> Result<()> {
    let mut maintainer = BookMaintainer::with_shared_book(
        book,
        config.exchange.rest_url.clone(),
        config.symbol.name.clone(),
        config.book.comparison_interval_secs,
    );
    // We use the shared health_monitor via a wrapper
    let mut health_wrapper = SharedHealthWrapper {
        inner: health_monitor,
    };

    run_feed_inner_shared(
        config,
        &mut maintainer,
        &mut health_wrapper,
        &trade_buffer,
        &ticker_state,
    )
    .await
}

/// Run the WebSocket feed with SPSC event producer (Phase 6 architecture).
///
/// After each book update, extracts BBO/imbalances/microprice and pushes a
/// `HotPathEvent::BookUpdate` through the SPSC producer. Ticker updates are
/// pushed as `HotPathEvent::TickerUpdate`. The strategy thread receives all
/// data through the ring buffer with zero mutex contention.
///
/// The ArrayOrderBook is still maintained on the I/O thread for BookMaintainer
/// snapshot/delta application, but the strategy thread never touches it.
pub async fn run_feed_spsc(
    config: &Config,
    book: Arc<Mutex<ArrayOrderBook>>,
    health_monitor: Arc<Mutex<FeedHealthMonitor>>,
    trade_buffer: Arc<Mutex<TradeBuffer>>,
    mut event_producer: rtrb::Producer<HotPathEvent>,
    epoch: std::time::Instant,
) -> Result<()> {
    let mut maintainer = BookMaintainer::with_shared_book(
        book,
        config.exchange.rest_url.clone(),
        config.symbol.name.clone(),
        config.book.comparison_interval_secs,
    );
    let mut health_wrapper = SharedHealthWrapper {
        inner: health_monitor,
    };
    let mut raw_logger = create_raw_logger(config);
    let mut backoff_secs = INITIAL_BACKOFF_SECS;
    let mut attempt: u64 = 0;

    // Track cumulative volume for delta computation
    let mut last_cumulative_volume: u64 = 0;
    // Throttle SPSC-full warnings
    let mut last_spsc_warn = Instant::now();

    loop {
        attempt += 1;
        tracing::info!(
            attempt,
            url = %config.exchange.ws_public_url,
            "Connecting to Bybit WebSocket (SPSC mode)"
        );

        let started = std::time::Instant::now();

        match connect_and_run_spsc(
            config,
            &mut maintainer,
            &mut health_wrapper,
            &trade_buffer,
            &mut event_producer,
            epoch,
            &mut last_cumulative_volume,
            &mut last_spsc_warn,
            &mut raw_logger,
        )
        .await
        {
            Ok(()) => {
                tracing::info!(attempt, "WebSocket connection closed cleanly, reconnecting");
            }
            Err(e) => {
                tracing::error!(attempt, error = %e, "WebSocket connection error");
            }
        }

        backoff_secs = compute_backoff(started, backoff_secs, &mut attempt);
        let sleep_secs = apply_jitter(backoff_secs);

        tracing::info!(
            backoff_secs = sleep_secs,
            next_attempt = attempt + 1,
            "Waiting before reconnection"
        );
        sleep(Duration::from_secs(sleep_secs)).await;

        backoff_secs = (backoff_secs * 2).min(MAX_BACKOFF_SECS);
    }
}

/// Connect and run with SPSC event producer (Phase 6).
/// After each book update, pushes HotPathEvent through the SPSC ring buffer.
#[allow(clippy::too_many_arguments)]
async fn connect_and_run_spsc(
    config: &Config,
    maintainer: &mut BookMaintainer,
    health: &mut SharedHealthWrapper,
    trade_buffer: &Arc<Mutex<TradeBuffer>>,
    event_producer: &mut rtrb::Producer<HotPathEvent>,
    epoch: std::time::Instant,
    last_cumulative_volume: &mut u64,
    last_spsc_warn: &mut Instant,
    raw_logger: &mut Option<RawMessageLogger>,
) -> Result<()> {
    let (sink, mut stream) =
        connect_and_subscribe(&config.exchange.ws_public_url, &config.symbol.name).await?;

    let heartbeat_handle = tokio::spawn(heartbeat_loop(sink));

    let tick_size_recip = config.symbol.tick_size_recip();
    let lot_size_recip = config.symbol.lot_size_recip();

    let mut last_metrics_log = Instant::now();
    let mut last_resnapshot_check = Instant::now();
    let mut raw_log_counter: u64 = 0;

    // Ticker state owned by feed (not shared) - used to extract funding data for SPSC push
    let mut local_ticker_state = TickerState::new(&config.symbol.name);

    while let Some(msg_result) = stream.next().await {
        // Process the raw message: update book, trade buffer, ticker state
        let mut is_book_update = false;
        let mut is_ticker_update = false;
        let mut ticker_has_funding = false;

        match &msg_result {
            Ok(Message::Text(text)) => {
                if let Some(logger) = raw_logger.as_mut() {
                    let _ = logger.log_message(text.as_bytes());
                    raw_log_counter += 1;
                    if raw_log_counter.is_multiple_of(RAW_LOG_FLUSH_INTERVAL) {
                        let _ = logger.flush();
                    }
                }

                if let Ok(ws_msg) = serde_json::from_str::<WsMessage>(text) {
                    let result = handle_message_spsc(
                        &ws_msg,
                        maintainer,
                        trade_buffer,
                        &mut local_ticker_state,
                        tick_size_recip,
                        lot_size_recip,
                    );
                    is_book_update = result.0;
                    is_ticker_update = result.1;
                    ticker_has_funding = result.2;
                    if is_book_update || is_ticker_update {
                        health.record_update();
                    }
                }
            }
            Ok(Message::Binary(data)) => {
                if let Some(logger) = raw_logger.as_mut() {
                    let _ = logger.log_message(data);
                    raw_log_counter += 1;
                    if raw_log_counter.is_multiple_of(RAW_LOG_FLUSH_INTERVAL) {
                        let _ = logger.flush();
                    }
                }

                if let Ok(ws_msg) = serde_json::from_slice::<WsMessage>(data) {
                    let result = handle_message_spsc(
                        &ws_msg,
                        maintainer,
                        trade_buffer,
                        &mut local_ticker_state,
                        tick_size_recip,
                        lot_size_recip,
                    );
                    is_book_update = result.0;
                    is_ticker_update = result.1;
                    ticker_has_funding = result.2;
                    if is_book_update || is_ticker_update {
                        health.record_update();
                    }
                }
            }
            Ok(Message::Close(frame)) => {
                tracing::warn!(?frame, "WebSocket close frame received");
            }
            Ok(Message::Ping(_)) => {
                tracing::trace!("WebSocket protocol ping received");
            }
            Ok(_) => {}
            Err(e) => {
                tracing::error!(error = %e, "WebSocket read error");
            }
        }

        if matches!(msg_result, Ok(Message::Close(_)) | Err(_)) {
            break;
        }

        // Push HotPathEvent through SPSC after book update
        if is_book_update {
            let book = maintainer.book();
            if book.is_initialized()
                && let (Some(best_bid), Some(best_ask)) = (book.best_bid(), book.best_ask())
            {
                let bid_ticks = best_bid.as_ticks();
                let ask_ticks = best_ask.as_ticks();
                let bid_qty = book.best_bid_qty().as_raw();
                let ask_qty = book.best_ask_qty().as_raw();
                let total_qty = bid_qty as f64 + ask_qty as f64;
                let microprice = if total_qty > 0.0 {
                    (bid_ticks as f64 * ask_qty as f64 + ask_ticks as f64 * bid_qty as f64)
                        / total_qty
                } else {
                    ((bid_ticks + ask_ticks) / 2) as f64
                };
                let imb5 = compute_imbalance_n(&book, 5);
                let imb10 = compute_imbalance_n(&book, 10);

                // Compute trade volume delta
                let current_cum_vol = { trade_buffer.lock().unwrap().cumulative_volume() };
                let vol_delta = current_cum_vol.saturating_sub(*last_cumulative_volume);
                *last_cumulative_volume = current_cum_vol;

                let event = HotPathEvent {
                    event_type: HotPathEventType::BookUpdate,
                    timestamp_ns: epoch.elapsed().as_nanos() as u64,
                    mid_ticks: (bid_ticks + ask_ticks) / 2,
                    bid_price_ticks: bid_ticks,
                    bid_qty,
                    ask_price_ticks: ask_ticks,
                    ask_qty,
                    spread_ticks: ask_ticks - bid_ticks,
                    microprice,
                    imbalance_5: imb5,
                    imbalance_10: imb10,
                    book_initialized: true,
                    trade_volume_since_last: vol_delta,
                    ..Default::default()
                };

                if event_producer.push(event).is_err() {
                    // SPSC full -- strategy thread falling behind
                    if last_spsc_warn.elapsed().as_secs() >= 1 {
                        tracing::warn!(
                            "SPSC event buffer full, dropping BookUpdate (strategy thread behind)"
                        );
                        *last_spsc_warn = Instant::now();
                    }
                }
            }
        }

        // Push TickerUpdate through SPSC when funding data arrives
        if is_ticker_update && ticker_has_funding {
            let funding_rate = local_ticker_state.funding_rate_f64().unwrap_or(f64::NAN);
            let next_funding_time = local_ticker_state
                .next_funding_time
                .as_ref()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);

            let event = HotPathEvent {
                event_type: HotPathEventType::TickerUpdate,
                timestamp_ns: epoch.elapsed().as_nanos() as u64,
                funding_rate,
                next_funding_time,
                ..Default::default()
            };
            let _ = event_producer.push(event);
        }

        health.check_stale();

        if last_resnapshot_check.elapsed().as_secs() >= config.book.comparison_interval_secs {
            if let Err(e) = maintainer.check_and_resnapshot().await {
                tracing::error!(error = %e, "REST re-snapshot check failed");
            }
            last_resnapshot_check = Instant::now();
        }

        if last_metrics_log.elapsed().as_secs() >= config.feed.metrics_log_interval_secs {
            log_book_metrics(maintainer, config);
            last_metrics_log = Instant::now();
        }
    }

    if let Some(logger) = raw_logger.as_mut() {
        let _ = logger.flush();
    }

    heartbeat_handle.abort();
    let _ = heartbeat_handle.await;

    Ok(())
}

/// Handle a parsed WebSocket message for SPSC mode.
/// Returns (is_book_update, is_ticker_update, ticker_has_funding).
fn handle_message_spsc(
    msg: &WsMessage,
    maintainer: &mut BookMaintainer,
    trade_buffer: &Arc<Mutex<TradeBuffer>>,
    ticker_state: &mut TickerState,
    tick_size_recip: f64,
    lot_size_recip: f64,
) -> (bool, bool, bool) {
    if msg.is_sub_response() {
        let success = msg.success.unwrap_or(false);
        tracing::info!(
            success,
            ret_msg = msg.ret_msg.as_deref().unwrap_or(""),
            conn_id = msg.conn_id.as_deref().unwrap_or(""),
            req_id = msg.req_id.as_deref().unwrap_or(""),
            "Subscription response"
        );
        (false, false, false)
    } else if msg.is_pong() {
        tracing::debug!(
            req_id = msg.req_id.as_deref().unwrap_or(""),
            "Heartbeat pong received"
        );
        (false, false, false)
    } else if msg.is_orderbook() && (msg.is_snapshot() || msg.is_delta()) {
        if let Some(data) = msg.as_orderbook_data() {
            let msg_type = msg.msg_type.as_deref().unwrap_or("delta");

            if msg.is_snapshot() {
                let best_bid = data.b.first().map(|l| format!("{}@{}", l[0], l[1]));
                let best_ask = data.a.first().map(|l| format!("{}@{}", l[0], l[1]));
                tracing::info!(
                    symbol = %data.s,
                    bids = data.b.len(),
                    asks = data.a.len(),
                    update_id = data.u,
                    seq = data.seq,
                    best_bid = best_bid.as_deref().unwrap_or("none"),
                    best_ask = best_ask.as_deref().unwrap_or("none"),
                    "Orderbook snapshot"
                );
            } else {
                tracing::debug!(
                    symbol = %data.s,
                    bid_changes = data.b.len(),
                    ask_changes = data.a.len(),
                    update_id = data.u,
                    seq = data.seq,
                    "Orderbook delta"
                );
            }

            maintainer.handle_orderbook_message(msg_type, &data, msg.ts.unwrap_or(0));
            (true, false, false)
        } else {
            (false, false, false)
        }
    } else if msg.is_trade() {
        if let Some(trades) = msg.as_trade_data() {
            {
                trade_buffer.lock().unwrap().push_from_trade_data(
                    &trades,
                    tick_size_recip,
                    lot_size_recip,
                );
            }
            if let Some(last) = trades.last() {
                tracing::debug!(
                    price = %last.p,
                    qty = %last.v,
                    side = %last.side,
                    trade_count = trades.len(),
                    "Trade"
                );
            }
            // Trades are accumulated via TradeBuffer.cumulative_volume; no separate SPSC push
            (false, false, false)
        } else {
            (false, false, false)
        }
    } else if msg.is_ticker() {
        if let Some(data) = msg.as_ticker_data() {
            let has_funding = data.funding_rate.is_some();
            ticker_state.update(&data);

            if has_funding {
                tracing::info!(
                    funding_rate = data.funding_rate.as_deref().unwrap_or(""),
                    mark_price = data.mark_price.as_deref().unwrap_or(""),
                    last_price = data.last_price.as_deref().unwrap_or(""),
                    "Ticker update (funding rate)"
                );
            } else {
                tracing::debug!(
                    last_price = data.last_price.as_deref().unwrap_or(""),
                    "Ticker delta"
                );
            }
            (false, true, has_funding)
        } else {
            (false, false, false)
        }
    } else {
        tracing::trace!(?msg, "Unhandled WebSocket message");
        (false, false, false)
    }
}

/// Wrapper around shared FeedHealthMonitor for the feed loop.
struct SharedHealthWrapper {
    inner: Arc<Mutex<FeedHealthMonitor>>,
}

impl SharedHealthWrapper {
    fn record_update(&self) {
        self.inner.lock().unwrap().record_update();
    }

    fn check_stale(&self) {
        self.inner.lock().unwrap().check_stale();
    }
}

/// Inner feed loop implementation using a direct FeedHealthMonitor (Phase 1-2).
async fn run_feed_inner(
    config: &Config,
    maintainer: &mut BookMaintainer,
    health: &mut FeedHealthMonitor,
    trade_buffer: &mut TradeBuffer,
    ticker_state: &mut TickerState,
) -> Result<()> {
    let mut raw_logger = create_raw_logger(config);
    let mut backoff_secs = INITIAL_BACKOFF_SECS;
    let mut attempt: u64 = 0;

    loop {
        attempt += 1;
        tracing::info!(
            attempt,
            url = %config.exchange.ws_public_url,
            "Connecting to Bybit WebSocket"
        );

        let started = std::time::Instant::now();

        match connect_and_run_direct(
            config,
            maintainer,
            health,
            trade_buffer,
            ticker_state,
            &mut raw_logger,
        )
        .await
        {
            Ok(()) => {
                tracing::info!(attempt, "WebSocket connection closed cleanly, reconnecting");
            }
            Err(e) => {
                tracing::error!(attempt, error = %e, "WebSocket connection error");
            }
        }

        backoff_secs = compute_backoff(started, backoff_secs, &mut attempt);
        let sleep_secs = apply_jitter(backoff_secs);

        tracing::info!(
            backoff_secs = sleep_secs,
            next_attempt = attempt + 1,
            "Waiting before reconnection"
        );
        sleep(Duration::from_secs(sleep_secs)).await;

        backoff_secs = (backoff_secs * 2).min(MAX_BACKOFF_SECS);
    }
}

/// Inner feed loop implementation using a shared FeedHealthMonitor (Phase 3+).
/// TradeBuffer and TickerState are also shared via Arc<Mutex<>> for Phase 4+ signal integration.
async fn run_feed_inner_shared(
    config: &Config,
    maintainer: &mut BookMaintainer,
    health: &mut SharedHealthWrapper,
    trade_buffer: &Arc<Mutex<TradeBuffer>>,
    ticker_state: &Arc<Mutex<TickerState>>,
) -> Result<()> {
    let mut raw_logger = create_raw_logger(config);
    let mut backoff_secs = INITIAL_BACKOFF_SECS;
    let mut attempt: u64 = 0;

    loop {
        attempt += 1;
        tracing::info!(
            attempt,
            url = %config.exchange.ws_public_url,
            "Connecting to Bybit WebSocket"
        );

        let started = std::time::Instant::now();

        match connect_and_run_shared(
            config,
            maintainer,
            health,
            trade_buffer,
            ticker_state,
            &mut raw_logger,
        )
        .await
        {
            Ok(()) => {
                tracing::info!(attempt, "WebSocket connection closed cleanly, reconnecting");
            }
            Err(e) => {
                tracing::error!(attempt, error = %e, "WebSocket connection error");
            }
        }

        backoff_secs = compute_backoff(started, backoff_secs, &mut attempt);
        let sleep_secs = apply_jitter(backoff_secs);

        tracing::info!(
            backoff_secs = sleep_secs,
            next_attempt = attempt + 1,
            "Waiting before reconnection"
        );
        sleep(Duration::from_secs(sleep_secs)).await;

        backoff_secs = (backoff_secs * 2).min(MAX_BACKOFF_SECS);
    }
}

/// Create raw message logger from config.
fn create_raw_logger(config: &Config) -> Option<RawMessageLogger> {
    if config.feed.raw_log_enabled {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let filename = format!("{}/feed_{}.bin", config.feed.raw_log_dir, ts);
        match RawMessageLogger::new(Path::new(&filename)) {
            Ok(logger) => {
                tracing::info!(path = %filename, "Raw message logger initialized");
                Some(logger)
            }
            Err(e) => {
                tracing::error!(error = %e, path = %filename, "Failed to create raw message logger");
                None
            }
        }
    } else {
        tracing::info!("Raw message logging disabled");
        None
    }
}

/// Compute backoff after a connection attempt.
fn compute_backoff(started: std::time::Instant, current: u64, attempt: &mut u64) -> u64 {
    if started.elapsed().as_secs() > 60 {
        *attempt = 0;
        INITIAL_BACKOFF_SECS
    } else {
        current
    }
}

/// Apply jitter (+/- 20%) to backoff duration.
fn apply_jitter(backoff_secs: u64) -> u64 {
    let jitter_range = backoff_secs / 5;
    let jitter = if jitter_range > 0 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos() as u64;
        (nanos % (jitter_range * 2 + 1)).saturating_sub(jitter_range)
    } else {
        0
    };
    backoff_secs.saturating_add(jitter)
}

/// Connect and run with direct (non-shared) health monitor.
async fn connect_and_run_direct(
    config: &Config,
    maintainer: &mut BookMaintainer,
    health: &mut FeedHealthMonitor,
    trade_buffer: &mut TradeBuffer,
    ticker_state: &mut TickerState,
    raw_logger: &mut Option<RawMessageLogger>,
) -> Result<()> {
    let (sink, mut stream) =
        connect_and_subscribe(&config.exchange.ws_public_url, &config.symbol.name).await?;

    let heartbeat_handle = tokio::spawn(heartbeat_loop(sink));

    let tick_size_recip = config.symbol.tick_size_recip();
    let lot_size_recip = config.symbol.lot_size_recip();

    let mut last_metrics_log = Instant::now();
    let mut last_resnapshot_check = Instant::now();
    let mut raw_log_counter: u64 = 0;

    while let Some(msg_result) = stream.next().await {
        process_raw_message(
            &msg_result,
            maintainer,
            trade_buffer,
            ticker_state,
            raw_logger,
            &mut raw_log_counter,
            tick_size_recip,
            lot_size_recip,
            &mut |_| {
                health.record_update();
            },
        );

        if matches!(msg_result, Ok(Message::Close(_)) | Err(_)) {
            break;
        }

        health.check_stale();

        if last_resnapshot_check.elapsed().as_secs() >= config.book.comparison_interval_secs {
            if let Err(e) = maintainer.check_and_resnapshot().await {
                tracing::error!(error = %e, "REST re-snapshot check failed");
            }
            last_resnapshot_check = Instant::now();
        }

        if last_metrics_log.elapsed().as_secs() >= config.feed.metrics_log_interval_secs {
            log_book_metrics(maintainer, config);
            last_metrics_log = Instant::now();
        }
    }

    if let Some(logger) = raw_logger.as_mut() {
        let _ = logger.flush();
    }

    heartbeat_handle.abort();
    let _ = heartbeat_handle.await;

    Ok(())
}

/// Connect and run with shared health monitor, trade buffer, and ticker state.
/// Lock scopes on TradeBuffer and TickerState are minimal (microseconds per operation).
async fn connect_and_run_shared(
    config: &Config,
    maintainer: &mut BookMaintainer,
    health: &mut SharedHealthWrapper,
    trade_buffer: &Arc<Mutex<TradeBuffer>>,
    ticker_state: &Arc<Mutex<TickerState>>,
    raw_logger: &mut Option<RawMessageLogger>,
) -> Result<()> {
    let (sink, mut stream) =
        connect_and_subscribe(&config.exchange.ws_public_url, &config.symbol.name).await?;

    let heartbeat_handle = tokio::spawn(heartbeat_loop(sink));

    let tick_size_recip = config.symbol.tick_size_recip();
    let lot_size_recip = config.symbol.lot_size_recip();

    let mut last_metrics_log = Instant::now();
    let mut last_resnapshot_check = Instant::now();
    let mut raw_log_counter: u64 = 0;

    while let Some(msg_result) = stream.next().await {
        process_raw_message_shared(
            &msg_result,
            maintainer,
            trade_buffer,
            ticker_state,
            raw_logger,
            &mut raw_log_counter,
            tick_size_recip,
            lot_size_recip,
            &mut |_| {
                health.record_update();
            },
        );

        if matches!(msg_result, Ok(Message::Close(_)) | Err(_)) {
            break;
        }

        health.check_stale();

        if last_resnapshot_check.elapsed().as_secs() >= config.book.comparison_interval_secs {
            if let Err(e) = maintainer.check_and_resnapshot().await {
                tracing::error!(error = %e, "REST re-snapshot check failed");
            }
            last_resnapshot_check = Instant::now();
        }

        if last_metrics_log.elapsed().as_secs() >= config.feed.metrics_log_interval_secs {
            log_book_metrics(maintainer, config);
            last_metrics_log = Instant::now();
        }
    }

    if let Some(logger) = raw_logger.as_mut() {
        let _ = logger.flush();
    }

    heartbeat_handle.abort();
    let _ = heartbeat_handle.await;

    Ok(())
}

/// Type alias for the WebSocket stream split types.
type WsSink = futures_util::stream::SplitSink<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    Message,
>;
type WsStream = futures_util::stream::SplitStream<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
>;

/// Connect to the WebSocket and send subscription message. Returns (sink, stream).
async fn connect_and_subscribe(ws_url: &str, symbol: &str) -> Result<(WsSink, WsStream)> {
    let (ws_stream, response) = connect_async(ws_url).await?;
    tracing::info!(
        status = %response.status(),
        "WebSocket connected"
    );

    let (mut sink, stream) = ws_stream.split();

    let sub_msg = format!(
        r#"{{"req_id":"sub_all","op":"subscribe","args":["orderbook.50.{}","publicTrade.{}","tickers.{}"]}}"#,
        symbol, symbol, symbol
    );
    tracing::info!(
        symbol = %symbol,
        "Subscribing to orderbook.50, publicTrade, tickers"
    );
    sink.send(Message::text(sub_msg)).await?;

    Ok((sink, stream))
}

/// Process a raw WebSocket message: dispatch to handlers, log raw bytes.
#[allow(clippy::too_many_arguments)]
fn process_raw_message(
    msg_result: &Result<Message, tokio_tungstenite::tungstenite::Error>,
    maintainer: &mut BookMaintainer,
    trade_buffer: &mut TradeBuffer,
    ticker_state: &mut TickerState,
    raw_logger: &mut Option<RawMessageLogger>,
    raw_log_counter: &mut u64,
    tick_size_recip: f64,
    lot_size_recip: f64,
    on_data_update: &mut dyn FnMut(()),
) {
    match msg_result {
        Ok(Message::Text(text)) => {
            if let Some(logger) = raw_logger.as_mut() {
                let _ = logger.log_message(text.as_bytes());
                *raw_log_counter += 1;
                if (*raw_log_counter).is_multiple_of(RAW_LOG_FLUSH_INTERVAL) {
                    let _ = logger.flush();
                }
            }

            match serde_json::from_str::<WsMessage>(text) {
                Ok(ws_msg) => {
                    let is_data = handle_message(
                        &ws_msg,
                        maintainer,
                        trade_buffer,
                        ticker_state,
                        tick_size_recip,
                        lot_size_recip,
                    );
                    if is_data {
                        on_data_update(());
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "Failed to parse WebSocket text message");
                }
            }
        }
        Ok(Message::Binary(data)) => {
            if let Some(logger) = raw_logger.as_mut() {
                let _ = logger.log_message(data);
                *raw_log_counter += 1;
                if (*raw_log_counter).is_multiple_of(RAW_LOG_FLUSH_INTERVAL) {
                    let _ = logger.flush();
                }
            }

            if let Ok(ws_msg) = serde_json::from_slice::<WsMessage>(data) {
                let is_data = handle_message(
                    &ws_msg,
                    maintainer,
                    trade_buffer,
                    ticker_state,
                    tick_size_recip,
                    lot_size_recip,
                );
                if is_data {
                    on_data_update(());
                }
            } else {
                tracing::trace!(len = data.len(), "Received unparseable binary message");
            }
        }
        Ok(Message::Close(frame)) => {
            tracing::warn!(?frame, "WebSocket close frame received");
        }
        Ok(Message::Ping(_)) => {
            tracing::trace!("WebSocket protocol ping received");
        }
        Ok(_) => {}
        Err(e) => {
            tracing::error!(error = %e, "WebSocket read error");
        }
    }
}

/// Handle a parsed WebSocket message: dispatch orderbook data to BookMaintainer,
/// trade data to TradeBuffer, ticker data to TickerState, and log non-data messages.
/// Returns true if the message was a data update (for health tracking).
fn handle_message(
    msg: &WsMessage,
    maintainer: &mut BookMaintainer,
    trade_buffer: &mut TradeBuffer,
    ticker_state: &mut TickerState,
    tick_size_recip: f64,
    lot_size_recip: f64,
) -> bool {
    if msg.is_sub_response() {
        let success = msg.success.unwrap_or(false);
        tracing::info!(
            success,
            ret_msg = msg.ret_msg.as_deref().unwrap_or(""),
            conn_id = msg.conn_id.as_deref().unwrap_or(""),
            req_id = msg.req_id.as_deref().unwrap_or(""),
            "Subscription response"
        );
        false
    } else if msg.is_pong() {
        tracing::debug!(
            req_id = msg.req_id.as_deref().unwrap_or(""),
            "Heartbeat pong received"
        );
        false
    } else if msg.is_orderbook() && (msg.is_snapshot() || msg.is_delta()) {
        if let Some(data) = msg.as_orderbook_data() {
            let msg_type = msg.msg_type.as_deref().unwrap_or("delta");

            if msg.is_snapshot() {
                let best_bid = data.b.first().map(|l| format!("{}@{}", l[0], l[1]));
                let best_ask = data.a.first().map(|l| format!("{}@{}", l[0], l[1]));

                tracing::info!(
                    symbol = %data.s,
                    bids = data.b.len(),
                    asks = data.a.len(),
                    update_id = data.u,
                    seq = data.seq,
                    best_bid = best_bid.as_deref().unwrap_or("none"),
                    best_ask = best_ask.as_deref().unwrap_or("none"),
                    "Orderbook snapshot"
                );
            } else {
                tracing::debug!(
                    symbol = %data.s,
                    bid_changes = data.b.len(),
                    ask_changes = data.a.len(),
                    update_id = data.u,
                    seq = data.seq,
                    "Orderbook delta"
                );
            }

            maintainer.handle_orderbook_message(msg_type, &data, msg.ts.unwrap_or(0));
            true
        } else {
            false
        }
    } else if msg.is_trade() {
        if let Some(trades) = msg.as_trade_data() {
            trade_buffer.push_from_trade_data(&trades, tick_size_recip, lot_size_recip);

            if let Some(last) = trades.last() {
                tracing::debug!(
                    price = %last.p,
                    qty = %last.v,
                    side = %last.side,
                    trade_count = trades.len(),
                    "Trade"
                );
            }
            true
        } else {
            false
        }
    } else if msg.is_ticker() {
        if let Some(data) = msg.as_ticker_data() {
            ticker_state.update(&data);

            if data.funding_rate.is_some() {
                tracing::info!(
                    funding_rate = data.funding_rate.as_deref().unwrap_or(""),
                    mark_price = data.mark_price.as_deref().unwrap_or(""),
                    last_price = data.last_price.as_deref().unwrap_or(""),
                    "Ticker update (funding rate)"
                );
            } else {
                tracing::debug!(
                    last_price = data.last_price.as_deref().unwrap_or(""),
                    "Ticker delta"
                );
            }
            true
        } else {
            false
        }
    } else {
        tracing::trace!(?msg, "Unhandled WebSocket message");
        false
    }
}

/// Process a raw WebSocket message with shared TradeBuffer and TickerState.
/// Lock scopes are minimal: lock, update, drop for each shared resource.
#[allow(clippy::too_many_arguments)]
fn process_raw_message_shared(
    msg_result: &Result<Message, tokio_tungstenite::tungstenite::Error>,
    maintainer: &mut BookMaintainer,
    trade_buffer: &Arc<Mutex<TradeBuffer>>,
    ticker_state: &Arc<Mutex<TickerState>>,
    raw_logger: &mut Option<RawMessageLogger>,
    raw_log_counter: &mut u64,
    tick_size_recip: f64,
    lot_size_recip: f64,
    on_data_update: &mut dyn FnMut(()),
) {
    match msg_result {
        Ok(Message::Text(text)) => {
            if let Some(logger) = raw_logger.as_mut() {
                let _ = logger.log_message(text.as_bytes());
                *raw_log_counter += 1;
                if (*raw_log_counter).is_multiple_of(RAW_LOG_FLUSH_INTERVAL) {
                    let _ = logger.flush();
                }
            }

            match serde_json::from_str::<WsMessage>(text) {
                Ok(ws_msg) => {
                    let is_data = handle_message_shared(
                        &ws_msg,
                        maintainer,
                        trade_buffer,
                        ticker_state,
                        tick_size_recip,
                        lot_size_recip,
                    );
                    if is_data {
                        on_data_update(());
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "Failed to parse WebSocket text message");
                }
            }
        }
        Ok(Message::Binary(data)) => {
            if let Some(logger) = raw_logger.as_mut() {
                let _ = logger.log_message(data);
                *raw_log_counter += 1;
                if (*raw_log_counter).is_multiple_of(RAW_LOG_FLUSH_INTERVAL) {
                    let _ = logger.flush();
                }
            }

            if let Ok(ws_msg) = serde_json::from_slice::<WsMessage>(data) {
                let is_data = handle_message_shared(
                    &ws_msg,
                    maintainer,
                    trade_buffer,
                    ticker_state,
                    tick_size_recip,
                    lot_size_recip,
                );
                if is_data {
                    on_data_update(());
                }
            } else {
                tracing::trace!(len = data.len(), "Received unparseable binary message");
            }
        }
        Ok(Message::Close(frame)) => {
            tracing::warn!(?frame, "WebSocket close frame received");
        }
        Ok(Message::Ping(_)) => {
            tracing::trace!("WebSocket protocol ping received");
        }
        Ok(_) => {}
        Err(e) => {
            tracing::error!(error = %e, "WebSocket read error");
        }
    }
}

/// Handle a parsed WebSocket message with shared TradeBuffer and TickerState.
/// Lock scopes are kept minimal (microseconds): lock, update, drop.
fn handle_message_shared(
    msg: &WsMessage,
    maintainer: &mut BookMaintainer,
    trade_buffer: &Arc<Mutex<TradeBuffer>>,
    ticker_state: &Arc<Mutex<TickerState>>,
    tick_size_recip: f64,
    lot_size_recip: f64,
) -> bool {
    if msg.is_sub_response() {
        let success = msg.success.unwrap_or(false);
        tracing::info!(
            success,
            ret_msg = msg.ret_msg.as_deref().unwrap_or(""),
            conn_id = msg.conn_id.as_deref().unwrap_or(""),
            req_id = msg.req_id.as_deref().unwrap_or(""),
            "Subscription response"
        );
        false
    } else if msg.is_pong() {
        tracing::debug!(
            req_id = msg.req_id.as_deref().unwrap_or(""),
            "Heartbeat pong received"
        );
        false
    } else if msg.is_orderbook() && (msg.is_snapshot() || msg.is_delta()) {
        if let Some(data) = msg.as_orderbook_data() {
            let msg_type = msg.msg_type.as_deref().unwrap_or("delta");

            if msg.is_snapshot() {
                let best_bid = data.b.first().map(|l| format!("{}@{}", l[0], l[1]));
                let best_ask = data.a.first().map(|l| format!("{}@{}", l[0], l[1]));

                tracing::info!(
                    symbol = %data.s,
                    bids = data.b.len(),
                    asks = data.a.len(),
                    update_id = data.u,
                    seq = data.seq,
                    best_bid = best_bid.as_deref().unwrap_or("none"),
                    best_ask = best_ask.as_deref().unwrap_or("none"),
                    "Orderbook snapshot"
                );
            } else {
                tracing::debug!(
                    symbol = %data.s,
                    bid_changes = data.b.len(),
                    ask_changes = data.a.len(),
                    update_id = data.u,
                    seq = data.seq,
                    "Orderbook delta"
                );
            }

            maintainer.handle_orderbook_message(msg_type, &data, msg.ts.unwrap_or(0));
            true
        } else {
            false
        }
    } else if msg.is_trade() {
        if let Some(trades) = msg.as_trade_data() {
            // Minimal lock scope: lock, push trades, drop
            {
                trade_buffer.lock().unwrap().push_from_trade_data(
                    &trades,
                    tick_size_recip,
                    lot_size_recip,
                );
            }

            if let Some(last) = trades.last() {
                tracing::debug!(
                    price = %last.p,
                    qty = %last.v,
                    side = %last.side,
                    trade_count = trades.len(),
                    "Trade"
                );
            }
            true
        } else {
            false
        }
    } else if msg.is_ticker() {
        if let Some(data) = msg.as_ticker_data() {
            // Minimal lock scope: lock, update, drop
            {
                ticker_state.lock().unwrap().update(&data);
            }

            if data.funding_rate.is_some() {
                tracing::info!(
                    funding_rate = data.funding_rate.as_deref().unwrap_or(""),
                    mark_price = data.mark_price.as_deref().unwrap_or(""),
                    last_price = data.last_price.as_deref().unwrap_or(""),
                    "Ticker update (funding rate)"
                );
            } else {
                tracing::debug!(
                    last_price = data.last_price.as_deref().unwrap_or(""),
                    "Ticker delta"
                );
            }
            true
        } else {
            false
        }
    } else {
        tracing::trace!(?msg, "Unhandled WebSocket message");
        false
    }
}

/// Log BookMetrics at info level.
fn log_book_metrics(maintainer: &BookMaintainer, config: &Config) {
    let book = maintainer.book();
    if book.is_initialized()
        && let Some(metrics) = BookMetrics::compute(&book)
    {
        let mid_f64 = metrics.mid_price.as_ticks() as f64 * config.symbol.tick_size;
        tracing::info!(
            mid_price = format!("{:.2}", mid_f64),
            microprice = format!("{:.4}", metrics.microprice * config.symbol.tick_size),
            spread_ticks = metrics.spread_ticks,
            imbalance = format!("{:.4}", metrics.imbalance),
            "BookMetrics"
        );
    }
}
