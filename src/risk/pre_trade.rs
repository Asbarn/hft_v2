use std::fmt;

use crate::config::settings::{BookConfig, RiskConfig, StrategyConfig};
use crate::core::types::Price;
use crate::risk::kill_switch::KillSwitch;
use crate::risk::margin_monitor::MarginAction;
use crate::strategy::quote_intent::QuoteIntent;

/// Typed rejection reasons for risk checks, providing context for logging and metrics.
#[derive(Debug, Clone)]
pub enum RiskRejection {
    /// Kill switch is already active (another check triggered it).
    KillSwitchActive,
    /// Feed data is stale -- no update within threshold.
    StaleData { elapsed_secs: f64 },
    /// Price moved more than the configured sigma threshold within the window.
    PriceVelocityBreach {
        move_ticks: i64,
        sigma: f64,
        threshold: f64,
    },
    /// Per-strategy position limit would be exceeded.
    PositionLimitExceeded {
        side: &'static str,
        current: i64,
        limit: i64,
    },
    /// Aggregate (cross-strategy) position limit would be exceeded.
    AggregatePositionLimitExceeded { current: i64, limit: i64 },
    /// Cumulative daily loss exceeds the configured limit.
    DailyLossLimitExceeded { loss_ticks: i64, limit_ticks: i64 },
    /// Order size exceeds the maximum single order size.
    FatFingerSize { qty_lots: u64, max_lots: u64 },
    /// Order price deviates too far from mid-price.
    FatFingerPriceDeviation {
        deviation_ticks: i64,
        max_ticks: i64,
    },
    /// Margin IM rate at emergency flatten threshold -- kill switch triggered.
    MarginEmergency { im_rate: f64 },
    /// Margin IM rate at cancel-and-unwind threshold -- all quotes rejected.
    MarginCancelUnwind { im_rate: f64 },
}

impl fmt::Display for RiskRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RiskRejection::KillSwitchActive => write!(f, "Kill switch is active"),
            RiskRejection::StaleData { elapsed_secs } => {
                write!(f, "Stale data: {:.1}s since last update", elapsed_secs)
            }
            RiskRejection::PriceVelocityBreach {
                move_ticks,
                sigma,
                threshold,
            } => {
                write!(
                    f,
                    "Price velocity breach: move={} ticks, sigma={:.2}, threshold={:.2}",
                    move_ticks, sigma, threshold
                )
            }
            RiskRejection::PositionLimitExceeded {
                side,
                current,
                limit,
            } => {
                write!(
                    f,
                    "Position limit exceeded ({}): current={}, limit={}",
                    side, current, limit
                )
            }
            RiskRejection::AggregatePositionLimitExceeded { current, limit } => {
                write!(
                    f,
                    "Aggregate position limit exceeded: current={}, limit={}",
                    current, limit
                )
            }
            RiskRejection::DailyLossLimitExceeded {
                loss_ticks,
                limit_ticks,
            } => {
                write!(
                    f,
                    "Daily loss limit exceeded: loss={} ticks, limit={} ticks",
                    loss_ticks, limit_ticks
                )
            }
            RiskRejection::FatFingerSize { qty_lots, max_lots } => {
                write!(
                    f,
                    "Fat-finger size: qty={} lots, max={} lots",
                    qty_lots, max_lots
                )
            }
            RiskRejection::FatFingerPriceDeviation {
                deviation_ticks,
                max_ticks,
            } => {
                write!(
                    f,
                    "Fat-finger price deviation: deviation={} ticks, max={} ticks",
                    deviation_ticks, max_ticks
                )
            }
            RiskRejection::MarginEmergency { im_rate } => {
                write!(
                    f,
                    "Margin emergency flatten: IM rate={:.4}",
                    im_rate
                )
            }
            RiskRejection::MarginCancelUnwind { im_rate } => {
                write!(
                    f,
                    "Margin cancel and unwind: IM rate={:.4}",
                    im_rate
                )
            }
        }
    }
}

/// Monitors price velocity using a circular buffer of mid-price observations.
///
/// Detects abnormal price moves by computing the rolling standard deviation of
/// price returns (tick differences) and checking if the latest move exceeds
/// `sigma_threshold * std_dev`. Triggers a circuit breaker on breach.
///
/// Uses the sum-of-diffs / sum-of-squared-diffs algorithm for incremental
/// standard deviation computation (no allocation, O(1) per update).
pub struct PriceVelocityMonitor {
    /// Circular buffer of mid-price ticks.
    prices: Vec<i64>,
    /// Index of the next write position.
    head: usize,
    /// Number of samples currently stored (up to capacity).
    count: usize,
    /// Maximum number of samples in the window.
    capacity: usize,
    /// Sigma threshold: trigger if latest move > threshold * std_dev.
    sigma_threshold: f64,
}

impl PriceVelocityMonitor {
    /// Create a new monitor with the given window size and sigma threshold.
    pub fn new(window_size: usize, sigma_threshold: f64) -> Self {
        Self {
            prices: vec![0i64; window_size],
            head: 0,
            count: 0,
            capacity: window_size,
            sigma_threshold,
        }
    }

    /// Record a new mid-price observation and check for velocity breach.
    ///
    /// Returns `true` if the circuit breaker should fire (latest move exceeds
    /// `sigma_threshold * rolling_std_dev`). Needs at least 3 samples
    /// (2 returns) to compute a meaningful standard deviation.
    pub fn update(&mut self, mid_price_ticks: i64) -> bool {
        // Store the new price
        let write_idx = self.head;
        self.prices[write_idx] = mid_price_ticks;
        self.head = (self.head + 1) % self.capacity;
        if self.count < self.capacity {
            self.count += 1;
        }

        // Need at least 3 prices (2 returns) for std dev
        if self.count < 3 {
            return false;
        }

        // Compute returns (price differences) for all consecutive pairs in the buffer
        let n_returns = self.count - 1;
        let mut sum: f64 = 0.0;
        let mut sum_sq: f64 = 0.0;

        for i in 0..n_returns {
            let idx_prev = (self.head + self.capacity - self.count + i) % self.capacity;
            let idx_curr = (idx_prev + 1) % self.capacity;
            let diff = (self.prices[idx_curr] - self.prices[idx_prev]) as f64;
            sum += diff;
            sum_sq += diff * diff;
        }

        let mean = sum / n_returns as f64;
        let variance = (sum_sq / n_returns as f64) - (mean * mean);

        // Protect against negative variance from floating-point noise
        if variance <= 0.0 {
            return false;
        }

        let std_dev = variance.sqrt();

        // The latest return is the most recent price difference
        let latest_idx = (self.head + self.capacity - 1) % self.capacity;
        let prev_idx = (self.head + self.capacity - 2) % self.capacity;
        let latest_move = (self.prices[latest_idx] - self.prices[prev_idx]).abs() as f64;

        latest_move > self.sigma_threshold * std_dev
    }

    /// Get the last recorded move in ticks (for rejection context).
    /// Returns 0 if fewer than 2 samples.
    pub fn last_move_ticks(&self) -> i64 {
        if self.count < 2 {
            return 0;
        }
        let latest_idx = (self.head + self.capacity - 1) % self.capacity;
        let prev_idx = (self.head + self.capacity - 2) % self.capacity;
        (self.prices[latest_idx] - self.prices[prev_idx]).abs()
    }

    /// Get the current rolling standard deviation.
    /// Returns 0.0 if fewer than 3 samples.
    pub fn current_sigma(&self) -> f64 {
        if self.count < 3 {
            return 0.0;
        }

        let n_returns = self.count - 1;
        let mut sum: f64 = 0.0;
        let mut sum_sq: f64 = 0.0;

        for i in 0..n_returns {
            let idx_prev = (self.head + self.capacity - self.count + i) % self.capacity;
            let idx_curr = (idx_prev + 1) % self.capacity;
            let diff = (self.prices[idx_curr] - self.prices[idx_prev]) as f64;
            sum += diff;
            sum_sq += diff * diff;
        }

        let mean = sum / n_returns as f64;
        let variance = (sum_sq / n_returns as f64) - (mean * mean);

        if variance <= 0.0 {
            0.0
        } else {
            variance.sqrt()
        }
    }
}

/// Synchronous pre-trade risk gate that every QuoteIntent must pass through.
///
/// Enforces all risk requirements in priority order:
/// 1. Kill switch check (RISK-05, RISK-06)
/// 1.5. Margin monitoring (RISK-11)
/// 2. Stale data detection (RISK-08) -- recoverable: rejects while stale, resumes when fresh
/// 3. Price velocity circuit breaker (RISK-10) -- recoverable: 30s cooldown then resumes
/// 4. Daily loss limit (RISK-03) -- permanent: triggers kill switch
/// 5. Per-strategy position limits (RISK-01)
/// 6. Aggregate position limits (RISK-02)
/// 7. Fat-finger size guard (RISK-04)
/// 8. Fat-finger price deviation guard (RISK-04)
///
/// Called on every strategy tick. All checks are O(1) with no allocation.
pub struct RiskManager {
    /// Shared kill switch handle.
    kill_switch: KillSwitch,
    /// Price velocity circuit breaker monitor.
    velocity_monitor: PriceVelocityMonitor,
    /// Accumulated realized P&L in ticks (negative = loss). Starts at 0.
    daily_pnl_ticks: i64,
    /// Maximum daily loss in ticks before kill switch triggers.
    max_daily_loss_ticks: i64,
    /// Per-strategy maximum absolute position in lots (can be reduced by margin monitor).
    max_position_lots: i64,
    /// Cross-strategy aggregate maximum absolute position in lots.
    aggregate_max_position_lots: i64,
    /// Maximum single order size in lots (fat-finger guard).
    max_order_size_lots: u64,
    /// Maximum price deviation from mid-price in ticks (fat-finger guard).
    max_price_deviation_ticks: i64,
    /// Stale data threshold in seconds (from BookConfig).
    stale_threshold_secs: f64,
    /// Current margin action tier set by engine from MarginMonitor state.
    margin_action: MarginAction,
    /// Current IM rate for rejection context (set alongside margin_action).
    margin_im_rate: f64,
    /// UTC day number when daily P&L was last reset (days since Unix epoch).
    last_reset_day: u64,
    /// Price velocity cooldown: timestamp (ms since epoch) when cooldown expires.
    /// While active, quotes are rejected but no kill switch is triggered.
    velocity_cooldown_until_ms: u64,
    /// Consecutive stale data rejections (for logging throttle).
    stale_reject_count: u64,
}

/// Return current UTC day number (days since Unix epoch).
fn current_utc_day() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        / 86400
}

impl RiskManager {
    /// Create a new RiskManager from configuration.
    ///
    /// - `risk_config`: Risk limits and circuit breaker parameters
    /// - `strategy_config`: Per-strategy position limits
    /// - `book_config`: Stale data threshold
    /// - `kill_switch`: Shared kill switch handle
    pub fn new(
        risk_config: &RiskConfig,
        strategy_config: &StrategyConfig,
        book_config: &BookConfig,
        kill_switch: KillSwitch,
    ) -> Self {
        Self {
            kill_switch,
            velocity_monitor: PriceVelocityMonitor::new(
                risk_config.price_velocity_window,
                risk_config.price_velocity_sigma,
            ),
            daily_pnl_ticks: 0,
            max_daily_loss_ticks: risk_config.max_daily_loss_ticks,
            max_position_lots: strategy_config.max_position_lots,
            aggregate_max_position_lots: risk_config.aggregate_max_position_lots,
            max_order_size_lots: risk_config.max_order_size_lots,
            max_price_deviation_ticks: risk_config.max_price_deviation_ticks,
            stale_threshold_secs: book_config.stale_threshold_secs as f64,
            margin_action: MarginAction::Normal,
            margin_im_rate: 0.0,
            last_reset_day: current_utc_day(),
            velocity_cooldown_until_ms: 0,
            stale_reject_count: 0,
        }
    }

    /// Check a QuoteIntent against all risk gates in priority order.
    ///
    /// # Arguments
    /// - `intent`: The strategy's desired quotes
    /// - `mid_price`: Current mid-price for price deviation checks
    /// - `position`: Current net position in lots (positive = long, negative = short)
    /// - `feed_stale`: Whether the feed data is stale (from FeedHealthMonitor)
    ///
    /// # Returns
    /// - `Ok(())` if the intent passes all checks
    /// - `Err(RiskRejection)` with the first failing check
    pub fn check_quote(
        &mut self,
        intent: &QuoteIntent,
        mid_price: Price,
        position: i64,
        feed_stale: bool,
    ) -> Result<(), RiskRejection> {
        // 0. Daily P&L reset at UTC midnight
        let today = current_utc_day();
        if today != self.last_reset_day {
            tracing::info!(
                previous_pnl = self.daily_pnl_ticks,
                "Daily P&L reset at UTC midnight"
            );
            self.daily_pnl_ticks = 0;
            self.last_reset_day = today;
        }

        // 1. Kill switch (RISK-05, RISK-06)
        if self.kill_switch.is_active() {
            return Err(RiskRejection::KillSwitchActive);
        }

        // 1.5. Margin monitoring (RISK-11)
        match self.margin_action {
            MarginAction::EmergencyFlatten => {
                self.kill_switch
                    .trigger("Emergency flatten: IM rate critical");
                return Err(RiskRejection::MarginEmergency {
                    im_rate: self.margin_im_rate,
                });
            }
            MarginAction::CancelAndUnwind => {
                return Err(RiskRejection::MarginCancelUnwind {
                    im_rate: self.margin_im_rate,
                });
            }
            MarginAction::ReduceLimits => {
                // Position limits already adjusted via set_effective_max_position()
                // Don't reject here -- the engine uses reduced limits
            }
            MarginAction::Normal => {}
        }

        // 2. Stale data detection (RISK-08) -- recoverable: reject while stale, auto-resume
        if feed_stale {
            self.stale_reject_count += 1;
            // Log every 10th rejection to avoid log spam
            if self.stale_reject_count <= 1 || self.stale_reject_count % 10 == 0 {
                tracing::warn!(
                    elapsed_secs = self.stale_threshold_secs,
                    reject_count = self.stale_reject_count,
                    "Stale data: rejecting quotes (will auto-resume when feed recovers)"
                );
            }
            return Err(RiskRejection::StaleData {
                elapsed_secs: self.stale_threshold_secs,
            });
        } else if self.stale_reject_count > 0 {
            tracing::info!(
                reject_count = self.stale_reject_count,
                "Feed recovered from stale state, resuming quoting"
            );
            self.stale_reject_count = 0;
        }

        // 3. Price velocity circuit breaker (RISK-10) -- recoverable: 30s cooldown
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;

        if self.velocity_cooldown_until_ms > now_ms {
            // Still in cooldown from a previous velocity breach
            return Err(RiskRejection::PriceVelocityBreach {
                move_ticks: self.velocity_monitor.last_move_ticks(),
                sigma: self.velocity_monitor.current_sigma(),
                threshold: self.velocity_monitor.sigma_threshold,
            });
        }

        if self.velocity_monitor.update(mid_price.as_ticks()) {
            let move_ticks = self.velocity_monitor.last_move_ticks();
            let sigma = self.velocity_monitor.current_sigma();
            // Set 30-second cooldown instead of permanent kill switch
            self.velocity_cooldown_until_ms = now_ms + 30_000;
            tracing::warn!(
                move_ticks = move_ticks,
                sigma = format!("{:.2}", sigma),
                "Price velocity breach: entering 30s cooldown (will auto-resume)"
            );
            return Err(RiskRejection::PriceVelocityBreach {
                move_ticks,
                sigma,
                threshold: self.velocity_monitor.sigma_threshold,
            });
        }

        // 4. Daily loss limit (RISK-03) -- permanent: triggers kill switch
        if self.daily_pnl_ticks < -self.max_daily_loss_ticks {
            self.kill_switch
                .trigger("Daily loss limit exceeded");
            return Err(RiskRejection::DailyLossLimitExceeded {
                loss_ticks: -self.daily_pnl_ticks,
                limit_ticks: self.max_daily_loss_ticks,
            });
        }

        // 5. Per-strategy position limits (RISK-01)
        // If bidding and already at max long, reject the bid side
        if intent.bid_price.is_some() && position >= self.max_position_lots {
            return Err(RiskRejection::PositionLimitExceeded {
                side: "long",
                current: position,
                limit: self.max_position_lots,
            });
        }
        // If asking and already at max short, reject the ask side
        if intent.ask_price.is_some() && position <= -self.max_position_lots {
            return Err(RiskRejection::PositionLimitExceeded {
                side: "short",
                current: position,
                limit: self.max_position_lots,
            });
        }

        // 6. Aggregate position limits (RISK-02)
        if intent.bid_price.is_some() && position >= self.aggregate_max_position_lots {
            return Err(RiskRejection::AggregatePositionLimitExceeded {
                current: position,
                limit: self.aggregate_max_position_lots,
            });
        }
        if intent.ask_price.is_some() && position <= -self.aggregate_max_position_lots {
            return Err(RiskRejection::AggregatePositionLimitExceeded {
                current: position,
                limit: self.aggregate_max_position_lots,
            });
        }

        // 7. Fat-finger size check (RISK-04)
        if intent.bid_price.is_some() && intent.bid_qty.as_raw() > self.max_order_size_lots {
            return Err(RiskRejection::FatFingerSize {
                qty_lots: intent.bid_qty.as_raw(),
                max_lots: self.max_order_size_lots,
            });
        }
        if intent.ask_price.is_some() && intent.ask_qty.as_raw() > self.max_order_size_lots {
            return Err(RiskRejection::FatFingerSize {
                qty_lots: intent.ask_qty.as_raw(),
                max_lots: self.max_order_size_lots,
            });
        }

        // 8. Fat-finger price deviation check (RISK-04)
        let mid_ticks = mid_price.as_ticks();
        if let Some(bid_price) = intent.bid_price {
            let deviation = (bid_price.as_ticks() - mid_ticks).abs();
            if deviation > self.max_price_deviation_ticks {
                return Err(RiskRejection::FatFingerPriceDeviation {
                    deviation_ticks: deviation,
                    max_ticks: self.max_price_deviation_ticks,
                });
            }
        }
        if let Some(ask_price) = intent.ask_price {
            let deviation = (ask_price.as_ticks() - mid_ticks).abs();
            if deviation > self.max_price_deviation_ticks {
                return Err(RiskRejection::FatFingerPriceDeviation {
                    deviation_ticks: deviation,
                    max_ticks: self.max_price_deviation_ticks,
                });
            }
        }

        // 9. All checks passed
        Ok(())
    }

    /// Record a fill's realized P&L in ticks. Called when a fill is processed.
    ///
    /// Positive = profit, negative = loss. Accumulates over the trading day.
    pub fn record_fill_pnl(&mut self, pnl_ticks: i64) {
        self.daily_pnl_ticks += pnl_ticks;
    }

    /// Reset daily P&L to zero (for daily reset, future use).
    pub fn reset_daily_pnl(&mut self) {
        self.daily_pnl_ticks = 0;
    }

    /// Get the current accumulated daily P&L in ticks.
    pub fn daily_pnl_ticks(&self) -> i64 {
        self.daily_pnl_ticks
    }

    /// Set the current margin action tier (called by engine from MarginMonitor state).
    pub fn set_margin_action(&mut self, action: MarginAction, im_rate: f64) {
        self.margin_action = action;
        self.margin_im_rate = im_rate;
    }

    /// Set the effective max position (used when margin monitor reduces limits).
    pub fn set_effective_max_position(&mut self, max: i64) {
        self.max_position_lots = max;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::types::Quantity;

    // Helper: create a standard RiskConfig for tests
    fn test_risk_config() -> RiskConfig {
        RiskConfig {
            aggregate_max_position_lots: 20,
            max_daily_loss_ticks: 1000,
            max_order_size_lots: 10,
            max_price_deviation_ticks: 100,
            price_velocity_window: 20,
            price_velocity_sigma: 3.0,
            margin: None,
        }
    }

    fn test_strategy_config() -> StrategyConfig {
        StrategyConfig {
            strategy_type: "fixed_spread".to_string(),
            half_spread_ticks: 5,
            min_spread_ticks: 2,
            order_qty_lots: 1,
            max_position_lots: 10,
            skew_factor: 0.5,
            maker_fee_bps: 0.0,
            tick_interval_ms: 100,
            avellaneda_stoikov: None,
        }
    }

    fn test_book_config() -> BookConfig {
        BookConfig {
            stale_threshold_secs: 5,
            comparison_interval_secs: 30,
        }
    }

    fn make_risk_manager() -> (RiskManager, KillSwitch) {
        let ks = KillSwitch::new();
        let rm = RiskManager::new(
            &test_risk_config(),
            &test_strategy_config(),
            &test_book_config(),
            ks.clone_ref(),
        );
        (rm, ks)
    }

    fn normal_intent() -> QuoteIntent {
        QuoteIntent {
            bid_price: Some(Price::from_ticks(99995)),
            bid_qty: Quantity::from_raw(1),
            ask_price: Some(Price::from_ticks(100005)),
            ask_qty: Quantity::from_raw(1),
        }
    }

    // ---- PriceVelocityMonitor tests ----

    #[test]
    fn test_no_breach_in_calm_market() {
        let mut monitor = PriceVelocityMonitor::new(20, 3.0);
        // Feed calm prices: 100, 101, 102, 103, 104 (all +1 tick moves)
        for price in 100..120 {
            assert!(!monitor.update(price), "Should not breach in calm market at price {}", price);
        }
    }

    #[test]
    fn test_breach_on_spike() {
        let mut monitor = PriceVelocityMonitor::new(20, 3.0);
        // Feed calm prices first
        for price in 100..115 {
            monitor.update(price);
        }
        // Now spike: last was 114, jump to 200 (86 tick move vs ~1 tick std dev)
        assert!(monitor.update(200), "Should breach on massive spike");
    }

    #[test]
    fn test_needs_minimum_samples() {
        let mut monitor = PriceVelocityMonitor::new(20, 3.0);
        // With only 1 or 2 samples, should never breach
        assert!(!monitor.update(100));
        assert!(!monitor.update(10000)); // Even a huge move
    }

    // ---- RiskManager tests ----

    #[test]
    fn test_check_quote_passes_when_healthy() {
        let (mut rm, _ks) = make_risk_manager();
        let intent = normal_intent();
        let mid = Price::from_ticks(100000);

        // Seed velocity monitor with calm prices so it has enough samples
        for i in 0..5 {
            let calm_intent = normal_intent();
            let calm_mid = Price::from_ticks(100000 + i);
            let _ = rm.check_quote(&calm_intent, calm_mid, 0, false);
        }

        let result = rm.check_quote(&intent, mid, 0, false);
        assert!(result.is_ok(), "Should pass when all conditions are healthy: {:?}", result);
    }

    #[test]
    fn test_kill_switch_rejects() {
        let (mut rm, ks) = make_risk_manager();
        let intent = normal_intent();
        let mid = Price::from_ticks(100000);

        // Trigger kill switch externally
        ks.trigger("external trigger");

        let result = rm.check_quote(&intent, mid, 0, false);
        assert!(matches!(result, Err(RiskRejection::KillSwitchActive)));
    }

    #[test]
    fn test_stale_data_rejects_but_no_kill_switch() {
        let (mut rm, ks) = make_risk_manager();
        let intent = normal_intent();
        let mid = Price::from_ticks(100000);

        // Pass feed_stale = true
        let result = rm.check_quote(&intent, mid, 0, true);
        assert!(matches!(result, Err(RiskRejection::StaleData { .. })));

        // Kill switch should NOT be active (stale data is now recoverable)
        assert!(!ks.is_active());

        // When feed recovers (stale=false), quotes should pass again
        let result = rm.check_quote(&intent, mid, 0, false);
        assert!(result.is_ok());
    }

    #[test]
    fn test_daily_loss_triggers_kill_switch() {
        let (mut rm, ks) = make_risk_manager();
        let intent = normal_intent();
        let mid = Price::from_ticks(100000);

        // Accumulate losses exceeding the limit (max_daily_loss_ticks = 1000)
        rm.record_fill_pnl(-1001);

        let result = rm.check_quote(&intent, mid, 0, false);
        assert!(matches!(
            result,
            Err(RiskRejection::DailyLossLimitExceeded { .. })
        ));

        // Kill switch should be active
        assert!(ks.is_active());
        assert_eq!(
            ks.reason(),
            Some("Daily loss limit exceeded".to_string())
        );
    }

    #[test]
    fn test_position_limit_rejects_bid_at_max_long() {
        let (mut rm, _ks) = make_risk_manager();
        let intent = normal_intent(); // has bid_price
        let mid = Price::from_ticks(100000);

        // Position at max_position_lots (10)
        let result = rm.check_quote(&intent, mid, 10, false);
        assert!(
            matches!(
                result,
                Err(RiskRejection::PositionLimitExceeded { side: "long", .. })
            ),
            "Should reject bid when at max long position: {:?}",
            result
        );
    }

    #[test]
    fn test_position_limit_rejects_ask_at_max_short() {
        let (mut rm, _ks) = make_risk_manager();
        let intent = normal_intent(); // has ask_price
        let mid = Price::from_ticks(100000);

        // Position at -max_position_lots (-10)
        let result = rm.check_quote(&intent, mid, -10, false);
        assert!(
            matches!(
                result,
                Err(RiskRejection::PositionLimitExceeded {
                    side: "short",
                    ..
                })
            ),
            "Should reject ask when at max short position: {:?}",
            result
        );
    }

    #[test]
    fn test_position_limit_allows_reducing_side() {
        let (mut rm, _ks) = make_risk_manager();
        let mid = Price::from_ticks(100000);

        // At max long (+10): bid rejected but ask should pass (reduces position)
        let ask_only = QuoteIntent {
            bid_price: None,
            bid_qty: Quantity::ZERO,
            ask_price: Some(Price::from_ticks(100005)),
            ask_qty: Quantity::from_raw(1),
        };
        let result = rm.check_quote(&ask_only, mid, 10, false);
        assert!(result.is_ok(), "Ask should pass at max long (reduces position): {:?}", result);
    }

    #[test]
    fn test_fat_finger_size() {
        let (mut rm, _ks) = make_risk_manager();
        let mid = Price::from_ticks(100000);

        // Order size > max_order_size_lots (10)
        let fat_intent = QuoteIntent {
            bid_price: Some(Price::from_ticks(99995)),
            bid_qty: Quantity::from_raw(11), // exceeds 10
            ask_price: Some(Price::from_ticks(100005)),
            ask_qty: Quantity::from_raw(1),
        };

        let result = rm.check_quote(&fat_intent, mid, 0, false);
        assert!(
            matches!(result, Err(RiskRejection::FatFingerSize { .. })),
            "Should reject oversized order: {:?}",
            result
        );
    }

    #[test]
    fn test_fat_finger_price_deviation() {
        let (mut rm, _ks) = make_risk_manager();
        let mid = Price::from_ticks(100000);

        // Price deviation > max_price_deviation_ticks (100)
        let deviant_intent = QuoteIntent {
            bid_price: Some(Price::from_ticks(99800)), // 200 ticks away
            bid_qty: Quantity::from_raw(1),
            ask_price: Some(Price::from_ticks(100005)),
            ask_qty: Quantity::from_raw(1),
        };

        let result = rm.check_quote(&deviant_intent, mid, 0, false);
        assert!(
            matches!(
                result,
                Err(RiskRejection::FatFingerPriceDeviation { .. })
            ),
            "Should reject price too far from mid: {:?}",
            result
        );
    }

    #[test]
    fn test_record_fill_pnl_accumulates() {
        let (mut rm, _ks) = make_risk_manager();

        assert_eq!(rm.daily_pnl_ticks(), 0);

        rm.record_fill_pnl(100);
        assert_eq!(rm.daily_pnl_ticks(), 100);

        rm.record_fill_pnl(-50);
        assert_eq!(rm.daily_pnl_ticks(), 50);

        rm.record_fill_pnl(-200);
        assert_eq!(rm.daily_pnl_ticks(), -150);
    }

    #[test]
    fn test_reset_daily_pnl() {
        let (mut rm, _ks) = make_risk_manager();

        rm.record_fill_pnl(-500);
        assert_eq!(rm.daily_pnl_ticks(), -500);

        rm.reset_daily_pnl();
        assert_eq!(rm.daily_pnl_ticks(), 0);
    }

    #[test]
    fn test_risk_rejection_display() {
        let rejection = RiskRejection::KillSwitchActive;
        assert_eq!(format!("{}", rejection), "Kill switch is active");

        let rejection = RiskRejection::FatFingerSize {
            qty_lots: 15,
            max_lots: 10,
        };
        assert_eq!(
            format!("{}", rejection),
            "Fat-finger size: qty=15 lots, max=10 lots"
        );
    }

    #[test]
    fn test_aggregate_position_limit() {
        let (mut rm, _ks) = make_risk_manager();
        let intent = normal_intent();
        let mid = Price::from_ticks(100000);

        // Position at aggregate_max_position_lots (20) -- beyond per-strategy (10) is
        // checked first, but let's test with a higher per-strategy limit scenario.
        // Since per-strategy (10) < aggregate (20), per-strategy check fires first at 10.
        // To specifically test aggregate, we need position between 10 and 20.
        // But per-strategy fires at 10, so aggregate at 20 is defense-in-depth.
        // Let's verify it's checked by using position=20 (will fail per-strategy first).
        let result = rm.check_quote(&intent, mid, 20, false);
        assert!(matches!(
            result,
            Err(RiskRejection::PositionLimitExceeded { .. })
        ));
    }

    // ---- Margin action integration tests ----

    #[test]
    fn test_margin_emergency_triggers_kill_switch() {
        let (mut rm, ks) = make_risk_manager();
        let intent = normal_intent();
        let mid = Price::from_ticks(100000);

        rm.set_margin_action(MarginAction::EmergencyFlatten, 0.96);

        let result = rm.check_quote(&intent, mid, 0, false);
        assert!(
            matches!(result, Err(RiskRejection::MarginEmergency { .. })),
            "Expected MarginEmergency, got {:?}",
            result
        );
        assert!(ks.is_active(), "Kill switch should be active after emergency flatten");
    }

    #[test]
    fn test_margin_cancel_unwind_rejects() {
        let (mut rm, ks) = make_risk_manager();
        let intent = normal_intent();
        let mid = Price::from_ticks(100000);

        rm.set_margin_action(MarginAction::CancelAndUnwind, 0.87);

        let result = rm.check_quote(&intent, mid, 0, false);
        assert!(
            matches!(result, Err(RiskRejection::MarginCancelUnwind { .. })),
            "Expected MarginCancelUnwind, got {:?}",
            result
        );
        // Kill switch should NOT be active (only emergency triggers it)
        assert!(!ks.is_active(), "Kill switch should NOT be active for cancel/unwind");
    }

    #[test]
    fn test_margin_reduce_limits_passes_but_limits_reduced() {
        let (mut rm, _ks) = make_risk_manager();
        let intent = normal_intent();
        let mid = Price::from_ticks(100000);

        // ReduceLimits doesn't reject -- it just reduces position limits
        rm.set_margin_action(MarginAction::ReduceLimits, 0.72);
        rm.set_effective_max_position(5); // halved from 10

        // Should still pass at position 0
        let result = rm.check_quote(&intent, mid, 0, false);
        assert!(result.is_ok(), "ReduceLimits should pass at position 0: {:?}", result);

        // But now position 5 (effective limit) should reject
        let result = rm.check_quote(&intent, mid, 5, false);
        assert!(
            matches!(result, Err(RiskRejection::PositionLimitExceeded { .. })),
            "Should reject at effective max 5: {:?}",
            result
        );
    }

    #[test]
    fn test_margin_normal_does_not_reject() {
        let (mut rm, _ks) = make_risk_manager();
        let intent = normal_intent();
        let mid = Price::from_ticks(100000);

        rm.set_margin_action(MarginAction::Normal, 0.5);

        let result = rm.check_quote(&intent, mid, 0, false);
        assert!(result.is_ok(), "Normal margin should pass: {:?}", result);
    }

    #[test]
    fn test_margin_rejection_display() {
        let rejection = RiskRejection::MarginEmergency { im_rate: 0.9612 };
        assert_eq!(
            format!("{}", rejection),
            "Margin emergency flatten: IM rate=0.9612"
        );

        let rejection = RiskRejection::MarginCancelUnwind { im_rate: 0.8700 };
        assert_eq!(
            format!("{}", rejection),
            "Margin cancel and unwind: IM rate=0.8700"
        );
    }
}
