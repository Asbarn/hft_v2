use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tokio_util::sync::CancellationToken;

/// Emergency shutdown switch for the trading engine.
///
/// Provides a thread-safe kill switch with three complementary mechanisms:
/// - `AtomicBool` for fast-path synchronous checks (nanosecond overhead)
/// - `Mutex<Option<String>>` to preserve the first trigger reason
/// - `CancellationToken` for async shutdown coordination via `tokio::select!`
///
/// Multiple components receive handles via `clone()` (all fields are `Arc`/`Clone`).
/// Any component can trigger the kill switch; the first reason wins.
#[derive(Clone)]
pub struct KillSwitch {
    /// Fast-path check: Acquire/Release ordering for cross-thread visibility.
    active: Arc<AtomicBool>,
    /// First trigger reason preserved. Mutex is only contended on trigger (rare path).
    reason: Arc<Mutex<Option<String>>>,
    /// Async shutdown coordination. Cancel propagates to all child tokens.
    cancel_token: CancellationToken,
}

impl Default for KillSwitch {
    fn default() -> Self {
        Self::new()
    }
}

impl KillSwitch {
    /// Create a new kill switch in the inactive state.
    pub fn new() -> Self {
        Self {
            active: Arc::new(AtomicBool::new(false)),
            reason: Arc::new(Mutex::new(None)),
            cancel_token: CancellationToken::new(),
        }
    }

    /// Clone a reference to this kill switch for another component.
    ///
    /// Uses a child token so cancellation propagates from parent to children.
    /// All cloned references share the same `active` flag and `reason`.
    pub fn clone_ref(&self) -> Self {
        Self {
            active: Arc::clone(&self.active),
            reason: Arc::clone(&self.reason),
            cancel_token: self.cancel_token.child_token(),
        }
    }

    /// Trigger the kill switch. Sets the active flag, records the reason (first wins),
    /// cancels the token, and logs at error level.
    ///
    /// Safe to call from any thread, multiple times. Only the first reason is preserved.
    pub fn trigger(&self, reason: &str) {
        self.active.store(true, Ordering::Release);

        // Record the first trigger reason
        if let Ok(mut guard) = self.reason.lock()
            && guard.is_none()
        {
            *guard = Some(reason.to_string());
        }

        // Cancel the token for async shutdown coordination
        self.cancel_token.cancel();

        tracing::error!("KILL SWITCH TRIGGERED: {}", reason);
    }

    /// Fast-path check: is the kill switch active?
    ///
    /// Uses `Acquire` ordering to ensure visibility of the reason write.
    /// This is called on every tick -- must be branch-free and lock-free.
    #[inline(always)]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    /// Get the reason for the first trigger, if any.
    pub fn reason(&self) -> Option<String> {
        self.reason.lock().ok().and_then(|guard| guard.clone())
    }

    /// Get a clone of the CancellationToken for use in `tokio::select!`.
    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel_token.clone()
    }

    /// Get a shared reference to the underlying AtomicBool flag.
    ///
    /// Used by the strategy std::thread to check the kill switch without
    /// requiring the full KillSwitch struct (which carries CancellationToken
    /// and Mutex that are unnecessary for the hot path).
    pub fn active_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_initial_state() {
        let ks = KillSwitch::new();
        assert!(!ks.is_active());
        assert!(ks.reason().is_none());
    }

    #[test]
    fn test_trigger_sets_active() {
        let ks = KillSwitch::new();
        ks.trigger("test reason");
        assert!(ks.is_active());
    }

    #[test]
    fn test_trigger_records_reason() {
        let ks = KillSwitch::new();
        ks.trigger("test");
        assert_eq!(ks.reason(), Some("test".to_string()));
    }

    #[test]
    fn test_first_reason_wins() {
        let ks = KillSwitch::new();
        ks.trigger("first");
        ks.trigger("second");
        assert_eq!(ks.reason(), Some("first".to_string()));
    }

    #[test]
    fn test_clone_ref_shares_state() {
        let original = KillSwitch::new();
        let cloned = original.clone_ref();

        // Trigger on original
        original.trigger("from original");

        // Clone sees the trigger
        assert!(cloned.is_active());
        assert_eq!(cloned.reason(), Some("from original".to_string()));
    }

    #[test]
    fn test_clone_ref_trigger_from_clone() {
        let original = KillSwitch::new();
        let cloned = original.clone_ref();

        // Trigger on clone
        cloned.trigger("from clone");

        // Original sees the trigger
        assert!(original.is_active());
        assert_eq!(original.reason(), Some("from clone".to_string()));
    }

    #[test]
    fn test_cancel_token_is_cancelled_on_trigger() {
        let ks = KillSwitch::new();
        let token = ks.cancel_token();
        assert!(!token.is_cancelled());

        ks.trigger("shutdown");
        assert!(token.is_cancelled());
    }
}
