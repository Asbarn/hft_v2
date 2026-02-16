use serde::Deserialize;

use crate::config::settings::MarginConfig;

/// Tiered margin response action based on account IM rate thresholds.
///
/// Evaluated on each strategy tick. Higher tiers override lower ones.
/// The engine uses this to progressively reduce risk exposure before
/// exchange-forced liquidation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MarginAction {
    /// IM rate below reduce_limits threshold -- normal operation.
    Normal,
    /// IM rate >= reduce_limits threshold -- halve effective position limits.
    ReduceLimits,
    /// IM rate >= cancel_unwind threshold -- cancel all quotes, begin unwinding.
    CancelAndUnwind,
    /// IM rate >= emergency_flatten threshold -- trigger kill switch immediately.
    EmergencyFlatten,
}

/// Wallet data from Bybit private WebSocket "wallet" topic.
///
/// Uses explicit `#[serde(rename)]` per field because `rename_all = "camelCase"`
/// mishandles consecutive uppercase letters in "IMRate" / "MMRate" (would produce
/// "accountImRate" instead of the correct "accountIMRate").
#[derive(Debug, Deserialize)]
pub struct WalletData {
    #[serde(rename = "accountIMRate")]
    pub account_im_rate: String,
    #[serde(rename = "accountMMRate")]
    pub account_mm_rate: String,
    #[serde(rename = "totalEquity")]
    pub total_equity: String,
    #[serde(rename = "totalWalletBalance")]
    pub total_wallet_balance: String,
}

/// Monitors account margin utilization and determines risk response tier.
///
/// Stores the latest IM/MM rates from Bybit wallet WebSocket updates.
/// The engine reads `action()` on each tick to determine whether to
/// reduce limits, cancel orders, or trigger emergency flatten.
///
/// Initial state is seeded via REST on startup (wallet WS has no snapshot
/// on subscribe -- only delta updates after trades/transfers).
pub struct MarginMonitor {
    /// Current account initial margin rate (0.0 to 1.0+).
    account_im_rate: f64,
    /// Current account maintenance margin rate (0.0 to 1.0+).
    account_mm_rate: f64,
    /// Total equity in account currency.
    total_equity: f64,
    /// Timestamp of last update (epoch milliseconds).
    last_update_ms: u64,
    /// IM rate threshold for ReduceLimits action.
    reduce_limits_threshold: f64,
    /// IM rate threshold for CancelAndUnwind action.
    cancel_unwind_threshold: f64,
    /// IM rate threshold for EmergencyFlatten action.
    emergency_flatten_threshold: f64,
    /// Factor to multiply base max_position by when in ReduceLimits mode (e.g., 0.5 = halve).
    limit_reduction_factor: f64,
}

impl MarginMonitor {
    /// Create a new MarginMonitor with configured thresholds.
    ///
    /// Starts with zero rates (safe default -- Normal action until first update).
    pub fn new(config: &MarginConfig) -> Self {
        Self {
            account_im_rate: 0.0,
            account_mm_rate: 0.0,
            total_equity: 0.0,
            last_update_ms: 0,
            reduce_limits_threshold: config.reduce_limits_im_rate,
            cancel_unwind_threshold: config.cancel_unwind_im_rate,
            emergency_flatten_threshold: config.emergency_flatten_im_rate,
            limit_reduction_factor: config.limit_reduction_factor,
        }
    }

    /// Update margin state from a Bybit wallet WebSocket message.
    ///
    /// Parses string fields to f64. Invalid strings default to 0.0 (defensive).
    pub fn update(&mut self, data: &WalletData) {
        self.account_im_rate = data.account_im_rate.parse::<f64>().unwrap_or(0.0);
        self.account_mm_rate = data.account_mm_rate.parse::<f64>().unwrap_or(0.0);
        self.total_equity = data.total_equity.parse::<f64>().unwrap_or(0.0);
        self.last_update_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
    }

    /// Update margin rates from raw f64 values (from HotPathEvent on strategy thread).
    ///
    /// Used when the strategy thread receives WalletUpdate events through the SPSC
    /// ring buffer. The values are already parsed to f64 by the I/O thread.
    pub fn update_rates(&mut self, im_rate: f64, mm_rate: f64) {
        self.account_im_rate = im_rate;
        self.account_mm_rate = mm_rate;
        self.last_update_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
    }

    /// Seed margin state from REST API response on startup.
    ///
    /// Used because the wallet WS topic only sends deltas after subscribe --
    /// there is no initial snapshot on connection.
    pub fn update_from_rest(&mut self, im_rate: f64, mm_rate: f64, equity: f64) {
        self.account_im_rate = im_rate;
        self.account_mm_rate = mm_rate;
        self.total_equity = equity;
        self.last_update_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
    }

    /// Evaluate the current margin action tier based on IM rate.
    ///
    /// Checks thresholds in descending order (most severe first):
    /// emergency_flatten > cancel_unwind > reduce_limits > normal.
    pub fn action(&self) -> MarginAction {
        if self.account_im_rate >= self.emergency_flatten_threshold {
            MarginAction::EmergencyFlatten
        } else if self.account_im_rate >= self.cancel_unwind_threshold {
            MarginAction::CancelAndUnwind
        } else if self.account_im_rate >= self.reduce_limits_threshold {
            MarginAction::ReduceLimits
        } else {
            MarginAction::Normal
        }
    }

    /// Check if margin data is stale (no update within max_age_ms).
    pub fn is_stale(&self, now_ms: u64, max_age_ms: u64) -> bool {
        if self.last_update_ms == 0 {
            return true; // Never updated
        }
        now_ms.saturating_sub(self.last_update_ms) > max_age_ms
    }

    /// Get the current account IM rate for stats display.
    pub fn account_im_rate(&self) -> f64 {
        self.account_im_rate
    }

    /// Get the current account MM rate for stats display.
    pub fn account_mm_rate(&self) -> f64 {
        self.account_mm_rate
    }

    /// Compute effective max position based on current margin action.
    ///
    /// - Normal: returns base_max unchanged
    /// - ReduceLimits: returns base_max * limit_reduction_factor
    /// - CancelAndUnwind / EmergencyFlatten: returns 0 (no new positions)
    pub fn effective_max_position(&self, base_max: i64) -> i64 {
        match self.action() {
            MarginAction::Normal => base_max,
            MarginAction::ReduceLimits => {
                (base_max as f64 * self.limit_reduction_factor) as i64
            }
            MarginAction::CancelAndUnwind | MarginAction::EmergencyFlatten => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_margin_config() -> MarginConfig {
        MarginConfig {
            reduce_limits_im_rate: 0.70,
            cancel_unwind_im_rate: 0.85,
            emergency_flatten_im_rate: 0.95,
            limit_reduction_factor: 0.5,
        }
    }

    #[test]
    fn test_margin_action_normal() {
        let config = test_margin_config();
        let mut monitor = MarginMonitor::new(&config);
        monitor.account_im_rate = 0.5;
        assert_eq!(monitor.action(), MarginAction::Normal);
    }

    #[test]
    fn test_margin_action_reduce_limits() {
        let config = test_margin_config();
        let mut monitor = MarginMonitor::new(&config);
        monitor.account_im_rate = 0.72;
        assert_eq!(monitor.action(), MarginAction::ReduceLimits);
    }

    #[test]
    fn test_margin_action_cancel_unwind() {
        let config = test_margin_config();
        let mut monitor = MarginMonitor::new(&config);
        monitor.account_im_rate = 0.87;
        assert_eq!(monitor.action(), MarginAction::CancelAndUnwind);
    }

    #[test]
    fn test_margin_action_emergency() {
        let config = test_margin_config();
        let mut monitor = MarginMonitor::new(&config);
        monitor.account_im_rate = 0.96;
        assert_eq!(monitor.action(), MarginAction::EmergencyFlatten);
    }

    #[test]
    fn test_margin_action_at_exact_thresholds() {
        let config = test_margin_config();
        let mut monitor = MarginMonitor::new(&config);

        // Exactly at reduce_limits threshold
        monitor.account_im_rate = 0.70;
        assert_eq!(monitor.action(), MarginAction::ReduceLimits);

        // Exactly at cancel_unwind threshold
        monitor.account_im_rate = 0.85;
        assert_eq!(monitor.action(), MarginAction::CancelAndUnwind);

        // Exactly at emergency threshold
        monitor.account_im_rate = 0.95;
        assert_eq!(monitor.action(), MarginAction::EmergencyFlatten);
    }

    #[test]
    fn test_wallet_data_deserialization() {
        let json = r#"{
            "accountIMRate": "0.1234",
            "accountMMRate": "0.0567",
            "totalEquity": "50000.50",
            "totalWalletBalance": "48000.00"
        }"#;

        let data: WalletData = serde_json::from_str(json).unwrap();
        assert_eq!(data.account_im_rate, "0.1234");
        assert_eq!(data.account_mm_rate, "0.0567");
        assert_eq!(data.total_equity, "50000.50");
        assert_eq!(data.total_wallet_balance, "48000.00");
    }

    #[test]
    fn test_wallet_data_deserialization_real_bybit() {
        // Real Bybit wallet topic sample with additional fields (serde ignores extras)
        let json = r#"{
            "accountIMRate": "0.016328",
            "accountMMRate": "0.003000",
            "totalEquity": "10013.00234",
            "totalWalletBalance": "10000.00000",
            "totalMarginBalance": "10013.00234",
            "totalAvailableBalance": "9849.55555",
            "totalPerpUPL": "13.00234",
            "totalInitialMargin": "163.44679",
            "totalMaintenanceMargin": "30.03901",
            "coin": [],
            "accountLTV": ""
        }"#;

        let data: WalletData = serde_json::from_str(json).unwrap();
        assert_eq!(data.account_im_rate, "0.016328");
        assert_eq!(data.account_mm_rate, "0.003000");
        assert_eq!(data.total_equity, "10013.00234");
        assert_eq!(data.total_wallet_balance, "10000.00000");
    }

    #[test]
    fn test_effective_max_position() {
        let config = test_margin_config();
        let mut monitor = MarginMonitor::new(&config);

        // Normal: full position
        monitor.account_im_rate = 0.5;
        assert_eq!(monitor.effective_max_position(100), 100);

        // ReduceLimits: halved (0.5 factor)
        monitor.account_im_rate = 0.72;
        assert_eq!(monitor.effective_max_position(100), 50);

        // CancelAndUnwind: zero
        monitor.account_im_rate = 0.87;
        assert_eq!(monitor.effective_max_position(100), 0);

        // EmergencyFlatten: zero
        monitor.account_im_rate = 0.96;
        assert_eq!(monitor.effective_max_position(100), 0);
    }

    #[test]
    fn test_effective_max_position_odd_base() {
        let config = test_margin_config();
        let mut monitor = MarginMonitor::new(&config);
        monitor.account_im_rate = 0.72; // ReduceLimits
        // 7 * 0.5 = 3.5 -> truncated to 3
        assert_eq!(monitor.effective_max_position(7), 3);
    }

    #[test]
    fn test_update_from_wallet_data() {
        let config = test_margin_config();
        let mut monitor = MarginMonitor::new(&config);

        assert_eq!(monitor.account_im_rate(), 0.0);
        assert_eq!(monitor.account_mm_rate(), 0.0);

        let data = WalletData {
            account_im_rate: "0.75".to_string(),
            account_mm_rate: "0.03".to_string(),
            total_equity: "50000.0".to_string(),
            total_wallet_balance: "48000.0".to_string(),
        };
        monitor.update(&data);

        assert!((monitor.account_im_rate() - 0.75).abs() < f64::EPSILON);
        assert!((monitor.account_mm_rate() - 0.03).abs() < f64::EPSILON);
        assert!(monitor.last_update_ms > 0);
    }

    #[test]
    fn test_update_from_rest() {
        let config = test_margin_config();
        let mut monitor = MarginMonitor::new(&config);

        monitor.update_from_rest(0.5, 0.02, 100000.0);

        assert!((monitor.account_im_rate() - 0.5).abs() < f64::EPSILON);
        assert!((monitor.account_mm_rate() - 0.02).abs() < f64::EPSILON);
        assert!(monitor.last_update_ms > 0);
    }

    #[test]
    fn test_is_stale() {
        let config = test_margin_config();
        let mut monitor = MarginMonitor::new(&config);

        // Never updated -> stale
        assert!(monitor.is_stale(1000000, 5000));

        // Update, then check immediately -> not stale
        monitor.update_from_rest(0.1, 0.01, 50000.0);
        let now = monitor.last_update_ms;
        assert!(!monitor.is_stale(now, 5000));
        assert!(!monitor.is_stale(now + 4999, 5000));

        // After max_age -> stale
        assert!(monitor.is_stale(now + 5001, 5000));
    }

    #[test]
    fn test_initial_state_is_normal() {
        let config = test_margin_config();
        let monitor = MarginMonitor::new(&config);
        // Zero IM rate -> Normal (safe default)
        assert_eq!(monitor.action(), MarginAction::Normal);
        assert_eq!(monitor.account_im_rate(), 0.0);
        assert_eq!(monitor.account_mm_rate(), 0.0);
    }

    #[test]
    fn test_update_with_invalid_strings() {
        let config = test_margin_config();
        let mut monitor = MarginMonitor::new(&config);

        let data = WalletData {
            account_im_rate: "not_a_number".to_string(),
            account_mm_rate: "".to_string(),
            total_equity: "abc".to_string(),
            total_wallet_balance: "".to_string(),
        };
        monitor.update(&data);

        // Invalid strings default to 0.0
        assert_eq!(monitor.account_im_rate(), 0.0);
        assert_eq!(monitor.account_mm_rate(), 0.0);
        assert_eq!(monitor.action(), MarginAction::Normal);
    }
}
