use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::Deserialize;

use super::book::ArrayOrderBook;
use super::metrics::BookMetrics;
use crate::feed::messages::OrderbookData;

/// BookMaintainer handles the full maintenance lifecycle for a shared ArrayOrderBook:
/// - Snapshot/delta dispatch from WebSocket messages
/// - Pre-snapshot delta gating (discards deltas before first snapshot)
/// - Sequence gap detection (triggers REST re-snapshot)
/// - Periodic REST snapshot comparison for drift detection
///
/// The underlying ArrayOrderBook is protected by an `Arc<Mutex<...>>` so that the
/// strategy loop can concurrently read BookMetrics from it. The mutex is held only
/// for microseconds during apply_snapshot/apply_delta operations.
/// Sentinel written into the book's stream-sequence tracker after a REST snapshot.
///
/// Bybit's REST `/v5/market/orderbook` and the `orderbook.50` WebSocket stream carry
/// independent `u` (updateId) spaces, so a REST `u` is meaningless as a stream cursor.
/// Writing one into the tracker makes every subsequent WS delta look like a sequence gap,
/// which requests another REST snapshot, which re-poisons the tracker -- the book then
/// never updates again. Storing 0 instead marks the book "initialized but unsequenced":
/// the `last_update_id() != 0` guard in `handle_orderbook_message` lets the next WS
/// message re-establish the baseline from the stream's own id space.
const UNSEQUENCED: u64 = 0;

pub struct BookMaintainer {
    book: Arc<Mutex<ArrayOrderBook>>,
    rest_url: String,
    symbol: String,
    http_client: reqwest::Client,
    last_comparison_time: Instant,
    comparison_interval: Duration,
    needs_resnapshot: bool,
}

/// Bybit REST API orderbook response.
#[derive(Debug, Deserialize)]
struct RestOrderbookResponse {
    #[serde(rename = "retCode")]
    ret_code: i32,
    result: RestOrderbookResult,
}

/// Inner result of the REST orderbook response.
#[derive(Debug, Deserialize)]
struct RestOrderbookResult {
    #[allow(dead_code)]
    s: String,
    b: Vec<[String; 2]>,
    a: Vec<[String; 2]>,
    u: u64,
    #[allow(dead_code)]
    seq: u64,
    #[allow(dead_code)]
    ts: u64,
}

impl BookMaintainer {
    /// Create a new BookMaintainer with an uninitialized book (creates its own ArrayOrderBook).
    ///
    /// Use this constructor when the feed owns the book (Phase 1-2 compatibility).
    pub fn new(
        tick_size: f64,
        lot_size: f64,
        rest_url: String,
        symbol: String,
        comparison_interval_secs: u64,
    ) -> Self {
        Self {
            book: Arc::new(Mutex::new(ArrayOrderBook::new(tick_size, lot_size))),
            rest_url,
            symbol,
            http_client: reqwest::Client::new(),
            last_comparison_time: Instant::now(),
            comparison_interval: Duration::from_secs(comparison_interval_secs),
            needs_resnapshot: false,
        }
    }

    /// Create a new BookMaintainer with a shared ArrayOrderBook.
    ///
    /// Use this constructor when the book is shared with the strategy loop (Phase 3+).
    pub fn with_shared_book(
        book: Arc<Mutex<ArrayOrderBook>>,
        rest_url: String,
        symbol: String,
        comparison_interval_secs: u64,
    ) -> Self {
        Self {
            book,
            rest_url,
            symbol,
            http_client: reqwest::Client::new(),
            last_comparison_time: Instant::now(),
            comparison_interval: Duration::from_secs(comparison_interval_secs),
            needs_resnapshot: false,
        }
    }

    /// Apply a REST snapshot as the book's new price baseline.
    ///
    /// The stream cursor is deliberately left [`UNSEQUENCED`] rather than set to the REST
    /// `u` -- see that constant for why storing it breaks the feed permanently.
    fn apply_rest_snapshot(book: &mut ArrayOrderBook, rest: &RestOrderbookResult) {
        book.apply_snapshot(
            &rest.b,
            &rest.a,
            UNSEQUENCED,
            UNSEQUENCED,
            0, // REST carries no WS timestamp
        );
    }

    /// Main dispatch method called from the feed client for each orderbook message.
    ///
    /// - Snapshots and server restarts (u=1) apply the full snapshot.
    /// - Deltas before the first snapshot are discarded.
    /// - Sequence gaps set the resnapshot flag and skip the delta.
    /// - After a successful update, metrics are computed and logged at debug level.
    pub fn handle_orderbook_message(&mut self, msg_type: &str, data: &OrderbookData, ts: u64) {
        let mut book = self.book.lock().unwrap();

        if msg_type == "snapshot" || data.u == 1 {
            // Apply snapshot (either normal or server restart)
            book.apply_snapshot(&data.b, &data.a, data.u, data.seq, ts);

            if data.u == 1 {
                tracing::warn!(
                    symbol = %data.s,
                    update_id = data.u,
                    bid_count = data.b.len(),
                    ask_count = data.a.len(),
                    "Server restart detected, book re-initialized"
                );
            } else {
                tracing::info!(
                    symbol = %data.s,
                    update_id = data.u,
                    bid_count = data.b.len(),
                    ask_count = data.a.len(),
                    "Book snapshot applied"
                );
            }

            // Clear resnapshot flag after applying snapshot
            self.needs_resnapshot = false;
        } else if msg_type == "delta" {
            // Gate: discard deltas before first snapshot
            if !book.is_initialized() {
                tracing::debug!(update_id = data.u, "Delta before snapshot, discarding");
                return;
            }

            // Sequence gap detection: check if u values are contiguous
            let expected_u = book.last_update_id() + 1;
            if data.u != expected_u && book.last_update_id() != 0 {
                tracing::warn!(
                    expected = expected_u,
                    received = data.u,
                    "Sequence gap detected, requesting re-snapshot"
                );
                self.needs_resnapshot = true;
                return;
            }

            // Apply the delta
            book.apply_delta(&data.b, &data.a, data.u, data.seq, ts);
        }

        // Log metrics at debug level after any successful update
        if let Some(metrics) = BookMetrics::compute(&book) {
            tracing::debug!(
                mid_price_ticks = metrics.mid_price.as_ticks(),
                microprice = format!("{:.4}", metrics.microprice),
                spread_ticks = metrics.spread_ticks,
                imbalance = format!("{:.4}", metrics.imbalance),
                "Book metrics updated"
            );
        }
    }

    /// Periodically called to check if a REST re-snapshot is needed.
    ///
    /// Triggers on:
    /// - `needs_resnapshot` flag (sequence gap detected)
    /// - Elapsed time exceeds `comparison_interval` (periodic drift check)
    ///
    /// On drift detection (periodic comparison): if REST best bid/ask differs from
    /// the book's best bid/ask by more than 2 ticks, re-applies the REST snapshot.
    pub async fn check_and_resnapshot(&mut self) -> Result<()> {
        let needs_periodic = self.last_comparison_time.elapsed() > self.comparison_interval;

        if !self.needs_resnapshot && !needs_periodic {
            return Ok(());
        }

        let url = format!(
            "{}/v5/market/orderbook?category=linear&symbol={}&limit=50",
            self.rest_url, self.symbol
        );

        tracing::info!(
            reason = if self.needs_resnapshot {
                "sequence_gap"
            } else {
                "periodic_comparison"
            },
            "Fetching REST orderbook snapshot"
        );

        let resp: RestOrderbookResponse = self.http_client.get(&url).send().await?.json().await?;

        if resp.ret_code != 0 {
            tracing::error!(ret_code = resp.ret_code, "REST orderbook request failed");
            return Ok(());
        }

        let rest_result = &resp.result;
        let mut book = self.book.lock().unwrap();

        if self.needs_resnapshot {
            // Direct re-snapshot: apply REST data as new baseline
            tracing::info!(
                update_id = rest_result.u,
                bid_count = rest_result.b.len(),
                ask_count = rest_result.a.len(),
                "Applying REST re-snapshot (gap recovery)"
            );
            Self::apply_rest_snapshot(&mut book, rest_result);
            self.needs_resnapshot = false;
        } else {
            // Periodic comparison: check for drift
            let drift_detected = check_drift(&book, rest_result);
            if drift_detected {
                tracing::warn!(
                    update_id = rest_result.u,
                    "Book drift detected, applying REST re-snapshot"
                );
                Self::apply_rest_snapshot(&mut book, rest_result);
            } else {
                tracing::debug!("Periodic snapshot comparison: book is in sync");
            }
        }

        self.last_comparison_time = Instant::now();
        Ok(())
    }

    /// Immutable access to the underlying shared order book.
    pub fn shared_book(&self) -> &Arc<Mutex<ArrayOrderBook>> {
        &self.book
    }

    /// Access the order book for reading (locks briefly).
    /// For tests and backward compatibility.
    pub fn book(&self) -> std::sync::MutexGuard<'_, ArrayOrderBook> {
        self.book.lock().unwrap()
    }

    /// Whether the book has been initialized with at least one snapshot.
    pub fn is_book_ready(&self) -> bool {
        self.book.lock().unwrap().is_initialized()
    }

    /// Whether a REST re-snapshot is needed (exposed for testing).
    #[cfg(test)]
    fn needs_resnapshot(&self) -> bool {
        self.needs_resnapshot
    }
}

/// Compare REST snapshot BBO against the book's BBO.
/// Returns true if drift exceeds 2 ticks on either side.
fn check_drift(book: &ArrayOrderBook, rest: &RestOrderbookResult) -> bool {
    let tick_size = book.tick_size();
    if tick_size <= 0.0 {
        return false;
    }
    let tick_size_recip = 1.0 / tick_size;

    // Parse REST best bid
    let rest_best_bid_ticks = rest
        .b
        .first()
        .and_then(|l| l[0].parse::<f64>().ok())
        .map(|p| (p * tick_size_recip).round() as i64);

    // Parse REST best ask
    let rest_best_ask_ticks = rest
        .a
        .first()
        .and_then(|l| l[0].parse::<f64>().ok())
        .map(|p| (p * tick_size_recip).round() as i64);

    // Compare bid drift
    if let (Some(rest_bid), Some(book_bid)) =
        (rest_best_bid_ticks, book.best_bid().map(|p| p.as_ticks()))
    {
        let bid_drift = (rest_bid - book_bid).abs();
        if bid_drift > 2 {
            tracing::warn!(
                rest_bid_ticks = rest_bid,
                book_bid_ticks = book_bid,
                drift_ticks = bid_drift,
                "Bid drift exceeds threshold"
            );
            return true;
        }
    }

    // Compare ask drift
    if let (Some(rest_ask), Some(book_ask)) =
        (rest_best_ask_ticks, book.best_ask().map(|p| p.as_ticks()))
    {
        let ask_drift = (rest_ask - book_ask).abs();
        if ask_drift > 2 {
            tracing::warn!(
                rest_ask_ticks = rest_ask,
                book_ask_ticks = book_ask,
                drift_ticks = ask_drift,
                "Ask drift exceeds threshold"
            );
            return true;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_maintainer() -> BookMaintainer {
        BookMaintainer::new(
            0.10,
            0.001,
            "https://api-demo.bybit.com".to_string(),
            "BTCUSDT".to_string(),
            30,
        )
    }

    fn make_snapshot_data(u: u64) -> OrderbookData {
        OrderbookData {
            s: "BTCUSDT".to_string(),
            b: vec![
                ["100.00".to_string(), "1.000".to_string()],
                ["99.90".to_string(), "2.000".to_string()],
            ],
            a: vec![
                ["100.10".to_string(), "1.500".to_string()],
                ["100.20".to_string(), "2.500".to_string()],
            ],
            u,
            seq: 1000,
        }
    }

    fn make_delta_data(u: u64) -> OrderbookData {
        OrderbookData {
            s: "BTCUSDT".to_string(),
            b: vec![["99.90".to_string(), "3.000".to_string()]],
            a: vec![],
            u,
            seq: 1001,
        }
    }

    /// Regression: a REST snapshot must not poison the WebSocket sequence tracker.
    ///
    /// REST and WS `u` live in different id spaces. Before the fix, applying a REST
    /// snapshot stored the REST `u`, so every following WS delta was rejected as a gap,
    /// which triggered another REST snapshot -- the book stopped updating permanently.
    #[test]
    fn test_rest_snapshot_does_not_poison_ws_sequence() {
        let book = Arc::new(Mutex::new(ArrayOrderBook::new(0.10, 0.001)));
        let mut maintainer = BookMaintainer::with_shared_book(
            book.clone(),
            "https://api-demo.bybit.com".to_string(),
            "BTCUSDT".to_string(),
            30,
        );

        // A WS snapshot establishes the stream baseline.
        maintainer.handle_orderbook_message("snapshot", &make_snapshot_data(55_453_852), 1000);
        assert_eq!(book.lock().unwrap().last_update_id(), 55_453_852);

        // A REST snapshot lands (drift check or gap recovery): it refreshes prices but
        // must leave the stream cursor unsequenced rather than storing the REST id.
        let rest = RestOrderbookResult {
            s: "BTCUSDT".to_string(),
            b: vec![["100.00".to_string(), "1.000".to_string()]],
            a: vec![["100.10".to_string(), "1.500".to_string()]],
            u: 15_636_002, // REST id space -- must never reach the stream cursor
            seq: 42,
            ts: 0,
        };
        BookMaintainer::apply_rest_snapshot(&mut book.lock().unwrap(), &rest);
        assert_eq!(book.lock().unwrap().last_update_id(), UNSEQUENCED);

        // The next WS delta -- far away in the stream's own id space -- must be applied,
        // not rejected as a gap, and must re-establish the baseline.
        maintainer.handle_orderbook_message("delta", &make_delta_data(55_454_475), 1001);
        assert!(
            !maintainer.needs_resnapshot(),
            "WS delta after a REST snapshot must not be treated as a sequence gap"
        );
        assert_eq!(book.lock().unwrap().last_update_id(), 55_454_475);

        // Sequencing is live again: a contiguous delta applies, a gap is still caught.
        maintainer.handle_orderbook_message("delta", &make_delta_data(55_454_476), 1002);
        assert!(!maintainer.needs_resnapshot());
        maintainer.handle_orderbook_message("delta", &make_delta_data(55_999_999), 1003);
        assert!(
            maintainer.needs_resnapshot(),
            "a genuine gap must still be detected once the stream is re-baselined"
        );
    }

    #[test]
    fn test_delta_before_snapshot_discarded() {
        let mut maintainer = make_maintainer();

        // Send a delta before any snapshot -- should be discarded
        let delta = make_delta_data(5);
        maintainer.handle_orderbook_message("delta", &delta, 1000);

        // Book should remain uninitialized
        assert!(!maintainer.is_book_ready());
    }

    #[test]
    fn test_snapshot_initializes_book() {
        let mut maintainer = make_maintainer();

        // Apply a snapshot
        let snapshot = make_snapshot_data(100);
        maintainer.handle_orderbook_message("snapshot", &snapshot, 1000);

        // Book should be initialized
        assert!(maintainer.is_book_ready());

        // Metrics should be computable
        let metrics = BookMetrics::compute(&maintainer.book());
        assert!(metrics.is_some());

        let metrics = metrics.unwrap();
        assert!(metrics.spread_ticks > 0);
    }

    #[test]
    fn test_sequence_gap_sets_resnapshot_flag() {
        let mut maintainer = make_maintainer();

        // Apply snapshot with u=100
        let snapshot = make_snapshot_data(100);
        maintainer.handle_orderbook_message("snapshot", &snapshot, 1000);
        assert!(maintainer.is_book_ready());
        assert!(!maintainer.needs_resnapshot());

        // Send delta with u=103 (gap: expected 101)
        let delta = make_delta_data(103);
        maintainer.handle_orderbook_message("delta", &delta, 1001);

        // Resnapshot flag should be set
        assert!(maintainer.needs_resnapshot());

        // The book's last_update_id should still be 100 (gap delta was not applied)
        assert_eq!(maintainer.book().last_update_id(), 100);
    }

    #[test]
    fn test_contiguous_delta_applied() {
        let mut maintainer = make_maintainer();

        // Apply snapshot with u=100
        let snapshot = make_snapshot_data(100);
        maintainer.handle_orderbook_message("snapshot", &snapshot, 1000);

        // Send contiguous delta with u=101
        let delta = make_delta_data(101);
        maintainer.handle_orderbook_message("delta", &delta, 1001);

        // The delta should have been applied
        assert_eq!(maintainer.book().last_update_id(), 101);
        assert!(!maintainer.needs_resnapshot());
    }

    #[test]
    fn test_server_restart_u1_treated_as_snapshot() {
        let mut maintainer = make_maintainer();

        // Apply initial snapshot with u=100
        let snapshot = make_snapshot_data(100);
        maintainer.handle_orderbook_message("snapshot", &snapshot, 1000);

        // Server restart: u=1 as a delta message type still triggers snapshot behavior
        let restart_data = make_snapshot_data(1);
        maintainer.handle_orderbook_message("delta", &restart_data, 2000);

        // Book should be re-initialized with u=1
        assert!(maintainer.is_book_ready());
        assert_eq!(maintainer.book().last_update_id(), 1);
    }

    #[test]
    fn test_shared_book_constructor() {
        let book = Arc::new(Mutex::new(ArrayOrderBook::new(0.10, 0.001)));
        let mut maintainer = BookMaintainer::with_shared_book(
            Arc::clone(&book),
            "https://api-demo.bybit.com".to_string(),
            "BTCUSDT".to_string(),
            30,
        );

        // Apply a snapshot via maintainer
        let snapshot = make_snapshot_data(100);
        maintainer.handle_orderbook_message("snapshot", &snapshot, 1000);

        // Verify the shared book is updated
        let guard = book.lock().unwrap();
        assert!(guard.is_initialized());
        assert!(guard.best_bid().is_some());
    }
}
