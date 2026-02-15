use std::sync::{Arc, Mutex};

use anyhow::Result;
use tokio::time::Duration;

use hft_v2::book::book::ArrayOrderBook;
use hft_v2::feed::health::FeedHealthMonitor;
use hft_v2::feed::private_ws::{connect_private_ws, OrderUpdate};
use hft_v2::risk::kill_switch::KillSwitch;

#[tokio::main]
async fn main() -> Result<()> {
    // 1. Load configuration
    let config = hft_v2::config::Config::load("config.toml")?;

    // 2. Initialize logging
    let _log_guard = hft_v2::logging::init_logging(&config.logging);

    // 3. Load credentials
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

    // 6. Require credentials for Phase 3 market making
    if !creds.has_keys() {
        tracing::error!(
            "API credentials required for market making. \
             Set BYBIT_API_KEY and BYBIT_API_SECRET in .env"
        );
        return Ok(());
    }

    // 7. Create shared state
    let kill_switch = KillSwitch::new();

    let book = Arc::new(Mutex::new(ArrayOrderBook::new(
        config.symbol.tick_size,
        config.symbol.lot_size,
    )));

    let health_monitor = Arc::new(Mutex::new(FeedHealthMonitor::new(
        config.book.stale_threshold_secs,
    )));

    let (order_tx, order_rx) =
        tokio::sync::mpsc::unbounded_channel::<OrderUpdate>();

    // 8. Spawn public WebSocket feed task (shared book + health monitor)
    let feed_config = config.clone();
    let feed_book = Arc::clone(&book);
    let feed_health = Arc::clone(&health_monitor);
    let feed_handle = tokio::spawn(async move {
        if let Err(e) = hft_v2::feed::client::run_feed_shared(
            &feed_config,
            feed_book,
            feed_health,
        )
        .await
        {
            tracing::error!(error = %e, "Public feed task error");
        }
    });

    // 9. Spawn private WebSocket task (reconnects on disconnect)
    let private_ws_url = config.exchange.ws_private_url.clone();
    let private_api_key = creds.api_key.clone().unwrap_or_default();
    let private_api_secret = creds.api_secret.clone().unwrap_or_default();
    let private_order_tx = order_tx.clone();
    let _private_ws_handle = tokio::spawn(async move {
        loop {
            tracing::info!("Connecting to private WebSocket");
            match connect_private_ws(
                &private_ws_url,
                &private_api_key,
                &private_api_secret,
                private_order_tx.clone(),
            )
            .await
            {
                Ok(()) => {
                    tracing::info!("Private WebSocket disconnected, reconnecting");
                }
                Err(e) => {
                    tracing::error!(error = %e, "Private WebSocket error");
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });

    // 10. Run strategy loop (blocking until kill switch or shutdown)
    let strategy_kill_switch = kill_switch.clone_ref();
    let strategy_book = Arc::clone(&book);
    let strategy_health = Arc::clone(&health_monitor);
    let strategy_config = config.clone();
    let strategy_creds = creds.clone();
    let strategy_handle = tokio::spawn(async move {
        if let Err(e) = hft_v2::engine::run_strategy_loop(
            &strategy_config,
            strategy_book,
            strategy_health,
            strategy_kill_switch,
            order_rx,
            &strategy_creds,
        )
        .await
        {
            tracing::error!(error = %e, "Strategy loop error");
        }
    });

    // 11. SIGINT handler + strategy loop await
    tokio::select! {
        _ = strategy_handle => {
            tracing::info!("Strategy loop exited");
        }
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("SIGINT received, triggering kill switch");
            kill_switch.trigger("SIGINT received");
            // Wait briefly for strategy loop to finish cleanup (cancel_all_orders)
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    // 12. Final cleanup
    feed_handle.abort();
    tracing::info!("HFT Engine shutdown complete");
    Ok(())
}
