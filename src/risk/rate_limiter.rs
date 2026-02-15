use crate::core::types::Timestamp;

/// Sliding-window rate limiter using a circular buffer of timestamps.
///
/// Tracks request timestamps within a rolling window and rejects requests
/// that would exceed the configured maximum. Uses an 80% safety margin
/// by default to avoid hitting exchange rate limits.
pub struct RateLimiter {
    window_ms: u64,
    max_requests: usize,
    timestamps: Vec<u64>,
    head: usize,
    count: usize,
}

impl RateLimiter {
    /// Create a new rate limiter with 1-second window.
    ///
    /// `max_requests_per_sec` is the exchange limit. An 80% safety margin is applied,
    /// so if max is 10, only 8 requests per second are allowed.
    pub fn new(max_requests_per_sec: usize) -> Self {
        // Apply 80% safety margin
        let effective_max = (max_requests_per_sec * 4) / 5;
        let effective_max = effective_max.max(1); // At least 1
        Self {
            window_ms: 1000,
            max_requests: effective_max,
            timestamps: vec![0u64; effective_max],
            head: 0,
            count: 0,
        }
    }

    /// Create a rate limiter with custom window for testing.
    #[cfg(test)]
    pub fn with_window(max_requests: usize, window_ms: u64) -> Self {
        Self {
            window_ms,
            max_requests,
            timestamps: vec![0u64; max_requests],
            head: 0,
            count: 0,
        }
    }

    /// Try to acquire a request slot. Returns true if the request can proceed.
    ///
    /// Purges expired timestamps and checks if there is capacity for a new request.
    pub fn try_acquire(&mut self) -> bool {
        self.try_acquire_at(Timestamp::now().as_millis())
    }

    /// Try to acquire at a specific timestamp (for testing).
    pub fn try_acquire_at(&mut self, now_ms: u64) -> bool {
        let cutoff = now_ms.saturating_sub(self.window_ms);

        // Purge timestamps older than the window (strictly older, not at boundary)
        while self.count > 0 && self.timestamps[self.oldest_index()] < cutoff {
            self.head = (self.head + 1) % self.max_requests;
            self.count -= 1;
        }

        if self.count < self.max_requests {
            // Record this request
            let insert_idx = (self.head + self.count) % self.max_requests;
            self.timestamps[insert_idx] = now_ms;
            self.count += 1;
            true
        } else {
            false
        }
    }

    /// How many requests remain in the current window.
    pub fn remaining(&self) -> usize {
        self.max_requests.saturating_sub(self.count)
    }

    /// The effective max requests (after safety margin).
    pub fn effective_limit(&self) -> usize {
        self.max_requests
    }

    /// Index of the oldest timestamp in the circular buffer.
    fn oldest_index(&self) -> usize {
        self.head
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_allows_requests_up_to_limit() {
        let mut limiter = RateLimiter::with_window(3, 1000);
        let now = 10000u64;

        assert!(limiter.try_acquire_at(now));
        assert!(limiter.try_acquire_at(now + 1));
        assert!(limiter.try_acquire_at(now + 2));
        assert_eq!(limiter.remaining(), 0);
    }

    #[test]
    fn test_rejects_at_limit() {
        let mut limiter = RateLimiter::with_window(3, 1000);
        let now = 10000u64;

        assert!(limiter.try_acquire_at(now));
        assert!(limiter.try_acquire_at(now + 1));
        assert!(limiter.try_acquire_at(now + 2));
        // Fourth request should be rejected
        assert!(!limiter.try_acquire_at(now + 3));
        assert_eq!(limiter.remaining(), 0);
    }

    #[test]
    fn test_allows_after_window_passes() {
        let mut limiter = RateLimiter::with_window(3, 1000);
        let now = 10000u64;

        // Fill up
        assert!(limiter.try_acquire_at(now));
        assert!(limiter.try_acquire_at(now + 100));
        assert!(limiter.try_acquire_at(now + 200));
        assert!(!limiter.try_acquire_at(now + 300));

        // After window passes (1001ms after first request), the first should expire
        assert!(limiter.try_acquire_at(now + 1001));
        assert_eq!(limiter.remaining(), 0);
    }

    #[test]
    fn test_sliding_window_gradual_expiry() {
        let mut limiter = RateLimiter::with_window(2, 100);

        // t=0: request 1
        assert!(limiter.try_acquire_at(0));
        // t=50: request 2
        assert!(limiter.try_acquire_at(50));
        // t=60: rejected (both still in window)
        assert!(!limiter.try_acquire_at(60));

        // t=101: request 1 (t=0) expired, request 2 (t=50) still active
        assert!(limiter.try_acquire_at(101));
        // Now at limit again
        assert!(!limiter.try_acquire_at(120));

        // t=151: request 2 (t=50) expired
        assert!(limiter.try_acquire_at(151));
    }

    #[test]
    fn test_safety_margin_applied() {
        // Exchange limit = 10, safety margin = 80% => effective = 8
        let limiter = RateLimiter::new(10);
        assert_eq!(limiter.effective_limit(), 8);
    }

    #[test]
    fn test_safety_margin_minimum_one() {
        // Exchange limit = 1, 80% = 0.8, rounded down to 0, but clamped to 1
        let limiter = RateLimiter::new(1);
        assert_eq!(limiter.effective_limit(), 1);
    }

    #[test]
    fn test_remaining_count() {
        let mut limiter = RateLimiter::with_window(5, 1000);
        assert_eq!(limiter.remaining(), 5);

        limiter.try_acquire_at(1000);
        assert_eq!(limiter.remaining(), 4);

        limiter.try_acquire_at(1001);
        limiter.try_acquire_at(1002);
        assert_eq!(limiter.remaining(), 2);
    }
}
