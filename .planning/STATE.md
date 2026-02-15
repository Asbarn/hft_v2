# Project State

## Project Reference

See: .planning/PROJECT.md (updated 2026-02-15)

**Core value:** The shared signal infrastructure computed once per tick and consumed by all strategies must be correct, fast, and zero-allocation -- everything else builds on this foundation
**Current focus:** Phase 2 Complete -- Ready for Phase 3 (Market Making Strategy)

## Current Position

Phase: 2 of 6 (Order Book and Basic Execution) -- COMPLETE
Plan: 4 of 4 in current phase (all done)
Status: Phase Complete
Last activity: 2026-02-15 -- Plan 02-04 complete: Trade/ticker feed ingestion, raw logging, Phase 2 fully wired

Progress: [████░░░░░░] 44%

## Performance Metrics

**Velocity:**
- Total plans completed: 7
- Average duration: 7.7 min
- Total execution time: 0.9 hours

**By Phase:**

| Phase | Plans | Total | Avg/Plan |
|-------|-------|-------|----------|
| 01-foundation | 3/3 | 13 min | 4.3 min |
| 02-order-book | 4/4 | 40 min | 10.0 min |

**Recent Trend:**
- Last 5 plans: 02-01 (13 min), 02-03 (14 min), 02-02 (6 min), 02-04 (7 min)
- Trend: Phase 2 plans vary in complexity (6-14 min)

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

### Pending Todos

None yet.

### Blockers/Concerns

- ~~[Research]: Bybit V5 API specifics~~ RESOLVED by Phase 1 research -- all endpoints, message formats, and protocols verified against official V5 docs
- [Research]: VPIN calibration for crypto perpetuals lacks established parameter values -- will need empirical tuning in Phase 4
- [Research]: Queue model for Bybit L2 data (aggregated depth, not order-by-order) needs validation in Phase 4

## Session Continuity

Last session: 2026-02-15
Stopped at: Completed 02-04-PLAN.md (Trade/ticker feed ingestion, raw logging, Phase 2 complete). Next: Phase 3 planning
Resume file: None
