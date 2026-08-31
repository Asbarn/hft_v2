//! HDR histogram latency tracking for each pipeline stage.
//!
//! All times are recorded in nanoseconds. Each histogram tracks latencies from
//! 1ns to 1 second with 3 significant figures of precision. Recording is O(1)
//! and allocation-free after initialization.
//!
//! Every stage keeps two histograms: an `interval` one, reset after each periodic
//! report so an operator sees the current window, and a `lifetime` one that is never
//! reset and backs the end-of-run summary (`report_final`).
//!
//! Stages tracked:
//! - `io_to_strategy`: SPSC handoff -- I/O thread push to strategy thread pop
//! - `signal_compute`: signal computation (OFI, EWMA vol, imbalance, toxicity)
//! - `strategy_compute`: strategy `on_tick` computation
//! - `risk_check`: pre-trade risk gate
//! - `tick_to_order`: full in-process path, SPSC pop to a risk-approved quote intent

use hdrhistogram::Histogram;

/// Percentiles reported for every stage.
const QUANTILES: [(f64, &str); 4] = [
    (0.50, "p50"),
    (0.90, "p90"),
    (0.99, "p99"),
    (0.999, "p99.9"),
];

/// One pipeline stage, tracked over both the current report window and the whole run.
struct Stage {
    interval: Histogram<u64>,
    lifetime: Histogram<u64>,
}

impl Stage {
    fn new() -> Self {
        Self {
            interval: Histogram::new_with_bounds(1, 1_000_000_000, 3)
                .expect("valid histogram bounds"),
            lifetime: Histogram::new_with_bounds(1, 1_000_000_000, 3)
                .expect("valid histogram bounds"),
        }
    }

    /// Record a nanosecond sample into both histograms.
    ///
    /// Allocation-free: the value is clamped into the pre-sized range, so neither
    /// histogram ever resizes.
    #[inline(always)]
    fn record(&mut self, nanos: u64) {
        let v = nanos.clamp(1, 1_000_000_000);
        let _ = self.interval.record(v);
        let _ = self.lifetime.record(v);
    }

    /// Reset only the interval histogram -- lifetime data is kept for the final summary.
    fn reset(&mut self) {
        self.interval.reset();
    }

    /// `p50=123ns p90=456ns p99=789ns p99.9=1234ns` for the given histogram.
    fn percentiles(h: &Histogram<u64>) -> String {
        let mut out = String::with_capacity(64);
        for (q, label) in QUANTILES {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(label);
            out.push('=');
            out.push_str(&h.value_at_quantile(q).to_string());
            out.push_str("ns");
        }
        out
    }
}

/// HDR histogram latency tracking for each pipeline stage.
/// All times are recorded in nanoseconds.
pub struct LatencyHistograms {
    /// SPSC handoff: I/O thread push -> strategy thread pop
    io_to_strategy: Stage,
    /// Signal computation (OFI, EWMA vol, imbalance, toxicity)
    signal_compute: Stage,
    /// Strategy on_tick computation
    strategy_compute: Stage,
    /// Pre-trade risk gate
    risk_check: Stage,
    /// Full tick-to-order: SPSC pop -> risk-approved quote intent
    tick_to_order: Stage,
}

impl Default for LatencyHistograms {
    fn default() -> Self {
        Self::new()
    }
}

impl LatencyHistograms {
    /// Create new histograms. All allocation happens here during initialization.
    /// Each histogram covers 1ns to 1s with 3 significant figures of precision.
    pub fn new() -> Self {
        Self {
            io_to_strategy: Stage::new(),
            signal_compute: Stage::new(),
            strategy_compute: Stage::new(),
            risk_check: Stage::new(),
            tick_to_order: Stage::new(),
        }
    }

    /// Record IO-to-strategy transit time (nanoseconds).
    #[inline(always)]
    pub fn record_io_to_strategy(&mut self, nanos: u64) {
        self.io_to_strategy.record(nanos);
    }

    /// Record signal computation time (nanoseconds).
    #[inline(always)]
    pub fn record_signal_compute(&mut self, nanos: u64) {
        self.signal_compute.record(nanos);
    }

    /// Record strategy computation time (nanoseconds).
    #[inline(always)]
    pub fn record_strategy_compute(&mut self, nanos: u64) {
        self.strategy_compute.record(nanos);
    }

    /// Record risk check time (nanoseconds).
    #[inline(always)]
    pub fn record_risk_check(&mut self, nanos: u64) {
        self.risk_check.record(nanos);
    }

    /// Record full tick-to-order time (nanoseconds).
    #[inline(always)]
    pub fn record_tick_to_order(&mut self, nanos: u64) {
        self.tick_to_order.record(nanos);
    }

    /// Log percentiles for the current interval at info level.
    /// Only reports once the full path has produced at least one sample.
    pub fn report(&self) {
        if self.tick_to_order.interval.is_empty() {
            return;
        }
        tracing::info!(
            "LATENCY (interval) | tick_to_order {tto} | signal {sig} | strategy {strat} | risk {risk} | io_age {io} | n={count}",
            tto = Stage::percentiles(&self.tick_to_order.interval),
            sig = Stage::percentiles(&self.signal_compute.interval),
            strat = Stage::percentiles(&self.strategy_compute.interval),
            risk = Stage::percentiles(&self.risk_check.interval),
            io = Stage::percentiles(&self.io_to_strategy.interval),
            count = self.tick_to_order.interval.len(),
        );
    }

    /// Log a whole-run summary, one line per stage. Called once at shutdown.
    pub fn report_final(&self) {
        let stages: [(&str, &Stage); 5] = [
            ("io_to_strategy ", &self.io_to_strategy),
            ("signal_compute ", &self.signal_compute),
            ("strategy_compute", &self.strategy_compute),
            ("risk_check     ", &self.risk_check),
            ("tick_to_order  ", &self.tick_to_order),
        ];
        tracing::info!("LATENCY SUMMARY (whole run, nanoseconds)");
        for (name, stage) in stages {
            let h = &stage.lifetime;
            if h.is_empty() {
                tracing::info!("  {name} | no samples");
                continue;
            }
            tracing::info!(
                "  {name} | {pcts} max={max}ns n={count}",
                pcts = Stage::percentiles(h),
                max = h.max(),
                count = h.len(),
            );
        }
    }

    /// Reset the per-interval histograms. Lifetime histograms are untouched.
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
        assert_eq!(h.tick_to_order.interval.len(), 0);
        assert_eq!(h.signal_compute.interval.len(), 0);
        assert_eq!(h.strategy_compute.interval.len(), 0);
        assert_eq!(h.risk_check.interval.len(), 0);
        assert_eq!(h.io_to_strategy.interval.len(), 0);
    }

    #[test]
    fn test_latency_histograms_record_and_report() {
        let mut h = LatencyHistograms::new();

        // Record some latencies
        for _ in 0..100 {
            h.record_io_to_strategy(500); // 500ns
            h.record_signal_compute(1_000); // 1us
            h.record_strategy_compute(2_000); // 2us
            h.record_risk_check(300); // 300ns
            h.record_tick_to_order(4_000); // 4us
        }

        assert_eq!(h.tick_to_order.interval.len(), 100);
        assert_eq!(h.signal_compute.interval.len(), 100);

        // p50 should be close to the recorded value
        let p50 = h.tick_to_order.interval.value_at_quantile(0.50);
        assert!((3_500..=4_500).contains(&p50), "p50={}", p50);

        // Report should not panic
        h.report();
    }

    #[test]
    fn test_latency_histograms_reset() {
        let mut h = LatencyHistograms::new();
        h.record_tick_to_order(1_000);
        assert_eq!(h.tick_to_order.interval.len(), 1);

        h.reset();
        assert_eq!(h.tick_to_order.interval.len(), 0);
        assert_eq!(h.signal_compute.interval.len(), 0);

        // Lifetime data survives a reset -- it backs the end-of-run summary.
        assert_eq!(h.tick_to_order.lifetime.len(), 1);
    }

    #[test]
    fn test_report_final_spans_intervals() {
        let mut h = LatencyHistograms::new();
        for _ in 0..50 {
            h.record_tick_to_order(4_000);
        }
        h.reset();
        for _ in 0..50 {
            h.record_tick_to_order(6_000);
        }

        // Interval sees only the second batch; lifetime sees both.
        assert_eq!(h.tick_to_order.interval.len(), 50);
        assert_eq!(h.tick_to_order.lifetime.len(), 100);

        // Sub-microsecond values must survive reporting (the old reporter divided
        // nanoseconds by 1000 as integers and printed 0 for every fast stage).
        h.record_signal_compute(250);
        assert_eq!(h.signal_compute.lifetime.value_at_quantile(0.50), 250);

        // Should not panic with a mix of populated and empty stages.
        h.report();
        h.report_final();
    }

    #[test]
    fn test_latency_histograms_clamp() {
        let mut h = LatencyHistograms::new();
        // Value below 1 should be clamped to 1
        h.record_tick_to_order(0);
        assert_eq!(h.tick_to_order.interval.len(), 1);

        // Value above 1B should be clamped to 1B
        h.record_tick_to_order(2_000_000_000);
        assert_eq!(h.tick_to_order.interval.len(), 2);
    }
}
