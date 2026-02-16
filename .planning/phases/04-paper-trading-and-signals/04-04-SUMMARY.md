---
phase: 04-paper-trading-and-signals
plan: 04
subsystem: signals
tags: [ofi, order-flow-imbalance, rolling-window, warmup, cont-et-al]

# Dependency graph
requires:
  - phase: 04-03
    provides: "Signal engine integration in strategy loop with stats display"
provides:
  - "Rolling-window accumulated OFI signal (50-tick default) instead of instantaneous single-tick"
  - "Warmup log visible on first non-warm tick via boolean flag"
  - "OFI display precision {:.4} for small-value visibility"
affects: [05-avellaneda-stoikov, strategy-signals]

# Tech tracking
tech-stack:
  added: [VecDeque rolling window]
  patterns: [running-sum accumulation with circular buffer eviction]

key-files:
  created: []
  modified:
    - src/signals/ofi.rs
    - src/engine/mod.rs

key-decisions:
  - "OFI window size 50 ticks (5s at 100ms intervals) -- standard practice per Cont et al. for liquid markets"
  - "Running sum avoids O(N) re-summation per tick -- O(1) amortized update"
  - "warmup_logged_once boolean flag fires first warmup log immediately, preserving 5s throttle for edge cases"

patterns-established:
  - "Rolling-window accumulation: VecDeque + running sum for O(1) sliding-window signals"

# Metrics
duration: 3min
completed: 2026-02-16
---

# Phase 4 Plan 4: UAT Gap Closure Summary

**Rolling-window OFI accumulation (50-tick VecDeque) replacing near-zero instantaneous values, plus warmup log boolean flag for immediate first-tick visibility**

## Performance

- **Duration:** 3 min
- **Started:** 2026-02-16T10:03:15Z
- **Completed:** 2026-02-16T10:06:22Z
- **Tasks:** 2
- **Files modified:** 2

## Accomplishments
- OfiEstimator now accumulates OFI over a configurable rolling window (default 50 ticks = 5 seconds), producing meaningful non-zero values in liquid BTCUSDT markets
- Warmup log message fires on the very first non-warm tick, ensuring user sees "Warming up signal estimators" within the first ~100ms of startup
- OFI display precision increased from {:.2} to {:.4} for additional small-value safety margin
- Two new tests (windowed accumulation and window eviction) validate correctness of the rolling-window implementation

## Task Commits

Each task was committed atomically:

1. **Task 1: Add rolling-window OFI accumulation and fix display precision** - `0d900fa` (feat)
2. **Task 2: Fix warmup log visibility with boolean flag** - `c84741b` (fix)

## Files Created/Modified
- `src/signals/ofi.rs` - Added VecDeque rolling window with running sum for accumulated OFI; added with_window_size() constructor; 2 new tests
- `src/engine/mod.rs` - Added warmup_logged_once boolean flag for immediate first-tick log; changed OFI format from {:.2} to {:.4}

## Decisions Made
- Window size of 50 ticks chosen as default (5 seconds at 100ms tick intervals) -- standard practice for liquid markets per Cont et al. applied implementations
- Running sum pattern (add new, subtract evicted) for O(1) per-tick update rather than O(N) re-summation
- Boolean flag approach for warmup log (simplest fix) rather than reducing throttle interval (which would flood logs in longer warmup scenarios)

## Deviations from Plan

None - plan executed exactly as written.

## Issues Encountered

None.

## User Setup Required

None - no external service configuration required.

## Next Phase Readiness
- All Phase 4 UAT gaps resolved: OFI shows non-zero values, warmup log is visible
- Signal infrastructure complete and verified for Phase 5 (Avellaneda-Stoikov pricing model)
- 262 tests passing, zero clippy warnings

## Self-Check: PASSED

- FOUND: src/signals/ofi.rs (rolling window fields, with_window_size constructor, 2 new tests)
- FOUND: src/engine/mod.rs (warmup_logged_once flag, {:.4} format)
- FOUND: commit 0d900fa (Task 1)
- FOUND: commit c84741b (Task 2)

---
*Phase: 04-paper-trading-and-signals*
*Completed: 2026-02-16*
