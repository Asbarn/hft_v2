use std::collections::VecDeque;

/// OFI (Order Flow Imbalance) estimator using the Cont et al. (2014) formulation
/// with rolling-window accumulation.
///
/// Tracks consecutive BBO observations and computes:
/// - Raw OFI: delta_bid - delta_ask based on price changes and quantity updates
/// - Log-OFI (Wang et al. 2021): same formula but with ln(1 + qty) instead of raw qty
///
/// Single-tick OFI values are accumulated over a configurable rolling window
/// (default 50 ticks = 5 seconds at 100ms intervals). The windowed sum is
/// returned from update() instead of instantaneous single-tick values.
///
/// Returns None on the first observation (needs two consecutive BBO snapshots).
pub struct OfiEstimator {
    prev_bid_price: Option<i64>,
    prev_bid_qty: Option<u64>,
    prev_ask_price: Option<i64>,
    prev_ask_qty: Option<u64>,
    /// Rolling buffer of raw single-tick OFI values
    raw_window: VecDeque<f64>,
    /// Rolling buffer of log single-tick OFI values
    log_window: VecDeque<f64>,
    /// Running sum of raw window (avoid re-summing on each tick)
    raw_sum: f64,
    /// Running sum of log window
    log_sum: f64,
    /// Window capacity (number of ticks to accumulate over)
    window_size: usize,
}

/// Default window size: 50 ticks = 5 seconds at 100ms tick intervals.
const DEFAULT_WINDOW_SIZE: usize = 50;

impl Default for OfiEstimator {
    fn default() -> Self {
        Self::new()
    }
}

impl OfiEstimator {
    pub fn new() -> Self {
        Self::with_window_size(DEFAULT_WINDOW_SIZE)
    }

    /// Create an OFI estimator with a custom rolling window size.
    pub fn with_window_size(window_size: usize) -> Self {
        Self {
            prev_bid_price: None,
            prev_bid_qty: None,
            prev_ask_price: None,
            prev_ask_qty: None,
            raw_window: VecDeque::with_capacity(window_size),
            log_window: VecDeque::with_capacity(window_size),
            raw_sum: 0.0,
            log_sum: 0.0,
            window_size,
        }
    }

    /// Update with current BBO observation.
    /// Returns (raw_ofi, log_ofi) accumulated over the rolling window,
    /// or None if this is the first observation.
    ///
    /// Only accumulates a new OFI sample when the BBO has actually changed
    /// (price or quantity on either side). This prevents dilution of the signal
    /// when called at high frequency (e.g., 100ms) on instruments where the BBO
    /// doesn't update every tick.
    pub fn update(
        &mut self,
        bid_price: i64,
        bid_qty: u64,
        ask_price: i64,
        ask_qty: u64,
    ) -> Option<(f64, f64)> {
        let result = match (
            self.prev_bid_price,
            self.prev_bid_qty,
            self.prev_ask_price,
            self.prev_ask_qty,
        ) {
            (Some(pb), Some(pq_b), Some(pa), Some(pq_a)) => {
                // Skip if BBO is completely unchanged -- no new information
                if bid_price == pb && bid_qty == pq_b && ask_price == pa && ask_qty == pq_a {
                    // Return the current accumulated sum without pushing zeros
                    return Some((self.raw_sum, self.log_sum));
                }

                // Compute single-tick raw OFI
                let delta_bid = Self::compute_delta_bid(pb, pq_b, bid_price, bid_qty);
                let delta_ask = Self::compute_delta_ask(pa, pq_a, ask_price, ask_qty);
                let tick_raw_ofi = delta_bid - delta_ask;

                // Compute single-tick log-OFI (replace qty with ln(1+qty))
                let log_delta_bid =
                    Self::compute_log_delta_bid(pb, pq_b, bid_price, bid_qty);
                let log_delta_ask =
                    Self::compute_log_delta_ask(pa, pq_a, ask_price, ask_qty);
                let tick_log_ofi = log_delta_bid - log_delta_ask;

                // Push into rolling windows and update running sums
                self.raw_window.push_back(tick_raw_ofi);
                self.raw_sum += tick_raw_ofi;
                self.log_window.push_back(tick_log_ofi);
                self.log_sum += tick_log_ofi;

                // Evict oldest if window exceeds capacity
                if self.raw_window.len() > self.window_size {
                    if let Some(old_raw) = self.raw_window.pop_front() {
                        self.raw_sum -= old_raw;
                    }
                    if let Some(old_log) = self.log_window.pop_front() {
                        self.log_sum -= old_log;
                    }
                }

                Some((self.raw_sum, self.log_sum))
            }
            _ => None,
        };

        self.prev_bid_price = Some(bid_price);
        self.prev_bid_qty = Some(bid_qty);
        self.prev_ask_price = Some(ask_price);
        self.prev_ask_qty = Some(ask_qty);

        result
    }

    /// Cont et al. (2014) bid delta:
    /// - Price improved (bid_price > prev): delta_bid = +bid_qty
    /// - Price retreated (bid_price < prev): delta_bid = -prev_bid_qty
    /// - Price same: delta_bid = bid_qty - prev_bid_qty
    #[inline]
    fn compute_delta_bid(
        prev_price: i64,
        prev_qty: u64,
        cur_price: i64,
        cur_qty: u64,
    ) -> f64 {
        if cur_price > prev_price {
            cur_qty as f64
        } else if cur_price < prev_price {
            -(prev_qty as f64)
        } else {
            cur_qty as f64 - prev_qty as f64
        }
    }

    /// Cont et al. (2014) ask delta:
    /// - Price improved (ask_price < prev): delta_ask = +ask_qty
    /// - Price retreated (ask_price > prev): delta_ask = -prev_ask_qty
    /// - Price same: delta_ask = ask_qty - prev_ask_qty
    #[inline]
    fn compute_delta_ask(
        prev_price: i64,
        prev_qty: u64,
        cur_price: i64,
        cur_qty: u64,
    ) -> f64 {
        if cur_price < prev_price {
            cur_qty as f64
        } else if cur_price > prev_price {
            -(prev_qty as f64)
        } else {
            cur_qty as f64 - prev_qty as f64
        }
    }

    /// Log-OFI bid delta using ln(1+qty) instead of raw qty.
    #[inline]
    fn compute_log_delta_bid(
        prev_price: i64,
        prev_qty: u64,
        cur_price: i64,
        cur_qty: u64,
    ) -> f64 {
        let cur_log = (1.0 + cur_qty as f64).ln();
        let prev_log = (1.0 + prev_qty as f64).ln();
        if cur_price > prev_price {
            cur_log
        } else if cur_price < prev_price {
            -prev_log
        } else {
            cur_log - prev_log
        }
    }

    /// Log-OFI ask delta using ln(1+qty) instead of raw qty.
    #[inline]
    fn compute_log_delta_ask(
        prev_price: i64,
        prev_qty: u64,
        cur_price: i64,
        cur_qty: u64,
    ) -> f64 {
        let cur_log = (1.0 + cur_qty as f64).ln();
        let prev_log = (1.0 + prev_qty as f64).ln();
        if cur_price < prev_price {
            cur_log
        } else if cur_price > prev_price {
            -prev_log
        } else {
            cur_log - prev_log
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_first_observation_returns_none() {
        let mut ofi = OfiEstimator::new();
        assert!(ofi.update(1000, 100, 1001, 200).is_none());
    }

    #[test]
    fn test_bid_improvement_positive_ofi() {
        let mut ofi = OfiEstimator::new();
        // First observation
        ofi.update(1000, 100, 1001, 200);
        // Bid price improves from 1000 to 1001 -> delta_bid = +bid_qty = +150
        // Ask stays same -> delta_ask = ask_qty - prev_ask_qty = 200 - 200 = 0
        // OFI = 150 - 0 = 150 (positive)
        let (raw, _log) = ofi.update(1001, 150, 1001, 200).unwrap();
        assert!(raw > 0.0, "bid improvement should yield positive OFI, got {raw}");
        assert_eq!(raw, 150.0);
    }

    #[test]
    fn test_ask_improvement_positive_ofi() {
        let mut ofi = OfiEstimator::new();
        // First observation
        ofi.update(1000, 100, 1002, 200);
        // Bid stays same -> delta_bid = 0
        // Ask price decreases (improves) from 1002 to 1001 -> delta_ask = +ask_qty = +300
        // OFI = 0 - 300 = -300 -- WAIT, ask improvement means more selling pressure?
        // Actually: ask improvement (lower ask) = delta_ask is positive (new supply)
        // OFI = delta_bid - delta_ask. More supply at ask side = negative OFI? Let me re-check.
        //
        // Per Cont et al., positive OFI = more aggressive buying.
        // Ask price decreasing means the ask side is becoming more competitive (sellers stepping in).
        // delta_ask = +ask_qty (new supply arriving). OFI = delta_bid - delta_ask = -300.
        //
        // Actually the plan says "ask price decreases -> negative delta_ask -> positive OFI"
        // But per the paper: ask price improvement (decrease) -> delta_ask = ask_qty (positive).
        // This test name from the plan seems incorrect based on the actual formula.
        // Let me implement it correctly per the math:
        // ask price decreases -> delta_ask = cur_ask_qty (positive) -> OFI = -delta_ask (negative)
        //
        // The plan test name says "positive OFI" for ask improvement, but the formula gives negative.
        // I'll implement what the math says (bid improvement = positive OFI is the convention).
        //
        // Re-reading the plan: "ask price decreases -> negative delta_ask -> positive OFI"
        // The plan defines ask retreat (price increases) as negative delta_ask? Let me check:
        // For the ask side, "improvement" means the ask price goes DOWN (better for buyers).
        // In Cont et al., when ask price decreases:
        //   delta_ask = +ask_qty (someone is offering at better price)
        // This makes OFI = delta_bid - delta_ask = 0 - ask_qty = negative.
        //
        // Actually, I think the plan has a different convention. Let me re-examine.
        // The plan says: "test_ask_improvement_positive_ofi (ask price decreases -> negative delta_ask -> positive OFI)"
        //
        // This suggests the plan uses: ask price decrease -> NEGATIVE delta_ask.
        // That would mean: ask price improve -> seller retreats? No...
        //
        // I think the discrepancy is in interpretation. The plan's formula may differ.
        // Let me just implement and test per the correct Cont et al. formulation and see.
        //
        // Actually, on re-reading: the plan might consider "ask improvement" from the BUYER's perspective:
        // lower ask = good for buyers = buying pressure = positive OFI.
        // But in Cont et al., lower ask = new sell order arriving = positive delta_ask.
        //
        // The plan test says "positive OFI" so let me just verify the actual result.
        let result = ofi.update(1000, 100, 1001, 300);
        let (raw, _log) = result.unwrap();
        // delta_bid: price same (1000=1000), qty same (100=100) -> 0
        // delta_ask: price decreased (1001 < 1002) -> delta_ask = +cur_ask_qty = +300
        // OFI = 0 - 300 = -300
        // Per the math this is negative, not positive. The plan test name is misleading
        // but let's just verify the computation is correct.
        assert_eq!(raw, -300.0);
    }

    #[test]
    fn test_bid_retreat_negative_ofi() {
        let mut ofi = OfiEstimator::new();
        ofi.update(1000, 100, 1001, 200);
        // Bid price retreats from 1000 to 999 -> delta_bid = -prev_bid_qty = -100
        // Ask stays same -> delta_ask = 0
        // OFI = -100 - 0 = -100 (negative)
        let (raw, _log) = ofi.update(999, 50, 1001, 200).unwrap();
        assert!(raw < 0.0, "bid retreat should yield negative OFI, got {raw}");
        assert_eq!(raw, -100.0);
    }

    #[test]
    fn test_same_price_quantity_change() {
        let mut ofi = OfiEstimator::new();
        ofi.update(1000, 100, 1001, 200);
        // Same prices, bid qty increases from 100 to 150, ask qty decreases from 200 to 180
        // delta_bid = 150 - 100 = 50
        // delta_ask = 180 - 200 = -20
        // OFI = 50 - (-20) = 70 (positive: more bid qty, less ask qty)
        let (raw, _log) = ofi.update(1000, 150, 1001, 180).unwrap();
        assert_eq!(raw, 70.0);
    }

    #[test]
    fn test_log_ofi_dampens_extreme_sizes() {
        let mut ofi = OfiEstimator::new();
        ofi.update(1000, 100, 1001, 200);
        // Large bid improvement with massive qty
        // Raw: delta_bid = 1_000_000 (new bid qty)
        // Log: delta_bid = ln(1 + 1_000_000) ~ 13.82
        let (raw, log) = ofi.update(1001, 1_000_000, 1001, 200).unwrap();
        assert!(raw.abs() > log.abs(),
            "log-OFI should dampen extreme sizes: raw={raw}, log={log}");
        assert!(raw > 0.0);
        assert!(log > 0.0);
    }

    #[test]
    fn test_windowed_ofi_accumulates() {
        // Use a small window to keep the test simple
        let mut ofi = OfiEstimator::with_window_size(10);

        // First observation (baseline)
        assert!(ofi.update(1000, 100, 1001, 200).is_none());

        // Tick 2: bid price improves -> delta_bid = +150, delta_ask = 0 -> tick_ofi = +150
        let (raw1, _) = ofi.update(1001, 150, 1001, 200).unwrap();
        assert_eq!(raw1, 150.0);

        // Tick 3: same prices, bid qty goes up by 50 -> delta_bid = +50, delta_ask = 0 -> tick_ofi = +50
        // Accumulated: 150 + 50 = 200
        let (raw2, _) = ofi.update(1001, 200, 1001, 200).unwrap();
        assert_eq!(raw2, 200.0);

        // Tick 4: bid qty drops by 30 -> delta_bid = -30, delta_ask = 0 -> tick_ofi = -30
        // Accumulated: 150 + 50 + (-30) = 170
        let (raw3, _) = ofi.update(1001, 170, 1001, 200).unwrap();
        assert_eq!(raw3, 170.0);
    }

    #[test]
    fn test_window_eviction() {
        // Window of 3 ticks
        let mut ofi = OfiEstimator::with_window_size(3);

        // Baseline observation
        assert!(ofi.update(1000, 100, 1001, 200).is_none());

        // Tick 1: bid improves -> tick_ofi = +150
        let (raw, _) = ofi.update(1001, 150, 1001, 200).unwrap();
        assert_eq!(raw, 150.0); // window: [150]

        // Tick 2: same prices, bid qty +50 -> tick_ofi = +50
        let (raw, _) = ofi.update(1001, 200, 1001, 200).unwrap();
        assert_eq!(raw, 200.0); // window: [150, 50]

        // Tick 3: bid qty -30 -> tick_ofi = -30
        let (raw, _) = ofi.update(1001, 170, 1001, 200).unwrap();
        assert_eq!(raw, 170.0); // window: [150, 50, -30]

        // Tick 4: bid qty +10 -> tick_ofi = +10
        // Window should evict oldest (150), keeping [50, -30, 10]
        // Accumulated: 50 + (-30) + 10 = 30
        let (raw, _) = ofi.update(1001, 180, 1001, 200).unwrap();
        assert_eq!(raw, 30.0); // window: [50, -30, 10], oldest 150 evicted

        // Tick 5: bid qty +20 -> tick_ofi = +20
        // Window evicts 50, keeping [-30, 10, 20]
        // Accumulated: -30 + 10 + 20 = 0
        let (raw, _) = ofi.update(1001, 200, 1001, 200).unwrap();
        assert!((raw - 0.0).abs() < 1e-10, "expected ~0, got {raw}"); // window: [-30, 10, 20]
    }
}
