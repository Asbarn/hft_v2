use std::time::Instant;

use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use tokio::time::{sleep, Duration};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::protocol::Message;

use crate::book::maintenance::BookMaintainer;
use crate::book::metrics::BookMetrics;
use crate::config::Config;
use super::health::FeedHealthMonitor;
use super::heartbeat::heartbeat_loop;
use super::messages::WsMessage;

/// Maximum backoff between reconnection attempts.
const MAX_BACKOFF_SECS: u64 = 30;
/// Initial backoff between reconnection attempts.
const INITIAL_BACKOFF_SECS: u64 = 1;
/// Interval between periodic BookMetrics logging.
const METRICS_LOG_INTERVAL_SECS: u64 = 5;

/// Run the WebSocket feed with automatic reconnection.
///
/// Creates the BookMaintainer and FeedHealthMonitor, then enters the
/// reconnection loop. The book and health state persist across reconnections
/// (the exchange sends a fresh snapshot on each new subscription).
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

        match connect_and_run(config, &mut maintainer, &mut health).await {
            Ok(()) => {
                tracing::info!(attempt, "WebSocket connection closed cleanly, reconnecting");
            }
            Err(e) => {
                tracing::error!(attempt, error = %e, "WebSocket connection error");
            }
        }

        // Reset backoff if connection lasted > 60 seconds (was successfully established)
        if started.elapsed().as_secs() > 60 {
            backoff_secs = INITIAL_BACKOFF_SECS;
            attempt = 0;
        }

        // Apply jitter: +/- 20% of backoff
        let jitter_range = backoff_secs / 5; // 20%
        let jitter = if jitter_range > 0 {
            // Use system time nanos as cheap source of randomness
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos() as u64;
            (nanos % (jitter_range * 2 + 1)).saturating_sub(jitter_range)
        } else {
            0
        };
        let sleep_secs = backoff_secs.saturating_add(jitter);

        tracing::info!(
            backoff_secs = sleep_secs,
            next_attempt = attempt + 1,
            "Waiting before reconnection"
        );
        sleep(Duration::from_secs(sleep_secs)).await;

        // Double backoff, capped at max
        backoff_secs = (backoff_secs * 2).min(MAX_BACKOFF_SECS);
    }
}

/// Connect to Bybit WebSocket, subscribe, and process messages until disconnect.
///
/// The BookMaintainer and FeedHealthMonitor are passed by mutable reference
/// so they persist across reconnections.
async fn connect_and_run(
    config: &Config,
    maintainer: &mut BookMaintainer,
    health: &mut FeedHealthMonitor,
) -> Result<()> {
    // 1. Connect
    let (ws_stream, response) = connect_async(&config.exchange.ws_public_url).await?;
    tracing::info!(
        status = %response.status(),
        "WebSocket connected"
    );

    // 2. Split into sink (write) and stream (read)
    let (mut sink, mut stream) = ws_stream.split();

    // 3. Send subscription before handing sink to heartbeat
    let sub_msg = format!(
        r#"{{"req_id":"sub_ob","op":"subscribe","args":["orderbook.50.{}"]}}"#,
        config.symbol.name
    );
    tracing::info!(symbol = %config.symbol.name, "Subscribing to orderbook.50");
    sink.send(Message::text(sub_msg)).await?;

    // 4. Spawn heartbeat task (owns the sink exclusively)
    let heartbeat_handle = tokio::spawn(heartbeat_loop(sink));

    // 5. Periodic timers
    let mut last_metrics_log = Instant::now();
    let mut last_resnapshot_check = Instant::now();

    // 6. Process incoming messages
    while let Some(msg_result) = stream.next().await {
        match msg_result {
            Ok(Message::Text(text)) => {
                match serde_json::from_str::<WsMessage>(&text) {
                    Ok(ws_msg) => handle_message(&ws_msg, maintainer, health),
                    Err(e) => {
                        tracing::warn!(error = %e, "Failed to parse WebSocket text message");
                    }
                }
            }
            Ok(Message::Binary(data)) => {
                // Bybit may send binary -- try parsing as JSON
                if let Ok(ws_msg) = serde_json::from_slice::<WsMessage>(&data) {
                    handle_message(&ws_msg, maintainer, health);
                } else {
                    tracing::trace!(len = data.len(), "Received unparseable binary message");
                }
            }
            Ok(Message::Close(frame)) => {
                tracing::warn!(?frame, "WebSocket close frame received");
                break;
            }
            Ok(Message::Ping(_)) => {
                // Protocol-level ping -- tungstenite handles pong automatically
                tracing::trace!("WebSocket protocol ping received");
            }
            Ok(_) => {} // Pong, Frame
            Err(e) => {
                tracing::error!(error = %e, "WebSocket read error");
                break;
            }
        }

        // Periodic: check for stale feed data
        health.check_stale();

        // Periodic: REST re-snapshot check (gap recovery or drift detection)
        if last_resnapshot_check.elapsed().as_secs() >= config.book.comparison_interval_secs {
            if let Err(e) = maintainer.check_and_resnapshot().await {
                tracing::error!(error = %e, "REST re-snapshot check failed");
            }
            last_resnapshot_check = Instant::now();
        }

        // Periodic: log BookMetrics at info level
        if last_metrics_log.elapsed().as_secs() >= METRICS_LOG_INTERVAL_SECS {
            if maintainer.is_book_ready()
                && let Some(metrics) = BookMetrics::compute(maintainer.book())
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
            last_metrics_log = Instant::now();
        }
    }

    // 7. Clean up: abort heartbeat when message loop exits
    heartbeat_handle.abort();
    let _ = heartbeat_handle.await;

    Ok(())
}

/// Handle a parsed WebSocket message: dispatch orderbook data to BookMaintainer,
/// record health updates, and log non-orderbook messages.
fn handle_message(
    msg: &WsMessage,
    maintainer: &mut BookMaintainer,
    health: &mut FeedHealthMonitor,
) {
    if msg.is_sub_response() {
        let success = msg.success.unwrap_or(false);
        tracing::info!(
            success,
            ret_msg = msg.ret_msg.as_deref().unwrap_or(""),
            conn_id = msg.conn_id.as_deref().unwrap_or(""),
            req_id = msg.req_id.as_deref().unwrap_or(""),
            "Subscription response"
        );
    } else if msg.is_pong() {
        tracing::debug!(
            req_id = msg.req_id.as_deref().unwrap_or(""),
            "Heartbeat pong received"
        );
    } else if msg.is_orderbook() && (msg.is_snapshot() || msg.is_delta()) {
        if let Some(data) = msg.as_orderbook_data() {
            let msg_type = msg.msg_type.as_deref().unwrap_or("delta");

            // Log raw message info (snapshot at info, delta at debug)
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

            // Dispatch to BookMaintainer for snapshot/delta application
            maintainer.handle_orderbook_message(msg_type, &data, msg.ts.unwrap_or(0));

            // Record health update (feed is alive)
            health.record_update();
        }
    } else {
        // Unknown message type -- log at trace for debugging
        tracing::trace!(?msg, "Unhandled WebSocket message");
    }
}
