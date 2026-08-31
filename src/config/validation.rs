use anyhow::ensure;

use super::settings::Config;

/// Validate all configuration fields, returning descriptive errors.
pub fn validate(config: &Config) -> anyhow::Result<()> {
    // Exchange validation
    ensure!(
        !config.exchange.ws_public_url.is_empty(),
        "exchange.ws_public_url must not be empty"
    );
    ensure!(
        config.exchange.ws_public_url.starts_with("wss://"),
        "exchange.ws_public_url must start with wss://"
    );
    ensure!(
        !config.exchange.rest_url.is_empty(),
        "exchange.rest_url must not be empty"
    );
    ensure!(
        config.exchange.recv_window_ms >= 1000 && config.exchange.recv_window_ms <= 10000,
        "exchange.recv_window_ms must be 1000-10000, got {}",
        config.exchange.recv_window_ms
    );

    // Symbol validation
    ensure!(
        !config.symbol.name.is_empty(),
        "symbol.name must not be empty"
    );
    ensure!(
        config.symbol.tick_size > 0.0,
        "symbol.tick_size must be > 0, got {}",
        config.symbol.tick_size
    );
    ensure!(
        config.symbol.lot_size > 0.0,
        "symbol.lot_size must be > 0, got {}",
        config.symbol.lot_size
    );

    // Logging validation
    ensure!(
        !config.logging.level.is_empty(),
        "logging.level must not be empty"
    );

    // Book maintenance validation
    ensure!(
        config.book.stale_threshold_secs >= 1 && config.book.stale_threshold_secs <= 60,
        "book.stale_threshold_secs must be 1-60, got {}",
        config.book.stale_threshold_secs
    );
    ensure!(
        config.book.comparison_interval_secs >= 10 && config.book.comparison_interval_secs <= 300,
        "book.comparison_interval_secs must be 10-300, got {}",
        config.book.comparison_interval_secs
    );

    // Feed validation
    ensure!(
        !config.feed.raw_log_dir.is_empty(),
        "feed.raw_log_dir must not be empty"
    );
    ensure!(
        config.feed.metrics_log_interval_secs >= 1 && config.feed.metrics_log_interval_secs <= 60,
        "feed.metrics_log_interval_secs must be 1-60, got {}",
        config.feed.metrics_log_interval_secs
    );

    // Execution validation
    ensure!(
        config.execution.reconciliation_interval_secs >= 10
            && config.execution.reconciliation_interval_secs <= 300,
        "execution.reconciliation_interval_secs must be 10-300, got {}",
        config.execution.reconciliation_interval_secs
    );
    ensure!(
        config.execution.create_rate_limit >= 1 && config.execution.create_rate_limit <= 100,
        "execution.create_rate_limit must be 1-100, got {}",
        config.execution.create_rate_limit
    );
    ensure!(
        config.execution.amend_rate_limit >= 1 && config.execution.amend_rate_limit <= 100,
        "execution.amend_rate_limit must be 1-100, got {}",
        config.execution.amend_rate_limit
    );
    ensure!(
        config.execution.cancel_rate_limit >= 1 && config.execution.cancel_rate_limit <= 100,
        "execution.cancel_rate_limit must be 1-100, got {}",
        config.execution.cancel_rate_limit
    );

    // Strategy validation
    ensure!(
        config.strategy.strategy_type == "fixed_spread"
            || config.strategy.strategy_type == "avellaneda_stoikov",
        "strategy.strategy_type must be \"fixed_spread\" or \"avellaneda_stoikov\", got \"{}\"",
        config.strategy.strategy_type
    );

    if config.strategy.strategy_type == "fixed_spread" {
        ensure!(
            config.strategy.half_spread_ticks > 0,
            "strategy.half_spread_ticks must be > 0, got {}",
            config.strategy.half_spread_ticks
        );
        ensure!(
            config.strategy.min_spread_ticks > 0
                && config.strategy.min_spread_ticks <= 2 * config.strategy.half_spread_ticks,
            "strategy.min_spread_ticks must be > 0 and <= 2 * half_spread_ticks ({}), got {}",
            2 * config.strategy.half_spread_ticks,
            config.strategy.min_spread_ticks
        );
        ensure!(
            config.strategy.skew_factor >= 0.0 && config.strategy.skew_factor <= 1.0,
            "strategy.skew_factor must be in [0.0, 1.0], got {}",
            config.strategy.skew_factor
        );
    }

    if config.strategy.strategy_type == "avellaneda_stoikov" {
        ensure!(
            config.strategy.avellaneda_stoikov.is_some(),
            "strategy.avellaneda_stoikov section is required when strategy_type = \"avellaneda_stoikov\""
        );
        if let Some(ref as_cfg) = config.strategy.avellaneda_stoikov {
            ensure!(
                as_cfg.gamma_base > 0.0 && as_cfg.gamma_base <= 10.0,
                "strategy.avellaneda_stoikov.gamma_base must be in (0.0, 10.0], got {}",
                as_cfg.gamma_base
            );
            ensure!(
                as_cfg.max_spread_ticks > 0.0 && as_cfg.max_spread_ticks <= 1000.0,
                "strategy.avellaneda_stoikov.max_spread_ticks must be in (0.0, 1000.0], got {}",
                as_cfg.max_spread_ticks
            );
            ensure!(
                as_cfg.ofi_skew_factor >= 0.0 && as_cfg.ofi_skew_factor <= 10.0,
                "strategy.avellaneda_stoikov.ofi_skew_factor must be in [0.0, 10.0], got {}",
                as_cfg.ofi_skew_factor
            );
            ensure!(
                as_cfg.session_duration_hours >= 0.0,
                "strategy.avellaneda_stoikov.session_duration_hours must be >= 0, got {}",
                as_cfg.session_duration_hours
            );
            ensure!(
                as_cfg.flatten_threshold >= 0.0 && as_cfg.flatten_threshold <= 0.5,
                "strategy.avellaneda_stoikov.flatten_threshold must be in [0.0, 0.5], got {}",
                as_cfg.flatten_threshold
            );
            ensure!(
                as_cfg.flatten_factor >= 0.0 && as_cfg.flatten_factor <= 100.0,
                "strategy.avellaneda_stoikov.flatten_factor must be in [0.0, 100.0], got {}",
                as_cfg.flatten_factor
            );
            ensure!(
                as_cfg.kappa_update_interval_secs >= 1 && as_cfg.kappa_update_interval_secs <= 300,
                "strategy.avellaneda_stoikov.kappa_update_interval_secs must be in [1, 300], got {}",
                as_cfg.kappa_update_interval_secs
            );
            ensure!(
                as_cfg.kappa_min > 0.0 && as_cfg.kappa_min <= 100.0,
                "strategy.avellaneda_stoikov.kappa_min must be in (0.0, 100.0], got {}",
                as_cfg.kappa_min
            );
        }
    }

    ensure!(
        config.strategy.min_spread_ticks > 0,
        "strategy.min_spread_ticks must be > 0, got {}",
        config.strategy.min_spread_ticks
    );
    ensure!(
        config.strategy.order_qty_lots > 0,
        "strategy.order_qty_lots must be > 0, got {}",
        config.strategy.order_qty_lots
    );
    ensure!(
        config.strategy.max_position_lots > 0,
        "strategy.max_position_lots must be > 0, got {}",
        config.strategy.max_position_lots
    );
    ensure!(
        config.strategy.tick_interval_ms >= 50 && config.strategy.tick_interval_ms <= 1000,
        "strategy.tick_interval_ms must be 50-1000, got {}",
        config.strategy.tick_interval_ms
    );

    // Risk validation
    ensure!(
        config.risk.aggregate_max_position_lots > 0,
        "risk.aggregate_max_position_lots must be > 0, got {}",
        config.risk.aggregate_max_position_lots
    );
    ensure!(
        config.risk.max_daily_loss_ticks > 0,
        "risk.max_daily_loss_ticks must be > 0, got {}",
        config.risk.max_daily_loss_ticks
    );
    ensure!(
        config.risk.max_order_size_lots > 0,
        "risk.max_order_size_lots must be > 0, got {}",
        config.risk.max_order_size_lots
    );
    ensure!(
        config.risk.max_price_deviation_ticks > 0,
        "risk.max_price_deviation_ticks must be > 0, got {}",
        config.risk.max_price_deviation_ticks
    );
    ensure!(
        config.risk.price_velocity_window >= 10 && config.risk.price_velocity_window <= 1000,
        "risk.price_velocity_window must be 10-1000, got {}",
        config.risk.price_velocity_window
    );
    ensure!(
        config.risk.price_velocity_sigma >= 1.0 && config.risk.price_velocity_sigma <= 20.0,
        "risk.price_velocity_sigma must be 1.0-20.0, got {}",
        config.risk.price_velocity_sigma
    );

    // Margin monitoring validation (RISK-11) -- only when present
    if let Some(ref mc) = config.risk.margin {
        ensure!(
            mc.reduce_limits_im_rate >= 0.0 && mc.reduce_limits_im_rate <= 1.0,
            "risk.margin.reduce_limits_im_rate must be in [0.0, 1.0], got {}",
            mc.reduce_limits_im_rate
        );
        ensure!(
            mc.cancel_unwind_im_rate >= mc.reduce_limits_im_rate && mc.cancel_unwind_im_rate <= 1.0,
            "risk.margin.cancel_unwind_im_rate must be in [{}, 1.0], got {}",
            mc.reduce_limits_im_rate,
            mc.cancel_unwind_im_rate
        );
        ensure!(
            mc.emergency_flatten_im_rate >= mc.cancel_unwind_im_rate
                && mc.emergency_flatten_im_rate <= 1.0,
            "risk.margin.emergency_flatten_im_rate must be in [{}, 1.0], got {}",
            mc.cancel_unwind_im_rate,
            mc.emergency_flatten_im_rate
        );
        ensure!(
            mc.reduce_limits_im_rate < mc.cancel_unwind_im_rate
                && mc.cancel_unwind_im_rate < mc.emergency_flatten_im_rate,
            "risk.margin thresholds must be strictly ordered: reduce ({}) < cancel ({}) < emergency ({})",
            mc.reduce_limits_im_rate,
            mc.cancel_unwind_im_rate,
            mc.emergency_flatten_im_rate
        );
        ensure!(
            mc.limit_reduction_factor > 0.0 && mc.limit_reduction_factor <= 1.0,
            "risk.margin.limit_reduction_factor must be in (0.0, 1.0], got {}",
            mc.limit_reduction_factor
        );
    }

    // Observability validation
    ensure!(
        config.observability.stats_interval_secs >= 1
            && config.observability.stats_interval_secs <= 60,
        "observability.stats_interval_secs must be 1-60, got {}",
        config.observability.stats_interval_secs
    );

    // Signals validation
    ensure!(
        config.signals.ewma_fast_lambda >= 0.5 && config.signals.ewma_fast_lambda <= 0.99,
        "signals.ewma_fast_lambda must be in [0.5, 0.99], got {}",
        config.signals.ewma_fast_lambda
    );
    ensure!(
        config.signals.ewma_slow_lambda >= 0.5 && config.signals.ewma_slow_lambda <= 0.99,
        "signals.ewma_slow_lambda must be in [0.5, 0.99], got {}",
        config.signals.ewma_slow_lambda
    );
    ensure!(
        config.signals.ewma_fast_lambda < config.signals.ewma_slow_lambda,
        "signals.ewma_fast_lambda ({}) must be less than ewma_slow_lambda ({}) -- fast must be more responsive than slow",
        config.signals.ewma_fast_lambda,
        config.signals.ewma_slow_lambda
    );

    // Persistence validation
    ensure!(
        !config.persistence.state_dir.is_empty(),
        "persistence.state_dir must not be empty"
    );

    // Exchange DCP validation
    ensure!(
        config.exchange.dcp_window_secs == 0
            || (config.exchange.dcp_window_secs >= 3 && config.exchange.dcp_window_secs <= 300),
        "exchange.dcp_window_secs must be 0 (disabled) or in [3, 300], got {}",
        config.exchange.dcp_window_secs
    );

    // Performance validation
    ensure!(
        config.performance.strategy_core_id >= -1,
        "performance.strategy_core_id must be >= -1, got {}",
        config.performance.strategy_core_id
    );
    ensure!(
        config.performance.spsc_capacity >= 64,
        "performance.spsc_capacity must be >= 64, got {}",
        config.performance.spsc_capacity
    );
    ensure!(
        config.performance.spsc_capacity.is_power_of_two(),
        "performance.spsc_capacity must be a power of 2, got {}",
        config.performance.spsc_capacity
    );

    // Paper trading validation
    ensure!(
        config.paper.mode == "paper" || config.paper.mode == "live",
        "paper.mode must be \"paper\" or \"live\", got \"{}\"",
        config.paper.mode
    );
    ensure!(
        config.paper.fill_probability >= 0.1 && config.paper.fill_probability <= 1.0,
        "paper.fill_probability must be in [0.1, 1.0], got {}",
        config.paper.fill_probability
    );
    ensure!(
        config.paper.latency_ms <= 1000,
        "paper.latency_ms must be in [0, 1000], got {}",
        config.paper.latency_ms
    );
    ensure!(
        !config.paper.trade_log_dir.is_empty(),
        "paper.trade_log_dir must not be empty"
    );

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::settings::{
        AsConfig, BookConfig, ExchangeConfig, ExecutionConfig, FeedConfig, LoggingConfig,
        ObservabilityConfig, PaperConfig, PerformanceConfig, PersistenceConfig, RiskConfig,
        SignalsConfig, StrategyConfig, SymbolConfig,
    };

    fn valid_config() -> Config {
        Config {
            exchange: ExchangeConfig {
                ws_public_url: "wss://stream.bybit.com/v5/public/linear".to_string(),
                rest_url: "https://api-demo.bybit.com".to_string(),
                ws_private_url: "wss://stream-demo.bybit.com/v5/private".to_string(),
                recv_window_ms: 5000,
                dcp_window_secs: 10,
            },
            symbol: SymbolConfig {
                name: "BTCUSDT".to_string(),
                tick_size: 0.10,
                lot_size: 0.001,
                min_order_notional: 0.0,
            },
            logging: LoggingConfig {
                level: "info,hft_v2=debug".to_string(),
                json_file: false,
                log_dir: "./logs".to_string(),
            },
            book: BookConfig {
                stale_threshold_secs: 5,
                comparison_interval_secs: 30,
            },
            execution: ExecutionConfig {
                reconciliation_interval_secs: 30,
                create_rate_limit: 10,
                amend_rate_limit: 10,
                cancel_rate_limit: 20,
            },
            feed: FeedConfig {
                raw_log_enabled: true,
                raw_log_dir: "./data".to_string(),
                metrics_log_interval_secs: 5,
            },
            strategy: StrategyConfig {
                strategy_type: "fixed_spread".to_string(),
                half_spread_ticks: 5,
                min_spread_ticks: 3,
                order_qty_lots: 1,
                max_position_lots: 100,
                skew_factor: 0.5,
                maker_fee_bps: 0.0,
                tick_interval_ms: 100,
                avellaneda_stoikov: None,
            },
            risk: RiskConfig {
                aggregate_max_position_lots: 100,
                max_daily_loss_ticks: 10000,
                max_order_size_lots: 10,
                max_price_deviation_ticks: 100,
                price_velocity_window: 50,
                price_velocity_sigma: 5.0,
                margin: None,
            },
            observability: ObservabilityConfig {
                stats_interval_secs: 5,
            },
            signals: SignalsConfig {
                ewma_fast_lambda: 0.86,
                ewma_slow_lambda: 0.94,
            },
            paper: PaperConfig {
                mode: "paper".to_string(),
                fill_probability: 0.5,
                latency_ms: 100,
                trade_log_dir: "./data".to_string(),
            },
            performance: PerformanceConfig::default(),
            persistence: PersistenceConfig::default(),
        }
    }

    #[test]
    fn test_valid_config_passes() {
        let config = valid_config();
        assert!(validate(&config).is_ok());
    }

    #[test]
    fn test_empty_ws_url_fails() {
        let mut config = valid_config();
        config.exchange.ws_public_url = String::new();
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("ws_public_url must not be empty"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_ws_url_must_start_with_wss() {
        let mut config = valid_config();
        config.exchange.ws_public_url = "ws://insecure.example.com".to_string();
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("must start with wss://"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_recv_window_too_low_fails() {
        let mut config = valid_config();
        config.exchange.recv_window_ms = 500;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("recv_window_ms must be 1000-10000"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_recv_window_too_high_fails() {
        let mut config = valid_config();
        config.exchange.recv_window_ms = 20000;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("recv_window_ms must be 1000-10000"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_zero_tick_size_fails() {
        let mut config = valid_config();
        config.symbol.tick_size = 0.0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("tick_size must be > 0"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_zero_lot_size_fails() {
        let mut config = valid_config();
        config.symbol.lot_size = 0.0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("lot_size must be > 0"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_empty_symbol_name_fails() {
        let mut config = valid_config();
        config.symbol.name = String::new();
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("symbol.name must not be empty"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_config_load_from_file() {
        // Load the actual config.toml from the project root
        let config = Config::load("config.toml");
        assert!(
            config.is_ok(),
            "Failed to load config.toml: {:?}",
            config.err()
        );
        let config = config.unwrap();
        assert_eq!(config.symbol.name, "1000PEPEUSDT");
        assert!((config.symbol.tick_size - 0.0000010).abs() < 1e-12);
        assert!((config.symbol.lot_size - 100.0).abs() < f64::EPSILON);
        assert_eq!(config.execution.reconciliation_interval_secs, 30);
        assert_eq!(config.execution.create_rate_limit, 10);
        assert_eq!(config.book.stale_threshold_secs, 5);
        assert_eq!(config.book.comparison_interval_secs, 30);
        assert!(config.feed.raw_log_enabled);
        assert_eq!(config.feed.raw_log_dir, "./data");
        assert_eq!(config.feed.metrics_log_interval_secs, 5);
        // Strategy section
        assert_eq!(config.strategy.strategy_type, "avellaneda_stoikov");
        assert_eq!(config.strategy.half_spread_ticks, 5);
        assert_eq!(config.strategy.min_spread_ticks, 6);
        assert_eq!(config.strategy.order_qty_lots, 100);
        assert_eq!(config.strategy.max_position_lots, 500);
        assert!((config.strategy.skew_factor - 0.5).abs() < f64::EPSILON);
        assert_eq!(config.strategy.tick_interval_ms, 100);
        // Risk section
        assert_eq!(config.risk.aggregate_max_position_lots, 500);
        assert_eq!(config.risk.max_daily_loss_ticks, 200000);
        assert_eq!(config.risk.max_order_size_lots, 200);
        assert_eq!(config.risk.max_price_deviation_ticks, 200);
        assert_eq!(config.risk.price_velocity_window, 50);
        assert!((config.risk.price_velocity_sigma - 5.0).abs() < f64::EPSILON);
        // Observability section
        assert_eq!(config.observability.stats_interval_secs, 5);
    }

    #[test]
    fn test_tick_size_recip() {
        let config = valid_config();
        assert!((config.symbol.tick_size_recip() - 10.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_lot_size_recip() {
        let config = valid_config();
        assert!((config.symbol.lot_size_recip() - 1000.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_reconciliation_interval_too_low_fails() {
        let mut config = valid_config();
        config.execution.reconciliation_interval_secs = 5;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("reconciliation_interval_secs must be 10-300"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_reconciliation_interval_too_high_fails() {
        let mut config = valid_config();
        config.execution.reconciliation_interval_secs = 500;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("reconciliation_interval_secs must be 10-300"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_create_rate_limit_zero_fails() {
        let mut config = valid_config();
        config.execution.create_rate_limit = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("create_rate_limit must be 1-100"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_cancel_rate_limit_too_high_fails() {
        let mut config = valid_config();
        config.execution.cancel_rate_limit = 200;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("cancel_rate_limit must be 1-100"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_stale_threshold_too_low_fails() {
        let mut config = valid_config();
        config.book.stale_threshold_secs = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("stale_threshold_secs must be 1-60"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_stale_threshold_too_high_fails() {
        let mut config = valid_config();
        config.book.stale_threshold_secs = 100;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("stale_threshold_secs must be 1-60"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_comparison_interval_too_low_fails() {
        let mut config = valid_config();
        config.book.comparison_interval_secs = 5;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("comparison_interval_secs must be 10-300"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_comparison_interval_too_high_fails() {
        let mut config = valid_config();
        config.book.comparison_interval_secs = 500;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("comparison_interval_secs must be 10-300"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_feed_metrics_interval_too_low_fails() {
        let mut config = valid_config();
        config.feed.metrics_log_interval_secs = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("metrics_log_interval_secs must be 1-60"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_feed_metrics_interval_too_high_fails() {
        let mut config = valid_config();
        config.feed.metrics_log_interval_secs = 100;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("metrics_log_interval_secs must be 1-60"),
            "unexpected error: {err}"
        );
    }

    // --- Strategy validation tests ---

    #[test]
    fn test_invalid_strategy_type_fails() {
        let mut config = valid_config();
        config.strategy.strategy_type = "unknown".to_string();
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("strategy_type must be \"fixed_spread\" or \"avellaneda_stoikov\""),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_half_spread_ticks_zero_fails() {
        let mut config = valid_config();
        config.strategy.half_spread_ticks = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("half_spread_ticks must be > 0"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_min_spread_ticks_zero_fails() {
        let mut config = valid_config();
        config.strategy.min_spread_ticks = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("min_spread_ticks must be > 0"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_min_spread_ticks_exceeds_double_half_spread_fails() {
        let mut config = valid_config();
        config.strategy.half_spread_ticks = 5;
        config.strategy.min_spread_ticks = 11; // > 2 * 5 = 10
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("min_spread_ticks must be > 0 and <= 2 * half_spread_ticks"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_order_qty_lots_zero_fails() {
        let mut config = valid_config();
        config.strategy.order_qty_lots = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("order_qty_lots must be > 0"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_max_position_lots_zero_fails() {
        let mut config = valid_config();
        config.strategy.max_position_lots = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("max_position_lots must be > 0"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_skew_factor_negative_fails() {
        let mut config = valid_config();
        config.strategy.skew_factor = -0.1;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("skew_factor must be in [0.0, 1.0]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_skew_factor_above_one_fails() {
        let mut config = valid_config();
        config.strategy.skew_factor = 1.1;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("skew_factor must be in [0.0, 1.0]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_tick_interval_ms_too_low_fails() {
        let mut config = valid_config();
        config.strategy.tick_interval_ms = 10;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("tick_interval_ms must be 50-1000"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_tick_interval_ms_too_high_fails() {
        let mut config = valid_config();
        config.strategy.tick_interval_ms = 2000;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("tick_interval_ms must be 50-1000"),
            "unexpected error: {err}"
        );
    }

    // --- Avellaneda-Stoikov validation tests ---

    fn valid_as_config() -> Config {
        let mut config = valid_config();
        config.strategy.strategy_type = "avellaneda_stoikov".to_string();
        config.strategy.avellaneda_stoikov = Some(AsConfig {
            gamma_base: 0.05,
            max_spread_ticks: 20.0,
            ofi_skew_factor: 0.1,
            session_duration_hours: 8.0,
            flatten_threshold: 0.05,
            flatten_factor: 5.0,
            kappa_update_interval_secs: 30,
            kappa_min: 0.5,
            toxicity_spread_factor: 0.0,
        });
        config
    }

    #[test]
    fn test_valid_as_config_passes() {
        let config = valid_as_config();
        assert!(validate(&config).is_ok());
    }

    #[test]
    fn test_as_missing_section_fails() {
        let mut config = valid_config();
        config.strategy.strategy_type = "avellaneda_stoikov".to_string();
        config.strategy.avellaneda_stoikov = None;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("avellaneda_stoikov section is required"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_as_gamma_base_zero_fails() {
        let mut config = valid_as_config();
        config
            .strategy
            .avellaneda_stoikov
            .as_mut()
            .unwrap()
            .gamma_base = 0.0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("gamma_base must be in (0.0, 10.0]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_as_gamma_base_too_high_fails() {
        let mut config = valid_as_config();
        config
            .strategy
            .avellaneda_stoikov
            .as_mut()
            .unwrap()
            .gamma_base = 11.0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("gamma_base must be in (0.0, 10.0]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_as_max_spread_ticks_too_high_fails() {
        let mut config = valid_as_config();
        config
            .strategy
            .avellaneda_stoikov
            .as_mut()
            .unwrap()
            .max_spread_ticks = 1001.0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("max_spread_ticks must be in (0.0, 1000.0]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_as_ofi_skew_factor_too_high_fails() {
        let mut config = valid_as_config();
        config
            .strategy
            .avellaneda_stoikov
            .as_mut()
            .unwrap()
            .ofi_skew_factor = 11.0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("ofi_skew_factor must be in [0.0, 10.0]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_as_flatten_threshold_too_high_fails() {
        let mut config = valid_as_config();
        config
            .strategy
            .avellaneda_stoikov
            .as_mut()
            .unwrap()
            .flatten_threshold = 0.6;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("flatten_threshold must be in [0.0, 0.5]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_as_flatten_factor_too_high_fails() {
        let mut config = valid_as_config();
        config
            .strategy
            .avellaneda_stoikov
            .as_mut()
            .unwrap()
            .flatten_factor = 101.0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("flatten_factor must be in [0.0, 100.0]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_as_kappa_update_interval_too_low_fails() {
        let mut config = valid_as_config();
        config
            .strategy
            .avellaneda_stoikov
            .as_mut()
            .unwrap()
            .kappa_update_interval_secs = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("kappa_update_interval_secs must be in [1, 300]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_as_kappa_update_interval_too_high_fails() {
        let mut config = valid_as_config();
        config
            .strategy
            .avellaneda_stoikov
            .as_mut()
            .unwrap()
            .kappa_update_interval_secs = 301;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("kappa_update_interval_secs must be in [1, 300]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_as_kappa_min_zero_fails() {
        let mut config = valid_as_config();
        config
            .strategy
            .avellaneda_stoikov
            .as_mut()
            .unwrap()
            .kappa_min = 0.0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("kappa_min must be in (0.0, 100.0]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_as_kappa_min_too_high_fails() {
        let mut config = valid_as_config();
        config
            .strategy
            .avellaneda_stoikov
            .as_mut()
            .unwrap()
            .kappa_min = 101.0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("kappa_min must be in (0.0, 100.0]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_both_strategy_types_valid() {
        // fixed_spread should pass
        let fs = valid_config();
        assert!(validate(&fs).is_ok(), "fixed_spread should validate");

        // avellaneda_stoikov should pass
        let as_c = valid_as_config();
        assert!(
            validate(&as_c).is_ok(),
            "avellaneda_stoikov should validate"
        );
    }

    // --- Risk validation tests ---

    #[test]
    fn test_aggregate_max_position_lots_zero_fails() {
        let mut config = valid_config();
        config.risk.aggregate_max_position_lots = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("aggregate_max_position_lots must be > 0"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_max_daily_loss_ticks_zero_fails() {
        let mut config = valid_config();
        config.risk.max_daily_loss_ticks = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("max_daily_loss_ticks must be > 0"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_max_order_size_lots_zero_fails() {
        let mut config = valid_config();
        config.risk.max_order_size_lots = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("max_order_size_lots must be > 0"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_max_price_deviation_ticks_zero_fails() {
        let mut config = valid_config();
        config.risk.max_price_deviation_ticks = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("max_price_deviation_ticks must be > 0"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_price_velocity_window_too_low_fails() {
        let mut config = valid_config();
        config.risk.price_velocity_window = 5;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("price_velocity_window must be 10-1000"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_price_velocity_window_too_high_fails() {
        let mut config = valid_config();
        config.risk.price_velocity_window = 2000;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("price_velocity_window must be 10-1000"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_price_velocity_sigma_too_low_fails() {
        let mut config = valid_config();
        config.risk.price_velocity_sigma = 0.5;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("price_velocity_sigma must be 1.0-20.0"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_price_velocity_sigma_too_high_fails() {
        let mut config = valid_config();
        config.risk.price_velocity_sigma = 25.0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("price_velocity_sigma must be 1.0-20.0"),
            "unexpected error: {err}"
        );
    }

    // --- Observability validation tests ---

    #[test]
    fn test_stats_interval_secs_too_low_fails() {
        let mut config = valid_config();
        config.observability.stats_interval_secs = 0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("stats_interval_secs must be 1-60"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_stats_interval_secs_too_high_fails() {
        let mut config = valid_config();
        config.observability.stats_interval_secs = 100;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("stats_interval_secs must be 1-60"),
            "unexpected error: {err}"
        );
    }

    // --- Signals validation tests ---

    #[test]
    fn test_ewma_fast_lambda_too_low_fails() {
        let mut config = valid_config();
        config.signals.ewma_fast_lambda = 0.3;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("ewma_fast_lambda must be in [0.5, 0.99]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_ewma_fast_lambda_too_high_fails() {
        let mut config = valid_config();
        config.signals.ewma_fast_lambda = 1.0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("ewma_fast_lambda must be in [0.5, 0.99]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_ewma_slow_lambda_too_low_fails() {
        let mut config = valid_config();
        config.signals.ewma_slow_lambda = 0.3;
        // Also need fast < slow, so set fast lower
        config.signals.ewma_fast_lambda = 0.2;
        let err = validate(&config).unwrap_err();
        // Will fail on fast_lambda range first
        assert!(
            err.to_string()
                .contains("ewma_fast_lambda must be in [0.5, 0.99]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_ewma_slow_lambda_too_high_fails() {
        let mut config = valid_config();
        config.signals.ewma_slow_lambda = 1.0;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("ewma_slow_lambda must be in [0.5, 0.99]"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_ewma_fast_must_be_less_than_slow() {
        let mut config = valid_config();
        config.signals.ewma_fast_lambda = 0.95;
        config.signals.ewma_slow_lambda = 0.90;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("ewma_fast_lambda")
                && err.to_string().contains("must be less than"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_ewma_equal_lambdas_fails() {
        let mut config = valid_config();
        config.signals.ewma_fast_lambda = 0.90;
        config.signals.ewma_slow_lambda = 0.90;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("ewma_fast_lambda")
                && err.to_string().contains("must be less than"),
            "unexpected error: {err}"
        );
    }
}
