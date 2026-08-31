use std::sync::{Arc, Mutex};

use anyhow::Result;
use tokio::time::Duration;

use hft_v2::book::book::ArrayOrderBook;
use hft_v2::engine::state::PersistedState;
use hft_v2::execution::rest_client::BybitRestClient;
use hft_v2::feed::TradeBuffer;
use hft_v2::feed::health::FeedHealthMonitor;
use hft_v2::feed::private_ws::{OrderUpdate, connect_private_ws};
use hft_v2::risk::kill_switch::KillSwitch;
use hft_v2::risk::margin_monitor::WalletData;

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
    tracing::info!(has_api_key = creds.has_keys(), "Credentials loaded");

    // 5. Sync clock with Bybit
    match hft_v2::feed::clock::sync_clock(&config.exchange.rest_url).await {
        Ok(offset) => tracing::info!(offset_ms = offset, "Clock sync successful"),
        Err(e) => tracing::warn!(error = %e, "Clock sync failed, using local time"),
    }

    let is_paper_mode = config.paper.mode == "paper";

    // 6. Check credentials requirement based on mode
    if !is_paper_mode && !creds.has_keys() {
        tracing::error!(
            "API credentials required for live market making. \
             Set BYBIT_API_KEY and BYBIT_API_SECRET in .env"
        );
        return Ok(());
    }

    if is_paper_mode {
        tracing::info!("Starting in PAPER TRADING mode -- no real orders will be submitted");
    }

    // 7. Ensure data directories exist
    std::fs::create_dir_all(&config.paper.trade_log_dir)?;
    std::fs::create_dir_all(&config.persistence.state_dir)?;

    // 8. Create shared state
    let kill_switch = KillSwitch::new();

    let book = Arc::new(Mutex::new(ArrayOrderBook::new(
        config.symbol.tick_size,
        config.symbol.lot_size,
    )));

    let health_monitor = Arc::new(Mutex::new(FeedHealthMonitor::new(
        config.book.stale_threshold_secs,
    )));

    let trade_buffer = Arc::new(Mutex::new(TradeBuffer::new(1024)));

    // 9. Process-start epoch for nanosecond timestamps
    let epoch = std::time::Instant::now();

    // 10. Create SPSC ring buffers
    let spsc_capacity = config.performance.spsc_capacity;
    let (event_producer, event_consumer) = rtrb::RingBuffer::new(spsc_capacity);
    let (command_producer, command_consumer) = rtrb::RingBuffer::new(spsc_capacity);
    let (feedback_producer, feedback_consumer) = rtrb::RingBuffer::new(256);

    tracing::info!(
        event_capacity = spsc_capacity,
        command_capacity = spsc_capacity,
        feedback_capacity = 256,
        "SPSC ring buffers created"
    );

    // 11. Spawn public WebSocket feed task (SPSC mode: pushes HotPathEvent)
    let feed_config = config.clone();
    let feed_book = Arc::clone(&book);
    let feed_health = Arc::clone(&health_monitor);
    let feed_trade_buffer = Arc::clone(&trade_buffer);
    let feed_epoch = epoch;
    let feed_handle = tokio::spawn(async move {
        if let Err(e) = hft_v2::feed::client::run_feed_spsc(
            &feed_config,
            feed_book,
            feed_health,
            feed_trade_buffer,
            event_producer,
            feed_epoch,
        )
        .await
        {
            tracing::error!(error = %e, "Public feed task error");
        }
    });

    // 12. Mode-dependent: private WS, order channel, and wallet channel
    let order_rx: Option<tokio::sync::mpsc::UnboundedReceiver<OrderUpdate>>;
    let wallet_rx: Option<tokio::sync::mpsc::UnboundedReceiver<WalletData>>;
    let has_margin_config = config.risk.margin.is_some();

    if is_paper_mode {
        // Paper mode: no private WebSocket, no order channel
        order_rx = None;
        wallet_rx = None;
    } else {
        // Live mode: spawn private WebSocket task
        let (order_tx, rx) = tokio::sync::mpsc::unbounded_channel::<OrderUpdate>();
        order_rx = Some(rx);

        // Create wallet channel if margin monitoring is configured
        let (wallet_tx_opt, wrx) = if has_margin_config {
            let (wtx, wrx) = tokio::sync::mpsc::unbounded_channel::<WalletData>();
            (Some(wtx), Some(wrx))
        } else {
            (None, None)
        };
        wallet_rx = wrx;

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
                    wallet_tx_opt.clone(),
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
    }

    // 13. Crash recovery: load persisted state and reconcile with exchange
    let symbol = config.symbol.name.clone();
    let rest_client_for_recovery: Option<BybitRestClient> = if !is_paper_mode {
        let api_key = creds.api_key.as_deref().unwrap_or("");
        let api_secret = creds.api_secret.as_deref().unwrap_or("");
        Some(BybitRestClient::new(
            config.exchange.rest_url.clone(),
            api_key.to_string(),
            api_secret.to_string(),
            config.exchange.recv_window_ms,
        ))
    } else {
        None
    };

    let initial_state = if !is_paper_mode {
        // Live mode: recover state from disk and reconcile with exchange
        let rc = rest_client_for_recovery.as_ref().unwrap();
        match hft_v2::engine::recovery::recover_state(
            &config,
            rc,
            &symbol,
            config.symbol.lot_size,
            config.symbol.tick_size,
        )
        .await
        {
            Ok(state) => {
                tracing::info!(
                    position = state.position_lots,
                    pnl = state.realized_pnl_ticks,
                    "State recovered and reconciled"
                );
                state
            }
            Err(e) => {
                tracing::warn!(error = %e, "Recovery failed, starting fresh");
                PersistedState::new(&symbol)
            }
        }
    } else {
        // Paper mode: try to load previous paper session, or start fresh
        PersistedState::load(&config.persistence.state_dir).unwrap_or_else(|_| {
            tracing::info!("No persisted paper state, starting fresh");
            PersistedState::new(&symbol)
        })
    };

    // 14. DCP activation (live mode only, after private WS connects)
    if !is_paper_mode
        && config.exchange.dcp_window_secs > 0
        && let Some(ref rc) = rest_client_for_recovery
    {
        match rc.set_dcp(config.exchange.dcp_window_secs).await {
            Ok(()) => tracing::info!(
                window_secs = config.exchange.dcp_window_secs,
                "Bybit DCP configured"
            ),
            Err(e) => tracing::warn!(
                error = %e,
                "Failed to configure DCP (orders will NOT auto-cancel on disconnect)"
            ),
        }
    }

    // 15. Spawn strategy thread on dedicated std::thread
    let strategy_kill_active = kill_switch.active_flag();
    let strategy_config = config.clone();
    let strategy_epoch = epoch;
    let strategy_handle = std::thread::Builder::new()
        .name("strategy-hot".to_string())
        .spawn(move || {
            hft_v2::engine::hot_path::strategy_hot_loop(
                event_consumer,
                feedback_consumer,
                command_producer,
                strategy_kill_active,
                strategy_config,
                strategy_epoch,
                initial_state,
            );
        })
        .expect("failed to spawn strategy thread");

    tracing::info!("Strategy thread spawned (strategy-hot)");

    // 16. Spawn execution consumer on tokio runtime
    let exec_config = config.clone();
    let exec_creds = creds.clone();
    let exec_symbol = symbol.clone();
    let exec_kill_switch = kill_switch.clone_ref();
    let exec_epoch = epoch;
    let exec_handle = tokio::spawn(async move {
        if let Err(e) = hft_v2::engine::run_execution_consumer(
            command_consumer,
            feedback_producer,
            &exec_config,
            &exec_creds,
            exec_symbol,
            exec_kill_switch,
            order_rx,
            wallet_rx,
            exec_epoch,
        )
        .await
        {
            tracing::error!(error = %e, "Execution consumer error");
        }
    });

    // 17. Enhanced graceful shutdown on SIGINT
    tokio::select! {
        _ = exec_handle => {
            tracing::info!("Execution consumer exited");
        }
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("Ctrl+C received, initiating graceful shutdown");

            // Step 1: Set kill switch (strategy thread sees immediately via AtomicBool)
            kill_switch.trigger("Ctrl+C received");

            // Step 2: Brief delay for kill switch to propagate
            tokio::time::sleep(Duration::from_millis(100)).await;

            // Step 3: Cancel all resting orders (REST, async) -- live mode only
            if !is_paper_mode
                && let Some(ref rc) = rest_client_for_recovery {
                    tracing::info!("Cancelling all resting orders");
                    if let Err(e) = rc.cancel_all_orders(&symbol).await {
                        tracing::error!(error = %e, "Failed to cancel orders during shutdown");
                    }
                }

            // Step 4: Wait for strategy thread to join (with 3-second timeout)
            //   strategy_hot_loop exits quickly after seeing kill switch,
            //   persists state on exit (and via StateGuard Drop on panic).
            let join_start = std::time::Instant::now();
            let thread_panicked;
            loop {
                if strategy_handle.is_finished() {
                    match strategy_handle.join() {
                        Ok(()) => {
                            tracing::info!("Strategy thread joined cleanly");
                            thread_panicked = false;
                        }
                        Err(e) => {
                            tracing::error!("Strategy thread panicked: {:?}", e);
                            thread_panicked = true;
                        }
                    }
                    break;
                }
                if join_start.elapsed().as_secs() >= 3 {
                    tracing::warn!("Strategy thread did not exit within 3 seconds");
                    thread_panicked = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }

            // Step 5: If strategy thread panicked or timed out, state may need recovery.
            // The StateGuard Drop impl inside strategy_hot_loop ensures state is saved
            // even on panic (during stack unwinding). Log a warning if it didn't exit cleanly.
            if thread_panicked {
                tracing::warn!(
                    "Strategy thread did not exit cleanly -- \
                     StateGuard Drop should have saved state"
                );
            }

            // Step 6: Abort feed tasks (closes WebSocket connections)
            feed_handle.abort();
        }
    }

    // 18. Final cleanup
    // (_log_guard drops at end of main, flushing logs)
    tracing::info!("HFT Engine shutdown complete");
    Ok(())
}
