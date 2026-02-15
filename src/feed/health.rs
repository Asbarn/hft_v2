use std::time::{Duration, Instant};

/// Monitors the health of the WebSocket feed by tracking when the last
/// orderbook update was received. Reports stale data when no update arrives
/// within the configured threshold.
pub struct FeedHealthMonitor {
    last_update: Instant,
    stale_threshold: Duration,
    warned: bool,
}

impl FeedHealthMonitor {
    /// Create a new monitor with the given stale threshold in seconds.
    pub fn new(stale_threshold_secs: u64) -> Self {
        Self {
            last_update: Instant::now(),
            stale_threshold: Duration::from_secs(stale_threshold_secs),
            warned: false,
        }
    }

    /// Record that an orderbook update was received. Call on every message.
    /// Resets the stale warning flag.
    pub fn record_update(&mut self) {
        self.last_update = Instant::now();
        self.warned = false;
    }

    /// Check if feed data is stale (no update within threshold).
    /// Returns true if stale. Logs a warning on the first detection (not repeated).
    pub fn check_stale(&mut self) -> bool {
        let elapsed = self.last_update.elapsed();
        if elapsed > self.stale_threshold {
            if !self.warned {
                tracing::warn!(
                    elapsed_secs = elapsed.as_secs_f64(),
                    threshold_secs = self.stale_threshold.as_secs_f64(),
                    "Feed data is stale - no orderbook update received"
                );
                self.warned = true;
            }
            true
        } else {
            false
        }
    }

    /// Returns the duration since the last update.
    pub fn elapsed_since_update(&self) -> Duration {
        self.last_update.elapsed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn test_not_stale_immediately() {
        let mut monitor = FeedHealthMonitor::new(5);
        // A fresh monitor should not be stale
        assert!(!monitor.check_stale());
    }

    #[test]
    fn test_stale_after_threshold() {
        // Use a very short threshold (1ms) for testing
        let mut monitor = FeedHealthMonitor::new(0);
        // Override threshold to 1ms for testability
        monitor.stale_threshold = Duration::from_millis(1);

        // Wait slightly longer than threshold
        thread::sleep(Duration::from_millis(5));

        // Should now report stale
        assert!(monitor.check_stale());
    }

    #[test]
    fn test_record_update_resets_stale() {
        let mut monitor = FeedHealthMonitor::new(0);
        monitor.stale_threshold = Duration::from_millis(1);

        // Wait to become stale
        thread::sleep(Duration::from_millis(5));
        assert!(monitor.check_stale());

        // Record update should reset
        monitor.record_update();
        assert!(!monitor.check_stale());
    }

    #[test]
    fn test_warned_flag_prevents_repeated_warnings() {
        let mut monitor = FeedHealthMonitor::new(0);
        monitor.stale_threshold = Duration::from_millis(1);
        thread::sleep(Duration::from_millis(5));

        // First check sets warned=true
        assert!(monitor.check_stale());
        assert!(monitor.warned);

        // Second check still returns true but warned stays true (no re-log)
        assert!(monitor.check_stale());
        assert!(monitor.warned);

        // After record_update, warned is reset
        monitor.record_update();
        assert!(!monitor.warned);
    }
}
