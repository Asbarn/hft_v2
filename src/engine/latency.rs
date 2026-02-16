//! HDR histogram latency tracking for each pipeline stage.
//!
//! All times are recorded in nanoseconds. Each histogram tracks latencies from
//! 1ns to 1 second with 3 significant figures of precision. Recording is O(1)
//! and allocation-free after initialization.
//!
//! Stages tracked:
//! - `io_to_strategy`: SPSC pop to signal computation start (event age)
//! - `signal_compute`: Signal computation (OFI, EWMA vol, imbalance)
//! - `strategy_compute`: Strategy on_tick computation
//! - `risk_check`: Risk check computation
//! - `tick_to_order`: Full tick-to-order path (SPSC pop to QuoteCommand push)

use hdrhistogram::Histogram;

/// HDR histogram latency tracking for each pipeline stage.
/// All times are recorded in nanoseconds.
pub struct LatencyHistograms {
    /// SPSC pop -> signal computation start (event transit time)
    io_to_strategy: Histogram<u64>,
    /// Signal computation (OFI, EWMA vol, imbalance)
    signal_compute: Histogram<u64>,
    /// Strategy on_tick computation
    strategy_compute: Histogram<u64>,
    /// Risk check computation
    risk_check: Histogram<u64>,
    /// Full tick-to-order: SPSC pop -> QuoteCommand push
    tick_to_order: Histogram<u64>,
}

impl LatencyHistograms {
    /// Create new histograms. All allocation happens here during initialization.
    /// Each histogram covers 1ns to 1s with 3 significant figures of precision.
    pub fn new() -> Self {
        Self {
            io_to_strategy: Histogram::new_with_bounds(1, 1_000_000_000, 3)
                .expect("valid histogram bounds"),
            signal_compute: Histogram::new_with_bounds(1, 1_000_000_000, 3)
                .expect("valid histogram bounds"),
            strategy_compute: Histogram::new_with_bounds(1, 1_000_000_000, 3)
                .expect("valid histogram bounds"),
            risk_check: Histogram::new_with_bounds(1, 1_000_000_000, 3)
                .expect("valid histogram bounds"),
            tick_to_order: Histogram::new_with_bounds(1, 1_000_000_000, 3)
                .expect("valid histogram bounds"),
        }
    }

    /// Record IO-to-strategy transit time (nanoseconds).
    #[inline(always)]
    pub fn record_io_to_strategy(&mut self, nanos: u64) {
        let _ = self.io_to_strategy.record(nanos.max(1).min(1_000_000_000));
    }

    /// Record signal computation time (nanoseconds).
    #[inline(always)]
    pub fn record_signal_compute(&mut self, nanos: u64) {
        let _ = self.signal_compute.record(nanos.max(1).min(1_000_000_000));
    }

    /// Record strategy computation time (nanoseconds).
    #[inline(always)]
    pub fn record_strategy_compute(&mut self, nanos: u64) {
        let _ = self.strategy_compute.record(nanos.max(1).min(1_000_000_000));
    }

    /// Record risk check time (nanoseconds).
    #[inline(always)]
    pub fn record_risk_check(&mut self, nanos: u64) {
        let _ = self.risk_check.record(nanos.max(1).min(1_000_000_000));
    }

    /// Record full tick-to-order time (nanoseconds).
    #[inline(always)]
    pub fn record_tick_to_order(&mut self, nanos: u64) {
        let _ = self.tick_to_order.record(nanos.max(1).min(1_000_000_000));
    }

    /// Log p50/p90/p99/p99.9 for each histogram at info level.
    /// Latencies are displayed in microseconds for readability.
    /// Only reports histograms with at least one recorded value.
    pub fn report(&self) {
        if self.tick_to_order.len() > 0 {
            tracing::info!(
                "LATENCY | tick_to_order p50={p50}us p90={p90}us p99={p99}us p99_9={p999}us | signal={sig}us | strategy={strat}us | risk={risk}us | io={io}us | count={count}",
                p50 = self.tick_to_order.value_at_quantile(0.50) / 1000,
                p90 = self.tick_to_order.value_at_quantile(0.90) / 1000,
                p99 = self.tick_to_order.value_at_quantile(0.99) / 1000,
                p999 = self.tick_to_order.value_at_quantile(0.999) / 1000,
                sig = self.signal_compute.value_at_quantile(0.50) / 1000,
                strat = self.strategy_compute.value_at_quantile(0.50) / 1000,
                risk = self.risk_check.value_at_quantile(0.50) / 1000,
                io = self.io_to_strategy.value_at_quantile(0.50) / 1000,
                count = self.tick_to_order.len(),
            );
        }
    }

    /// Reset all histograms for per-interval statistics.
    pub fn reset(&mut self) {
        self.io_to_strategy.reset();
        self.signal_compute.reset();
        self.strategy_compute.reset();
        self.risk_check.reset();
        self.tick_to_order.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_latency_histograms_new() {
        let h = LatencyHistograms::new();
        assert_eq!(h.tick_to_order.len(), 0);
        assert_eq!(h.signal_compute.len(), 0);
        assert_eq!(h.strategy_compute.len(), 0);
        assert_eq!(h.risk_check.len(), 0);
        assert_eq!(h.io_to_strategy.len(), 0);
    }

    #[test]
    fn test_latency_histograms_record_and_report() {
        let mut h = LatencyHistograms::new();

        // Record some latencies
        for _ in 0..100 {
            h.record_io_to_strategy(500);        // 500ns
            h.record_signal_compute(1_000);       // 1us
            h.record_strategy_compute(2_000);     // 2us
            h.record_risk_check(300);             // 300ns
            h.record_tick_to_order(4_000);        // 4us
        }

        assert_eq!(h.tick_to_order.len(), 100);
        assert_eq!(h.signal_compute.len(), 100);

        // p50 should be close to the recorded value
        let p50 = h.tick_to_order.value_at_quantile(0.50);
        assert!(p50 >= 3_500 && p50 <= 4_500, "p50={}", p50);

        // Report should not panic
        h.report();
    }

    #[test]
    fn test_latency_histograms_reset() {
        let mut h = LatencyHistograms::new();
        h.record_tick_to_order(1_000);
        assert_eq!(h.tick_to_order.len(), 1);

        h.reset();
        assert_eq!(h.tick_to_order.len(), 0);
        assert_eq!(h.signal_compute.len(), 0);
    }

    #[test]
    fn test_latency_histograms_clamp() {
        let mut h = LatencyHistograms::new();
        // Value below 1 should be clamped to 1
        h.record_tick_to_order(0);
        assert_eq!(h.tick_to_order.len(), 1);

        // Value above 1B should be clamped to 1B
        h.record_tick_to_order(2_000_000_000);
        assert_eq!(h.tick_to_order.len(), 2);
    }
}
