---
phase: 03-minimum-viable-market-maker
plan: 02
subsystem: risk
tags: [risk-management, kill-switch, pre-trade-gate, circuit-breaker, position-limits, fat-finger, daily-loss, price-velocity, atomic-bool, cancellation-token]

# Dependency graph
requires:
  - phase: 03-minimum-viable-market-maker
    plan: 01
    provides: "QuoteIntent struct, StrategyConfig with max_position_lots, RiskConfig, BookConfig"
  - phase: 01-foundation
    provides: "Price/Quantity types, Config loading"
provides:
  - "KillSwitch with AtomicBool fast-path and CancellationToken async shutdown"
  - "RiskManager.check_quote() synchronous pre-trade gate with 8 risk checks"
  - "PriceVelocityMonitor with circular buffer and rolling sigma detection"
  - "RiskRejection typed enum with Display for all rejection reasons"
  - "Daily P&L tracking in integer ticks"
affects: [03-03-integration-wiring, 04-signals, 05-avellaneda-stoikov, 06-optimization]

# Tech tracking
tech-stack:
  added: [tokio-util]
  patterns: [atomic-bool-fast-path, first-trigger-wins, defense-in-depth-risk-checks, synchronous-pre-trade-gate]

key-files:
  created:
    - src/risk/kill_switch.rs
    - src/risk/pre_trade.rs
  modified:
    - src/risk/mod.rs
    - Cargo.toml
    - Cargo.lock

key-decisions:
  - "KillSwitch uses AtomicBool (Acquire/Release) for hot-path check, Mutex<Option<String>> for first-trigger-reason preservation -- separates fast path from rare path"
  - "CancellationToken child_token() on clone_ref for async shutdown propagation"
  - "Risk checks ordered by severity: kill switch > stale data > velocity > daily loss > position > aggregate > fat-finger"
  - "Stale data, price velocity breach, and daily loss all auto-trigger the kill switch (defense-in-depth)"
  - "PriceVelocityMonitor needs 3+ samples (2+ returns) before computing sigma -- avoids false positives during startup"

patterns-established:
  - "Synchronous pre-trade gate: check_quote(&mut self, intent, mid, position, stale) -> Result<(), RiskRejection>"
  - "Kill switch as shared Arc state: clone_ref() for multiple component handles"
  - "Typed rejection enum with Display: structured error context for logging and metrics"
  - "Circular buffer for rolling statistics: O(1) per update, no allocation"

# Metrics
duration: 4min
completed: 2026-02-15
---

# Phase 3 Plan 2: Risk Management & Kill Switch Summary

**Synchronous pre-trade risk gate with 8 priority-ordered checks (position, loss, fat-finger, velocity, stale data) and thread-safe AtomicBool kill switch with CancellationToken async shutdown**

## Performance

- **Duration:** 4 min
- **Started:** 2026-02-15T22:43:26Z
- **Completed:** 2026-02-15T22:47:49Z
- **Tasks:** 2
- **Files modified:** 5

## Accomplishments
- KillSwitch provides thread-safe emergency stop with AtomicBool fast-path (nanosecond overhead), first-trigger-reason preservation, and CancellationToken for async shutdown coordination
- RiskManager.check_quote() enforces 8 risk checks in strict priority order: kill switch, stale data, price velocity, daily loss, per-strategy position, aggregate position, fat-finger size, fat-finger price deviation
- PriceVelocityMonitor detects abnormal price moves using rolling standard deviation with configurable sigma threshold and circular buffer
- All risk rejections are typed enum variants with context fields and Display impl for structured logging
- 23 new tests (7 kill_switch + 16 pre_trade), all passing alongside 165 existing tests (188 total)

## Task Commits

Each task was committed atomically:

1. **Task 1: KillSwitch with AtomicBool and CancellationToken** - `8bc32db` (feat)
2. **Task 2: PreTrade RiskManager with all risk checks and PriceVelocityMonitor** - `32e87be` (feat)

## Files Created/Modified
- `src/risk/kill_switch.rs` - KillSwitch struct with AtomicBool, Mutex<Option<String>>, CancellationToken; trigger(), is_active(), clone_ref(); 7 unit tests
- `src/risk/pre_trade.rs` - RiskRejection enum (8 variants + Display), PriceVelocityMonitor (circular buffer, rolling sigma), RiskManager (check_quote, record_fill_pnl, reset_daily_pnl); 16 unit tests
- `src/risk/mod.rs` - Added `pub mod kill_switch;` and `pub mod pre_trade;`
- `Cargo.toml` - Added `tokio-util = { version = "0.7", features = ["rt"] }`
- `Cargo.lock` - Updated with tokio-util dependency tree

## Decisions Made
- **AtomicBool + Mutex separation:** is_active() uses lock-free AtomicBool for hot-path (every tick), while reason() uses Mutex only on trigger (rare path). This separates latency-critical from correctness-critical paths.
- **CancellationToken child_token on clone_ref:** Cancellation propagates from parent to children, enabling scoped async shutdown across components without shared state management.
- **Risk check priority order:** Kill switch first (already triggered = skip everything), then stale data and velocity (auto-trigger kill switch), then daily loss (auto-trigger), then position limits, then fat-finger guards. Severity determines order.
- **3-sample minimum for velocity monitor:** Requires at least 2 returns (3 prices) before computing sigma, preventing false positives during startup when the buffer is nearly empty.
- **Stale/velocity/loss auto-trigger kill switch:** Defense-in-depth -- these conditions are severe enough to warrant halting all trading, not just rejecting the current quote.

## Deviations from Plan

None - plan executed exactly as written.

## Issues Encountered
None

## User Setup Required
None - no external service configuration required.

## Next Phase Readiness
- Risk management layer ready for integration with strategy loop (Phase 3, Plan 3)
- KillSwitch.clone_ref() provides handles for main loop, strategy, and any future component
- RiskManager.check_quote() takes QuoteIntent from strategy and feeds stale status from FeedHealthMonitor -- clean integration boundary
- All 188 tests pass, codebase compiles cleanly with no warnings

## Self-Check: PASSED

- All 5 key files verified present on disk
- Commit 8bc32db (Task 1) verified in git log
- Commit 32e87be (Task 2) verified in git log
- 188/188 tests passing, 0 warnings

---
*Phase: 03-minimum-viable-market-maker / Plan: 02*
*Completed: 2026-02-15*
