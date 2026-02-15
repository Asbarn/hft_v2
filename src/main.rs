use anyhow::Result;

#[tokio::main]
async fn main() -> Result<()> {
    // 1. Load configuration
    let config = hft_v2::config::Config::load("config.toml")?;

    // 2. Initialize logging
    let _log_guard = hft_v2::logging::init_logging(&config.logging);

    // 3. Load credentials (optional in Phase 1)
    let creds = hft_v2::config::Credentials::load();

    // 4. Log startup info
    config.log_startup_info(creds.has_keys());
    tracing::info!(
        has_api_key = creds.has_keys(),
        "Credentials loaded"
    );

    // 5. Sync clock with Bybit
    match hft_v2::feed::clock::sync_clock(&config.exchange.rest_url).await {
        Ok(offset) => tracing::info!(offset_ms = offset, "Clock sync successful"),
        Err(e) => tracing::warn!(error = %e, "Clock sync failed, using local time"),
    }

    // 6. Run WebSocket feed (with Ctrl+C handling)
    tokio::select! {
        result = hft_v2::feed::client::run_feed(&config) => {
            match result {
                Ok(()) => tracing::info!("Feed loop exited"),
                Err(e) => tracing::error!(error = %e, "Feed loop error"),
            }
        }
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("Ctrl+C received, shutting down gracefully");
        }
    }

    tracing::info!("HFT Engine shutdown complete");
    Ok(())
}
