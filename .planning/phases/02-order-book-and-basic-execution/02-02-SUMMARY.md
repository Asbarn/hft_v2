---
phase: 02-order-book-and-basic-execution
plan: 02
subsystem: book
tags: [order-book, book-maintenance, gap-detection, rest-resnapshot, feed-health, drift-detection]

# Dependency graph
requires:
  - phase: 02-order-book-and-basic-execution
    provides: "ArrayOrderBook with O(1) array-indexed price levels, snapshot/delta application, BBO tracking, BookMetrics"
  - phase: 01-foundation-and-connectivity
    provides: "WebSocket feed client with reconnection, config system, reqwest HTTP client"
provides:
  - "BookMaintainer: snapshot/delta dispatch, pre-snapshot gating, sequence gap detection, REST re-snapshot recovery, periodic drift comparison"
  - "FeedHealthMonitor: stale data detection with configurable threshold and single-warning behavior"
  - "BookConfig: stale_threshold_secs and comparison_interval_secs with validation"
  - "Wired feed pipeline: WebSocket -> BookMaintainer -> ArrayOrderBook with periodic BookMetrics logging"
affects: [02-04-trade-ticker-feeds, 03-market-making, 04-signals]

# Tech tracking
tech-stack:
  added: []
  patterns:
    - "BookMaintainer owns ArrayOrderBook, dispatches WS messages through handle_orderbook_message"
    - "Sequence gap detection via u-field discontinuity, triggers REST re-snapshot"
    - "Periodic drift comparison: REST BBO vs book BBO with 2-tick threshold"
    - "FeedHealthMonitor single-warning pattern (warned flag prevents log spam)"

key-files:
  created:
    - src/book/maintenance.rs
    - src/feed/health.rs
  modified:
    - src/book/mod.rs
    - src/feed/mod.rs
    - src/feed/client.rs
    - src/config/settings.rs
    - src/config/validation.rs
    - config.toml

key-decisions:
  - "BookMaintainer comparison_interval_secs passed via constructor (not hardcoded 30s) for config-driven behavior"
  - "Server restart detection (u=1) triggers re-initialization regardless of msg_type field"
  - "Drift threshold is 2 ticks (matching 1-tick spread tolerance) -- stricter would cause false positives"
  - "Periodic REST check runs in the message loop (elapsed-time guard), not a separate tokio task -- simpler lifetime management"
  - "BookMetrics logged in dollar-space (mid_price * tick_size) at info level every 5 seconds for human readability"

patterns-established:
  - "BookMaintainer dispatch: run_feed -> connect_and_run -> handle_message -> maintainer.handle_orderbook_message"
  - "Health monitor: record_update on every message, check_stale on every loop iteration"
  - "Periodic checks via elapsed-time guards in message loop (not separate tasks)"

# Metrics
duration: 6min
completed: 2026-02-15
---

# Phase 2 Plan 02: Book Maintenance and Feed Health Summary

**BookMaintainer wired to WebSocket feed with sequence gap detection, REST re-snapshot recovery, periodic drift comparison, and FeedHealthMonitor for stale data detection**

## Performance

- **Duration:** 6 min
- **Started:** 2026-02-15T15:52:11Z
- **Completed:** 2026-02-15T15:57:46Z
- **Tasks:** 3
- **Files modified:** 8

## Accomplishments
- BookMaintainer handles full maintenance lifecycle: snapshot/delta dispatch, pre-snapshot delta gating, sequence gap detection, REST re-snapshot recovery
- Periodic REST snapshot comparison (every 30s configurable) detects book drift with 2-tick threshold and forces re-sync
- FeedHealthMonitor detects stale feed data (5s configurable threshold) with single-warning behavior to prevent log spam
- BookConfig added to config.toml with validation (stale_threshold_secs 1-60, comparison_interval_secs 10-300)
- Feed pipeline fully wired: WebSocket messages dispatched through BookMaintainer to ArrayOrderBook, periodic BookMetrics logged at info level
- 13 new tests (5 maintenance + 4 health + 4 config validation), 121 total project tests pass

## Task Commits

Each task was committed atomically:

1. **Task 1: Implement BookMaintainer with gap detection and REST re-snapshot** - `fc855c0` (feat)
2. **Task 2: Create FeedHealthMonitor and book configuration** - `8acf191` (feat)
3. **Task 3: Wire BookMaintainer and FeedHealthMonitor into the feed pipeline** - `b6c4b65` (feat)

## Files Created/Modified
- `src/book/maintenance.rs` - BookMaintainer: snapshot/delta dispatch, gap detection, REST re-snapshot, drift comparison
- `src/feed/health.rs` - FeedHealthMonitor: stale data detection with configurable threshold
- `src/book/mod.rs` - Added `pub mod maintenance` declaration
- `src/feed/mod.rs` - Added `pub mod health` declaration
- `src/feed/client.rs` - Wired BookMaintainer and FeedHealthMonitor into message loop with periodic checks
- `src/config/settings.rs` - Added BookConfig struct with stale_threshold_secs and comparison_interval_secs
- `src/config/validation.rs` - Added book config validation rules and 4 boundary-condition tests
- `config.toml` - Added [book] section with default values (5s stale, 30s comparison)

## Decisions Made
- **Comparison interval configurable:** BookMaintainer takes comparison_interval_secs via constructor rather than hardcoding 30s, allowing config.toml to drive the behavior.
- **Server restart via u=1:** When data.u == 1, the message is treated as a snapshot regardless of the msg_type field. This handles Bybit server restarts that may arrive as delta-typed messages.
- **2-tick drift threshold:** REST vs book BBO comparison allows up to 2 ticks of drift before triggering re-snapshot. A 1-tick threshold would cause false positives from normal market movement between REST fetch and book state.
- **Elapsed-time guards vs tokio tasks:** Periodic checks (REST re-snapshot, metrics logging) use Instant::now() elapsed checks in the message loop rather than separate spawned tasks. This avoids lifetime complexity with mutable borrows across async tasks.
- **BookMetrics in dollar-space:** Periodic metrics are logged with mid_price and microprice converted to dollar values (ticks * tick_size) for human readability in logs.

## Deviations from Plan

### Auto-fixed Issues

**1. [Rule 1 - Bug] Fixed collapsible-if clippy warning in metrics logging**
- **Found during:** Task 3 (feed pipeline wiring)
- **Issue:** Nested `if maintainer.is_book_ready() { if let Some(metrics) = ... }` triggered clippy::collapsible_if
- **Fix:** Collapsed to `if maintainer.is_book_ready() && let Some(metrics) = ...`
- **Files modified:** src/feed/client.rs
- **Verification:** cargo clippy -- -D warnings passes clean
- **Committed in:** b6c4b65 (Task 3 commit)

---

**Total deviations:** 1 auto-fixed (1 Rule 1 clippy lint)
**Impact on plan:** Trivial style fix required by clippy. No scope creep. Core deliverables implemented exactly as planned.

## Issues Encountered
None - all tasks completed without blocking issues.

## User Setup Required
None - no external service configuration required.

## Next Phase Readiness
- BookMaintainer is ready for Phase 3 strategy integration (provides maintained book state)
- FeedHealthMonitor can be wired into kill-switch logic in Phase 3
- Periodic BookMetrics logging provides mid-price, microprice, spread, and imbalance for strategy consumption
- REST re-snapshot recovery ensures book correctness across sequence gaps and server restarts

## Self-Check: PASSED

- All 8 key files verified present on disk
- Commit fc855c0 (Task 1) verified in git log
- Commit 8acf191 (Task 2) verified in git log
- Commit b6c4b65 (Task 3) verified in git log
- 121 tests passing, clippy clean

---
*Phase: 02-order-book-and-basic-execution*
*Completed: 2026-02-15*
