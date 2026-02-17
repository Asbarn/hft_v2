/// Adverse selection detector for market making.
///
/// After each fill, records the mid-price at fill time. After a configurable
/// look-ahead window (measured in book update ticks), measures how the mid-price
/// moved. If the price moved against the filled side (down after buying, up after
/// selling), the fill is classified as "toxic" (adversely selected).
///
/// The toxicity score is an EWMA over evaluated fills: 1.0 = every fill was
/// adversely selected, 0.0 = no fills were adversely selected.
///
/// Zero-allocation: uses a fixed-size array for pending fills, suitable for the
/// hot-path strategy thread.

/// Maximum number of fills that can be pending evaluation simultaneously.
const MAX_PENDING_FILLS: usize = 16;

/// How many book update ticks to wait before evaluating a fill.
/// At 100ms per tick, 50 ticks = 5 seconds look-ahead.
const LOOK_AHEAD_TICKS: u64 = 50;

/// EWMA decay factor for the toxicity score.
/// 0.9 means ~10 fills for a meaningful window.
const TOXICITY_LAMBDA: f64 = 0.9;

/// Minimum evaluated fills before returning a non-zero toxicity score.
const MIN_EVALUATED: u64 = 5;

/// A fill awaiting evaluation (stored inline, Copy for zero-allocation).
#[derive(Clone, Copy)]
struct PendingFill {
    /// 0 = Buy, 1 = Sell (matches HotPathEvent convention).
    side: u8,
    /// Mid-price in ticks at the time of fill.
    mid_at_fill: i64,
    /// Book update tick count when the fill was recorded.
    tick_at_fill: u64,
}

impl Default for PendingFill {
    fn default() -> Self {
        Self {
            side: 0,
            mid_at_fill: 0,
            tick_at_fill: 0,
        }
    }
}

/// Tracks flow toxicity from adverse selection on recent fills.
pub struct AdverseSelectionDetector {
    /// Ring of pending fills awaiting look-ahead evaluation.
    pending: [PendingFill; MAX_PENDING_FILLS],
    /// Number of valid entries in `pending` (acts as a stack).
    pending_count: usize,
    /// Book update counter (incremented on each BookUpdate).
    tick_count: u64,
    /// EWMA toxicity score in [0.0, 1.0].
    toxicity_ewma: f64,
    /// Total number of evaluated fills (for warmup gate).
    evaluated_count: u64,
}

impl AdverseSelectionDetector {
    /// Create a new detector with no history.
    pub fn new() -> Self {
        Self {
            pending: [PendingFill::default(); MAX_PENDING_FILLS],
            pending_count: 0,
            tick_count: 0,
            toxicity_ewma: 0.0,
            evaluated_count: 0,
        }
    }

    /// Record a new fill for future evaluation.
    ///
    /// `side`: 0 = Buy, 1 = Sell (matches HotPathEvent::fill_side).
    /// `mid_ticks`: current mid-price in ticks at the time of fill.
    pub fn on_fill(&mut self, side: u8, mid_ticks: i64) {
        if self.pending_count >= MAX_PENDING_FILLS {
            // Buffer full -- drop oldest by shifting left (rare path).
            for i in 0..MAX_PENDING_FILLS - 1 {
                self.pending[i] = self.pending[i + 1];
            }
            self.pending_count = MAX_PENDING_FILLS - 1;
        }
        self.pending[self.pending_count] = PendingFill {
            side,
            mid_at_fill: mid_ticks,
            tick_at_fill: self.tick_count,
        };
        self.pending_count += 1;
    }

    /// Called on each book update to evaluate matured fills and update toxicity.
    ///
    /// Returns the current toxicity score for convenience (same as `toxicity()`).
    pub fn on_book_update(&mut self, mid_ticks: i64) -> f64 {
        self.tick_count += 1;

        let mut i = 0;
        while i < self.pending_count {
            if self.tick_count.saturating_sub(self.pending[i].tick_at_fill) >= LOOK_AHEAD_TICKS {
                let fill = self.pending[i];
                let mid_delta = mid_ticks - fill.mid_at_fill;

                // Adverse if: bought and price fell, or sold and price rose.
                // Zero delta is not adverse.
                let is_adverse = if fill.side == 0 {
                    mid_delta < 0 // Buy: adverse if price dropped
                } else {
                    mid_delta > 0 // Sell: adverse if price rose
                };

                let observation = if is_adverse { 1.0 } else { 0.0 };
                if self.evaluated_count == 0 {
                    self.toxicity_ewma = observation;
                } else {
                    self.toxicity_ewma =
                        TOXICITY_LAMBDA * self.toxicity_ewma + (1.0 - TOXICITY_LAMBDA) * observation;
                }
                self.evaluated_count += 1;

                // Swap-remove from pending
                self.pending_count -= 1;
                if i < self.pending_count {
                    self.pending[i] = self.pending[self.pending_count];
                }
                // Don't increment i -- swapped element needs evaluation too
            } else {
                i += 1;
            }
        }

        self.toxicity()
    }

    /// Current toxicity score in [0.0, 1.0].
    ///
    /// Returns 0.0 until at least `MIN_EVALUATED` fills have been evaluated
    /// (insufficient data to make a meaningful estimate).
    #[inline]
    pub fn toxicity(&self) -> f64 {
        if self.evaluated_count < MIN_EVALUATED {
            0.0
        } else {
            self.toxicity_ewma
        }
    }

    /// Number of fills evaluated so far.
    #[inline]
    pub fn evaluated_count(&self) -> u64 {
        self.evaluated_count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_detector_zero_toxicity() {
        let det = AdverseSelectionDetector::new();
        assert_eq!(det.toxicity(), 0.0);
        assert_eq!(det.evaluated_count(), 0);
    }

    #[test]
    fn test_fill_not_evaluated_until_look_ahead() {
        let mut det = AdverseSelectionDetector::new();
        det.on_fill(0, 1000); // Buy at mid=1000

        // Process 49 book updates (one short of look-ahead)
        for _ in 0..49 {
            det.on_book_update(990); // Price dropped, but not yet evaluated
        }
        assert_eq!(det.evaluated_count(), 0);

        // 50th update triggers evaluation
        det.on_book_update(990);
        assert_eq!(det.evaluated_count(), 1);
    }

    #[test]
    fn test_all_adverse_fills() {
        let mut det = AdverseSelectionDetector::new();

        // Record 10 buys, each followed by a price drop
        for _ in 0..10u64 {
            det.on_fill(0, 1000); // Buy at mid=1000
            // Fast-forward look-ahead ticks with lower price
            for _ in 0..LOOK_AHEAD_TICKS {
                det.on_book_update(990); // Price dropped 10 ticks
            }
        }

        assert_eq!(det.evaluated_count(), 10);
        // All fills adverse -> toxicity should be close to 1.0
        assert!(
            det.toxicity() > 0.9,
            "Expected toxicity > 0.9 with all adverse fills, got {}",
            det.toxicity()
        );
    }

    #[test]
    fn test_no_adverse_fills() {
        let mut det = AdverseSelectionDetector::new();

        // Record 10 buys, each followed by a price increase
        for _ in 0..10u64 {
            det.on_fill(0, 1000); // Buy at mid=1000
            for _ in 0..LOOK_AHEAD_TICKS {
                det.on_book_update(1010); // Price rose 10 ticks
            }
        }

        assert_eq!(det.evaluated_count(), 10);
        // No adverse fills -> toxicity should be close to 0.0
        assert!(
            det.toxicity() < 0.1,
            "Expected toxicity < 0.1 with no adverse fills, got {}",
            det.toxicity()
        );
    }

    #[test]
    fn test_sell_adverse_selection() {
        let mut det = AdverseSelectionDetector::new();

        // Sell fills followed by price increase = adverse
        for _ in 0..10u64 {
            det.on_fill(1, 1000); // Sell at mid=1000
            for _ in 0..LOOK_AHEAD_TICKS {
                det.on_book_update(1010); // Price rose
            }
        }

        assert!(
            det.toxicity() > 0.9,
            "Sell adverse: expected toxicity > 0.9, got {}",
            det.toxicity()
        );
    }

    #[test]
    fn test_mixed_fills() {
        let mut det = AdverseSelectionDetector::new();

        // Alternate: adverse, non-adverse, adverse, non-adverse...
        for i in 0..10u64 {
            det.on_fill(0, 1000);
            let eval_price = if i % 2 == 0 { 990 } else { 1010 };
            for _ in 0..LOOK_AHEAD_TICKS {
                det.on_book_update(eval_price);
            }
        }

        // ~50% adverse -> toxicity should be around 0.5
        let tox = det.toxicity();
        assert!(
            tox > 0.3 && tox < 0.7,
            "Mixed fills: expected toxicity ~0.5, got {}",
            tox
        );
    }

    #[test]
    fn test_warmup_gate() {
        let mut det = AdverseSelectionDetector::new();

        // Only 3 fills (below MIN_EVALUATED=5)
        for _ in 0..3 {
            det.on_fill(0, 1000);
            for _ in 0..LOOK_AHEAD_TICKS {
                det.on_book_update(990); // Adverse
            }
        }

        assert_eq!(det.evaluated_count(), 3);
        assert_eq!(det.toxicity(), 0.0, "Below warmup threshold, toxicity should be 0.0");
    }

    #[test]
    fn test_pending_buffer_overflow() {
        let mut det = AdverseSelectionDetector::new();

        // Fill more than MAX_PENDING_FILLS without any book updates
        for i in 0..20 {
            det.on_fill(0, 1000 + i);
        }

        // Should not panic, pending_count should be capped
        assert!(det.pending_count <= MAX_PENDING_FILLS);

        // Process enough ticks to evaluate all
        for _ in 0..LOOK_AHEAD_TICKS + 1 {
            det.on_book_update(990);
        }

        // All should have been evaluated
        assert!(det.evaluated_count() > 0);
    }

    #[test]
    fn test_zero_mid_delta_not_adverse() {
        let mut det = AdverseSelectionDetector::new();

        // Fill where price doesn't move
        for _ in 0..10 {
            det.on_fill(0, 1000);
            for _ in 0..LOOK_AHEAD_TICKS {
                det.on_book_update(1000); // No movement
            }
        }

        // Zero delta is NOT adverse
        assert!(
            det.toxicity() < 0.1,
            "Zero delta should not be adverse, got {}",
            det.toxicity()
        );
    }
}
