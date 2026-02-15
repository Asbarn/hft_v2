---
phase: 02-order-book-and-basic-execution
plan: 03
subsystem: execution
tags: [bybit, hmac-sha256, rest-api, order-state-machine, rate-limiter, self-match-prevention, reconciliation]

# Dependency graph
requires:
  - phase: 01-foundation-and-connectivity
    provides: "Core types (Price, Quantity, Side, Timestamp), OrderIdGenerator, clock sync, credentials, reqwest"
provides:
  - "Order lifecycle state machine with type-safe transitions (OrderState enum)"
  - "BybitRestClient with HMAC-SHA256 signing for authenticated REST API calls"
  - "ExecutionEngine managing order tracking with submit/amend/cancel operations"
  - "Token-bucket RateLimiter with 80% safety margin for exchange rate limits"
  - "Self-match prevention rejecting orders that would cross the spread"
  - "Position Reconciler comparing internal vs exchange-reported positions"
  - "ExecutionConfig section in config.toml with rate limits and reconciliation interval"
affects: [03-strategy, 04-signals, 06-optimization]

# Tech tracking
tech-stack:
  added: []
  patterns:
    - "Enum-based state machine with transition methods returning Result"
    - "HMAC-SHA256 signing: timestamp+api_key+recv_window+payload"
    - "Circular buffer sliding window rate limiter"
    - "Self-throttled reconciliation (callers invoke freely, method checks elapsed time)"

key-files:
  created:
    - "src/execution/mod.rs"
    - "src/execution/order.rs"
    - "src/execution/rest_client.rs"
    - "src/execution/engine.rs"
    - "src/execution/reconciliation.rs"
    - "src/risk/mod.rs"
    - "src/risk/rate_limiter.rs"
    - "src/risk/self_match.rs"
  modified:
    - "src/lib.rs"
    - "src/config/settings.rs"
    - "src/config/validation.rs"
    - "config.toml"

key-decisions:
  - "Order state transitions return Result<OrderState, &str> for runtime validation (compile-time prevention not feasible with enum)"
  - "Rate limiter uses strict < for window boundary (timestamp at cutoff kept in window) to prevent off-by-one"
  - "Reconciler position tracking uses i64 in lots (positive=long, negative=short) with hardcoded 1000x multiplier for lot_size=0.001"
  - "Self-match check is a heuristic (client-side); exchange SMP (CancelBySmp) is the server-side safety net"
  - "Reconciliation struct and logic are Phase 2; periodic invocation deferred to Phase 3 strategy loop"

patterns-established:
  - "OrderState enum: each variant carries relevant data (timestamps, IDs). Transition methods consume self and return new state."
  - "REST client signing pattern: sign(timestamp_ms, payload) -> hex string. POST uses JSON body, GET uses query string as payload."
  - "Rate limiter pattern: try_acquire() returns bool, try_acquire_at(ms) for deterministic testing."
  - "Self-match pattern: check_self_match(side, price, best_bid, best_ask) -> Result<(), &str>"

# Metrics
duration: 14min
completed: 2026-02-15
---

# Phase 2 Plan 3: Execution Layer Summary

**Bybit V5 REST execution layer with HMAC-SHA256 auth, enum-based order state machine, sliding-window rate limiter, and client-side self-match prevention**

## Performance

- **Duration:** 14 min
- **Started:** 2026-02-15T15:35:38Z
- **Completed:** 2026-02-15T15:49:26Z
- **Tasks:** 2
- **Files modified:** 12

## Accomplishments
- Order lifecycle state machine (Created->Sent->Acked->PartialFill->Filled/Cancelled/Rejected) with 12 unit tests
- BybitRestClient with HMAC-SHA256 signing, place/amend/cancel/get_positions/get_open_orders endpoints
- ExecutionEngine orchestrating self-match check, rate limiting, REST submission, and order tracking
- Sliding-window rate limiter with circular buffer and 80% safety margin (8/s effective from 10/s limit)
- Self-match prevention rejecting buys >= ask and sells <= bid before REST submission
- Position Reconciler with self-throttled reconcile(), mismatch detection, and 2-cycle auto-reset
- ExecutionConfig in config.toml with validation (reconciliation_interval_secs 10-300, rate limits 1-100)
- 57 new tests across all modules (108 total project tests pass)

## Task Commits

Each task was committed atomically:

1. **Task 1: Order state machine, REST client with HMAC signing, rate limiter, and self-match prevention** - `0692261` (feat)
2. **Task 2: Execution engine, position reconciliation, and execution config** - `2af7854` (feat, bundled with parallel book plan commit)

## Files Created/Modified
- `src/execution/mod.rs` - Module declarations for order, rest_client, engine, reconciliation
- `src/execution/order.rs` - Order struct, OrderState enum with lifecycle transitions, Urgency enum
- `src/execution/rest_client.rs` - BybitRestClient with HMAC signing, all request/response types
- `src/execution/engine.rs` - ExecutionEngine with submit_order, cancel_order, amend_order, order tracking
- `src/execution/reconciliation.rs` - Reconciler with position tracking and exchange comparison
- `src/risk/mod.rs` - Module declarations for rate_limiter, self_match
- `src/risk/rate_limiter.rs` - Sliding-window RateLimiter with circular buffer
- `src/risk/self_match.rs` - check_self_match function preventing spread crossing
- `src/lib.rs` - Added `pub mod execution` and `pub mod risk`
- `src/config/settings.rs` - Added ExecutionConfig struct to Config
- `src/config/validation.rs` - Added execution config validation rules and tests
- `config.toml` - Added [execution] section with rate limits and reconciliation interval

## Decisions Made
- **Rate limiter boundary condition:** Used strict `<` comparison (not `<=`) when purging expired timestamps. An entry exactly at the window boundary is kept, preventing off-by-one issues at the expense of slightly conservative limiting.
- **Reconciler position multiplier:** Hardcoded 1000x multiplier for converting exchange position size (e.g., "0.100" BTC) to lots. This matches lot_size=0.001 for BTCUSDT. Future symbols with different lot sizes will need parameterization.
- **Phase 2 reconciliation scope:** Reconciler struct, logic, and unit tests are delivered. Periodic invocation from a running loop is deferred to Phase 3 (no strategy loop exists yet in Phase 2).
- **REST response handling:** On retCode != 0, orders transition to Rejected state with retMsg as reason. On REST success (retCode=0), orders transition to Acked (treating REST success as exchange acknowledgment). Private WebSocket for true fill tracking is a Phase 3 enhancement.

## Deviations from Plan

### Auto-fixed Issues

**1. [Rule 1 - Bug] Fixed rate limiter head pointer not advancing during purge**
- **Found during:** Task 1 (rate limiter unit tests)
- **Issue:** Circular buffer head pointer was not advanced when purging expired entries, causing all purge operations to check the same (stale) index
- **Fix:** Added `self.head = (self.head + 1) % self.max_requests` in the purge loop
- **Files modified:** src/risk/rate_limiter.rs
- **Verification:** All 7 rate limiter tests pass including sliding window gradual expiry
- **Committed in:** 0692261 (Task 1 commit)

**2. [Rule 1 - Bug] Fixed rate limiter window boundary off-by-one**
- **Found during:** Task 1 (sliding window test)
- **Issue:** Using `<= cutoff` caused entries at exactly the window boundary to be purged prematurely (e.g., at t=60 with 100ms window, entry at t=0 was incorrectly purged since 0 <= 0)
- **Fix:** Changed comparison from `<= cutoff` to `< cutoff` (strict less-than)
- **Files modified:** src/risk/rate_limiter.rs
- **Verification:** test_sliding_window_gradual_expiry passes with boundary-exact timestamps
- **Committed in:** 0692261 (Task 1 commit)

**3. [Rule 1 - Bug] Fixed collapsible-if clippy warning in self_match.rs**
- **Found during:** Task 1 (clippy check)
- **Issue:** Nested `if let Some(ask) = best_ask { if order_price >= ask }` triggered clippy::collapsible_if
- **Fix:** Collapsed to `if let Some(ask) = best_ask && order_price >= ask`
- **Files modified:** src/risk/self_match.rs
- **Verification:** cargo clippy -- -D warnings clean for risk module
- **Committed in:** 0692261 (Task 1 commit)

---

**Total deviations:** 3 auto-fixed (3 Rule 1 bugs)
**Impact on plan:** All auto-fixes were correctness bugs in the rate limiter and a clippy lint. No scope creep.

## Issues Encountered
- A parallel plan executor (02-01 book plan) committed changes that included my uncommitted Task 2 files, bundling execution engine, reconciliation, and config changes into commit 2af7854. This prevented creating a separate atomic commit for Task 2, but all Task 2 code was authored by this execution and is present in the repository.

## User Setup Required
None - no external service configuration required. API keys are loaded from .env file (already set up in Phase 1).

## Next Phase Readiness
- Execution layer is ready for strategy integration (Phase 3)
- ExecutionEngine.submit_order() provides the interface for strategy-to-exchange order flow
- Reconciler.reconcile() is ready to be called from the Phase 3 strategy loop
- Rate limiters are configured with Bybit Demo Trading limits (10/10/20 for create/amend/cancel)
- Position reconciliation struct is fully implemented and unit-tested; periodic calling deferred to Phase 3

---
*Phase: 02-order-book-and-basic-execution*
*Completed: 2026-02-15*
