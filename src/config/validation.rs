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
        config.feed.metrics_log_interval_secs >= 1
            && config.feed.metrics_log_interval_secs <= 60,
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

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::settings::{BookConfig, ExchangeConfig, ExecutionConfig, FeedConfig, LoggingConfig, StrategyConfig, SymbolConfig};

    fn valid_config() -> Config {
        Config {
            exchange: ExchangeConfig {
                ws_public_url: "wss://stream.bybit.com/v5/public/linear".to_string(),
                rest_url: "https://api-demo.bybit.com".to_string(),
                ws_private_url: "wss://stream-demo.bybit.com/v5/private".to_string(),
                recv_window_ms: 5000,
            },
            symbol: SymbolConfig {
                name: "BTCUSDT".to_string(),
                tick_size: 0.10,
                lot_size: 0.001,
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
                tick_interval_ms: 100,
            },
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
            err.to_string().contains("recv_window_ms must be 1000-10000"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_recv_window_too_high_fails() {
        let mut config = valid_config();
        config.exchange.recv_window_ms = 20000;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string().contains("recv_window_ms must be 1000-10000"),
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
        assert!(config.is_ok(), "Failed to load config.toml: {:?}", config.err());
        let config = config.unwrap();
        assert_eq!(config.symbol.name, "BTCUSDT");
        assert!((config.symbol.tick_size - 0.10).abs() < f64::EPSILON);
        assert!((config.symbol.lot_size - 0.001).abs() < f64::EPSILON);
        assert_eq!(config.execution.reconciliation_interval_secs, 30);
        assert_eq!(config.execution.create_rate_limit, 10);
        assert_eq!(config.book.stale_threshold_secs, 5);
        assert_eq!(config.book.comparison_interval_secs, 30);
        assert!(config.feed.raw_log_enabled);
        assert_eq!(config.feed.raw_log_dir, "./data");
        assert_eq!(config.feed.metrics_log_interval_secs, 5);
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
            err.to_string()
                .contains("create_rate_limit must be 1-100"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_cancel_rate_limit_too_high_fails() {
        let mut config = valid_config();
        config.execution.cancel_rate_limit = 200;
        let err = validate(&config).unwrap_err();
        assert!(
            err.to_string()
                .contains("cancel_rate_limit must be 1-100"),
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
}
