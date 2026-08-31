use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

/// Generates collision-free order IDs in `{boot_epoch_ms}_{counter}` format.
///
/// The boot epoch is captured once at construction time. The counter increments
/// monotonically with each call. Combined, these guarantee uniqueness within
/// a single process lifetime.
///
/// IDs are designed to fit within 36 characters (Bybit's order ID limit).
/// A 13-digit epoch ms + underscore + up to 20-digit counter = 34 chars max.
pub struct OrderIdGenerator {
    boot_epoch_ms: u64,
    counter: AtomicU64,
}

impl OrderIdGenerator {
    /// Create a new generator, capturing the current time as the boot epoch.
    pub fn new() -> Self {
        let duration = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("system time before Unix epoch");
        OrderIdGenerator {
            boot_epoch_ms: duration.as_millis() as u64,
            counter: AtomicU64::new(0),
        }
    }

    /// Generate the next order ID as a String.
    /// Format: `"{boot_epoch_ms}_{counter}"`
    ///
    /// This allocates a String. For hot-path usage, prefer `next_raw()`.
    pub fn next_id(&self) -> String {
        let count = self.counter.fetch_add(1, Ordering::Relaxed);
        format!("{}_{}", self.boot_epoch_ms, count)
    }

    /// Get the next raw (boot_epoch_ms, counter) pair without String allocation.
    /// Suitable for hot-path usage where you want to defer formatting.
    #[inline]
    pub fn next_raw(&self) -> (u64, u64) {
        let count = self.counter.fetch_add(1, Ordering::Relaxed);
        (self.boot_epoch_ms, count)
    }
}

impl Default for OrderIdGenerator {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn test_order_id_format() {
        let id_gen = OrderIdGenerator::new();
        let id = id_gen.next_id();
        // Must match "{digits}_{digits}" pattern
        let parts: Vec<&str> = id.split('_').collect();
        assert_eq!(
            parts.len(),
            2,
            "ID must have exactly one underscore: {}",
            id
        );
        assert!(
            parts[0].chars().all(|c| c.is_ascii_digit()),
            "Prefix must be digits: {}",
            id
        );
        assert!(
            parts[1].chars().all(|c| c.is_ascii_digit()),
            "Suffix must be digits: {}",
            id
        );
        assert!(
            id.len() <= 36,
            "ID must fit in 36 chars, got {}: {}",
            id.len(),
            id
        );
    }

    #[test]
    fn test_order_id_monotonic() {
        let id_gen = OrderIdGenerator::new();
        let (_, counter1) = id_gen.next_raw();
        let (_, counter2) = id_gen.next_raw();
        assert!(
            counter2 > counter1,
            "Counter must be monotonically increasing"
        );
    }

    #[test]
    fn test_order_id_unique() {
        let id_gen = OrderIdGenerator::new();
        let ids: HashSet<String> = (0..1000).map(|_| id_gen.next_id()).collect();
        assert_eq!(ids.len(), 1000, "All 1000 IDs must be unique");
    }
}
