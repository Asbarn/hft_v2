# Project State

## Project Reference

See: .planning/PROJECT.md (updated 2026-02-15)

**Core value:** The shared signal infrastructure computed once per tick and consumed by all strategies must be correct, fast, and zero-allocation -- everything else builds on this foundation
**Current focus:** Phase 6 COMPLETE -- All 6 phases finished

## Current Position

Phase: 6 of 6 (Hardening and Performance)
Plan: 3 of 3 in current phase (0 remaining)
Status: Phase 06 COMPLETE -- All plans executed
Last activity: 2026-02-16 -- Plan 06-03 complete: State persistence with bincode, crash recovery with exchange reconciliation, Bybit DCP, enhanced graceful shutdown (349 tests passing)

Progress: [██████████] 100%

## Performance Metrics

**Velocity:**
- Total plans completed: 20
- Average duration: 8.2 min
- Total execution time: 2.70 hours

**By Phase:**

| Phase | Plans | Total | Avg/Plan |
|-------|-------|-------|----------|
| 01-foundation | 3/3 | 13 min | 4.3 min |
| 02-order-book | 4/4 | 40 min | 10.0 min |
| 03-market-maker | 3/3 | 26 min | 8.7 min |
| 04-signals | 4/4 | 33 min | 8.3 min |
| 05-avellaneda-stoikov | 3/3 | 21 min | 7.0 min |
| 06-hardening | 3/3 | 30 min | 10.0 min |

**Recent Trend:**
- Last 5 plans: 05-02 (5 min), 06-01 (11 min), 06-02 (9 min), 06-03 (10 min)
- Trend: Hardening phase averaged 10 min/plan -- complex integration work with state persistence, recovery, and shutdown

*Updated after each plan completion*

## Accumulated Context

### Decisions

Decisions are logged in PROJECT.md Key Decisions table.
Recent decisions affecting current work:

- [Roadmap]: Build fixed-spread MM first (Phase 3), swap in A-S pricing later (Phase 5) -- validates pipeline before adding model complexity
- [Roadmap]: Signals deferred to Phase 4 (after basic MM works) -- fixed-spread quoting needs only mid-price, not full signal suite
- [Roadmap]: SPSC and CPU pinning deferred to Phase 6 -- get correctness first, optimize thread architecture last
- [01-01]: Price uses i64 (tick differences can be negative), Quantity uses u64 (always non-negative)
- [01-01]: Sub<Price> returns i64 tick difference, not Price; no Add impl (adding prices is meaningless)
- [01-01]: OrderIdGenerator uses Ordering::Relaxed atomic counter -- sufficient for single-thread monotonicity
- [01-02]: Config validation enforces wss:// prefix on WebSocket URLs for security
- [01-02]: Credentials fully optional (Option<String>) -- missing .env does not crash
- [01-02]: init_logging returns Option<WorkerGuard> -- caller must hold it for non-blocking writer lifetime
- [01-02]: log_startup_info takes has_api_key bool -- never logs actual API keys
- [01-03]: Heartbeat task exclusively owns WebSocket sink; subscription sent before split (no Arc<Mutex> needed)
- [01-03]: Clock sync uses timeNano field for millisecond precision (not timeSecond)
- [01-03]: Delta messages at debug level, snapshots at info (prevents log flooding at 50+ msg/sec)
- [01-03]: WsMessage is flat catch-all struct with Optional fields (simpler than tagged enum for Phase 1)
- [01-03]: Backoff resets after connection lasts >60 seconds (distinguishes transient from stable connections)
- [02-01]: ref_price set from integer midpoint of best bid/ask ticks -- truncates toward bid side for 1-tick spreads
- [02-01]: BOOK_DEPTH=10,000 per side covers $1,000 range with tick_size=0.10; 44x headroom
- [02-01]: NO_BEST sentinel = BOOK_DEPTH for branch-free BBO access
- [02-01]: BookMetrics microprice in tick-space (not dollar-space) for consistency
- [02-01]: tick_size corrected from 0.01 to 0.10 for BTCUSDT (verified via live Bybit API)
- [02-03]: Rate limiter uses strict < comparison for window boundary (entry at cutoff kept) -- prevents off-by-one
- [02-03]: Reconciler position uses i64 lots with 1000x multiplier for lot_size=0.001 -- needs parameterization for other symbols
- [02-03]: REST retCode=0 treated as Acked; private WebSocket fill tracking deferred to Phase 3
- [02-03]: Self-match prevention is client-side heuristic; exchange SMP (CancelBySmp) is safety net
- [02-02]: BookMaintainer comparison_interval_secs passed via constructor (config-driven, not hardcoded 30s)
- [02-02]: Server restart detection (u=1) triggers re-initialization regardless of msg_type field
- [02-02]: Drift threshold is 2 ticks -- stricter would cause false positives from normal market movement
- [02-02]: Periodic REST checks use elapsed-time guards in message loop (not separate tokio tasks)
- [02-02]: BookMetrics logged in dollar-space (ticks * tick_size) at info level every 5s for readability
- [02-04]: WsMessage.data changed to serde_json::Value with typed accessors for multi-topic support
- [02-04]: TradeBuffer capacity=1024 stores last 1024 trades for Phase 4 signal computation
- [02-04]: RawMessageLogger flushes every 1000 messages (not time-based) for write batching
- [02-04]: FeedConfig metrics_log_interval_secs replaces hardcoded constant (config-driven)
- [03-01]: StrategyConfig.max_position_lots co-located in strategy config (not risk) -- strategy needs it for skew and hard limits
- [03-01]: Daily loss tracked in ticks (integer) to avoid f64 drift -- convert to USD only for display
- [03-01]: Min spread floor enforced by proportional scaling of both offsets when effective spread < min_spread_ticks
- [03-01]: Inventory skew formula: -(position/max_position) * skew_factor * half_spread_ticks -- linear, configurable
- [03-02]: KillSwitch uses AtomicBool (Acquire/Release) for hot-path, Mutex<Option<String>> for first-trigger-reason -- separates fast from rare path
- [03-02]: CancellationToken child_token() on clone_ref for async shutdown propagation
- [03-02]: Risk check priority: kill switch > stale data > velocity > daily loss > position > aggregate > fat-finger
- [03-02]: Stale data, velocity breach, and daily loss auto-trigger the kill switch (defense-in-depth)
- [03-02]: PriceVelocityMonitor needs 3+ samples (2+ returns) before computing sigma -- avoids startup false positives
- [03-03]: Arc<Mutex<OrderBook>> shared between feed and strategy tasks with brief lock durations (microseconds)
- [03-03]: run_feed_shared() added alongside original run_feed() to preserve backward compatibility
- [03-03]: QuoteManager tick-size tolerance (>= 1 tick) prevents order churn (MM-08)
- [03-03]: Private WS auth uses 'GET/realtime{expires}' signature format (different from REST)
- [03-03]: Amend-first with cancel-recreate fallback for order reconciliation robustness
- [03-03]: SIGINT handler triggers kill switch with 2-second grace period for cancel_all and log flush
- [04-01]: OFI sign convention: bid improvement = positive delta_bid, OFI = delta_bid - delta_ask
- [04-01]: EWMA warmup count = ceil(1/(1-lambda)): lambda=0.86 needs 8 returns, lambda=0.94 needs 17
- [04-01]: Log-OFI uses ln(1+qty) to dampen extreme order sizes while preserving sign
- [04-01]: BookSignals all_warm = false until both EWMA estimators (fast + slow) report is_warm()
- [04-02]: Exact price matching for fill sim (most conservative for L2 aggregated depth)
- [04-02]: Fill threshold = queue_ahead / fill_probability -- deterministic, not stochastic
- [04-02]: P&L in ticks (i64) to avoid f64 drift, matching risk module daily_pnl_ticks pattern
- [04-02]: TradeLogger flushes every 100 entries for batched I/O without excessive buffering
- [04-02]: PaperConfig.mode field ('paper'/'live') prepares for future mode switching
- [04-03]: SignalEngine::update_from_data takes pre-extracted values to avoid holding book/ticker locks during computation
- [04-03]: Warmup gate logs every 5s (not every tick) to prevent log flooding during warmup period
- [04-03]: Dummy unbounded channel for paper mode order_rx (never yields, clean select! pattern)
- [04-03]: Date string via Howard Hinnant algorithm instead of chrono dependency
- [04-04]: OFI rolling window 50 ticks (5s at 100ms) -- standard Cont et al. accumulation for liquid markets
- [04-04]: Running sum pattern (VecDeque + add/subtract) for O(1) per-tick OFI update
- [04-04]: warmup_logged_once boolean flag fires first warmup log immediately, preserving 5s throttle for edge cases
- [05-01]: Kappa derived from spread bounds (Hummingbot approach), not online MLE -- inverts A-S spread formula
- [05-01]: Session auto-resets when tau hits 0.001 floor for rolling 24/7 crypto sessions
- [05-01]: OFI skew additive to reservation price: positive log_ofi shifts UP (sell into buying pressure)
- [05-01]: Conditional validation: fixed_spread fields validated only for fixed_spread strategy type
- [05-01]: AsConfig as Option<> with serde(default) for backward-compatible config extension
- [05-03]: Explicit serde rename per field for accountIMRate/accountMMRate (rename_all=camelCase mishandles consecutive uppercase)
- [05-03]: Margin check at risk priority 1.5 (between kill switch and stale data) -- emergency flatten fires immediately
- [05-03]: REST seeding best-effort for margin state (wallet WS has no snapshot on subscribe, only deltas)
- [05-03]: Base max position stored separately so ReduceLimits -> Normal transition restores original limits
- [05-03]: Optional wallet channel: only created when margin config exists, None for backward compatibility
- [05-02]: on_tick() takes BookSignals param for all strategy variants -- FixedSpread ignores it, A-S uses vol/OFI/microprice
- [05-02]: Config-driven strategy dispatch: match strategy_type string to construct enum variant, fallback to FixedSpread
- [06-01]: Three SPSC buffers (feed->strategy, strategy->exec, exec->strategy) because rtrb is single-producer -- no cloning
- [06-01]: Flat Copy HotPathEvent struct (all fields present, discriminant selects meaningful ones) for zero-allocation SPSC transfer
- [06-01]: Spin-loop with std::hint::spin_loop() on strategy thread -- lowest latency, CPU pinning in Plan 02
- [06-01]: Feed extracts BBO/microprice/imbalances under brief lock then pushes via SPSC -- strategy thread never touches book mutex
- [06-01]: Paper fill simulation uses trade_volume_since_last delta (not direct TradeBuffer access) to avoid mutex on strategy thread
- [06-01]: KillSwitch::active_flag() exposes Arc<AtomicBool> -- only shared mutable state between threads
- [06-02]: HDR histograms use new_with_bounds(1, 1_000_000_000, 3) -- 1ns to 1s, 3 significant figures for sub-microsecond precision
- [06-02]: Latency report every 5s gated behind 100-event counter to avoid Instant::now() syscall overhead on every tick
- [06-02]: alloc_counter as optional dep with count-alloc feature flag -- global allocator swap requires crate-level dependency, not dev-dep
- [06-02]: Record values clamped with .max(1).min(1_000_000_000) instead of saturating_record to avoid panic paths
- [06-02]: Risk check result captured before timestamp to ensure timing includes the full check even on rejection
- [06-03]: Atomic temp-file-and-rename pattern for state writes: prevents corruption if process crashes mid-write
- [06-03]: StateGuard wraps PersistedState and saves on Drop -- ensures persistence even on panic during stack unwinding
- [06-03]: Exchange position is source of truth on recovery: if persisted state disagrees with exchange, exchange wins
- [06-03]: DCP configured at startup after private WS connects -- server-side safety net (best-effort, failure doesn't abort)
- [06-03]: Fixed-size [u8; 16] for symbol name in PersistedState avoids String allocation on save path
- [06-03]: State saves on fills, periodic heartbeat (30s default), and clean shutdown -- NOT on every tick

### Pending Todos

None yet.

### Blockers/Concerns

- ~~[Research]: Bybit V5 API specifics~~ RESOLVED by Phase 1 research -- all endpoints, message formats, and protocols verified against official V5 docs
- [Research]: VPIN calibration for crypto perpetuals lacks established parameter values -- will need empirical tuning in Phase 4
- [Research]: Queue model for Bybit L2 data (aggregated depth, not order-by-order) needs validation in Phase 4

## Session Continuity

Last session: 2026-02-16
Stopped at: Completed 06-03-PLAN.md (State persistence, crash recovery, DCP, graceful shutdown: 349 tests passing). ALL PHASES COMPLETE.
Resume file: None
