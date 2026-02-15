# Project State

## Project Reference

See: .planning/PROJECT.md (updated 2026-02-15)

**Core value:** The shared signal infrastructure computed once per tick and consumed by all strategies must be correct, fast, and zero-allocation -- everything else builds on this foundation
**Current focus:** Phase 2 - Order Book and Basic Execution

## Current Position

Phase: 2 of 6 (Order Book and Basic Execution)
Plan: 3 of 4 in current phase
Status: In Progress
Last activity: 2026-02-15 -- Plan 02-03 complete: Execution layer with REST client, order state machine, rate limiter, self-match prevention, reconciliation

Progress: [████░░░░░░] 33%

## Performance Metrics

**Velocity:**
- Total plans completed: 5
- Average duration: 7.8 min
- Total execution time: 0.7 hours

**By Phase:**

| Phase | Plans | Total | Avg/Plan |
|-------|-------|-------|----------|
| 01-foundation | 3/3 | 13 min | 4.3 min |
| 02-order-book | 2/4 | 27 min | 13.5 min |

**Recent Trend:**
- Last 5 plans: 01-02 (2 min), 01-03 (5 min), 02-01 (13 min), 02-03 (14 min)
- Trend: increasing (more complex implementations in Phase 2)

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

### Pending Todos

None yet.

### Blockers/Concerns

- ~~[Research]: Bybit V5 API specifics~~ RESOLVED by Phase 1 research -- all endpoints, message formats, and protocols verified against official V5 docs
- [Research]: VPIN calibration for crypto perpetuals lacks established parameter values -- will need empirical tuning in Phase 4
- [Research]: Queue model for Bybit L2 data (aggregated depth, not order-by-order) needs validation in Phase 4

## Session Continuity

Last session: 2026-02-15
Stopped at: Completed 02-03-PLAN.md (Execution layer: REST client, order state machine, rate limiter, self-match, reconciliation). Next: 02-02 or 02-04 (remaining Phase 2 plans)
Resume file: None
