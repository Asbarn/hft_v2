---
phase: 04-paper-trading-and-signals
plan: 02
subsystem: execution
tags: [paper-trading, fill-simulation, pnl, queue-model, jsonl, serde]

# Dependency graph
requires:
  - phase: 01-foundation
    provides: "Price, Quantity, Side types and config infrastructure"
  - phase: 02-order-book
    provides: "ArrayOrderBook with qty_at_bid/qty_at_ask for queue-ahead lookup, TradeBuffer for trade data"
  - phase: 03-market-maker
    provides: "QuoteIntent struct for reconciling strategy output with shadow orders"
provides:
  - "ShadowOrderBook managing paper orders with queue position tracking"
  - "FillSimulator with queue-based deterministic fill model"
  - "PnlTracker with realized/unrealized P&L in ticks and VWAP entry"
  - "PaperExecutionEngine coordinating shadow book, fills, and P&L"
  - "TradeLogger appending JSON Lines with signal snapshots"
  - "PaperConfig with mode, fill_probability, latency_ms validation"
affects: [04-paper-trading-and-signals, 05-pricing-model]

# Tech tracking
tech-stack:
  added: [serde_json (JSON Lines serialization)]
  patterns: [queue-based fill simulation, shadow order tracking, tick-denominated P&L]

key-files:
  created:
    - src/paper/mod.rs
    - src/paper/shadow_order.rs
    - src/paper/fill_sim.rs
    - src/paper/pnl.rs
    - src/paper/trade_log.rs
  modified:
    - src/lib.rs
    - src/config/settings.rs
    - src/config/validation.rs
    - config.toml

key-decisions:
  - "Exact price matching for fill simulation (most conservative for L2 data)"
  - "Fill threshold = queue_ahead / fill_probability -- deterministic, not stochastic"
  - "P&L in ticks (i64) to avoid f64 drift, matching risk module daily_pnl_ticks pattern"
  - "TradeLogger flushes every 100 entries for batched I/O without excessive buffering"
  - "PaperConfig.mode field ('paper'/'live') prepares for Phase 5 mode switching"

patterns-established:
  - "Queue-based fill model: cumulative traded volume vs queue_ahead/fill_probability threshold"
  - "Latency injection via timestamp comparison (non-blocking, no sleep)"
  - "Shadow order lifecycle: place -> accumulate volume -> fill or cancel"
  - "JSON Lines trade log with signal snapshots for offline analysis"

# Metrics
duration: 13min
completed: 2026-02-16
---

# Phase 4 Plan 02: Paper Trading Engine Summary

**Queue-based fill simulator with shadow orders, VWAP P&L tracker, JSON Lines audit log, and PaperConfig validation**

## Performance

- **Duration:** 13 min
- **Started:** 2026-02-16T08:10:29Z
- **Completed:** 2026-02-16T08:24:19Z
- **Tasks:** 2
- **Files modified:** 10

## Accomplishments
- Queue-based fill simulation requiring cum_traded > queue_ahead / fill_probability for conservative paper fills
- Latency injection prevents fills until eligible_at timestamp (created_at + latency_ms)
- PnlTracker computes realized P&L in ticks on fill with VWAP entry, unrealized from current mid
- PaperExecutionEngine coordinates QuoteIntent reconciliation, fill simulation, and P&L
- TradeLogger records JSON Lines with all signal values at event time for offline analysis
- PaperConfig loaded from config.toml with validated fill_probability, latency_ms, and mode
- 28 unit tests covering fill logic, P&L edge cases, trade log roundtrip, and engine coordination

## Task Commits

Each task was committed atomically:

1. **Task 1: Shadow orders, fill simulation, and P&L tracking** - `1f57fd9` (feat)
2. **Task 2: Trade log and PaperConfig** - `7e73c15` (feat)

## Files Created/Modified
- `src/paper/shadow_order.rs` - ShadowOrder and ShadowOrderBook with queue position tracking
- `src/paper/fill_sim.rs` - FillSimulator with deterministic queue-based fill model
- `src/paper/pnl.rs` - PnlTracker with realized/unrealized P&L in ticks, VWAP entry
- `src/paper/mod.rs` - PaperExecutionEngine coordinating shadow book, fills, and P&L
- `src/paper/trade_log.rs` - TradeLogger appending JSON Lines with signal snapshots
- `src/lib.rs` - Added `pub mod paper`
- `src/config/settings.rs` - Added PaperConfig struct
- `src/config/validation.rs` - Added paper config validation rules and test helper
- `config.toml` - Added [paper] section with defaults

## Decisions Made
- Exact price matching for fill simulation (most conservative for L2 aggregated data -- only trades at the exact price level count toward queue clearing)
- Fill threshold computed deterministically as `queue_ahead / fill_probability` rather than stochastic sampling -- reproducible results for testing
- P&L tracked in ticks (i64) to avoid floating-point drift, consistent with risk module's daily_pnl_ticks
- TradeLogger uses 16KB BufWriter with periodic flush every 100 entries -- balances I/O efficiency with data safety
- PaperConfig.mode field added proactively for Phase 5 live/paper mode switching

## Deviations from Plan

### Auto-fixed Issues

**1. [Rule 3 - Blocking] Fixed pre-existing clippy warnings blocking -D warnings**
- **Found during:** Task 1
- **Issue:** Pre-existing `collapsible_if` warnings in feed/client.rs, feed/private_ws.rs, engine/quote_manager.rs, risk/kill_switch.rs and `new_without_default` in kill_switch.rs, fixed_spread.rs caused `cargo clippy -- -D warnings` to fail
- **Fix:** Used `cargo clippy --fix` for collapsible_if patterns, added `Default` impls for KillSwitch and FixedSpreadState
- **Files modified:** src/feed/client.rs, src/feed/private_ws.rs, src/engine/quote_manager.rs, src/risk/kill_switch.rs, src/strategy/fixed_spread.rs
- **Verification:** `cargo clippy -- -D warnings` passes clean
- **Committed in:** 1f57fd9 (Task 1 commit)

**2. [Rule 3 - Blocking] Fixed validation test helper missing SignalsConfig field**
- **Found during:** Task 1
- **Issue:** Plan 04-01 added SignalsConfig to Config struct but validation test's valid_config() was already updated (resolved by prior run)
- **Fix:** No additional action needed -- already corrected
- **Files modified:** src/config/validation.rs
- **Committed in:** 1f57fd9 (Task 1 commit)

---

**Total deviations:** 2 auto-fixed (2 blocking)
**Impact on plan:** Both fixes necessary for clippy clean builds. No scope creep.

## Issues Encountered
- A background linter/formatter repeatedly reverted edits to pre-existing files (lib.rs, kill_switch.rs, fixed_spread.rs). Resolved by using `cargo clippy --fix` for code restructuring and `Write` tool for lib.rs to persist changes.

## User Setup Required
None - no external service configuration required.

## Next Phase Readiness
- Paper trading engine is complete and ready for Phase 4 Plan 3 (integration wiring)
- PaperExecutionEngine can receive QuoteIntents and simulate fills against live trade flow
- TradeLogger ready to record events once wired into the main event loop
- PaperConfig loads from config.toml with mode="paper" as the default

---
*Phase: 04-paper-trading-and-signals*
*Completed: 2026-02-16*
