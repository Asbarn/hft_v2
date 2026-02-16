---
phase: 04-paper-trading-and-signals
plan: 01
subsystem: signals
tags: [ofi, ewma, volatility, book-imbalance, funding-rate, microprice, signal-engine]

# Dependency graph
requires:
  - phase: 02-order-book
    provides: "ArrayOrderBook with BBO access and BookMetrics microprice computation"
  - phase: 01-foundation
    provides: "Price/Quantity types in tick-space, TickerState for funding rate"
provides:
  - "BookSignals aggregate struct with microprice, OFI, EWMA vol, imbalance, funding"
  - "SignalEngine coordinating all estimators per tick"
  - "OfiEstimator with raw OFI (Cont 2014) and log-OFI (Wang 2021)"
  - "EwmaVolEstimator with SMA warmup and is_warm() gate"
  - "compute_imbalance_n for top-N level book imbalance"
  - "FundingRateMonitor from TickerState"
  - "ArrayOrderBook::top_n_bids/top_n_asks methods"
  - "SignalsConfig with validated lambda parameters"
affects: [05-avellaneda-stoikov, 04-02-paper-trading, strategy-tick-loop]

# Tech tracking
tech-stack:
  added: []
  patterns:
    - "Signal estimators as separate structs with update() + is_warm() interface"
    - "EWMA with SMA warmup: accumulate sum_sq during warmup, switch to exponential after"
    - "BookSignals as immutable snapshot produced once per tick"

key-files:
  created:
    - src/signals/mod.rs
    - src/signals/ofi.rs
    - src/signals/volatility.rs
    - src/signals/book_imbalance.rs
    - src/signals/funding.rs
  modified:
    - src/book/book.rs
    - src/config/settings.rs
    - src/config/validation.rs
    - src/lib.rs
    - config.toml

key-decisions:
  - "OFI sign convention: bid improvement = positive delta_bid, ask improvement (price decrease) = positive delta_ask, OFI = delta_bid - delta_ask"
  - "EWMA warmup count = ceil(1/(1-lambda)): lambda=0.86 needs 8 returns, lambda=0.94 needs 17 returns"
  - "SignalsConfig added to Config struct and config.toml in Task 1 as blocking dependency (Rule 3) rather than deferring to Task 2"
  - "Log-OFI uses ln(1+qty) instead of raw qty to dampen extreme order sizes"

patterns-established:
  - "Signal estimator pattern: new() -> update(observations) -> accessor methods, with is_warm() gate for warmup-dependent estimators"
  - "BookSignals as aggregate struct: all signals computed in single update() call from SignalEngine"
  - "top_n_bids/top_n_asks iteration: scan from best_offset forward collecting non-zero levels"

# Metrics
duration: 10min
completed: 2026-02-16
---

# Phase 4 Plan 1: Signal Infrastructure Summary

**Signal computation engine with OFI (Cont 2014), dual EWMA volatility (fast/slow), multi-level book imbalance, funding rate monitor, and all_warm gating in BookSignals aggregate struct**

## Performance

- **Duration:** 10 min
- **Started:** 2026-02-16T08:10:29Z
- **Completed:** 2026-02-16T08:20:54Z
- **Tasks:** 2
- **Files modified:** 10

## Accomplishments
- Complete signal engine covering all 8 SIG requirements (SIG-01 through SIG-08)
- OfiEstimator with both raw OFI and stationarized log-OFI per tick
- Dual EWMA volatility (fast lambda=0.86, slow lambda=0.94) with SMA warmup and is_warm() gating
- Multi-level book imbalance at top-5 and top-10 levels
- FundingRateMonitor reading funding rate and next funding time from TickerState
- SignalEngine producing BookSignals with all_warm flag (false until both EWMA estimators warm)
- ArrayOrderBook extended with top_n_bids/top_n_asks for depth iteration
- SignalsConfig with validated lambda parameters and fast < slow enforcement
- 32 new tests (25 signal + 7 config validation)

## Task Commits

Each task was committed atomically:

1. **Task 1: Signal estimator structs with TDD** - `9682565` (feat)
2. **Task 2: SignalsConfig validation and tests** - `4cc6000` (feat)

## Files Created/Modified
- `src/signals/mod.rs` - BookSignals struct, SignalEngine coordinating all estimators
- `src/signals/ofi.rs` - OfiEstimator: raw OFI + log-OFI per tick from BBO observations
- `src/signals/volatility.rs` - EwmaVolEstimator: EWMA with SMA warmup, is_warm() gate
- `src/signals/book_imbalance.rs` - compute_imbalance_n: multi-level book imbalance [-1, 1]
- `src/signals/funding.rs` - FundingRateMonitor: reads from TickerState
- `src/book/book.rs` - Added top_n_bids(n) and top_n_asks(n) methods
- `src/config/settings.rs` - Added SignalsConfig struct and signals field to Config
- `src/config/validation.rs` - Added signals validation rules (lambda ranges, fast < slow)
- `src/lib.rs` - Added pub mod signals
- `config.toml` - Added [signals] section with ewma_fast_lambda and ewma_slow_lambda

## Decisions Made
- OFI sign convention follows Cont et al. (2014): bid price improvement yields positive delta_bid (= new bid_qty), ask price improvement (decrease) yields positive delta_ask (= new ask_qty). OFI = delta_bid - delta_ask. Bid improvement is positive OFI; ask improvement is negative OFI.
- EWMA warmup uses ceil(1/(1-lambda)) as threshold. During warmup, variance is SMA of squared returns. After warmup, EWMA formula kicks in. This matches the standard approach for exponential filter initialization.
- SignalsConfig struct and config.toml section were added in Task 1 (not Task 2) because SignalEngine::new() requires SignalsConfig, and existing Config::load() tests fail without the [signals] section in config.toml. This is a blocking dependency (Rule 3).
- Log-OFI replaces qty with ln(1+qty) before computing deltas, dampening extreme order sizes while preserving sign and relative magnitude.

## Deviations from Plan

### Auto-fixed Issues

**1. [Rule 3 - Blocking] SignalsConfig added in Task 1 instead of Task 2**
- **Found during:** Task 1 (SignalEngine implementation)
- **Issue:** SignalEngine::new() requires SignalsConfig reference, and config.toml tests fail without [signals] section
- **Fix:** Added SignalsConfig struct, Config.signals field, valid_config() update, and config.toml [signals] section in Task 1
- **Files modified:** src/config/settings.rs, src/config/validation.rs, config.toml
- **Verification:** cargo test --lib config passes with config load test
- **Committed in:** 9682565 (Task 1 commit)

**2. [Rule 3 - Blocking] Fixed paper module compilation errors**
- **Found during:** Task 2 (test execution)
- **Issue:** An IDE auto-detection tool keeps adding `pub mod paper;` to lib.rs, and the pre-existing paper module tests had missing `use crate::core::types::{Price, Quantity}` import
- **Fix:** Added the missing import to paper/mod.rs tests
- **Files modified:** src/paper/mod.rs
- **Note:** The paper module is NOT part of this plan -- it's pre-existing code from a prior attempt. Fix was necessary to unblock compilation.
- **Not committed:** Change was not staged (paper module belongs to Plan 02/03)

---

**Total deviations:** 2 auto-fixed (2 blocking)
**Impact on plan:** Both auto-fixes necessary for compilation and test execution. No scope creep -- all plan deliverables completed as specified.

## Issues Encountered
- An IDE tool (likely rust-analyzer or IntelliJ module detection) persistently auto-adds `pub mod paper;` to lib.rs whenever the file is modified. This caused compilation failures because the pre-existing paper module had broken test code. Worked around by fixing the paper module's missing import and accepting the auto-addition.

## User Setup Required
None - no external service configuration required.

## Next Phase Readiness
- Signal infrastructure complete and tested, ready for integration into strategy tick loop (Phase 4 Plan 02/03)
- BookSignals struct provides all signals needed for Avellaneda-Stoikov reservation pricing (Phase 5)
- EWMA warmup gating verified: strategies can check all_warm before trading on signals
- All 8 SIG requirements covered with unit tests

## Self-Check: PASSED

All files verified present:
- FOUND: src/signals/mod.rs
- FOUND: src/signals/ofi.rs
- FOUND: src/signals/volatility.rs
- FOUND: src/signals/book_imbalance.rs
- FOUND: src/signals/funding.rs

All commits verified:
- FOUND: 9682565 (Task 1)
- FOUND: 4cc6000 (Task 2)

---
*Phase: 04-paper-trading-and-signals*
*Completed: 2026-02-16*
