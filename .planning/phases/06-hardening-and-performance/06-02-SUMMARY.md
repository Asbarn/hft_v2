---
phase: 06-hardening-and-performance
plan: 02
subsystem: engine
tags: [core_affinity, hdrhistogram, alloc_counter, cpu-pinning, latency-tracking, zero-allocation]

# Dependency graph
requires:
  - phase: 06-hardening-and-performance
    provides: "SPSC thread separation with rtrb, strategy_hot_loop on dedicated std::thread, PerformanceConfig with strategy_core_id"
provides:
  - "CPU core pinning via core_affinity::set_for_current on strategy thread"
  - "LatencyHistograms with per-stage HDR histograms (io_to_strategy, signal_compute, strategy_compute, risk_check, tick_to_order)"
  - "Periodic 5-second latency reports with p50/p90/p99/p99.9 in microseconds"
  - "Zero-allocation verification test proving signal->strategy->risk makes 0 heap allocations"
  - "alloc_counter optional dependency with count-alloc feature flag"
affects: [06-03-state-persistence]

# Tech tracking
tech-stack:
  added: [core_affinity 0.8, hdrhistogram 7.5, alloc_counter 0.0.4 (optional)]
  patterns: [HDR histogram per-stage latency recording with periodic report-and-reset, CPU affinity at thread start, feature-gated global allocator swap for allocation counting]

key-files:
  created:
    - src/engine/latency.rs
  modified:
    - Cargo.toml
    - src/engine/hot_path.rs
    - src/engine/mod.rs
    - src/lib.rs
    - src/main.rs

key-decisions:
  - "HDR histograms use new_with_bounds(1, 1_000_000_000, 3) -- 1ns to 1s range with 3 significant figures for sub-microsecond precision"
  - "Latency reporting every 5 seconds gated behind 100-event counter to avoid Instant::now() syscall on every tick"
  - "Record values clamped with .max(1).min(1_000_000_000) instead of saturating_record to avoid panic paths"
  - "alloc_counter as optional dependency (not dev-dependency) to enable global allocator swap via feature flag"
  - "Risk check result captured before timestamp to ensure timing includes the full check even on rejection"

patterns-established:
  - "HDR histogram pattern: create with new_with_bounds during init, record() is O(1) allocation-free, report at intervals, reset for per-interval stats"
  - "Feature-gated testing: cargo test --features count-alloc enables allocation counting without runtime cost in production"
  - "Pipeline instrumentation: Instant::now() at each stage boundary, record duration delta into per-stage histogram"

# Metrics
duration: 9min
completed: 2026-02-16
---

# Phase 06 Plan 02: CPU Pinning and Latency Histograms Summary

**CPU core pinning via core_affinity, HDR histogram nanosecond latency instrumentation at each pipeline stage, and alloc_counter zero-allocation verification test proving 0 heap allocations on the signal->strategy->risk hot path**

## Performance

- **Duration:** 9 min
- **Started:** 2026-02-16T16:58:48Z
- **Completed:** 2026-02-16T17:07:54Z
- **Tasks:** 2
- **Files modified:** 8

## Accomplishments
- Strategy thread pinned to configurable CPU core via core_affinity at thread start, with -1 disabling pinning
- HDR histograms record nanosecond-precision latencies for 5 pipeline stages: io_to_strategy, signal_compute, strategy_compute, risk_check, and full tick_to_order
- Periodic 5-second reports display p50/p90/p99/p99.9 in microseconds with event count, then reset for per-interval statistics
- Zero-allocation test with alloc_counter proves the signal -> strategy -> risk computation makes exactly 0 heap allocations
- All 349 tests passing (332 original + 17 new from this plan and linter-added modules)

## Task Commits

Each task was committed atomically:

1. **Task 1: CPU pinning, HDR histogram latency instrumentation** - `46745a3` (feat)
2. **Task 2: Zero-allocation verification test** - `3386184` (test)

## Files Created/Modified
- `src/engine/latency.rs` - LatencyHistograms struct with per-stage HDR histograms, record/report/reset methods
- `src/engine/hot_path.rs` - CPU pinning at thread start, Instant::now() timestamps at each stage boundary, latency recording, periodic report
- `src/engine/mod.rs` - Export latency module
- `src/lib.rs` - Conditional global allocator for alloc_counter (count-alloc feature)
- `Cargo.toml` - core_affinity 0.8, hdrhistogram 7.5, alloc_counter 0.0.4 (optional), count-alloc feature
- `src/main.rs` - Pass initial PersistedState to strategy_hot_loop
- `src/engine/state.rs` - PersistedState, StateGuard for crash recovery (linter-added, needed for compilation)
- `src/engine/recovery.rs` - Startup state reconciliation module (linter-added, needed for compilation)

## Decisions Made
- HDR histograms use `new_with_bounds(1, 1_000_000_000, 3)`: 1ns to 1s range with 3 significant figures provides sub-microsecond precision while covering the full range of realistic latencies.
- Latency reporting gated behind 100-event counter: avoids calling `Instant::now()` on every tick just for the report check. Only after 100 events does it check if 5 seconds have elapsed.
- Risk check result captured into a variable before recording the risk_done timestamp, ensuring the timing accurately includes the full risk computation even when the check rejects.
- `alloc_counter` as optional (not dev) dependency with `count-alloc` feature flag: the global allocator must be swappable at the crate level, which requires it to be a regular dependency. In normal builds it's entirely absent.
- Record values clamped with `.max(1).min(1_000_000_000)` to prevent panics from out-of-range values while staying within histogram bounds.

## Deviations from Plan

### Auto-fixed Issues

**1. [Rule 3 - Blocking] Fixed strategy_hot_loop signature change from linter**
- **Found during:** Task 1 (compilation check)
- **Issue:** Linter proactively added state persistence module (state.rs, recovery.rs) and modified strategy_hot_loop to accept an `initial_state: PersistedState` parameter, but main.rs was not updated to pass it
- **Fix:** Updated main.rs to construct a default PersistedState and pass it to strategy_hot_loop
- **Files modified:** src/main.rs, src/engine/state.rs, src/engine/recovery.rs
- **Verification:** cargo check passes, cargo test 349 tests pass
- **Committed in:** 46745a3 (Task 1 commit)

---

**Total deviations:** 1 auto-fixed (1 blocking)
**Impact on plan:** The linter pre-created state persistence modules (Plan 06-03 scope). These were included because they modify the strategy_hot_loop signature and are required for compilation. No scope creep -- the core deliverables (CPU pinning, latency histograms, zero-allocation test) are as specified.

## Issues Encountered
None

## User Setup Required
None - no external service configuration required.

## Next Phase Readiness
- CPU pinning and latency histograms complete, ready for state persistence and crash recovery (Plan 06-03)
- State persistence modules (state.rs, recovery.rs) already created by linter -- Plan 06-03 will wire them into the full lifecycle
- The PersistedState currently starts fresh on every launch; Plan 06-03 will add load-from-disk and reconciliation
- All 349 tests passing, zero-allocation guarantee proven

## Self-Check: PASSED

All 8 key files verified present. Both commit hashes (46745a3, 3386184) verified in git log.

---
*Phase: 06-hardening-and-performance*
*Completed: 2026-02-16*
