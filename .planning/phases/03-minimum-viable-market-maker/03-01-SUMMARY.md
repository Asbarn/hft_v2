---
phase: 03-minimum-viable-market-maker
plan: 01
subsystem: strategy
tags: [market-making, fixed-spread, inventory-skew, quoting, config, validation]

# Dependency graph
requires:
  - phase: 02-order-book
    provides: "BookMetrics with mid_price for strategy input"
  - phase: 01-foundation
    provides: "Price/Quantity types, Config loading, TOML deserialization"
provides:
  - "QuoteIntent struct for bid/ask quote representation"
  - "FixedSpreadState with inventory-skewed quoting algorithm"
  - "Strategy enum with FixedSpread variant and on_tick dispatch"
  - "StrategyConfig, RiskConfig, ObservabilityConfig in Config struct"
  - "config.toml [strategy], [risk], [observability] sections"
affects: [03-02-risk-management, 03-03-integration-wiring, 04-signals, 05-avellaneda-stoikov]

# Tech tracking
tech-stack:
  added: []
  patterns: [pure-function-strategy, inventory-linear-skew, config-co-located-with-consumer]

key-files:
  created:
    - src/strategy/quote_intent.rs
    - src/strategy/fixed_spread.rs
    - src/strategy/mod.rs
  modified:
    - src/lib.rs
    - src/config/settings.rs
    - src/config/validation.rs
    - config.toml

key-decisions:
  - "StrategyConfig.max_position_lots co-located in strategy config (not risk) because strategy needs it for skew computation and hard position limits"
  - "Daily loss tracked in ticks (integer) to avoid f64 drift; convert to USD only for display"
  - "Min spread floor enforced by proportional scaling of both offsets when effective spread < min_spread_ticks"
  - "Inventory skew uses linear ratio: -(position/max_position) * skew_factor * half_spread_ticks"

patterns-established:
  - "Pure function strategy: (BookMetrics, position, config) -> QuoteIntent with no side effects"
  - "Strategy enum dispatch: Strategy::on_tick delegates to inner variant state"
  - "Quote refresh detection: should_refresh() checks 1-tick mid-price change threshold"
  - "Config validation: ensure! macros with descriptive error messages including field name and value"

# Metrics
duration: 5min
completed: 2026-02-15
---

# Phase 3 Plan 1: Fixed-Spread Strategy & Config Summary

**Fixed-spread quoting strategy with linear inventory skew, min spread floor, hard position limits, and 3-section config extension (strategy/risk/observability)**

## Performance

- **Duration:** 5 min
- **Started:** 2026-02-15T22:34:52Z
- **Completed:** 2026-02-15T22:39:41Z
- **Tasks:** 2
- **Files modified:** 7

## Accomplishments
- QuoteIntent struct provides typed optional bid/ask quote representation with cancel_all() convenience
- FixedSpreadState computes inventory-skewed quotes around mid-price with configurable spread, skew factor, min spread floor, and hard position limits
- Strategy enum supports variant dispatch (INFRA-04) with FixedSpread variant and on_tick/should_refresh methods
- Config extended with [strategy], [risk], [observability] sections -- 7 strategy fields, 6 risk fields, 1 observability field, all validated
- 30 new tests (10 strategy unit tests + 20 config validation tests), all passing alongside 135 existing tests (165 total)

## Task Commits

Each task was committed atomically:

1. **Task 1: QuoteIntent, FixedSpreadState, and Strategy enum with inventory skew** - `bc14f07` (feat)
2. **Task 2: Config extensions for strategy, risk, and observability sections** - `c65a299` (feat)

## Files Created/Modified
- `src/strategy/quote_intent.rs` - QuoteIntent struct with optional bid/ask price, quantity, and cancel_all()
- `src/strategy/fixed_spread.rs` - FixedSpreadState with compute() implementing symmetric spread + inventory skew + min floor + hard limits; should_refresh() for MM-08; 10 unit tests
- `src/strategy/mod.rs` - Strategy enum with FixedSpread variant, on_tick() and should_refresh() dispatch, re-exports
- `src/lib.rs` - Added `pub mod strategy;`
- `src/config/settings.rs` - StrategyConfig, RiskConfig, ObservabilityConfig structs; wired into Config
- `src/config/validation.rs` - 15 new validation rules for strategy/risk/observability; 20 new tests; updated valid_config() helper
- `config.toml` - [strategy], [risk], [observability] sections with sensible defaults

## Decisions Made
- **StrategyConfig.max_position_lots co-located in strategy config:** The strategy needs max_position_lots for both skew computation and hard position limits. RiskConfig has its own aggregate_max_position_lots for cross-strategy risk checks.
- **Daily loss in ticks, not USD:** Per research recommendation, tracking in integer ticks avoids f64 drift. Convert to/from USD only at display boundaries.
- **Min spread floor via proportional scaling:** When inventory skew compresses the spread below min_spread_ticks, both offsets are scaled proportionally upward (extra tick goes to bid side for rounding).
- **Linear skew formula:** `skew_ticks = -(position/max_position) * skew_factor * half_spread_ticks` -- simple, predictable, configurable via skew_factor [0.0, 1.0].

## Deviations from Plan

### Auto-fixed Issues

**1. [Rule 3 - Blocking] Created StrategyConfig in Task 1 instead of Task 2**
- **Found during:** Task 1 (Strategy module creation)
- **Issue:** Task 1 imports `crate::config::settings::StrategyConfig` which the plan specifies is created in Task 2, but Task 1's unit tests need it to compile.
- **Fix:** Created StrategyConfig struct in settings.rs during Task 1, along with the config.toml [strategy] section and updated test helpers. Task 2 then added RiskConfig, ObservabilityConfig, and all validation rules.
- **Files modified:** src/config/settings.rs, src/config/validation.rs, config.toml
- **Verification:** cargo test --lib passes all tests
- **Committed in:** bc14f07 (Task 1 commit)

---

**Total deviations:** 1 auto-fixed (1 blocking)
**Impact on plan:** Necessary for Task 1 compilation. Task 2 still added all remaining work (RiskConfig, ObservabilityConfig, full validation). No scope creep.

## Issues Encountered
None

## User Setup Required
None - no external service configuration required.

## Next Phase Readiness
- Strategy module ready for integration with execution engine (Phase 3, Plan 3)
- RiskConfig ready for risk management layer (Phase 3, Plan 2)
- Strategy::on_tick() takes BookMetrics and position, produces QuoteIntent -- clean interface for wiring
- All 165 tests pass, codebase compiles cleanly with no warnings

## Self-Check: PASSED

- All 8 key files verified present on disk
- Commit bc14f07 (Task 1) verified in git log
- Commit c65a299 (Task 2) verified in git log
- 165/165 tests passing, 0 warnings

---
*Phase: 03-minimum-viable-market-maker / Plan: 01*
*Completed: 2026-02-15*
