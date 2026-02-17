use serde::Deserialize;

use super::validation;

/// Top-level configuration loaded from config.toml.
#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub exchange: ExchangeConfig,
    pub symbol: SymbolConfig,
    pub logging: LoggingConfig,
    pub execution: ExecutionConfig,
    pub book: BookConfig,
    pub feed: FeedConfig,
    pub strategy: StrategyConfig,
    pub risk: RiskConfig,
    pub observability: ObservabilityConfig,
    pub signals: SignalsConfig,
    pub paper: PaperConfig,
    #[serde(default)]
    pub performance: PerformanceConfig,
    #[serde(default)]
    pub persistence: PersistenceConfig,
}

/// Strategy configuration for the quoting engine.
#[derive(Debug, Clone, Deserialize)]
pub struct StrategyConfig {
    /// Strategy type identifier: "fixed_spread" or "avellaneda_stoikov".
    pub strategy_type: String,
    /// Fixed half-spread in ticks. The base distance from mid-price for each side.
    #[serde(default)]
    pub half_spread_ticks: i64,
    /// Minimum spread floor in ticks. Quotes never tighter than this (MM-07).
    pub min_spread_ticks: i64,
    /// Order quantity in lots per side.
    pub order_qty_lots: u64,
    /// Maximum absolute position in lots. Used for hard position limits (MM-05)
    /// and inventory skew computation. Co-located here since the strategy needs it directly.
    pub max_position_lots: i64,
    /// Inventory skew factor in [0.0, 1.0]. Controls how aggressively quotes
    /// shift away from the overweight side.
    #[serde(default)]
    pub skew_factor: f64,
    /// Maker fee in basis points (e.g., 2.0 = 0.02%). Used to compute the
    /// fee-aware minimum spread floor: quotes never tighter than round-trip fees.
    #[serde(default)]
    pub maker_fee_bps: f64,
    /// Strategy tick rate in milliseconds. How often the strategy recomputes quotes.
    pub tick_interval_ms: u64,
    /// Avellaneda-Stoikov configuration (used when strategy_type = "avellaneda_stoikov").
    #[serde(default)]
    pub avellaneda_stoikov: Option<AsConfig>,
}

/// Avellaneda-Stoikov model configuration parameters.
///
/// Used when `strategy_type = "avellaneda_stoikov"`. Controls the A-S reservation
/// price and optimal spread computation, dynamic gamma scaling, OFI skew, and
/// end-of-session flattening.
#[derive(Debug, Clone, Deserialize)]
pub struct AsConfig {
    /// Base risk aversion parameter (gamma). Dynamically scaled by inventory ratio.
    pub gamma_base: f64,
    /// Maximum spread at session start (ticks). Used to derive kappa.
    pub max_spread_ticks: f64,
    /// OFI skew factor: how strongly log_ofi shifts reservation price (ticks per unit OFI).
    pub ofi_skew_factor: f64,
    /// Session duration in hours (for tau computation; 0.0 = infinite horizon).
    pub session_duration_hours: f64,
    /// Flattening threshold: start aggressive flattening when tau < this fraction.
    pub flatten_threshold: f64,
    /// Flattening factor: multiplier on gamma at session end.
    pub flatten_factor: f64,
    /// Kappa recomputation interval in seconds.
    pub kappa_update_interval_secs: u64,
    /// Minimum kappa floor (fallback when derivation fails).
    pub kappa_min: f64,
    /// Spread widening factor for adverse selection toxicity.
    /// Effective spread = spread * (1 + toxicity * toxicity_spread_factor).
    /// 0 = disabled, 1.0 = at 100% toxicity spread doubles. Default 0.
    #[serde(default)]
    pub toxicity_spread_factor: f64,
}

/// Risk management configuration.
///
/// Defines pre-trade gates and circuit breaker thresholds. Daily loss is tracked
/// in ticks (integer arithmetic) to avoid f64 drift; convert to/from USD only for display.
#[derive(Debug, Clone, Deserialize)]
pub struct RiskConfig {
    /// Cross-strategy aggregate maximum absolute position in lots.
    pub aggregate_max_position_lots: i64,
    /// Maximum daily loss in ticks before kill switch triggers.
    /// Tracked in ticks (not USD) to avoid floating-point drift.
    pub max_daily_loss_ticks: i64,
    /// Fat-finger guard: maximum single order size in lots.
    pub max_order_size_lots: u64,
    /// Fat-finger guard: maximum price deviation from mid-price in ticks.
    pub max_price_deviation_ticks: i64,
    /// Number of price samples for the price velocity circuit breaker window.
    pub price_velocity_window: usize,
    /// Sigma threshold for the price velocity circuit breaker.
    pub price_velocity_sigma: f64,
    /// Margin monitoring configuration (RISK-11). Optional -- disabled if absent.
    #[serde(default)]
    pub margin: Option<MarginConfig>,
}

/// Margin monitoring configuration (RISK-11).
///
/// Defines IM rate thresholds for tiered risk response:
/// - reduce_limits: halve effective position limits
/// - cancel_unwind: cancel all quotes, begin unwinding
/// - emergency_flatten: trigger kill switch
///
/// Thresholds must be ordered: reduce < cancel < emergency, all in [0.0, 1.0].
#[derive(Debug, Clone, Deserialize)]
pub struct MarginConfig {
    /// IM rate threshold to start reducing position limits (e.g., 0.70).
    pub reduce_limits_im_rate: f64,
    /// IM rate threshold to cancel all quotes and begin unwinding (e.g., 0.85).
    pub cancel_unwind_im_rate: f64,
    /// IM rate threshold to trigger emergency flatten / kill switch (e.g., 0.95).
    pub emergency_flatten_im_rate: f64,
    /// Factor to multiply base max_position by when in ReduceLimits mode (e.g., 0.5 = halve).
    pub limit_reduction_factor: f64,
}

/// Observability configuration for stats output.
#[derive(Debug, Clone, Deserialize)]
pub struct ObservabilityConfig {
    /// Interval in seconds between periodic stats output (1-60).
    pub stats_interval_secs: u64,
}

/// Signal computation configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct SignalsConfig {
    /// EWMA fast volatility decay factor (range: 0.5-0.99, default: 0.86)
    pub ewma_fast_lambda: f64,
    /// EWMA slow volatility decay factor (range: 0.5-0.99, default: 0.94)
    pub ewma_slow_lambda: f64,
}

/// Paper trading configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct PaperConfig {
    /// Trading mode: "paper" or "live"
    pub mode: String,
    /// Non-adverse fill probability (0.1-1.0, default: 0.5)
    pub fill_probability: f64,
    /// Simulated round-trip latency in ms (0-1000, default: 100)
    pub latency_ms: u64,
    /// Trade log output directory
    pub trade_log_dir: String,
}

/// Performance tuning for the hot-path thread architecture (Phase 6).
#[derive(Debug, Clone, Deserialize)]
pub struct PerformanceConfig {
    /// CPU core ID for the strategy thread (0-based). -1 = no pinning.
    #[serde(default = "default_strategy_core_id")]
    pub strategy_core_id: i32,
    /// SPSC ring buffer capacity (number of HotPathEvent slots).
    #[serde(default = "default_spsc_capacity")]
    pub spsc_capacity: usize,
}

fn default_strategy_core_id() -> i32 {
    -1
}

fn default_spsc_capacity() -> usize {
    1024
}

impl Default for PerformanceConfig {
    fn default() -> Self {
        Self {
            strategy_core_id: default_strategy_core_id(),
            spsc_capacity: default_spsc_capacity(),
        }
    }
}

/// State persistence configuration (Phase 6: crash recovery).
#[derive(Debug, Clone, Deserialize)]
pub struct PersistenceConfig {
    /// Directory to store state files.
    #[serde(default = "default_state_dir")]
    pub state_dir: String,
    /// How often to persist state as a heartbeat (seconds). 0 = disable periodic saves.
    #[serde(default = "default_heartbeat_secs")]
    pub heartbeat_secs: u64,
}

fn default_state_dir() -> String {
    "state".to_string()
}

fn default_heartbeat_secs() -> u64 {
    30
}

impl Default for PersistenceConfig {
    fn default() -> Self {
        Self {
            state_dir: default_state_dir(),
            heartbeat_secs: default_heartbeat_secs(),
        }
    }
}

/// Exchange connection settings.
#[derive(Debug, Clone, Deserialize)]
pub struct ExchangeConfig {
    pub ws_public_url: String,
    pub rest_url: String,
    pub ws_private_url: String,
    pub recv_window_ms: u64,
    /// DCP (Disconnect Cancel All) window in seconds [3-300]. 0 = disabled.
    #[serde(default = "default_dcp_window_secs")]
    pub dcp_window_secs: u64,
}

fn default_dcp_window_secs() -> u64 {
    10
}

/// Trading symbol parameters.
#[derive(Debug, Clone, Deserialize)]
pub struct SymbolConfig {
    pub name: String,
    pub tick_size: f64,
    pub lot_size: f64,
    /// Minimum order notional in USD (e.g., Bybit requires 5 USDT).
    /// Orders below this are automatically sized up. 0 = disabled.
    #[serde(default)]
    pub min_order_notional: f64,
}

/// Logging configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct LoggingConfig {
    pub level: String,
    pub json_file: bool,
    pub log_dir: String,
}

/// Book maintenance configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct BookConfig {
    /// Threshold in seconds for detecting stale feed data (default: 5).
    pub stale_threshold_secs: u64,
    /// Interval in seconds between periodic REST snapshot comparisons (default: 30).
    pub comparison_interval_secs: u64,
}

/// Feed ingestion configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct FeedConfig {
    /// Whether to log raw WebSocket messages to binary file (default: true).
    pub raw_log_enabled: bool,
    /// Directory for raw message log files (default: "./data").
    pub raw_log_dir: String,
    /// Interval in seconds between periodic metrics logging (default: 5, range: 1-60).
    pub metrics_log_interval_secs: u64,
}

/// Execution engine configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct ExecutionConfig {
    /// Interval in seconds between position reconciliation checks (default: 30).
    pub reconciliation_interval_secs: u64,
    /// Maximum order create requests per second (exchange limit, before safety margin).
    pub create_rate_limit: usize,
    /// Maximum order amend requests per second.
    pub amend_rate_limit: usize,
    /// Maximum order cancel requests per second.
    pub cancel_rate_limit: usize,
}

impl Config {
    /// Load configuration from a TOML file at the given path.
    ///
    /// Reads the file, deserializes to Config, and validates all fields.
    pub fn load(path: &str) -> anyhow::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let config: Config = toml::from_str(&content)?;
        validation::validate(&config)?;
        Ok(config)
    }

    /// Log startup information including version, git hash, exchange URLs, and symbol details.
    ///
    /// Does NOT log API keys -- only reports whether they are present.
    pub fn log_startup_info(&self, has_api_key: bool) {
        let version = env!("CARGO_PKG_VERSION");
        let git_hash = option_env!("GIT_HASH").unwrap_or("unknown");

        tracing::info!(
            version = version,
            git_hash = git_hash,
            ws_public_url = %self.exchange.ws_public_url,
            rest_url = %self.exchange.rest_url,
            symbol = %self.symbol.name,
            tick_size = self.symbol.tick_size,
            "HFT engine starting"
        );

        tracing::info!(
            recv_window_ms = self.exchange.recv_window_ms,
            log_level = %self.logging.level,
            has_api_key = has_api_key,
            "Configuration loaded"
        );
    }
}

impl SymbolConfig {
    /// Precomputed reciprocal of tick_size for hot-path multiplication.
    /// Used by `Price::from_str` to avoid division.
    #[inline(always)]
    pub fn tick_size_recip(&self) -> f64 {
        1.0 / self.tick_size
    }

    /// Precomputed reciprocal of lot_size for hot-path multiplication.
    /// Used by `Quantity::from_f64` to avoid division.
    #[inline(always)]
    pub fn lot_size_recip(&self) -> f64 {
        1.0 / self.lot_size
    }
}
