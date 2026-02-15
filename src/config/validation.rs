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

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::settings::{ExchangeConfig, LoggingConfig, SymbolConfig};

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
                tick_size: 0.01,
                lot_size: 0.001,
            },
            logging: LoggingConfig {
                level: "info,hft_v2=debug".to_string(),
                json_file: false,
                log_dir: "./logs".to_string(),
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
        assert!((config.symbol.tick_size - 0.01).abs() < f64::EPSILON);
        assert!((config.symbol.lot_size - 0.001).abs() < f64::EPSILON);
    }

    #[test]
    fn test_tick_size_recip() {
        let config = valid_config();
        assert!((config.symbol.tick_size_recip() - 100.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_lot_size_recip() {
        let config = valid_config();
        assert!((config.symbol.lot_size_recip() - 1000.0).abs() < f64::EPSILON);
    }
}
