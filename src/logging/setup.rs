use tracing_subscriber::{fmt, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

use crate::config::settings::LoggingConfig;

/// Initialize the tracing logging infrastructure.
///
/// Sets up a global subscriber with:
/// - An `EnvFilter` (honors `RUST_LOG` env var, falls back to `config.level`)
/// - A console `fmt` layer with target, thread IDs, level, and ANSI colors
/// - An optional JSON file layer with daily rotation (if `config.json_file` is true)
///
/// Returns an `Option<WorkerGuard>` that MUST be held alive for the duration of the
/// program when JSON file logging is enabled. Dropping the guard flushes and closes
/// the non-blocking writer.
pub fn init_logging(config: &LoggingConfig) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    // Build env filter: prefer RUST_LOG env var, fall back to config
    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(&config.level));

    // Console layer: human-readable output
    let console_layer = fmt::layer()
        .with_target(true)
        .with_thread_ids(true)
        .with_level(true)
        .with_ansi(true);

    // Optional JSON file layer with daily rotation
    let (json_layer, guard) = if config.json_file {
        std::fs::create_dir_all(&config.log_dir).expect("failed to create log directory");

        let file_appender = tracing_appender::rolling::daily(&config.log_dir, "hft_v2.log");
        let (non_blocking, worker_guard) = tracing_appender::non_blocking(file_appender);

        let json_layer = fmt::layer()
            .json()
            .with_writer(non_blocking);

        (Some(json_layer), Some(worker_guard))
    } else {
        (None, None)
    };

    // Compose and install the global subscriber
    tracing_subscriber::registry()
        .with(env_filter)
        .with(console_layer)
        .with(json_layer)
        .init();

    guard
}

#[cfg(test)]
mod tests {
    use tracing_subscriber::EnvFilter;

    #[test]
    fn test_env_filter_parses_valid_directive() {
        // Verify that our config-style filter directives parse correctly
        let filter = EnvFilter::new("info,hft_v2=debug");
        // If parsing failed, EnvFilter::new would have fallen back to a default.
        // We verify the filter is usable by converting to string representation.
        let display = format!("{filter}");
        assert!(
            display.contains("info") || display.contains("hft_v2"),
            "EnvFilter should parse 'info,hft_v2=debug', got: {display}"
        );
    }

    #[test]
    fn test_env_filter_accepts_trace_level() {
        let filter = EnvFilter::new("trace");
        let display = format!("{filter}");
        assert!(
            display.contains("trace"),
            "EnvFilter should parse 'trace', got: {display}"
        );
    }
}
