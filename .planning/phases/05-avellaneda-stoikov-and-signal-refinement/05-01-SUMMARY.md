---
phase: 05-avellaneda-stoikov-and-signal-refinement
plan: 01
subsystem: strategy
tags: [avellaneda-stoikov, market-making, tdd, reservation-price, optimal-spread, kappa, dynamic-gamma, session-tau]

# Dependency graph
requires:
  - phase: 04-signals
    provides: "BookSignals with microprice, vol_fast, log_ofi, all_warm gate"
  - phase: 03-market-maker
    provides: "QuoteIntent output type, FixedSpread pattern for hard limits and min-spread floor"
provides:
  - "AvellanedaStoikovState struct with compute() and all helper functions"
  - "AsConfig struct in settings.rs with all A-S parameters"
  - "Pure functions: reservation_price, optimal_spread, derive_kappa, dynamic_gamma, compute_tau, flatten_gamma_multiplier"
  - "Kappa caching with sigma-change and time-interval triggers"
  - "Validation for avellaneda_stoikov strategy type"
affects: [05-02-integration, 05-03-margin-monitor]

# Tech tracking
tech-stack:
  added: []
  patterns:
    - "A-S layered computation: dynamic_gamma -> flatten_mult -> reservation_price + OFI skew -> optimal_spread -> bid/ask"
    - "Kappa caching: recompute on >10% sigma change or interval elapsed"
    - "Session tau with auto-reset at floor for rolling sessions"
    - "Option<AsConfig> nested struct with serde(default) for backward-compatible config extension"

key-files:
  created:
    - "src/strategy/avellaneda_stoikov.rs"
  modified:
    - "src/config/settings.rs"
    - "src/config/validation.rs"
    - "src/strategy/mod.rs"
    - "src/strategy/fixed_spread.rs"
    - "src/risk/pre_trade.rs"

key-decisions:
  - "Kappa derived from spread bounds (not online MLE) per Hummingbot approach"
  - "Session auto-resets when tau hits 0.001 floor for rolling 24/7 crypto sessions"
  - "OFI skew is additive to reservation price (positive log_ofi shifts up, favoring selling into buying pressure)"
  - "derive_kappa uses gamma_base for derivation (not dynamic gamma) to avoid circular dependency"
  - "Conditional validation: fixed_spread fields only validated when strategy_type=fixed_spread"

patterns-established:
  - "TDD RED/GREEN/REFACTOR for math-heavy strategy modules"
  - "Pure function helpers as associated functions on state struct"
  - "Kappa caching pattern: should_recompute_kappa() guards expensive derive_kappa()"

# Metrics
duration: 7min
completed: 2026-02-16
---

# Phase 5 Plan 1: Avellaneda-Stoikov Pure Math and Config Summary

**A-S reservation price and optimal spread model with 7 pure functions, kappa caching, dynamic gamma, session tau flattening, and OFI skew -- all TDD-verified against the 2008 paper**

## Performance

- **Duration:** 7 min
- **Started:** 2026-02-16T11:07:07Z
- **Completed:** 2026-02-16T11:14:16Z
- **Tasks:** 3 TDD phases (RED, GREEN, REFACTOR) covering 14 implementation subtasks
- **Files modified:** 6

## Accomplishments
- Implemented all 7 A-S functions: reservation_price, optimal_spread, derive_kappa, dynamic_gamma, compute_tau, flatten_gamma_multiplier, and the orchestrating compute() method
- 27 tests with concrete numeric cases verifying each formula against the A-S paper
- AsConfig struct with 8 parameters for full A-S model configuration
- Kappa caching with dual triggers (>10% sigma change OR time interval elapsed)
- Backward-compatible config extension: existing fixed_spread configs continue to work unchanged

## Task Commits

Each TDD phase was committed atomically:

1. **TDD RED: Stubs + failing tests** - `eb42f22` (test)
2. **TDD GREEN: Full implementation** - `3f293e5` (feat)
3. **TDD REFACTOR: Doc comments + inline annotations** - `ce538af` (refactor)

## Files Created/Modified
- `src/strategy/avellaneda_stoikov.rs` - A-S state struct, 7 pure functions, compute() orchestrator, 27 tests
- `src/config/settings.rs` - AsConfig struct, Option<AsConfig> on StrategyConfig with serde(default)
- `src/config/validation.rs` - Accept "avellaneda_stoikov" strategy type, conditional field validation
- `src/strategy/mod.rs` - Added `pub mod avellaneda_stoikov` declaration
- `src/strategy/fixed_spread.rs` - Added avellaneda_stoikov: None to test helper
- `src/risk/pre_trade.rs` - Added avellaneda_stoikov: None to test helper

## Decisions Made
- **Kappa from spread bounds:** derive_kappa inverts the A-S spread formula to get kappa from max_spread_ticks, gamma, and sigma. Matches the Hummingbot technical deep dive approach. No online MLE.
- **Conditional validation:** When strategy_type="fixed_spread", half_spread_ticks and skew_factor are validated. When "avellaneda_stoikov", AsConfig section is required and validated instead. Shared fields (min_spread_ticks, order_qty_lots, etc.) always validated.
- **Session auto-reset:** When tau hits the 0.001 floor and session_duration > 0, session_start_ms resets to now, starting a new rolling session. Suitable for 24/7 crypto markets.
- **OFI skew sign convention:** Positive log_ofi (buying pressure) shifts reservation price UP, making the ask tighter and bid wider. This causes the market maker to sell into buying flow, which is the correct inventory-reducing direction.

## Deviations from Plan

### Auto-fixed Issues

**1. [Rule 1 - Bug] OFI skew test used too-small factor**
- **Found during:** TDD GREEN phase (compute() integration tests)
- **Issue:** OFI skew of 0.1 * 2.0 = 0.2 ticks rounded to same tick as zero-OFI case, causing test to falsely fail
- **Fix:** Increased test ofi_skew_factor to 5.0 so the 10-tick shift is clearly visible after rounding
- **Files modified:** src/strategy/avellaneda_stoikov.rs (test only)
- **Verification:** Test passes with 5.0 factor, correctly distinguishes OFI-shifted from zero-OFI quotes
- **Committed in:** 3f293e5 (GREEN commit)

---

**Total deviations:** 1 auto-fixed (1 bug in test parameters)
**Impact on plan:** Minimal -- test parameter adjustment, no implementation changes.

## Issues Encountered
None - TDD cycle executed cleanly with all formulas verified against the A-S paper.

## User Setup Required
None - no external service configuration required.

## Next Phase Readiness
- A-S module complete with full test coverage, ready for Plan 02 integration
- Plan 02 will add AvellanedaStoikov variant to Strategy enum, pass BookSignals to on_tick(), and wire into engine
- All pure functions are independently tested and can be used directly by the integration layer

## Self-Check: PASSED

- All key files exist (src/strategy/avellaneda_stoikov.rs, src/config/settings.rs, src/config/validation.rs, src/strategy/mod.rs)
- All commits verified (eb42f22, 3f293e5, ce538af)
- 289 tests pass (262 existing + 27 new A-S tests)
- Zero compiler warnings

---
*Phase: 05-avellaneda-stoikov-and-signal-refinement*
*Completed: 2026-02-16*
