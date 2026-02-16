---
phase: 04-paper-trading-and-signals
plan: 03
subsystem: integration
tags: [paper-trading, signals, arc-mutex, strategy-loop, warmup-gate, fill-simulation]

# Dependency graph
requires:
  - phase: 04-paper-trading-and-signals
    provides: "SignalEngine with BookSignals (Plan 01), PaperExecutionEngine with fill sim and P&L (Plan 02)"
  - phase: 03-market-maker
    provides: "run_strategy_loop, QuoteManager, run_feed_shared, KillSwitch, RiskManager"
provides:
  - "Shared TradeBuffer and TickerState via Arc<Mutex<>> between feed and strategy"
  - "Signal engine integrated into strategy tick loop with update_from_data (lock-free computation)"
  - "Warmup gate preventing strategy ticks until EWMA estimators warm"
  - "Paper trading mode: full pipeline without real orders"
  - "Stats output with signal values (microprice, OFI, vol, imbalance, warmup)"
  - "Paper mode startup in main.rs: no credentials, no private WS"
affects: [05-avellaneda-stoikov, 06-optimization]

# Tech tracking
tech-stack:
  added: []
  patterns:
    - "Lock-free signal computation: extract data under lock, compute outside lock"
    - "Mode branching in strategy loop via is_paper_mode boolean"
    - "Dummy channel pattern for conditional tokio::select! branches"
    - "Howard Hinnant civil calendar for date strings without chrono dependency"

key-files:
  created: []
  modified:
    - src/feed/client.rs
    - src/feed/mod.rs
    - src/engine/mod.rs
    - src/signals/mod.rs
    - src/signals/funding.rs
    - src/main.rs

key-decisions:
  - "SignalEngine::update_from_data takes pre-extracted values to avoid holding book/ticker locks during computation"
  - "Warmup gate logs status every 5 seconds (not every tick) to avoid log flooding"
  - "Dummy unbounded channel for paper mode order_rx (never yields, clean select! pattern)"
  - "Date string computed via Howard Hinnant algorithm instead of adding chrono dependency"

patterns-established:
  - "Shared state pattern: Arc<Mutex<TradeBuffer>> and Arc<Mutex<TickerState>> alongside existing Arc<Mutex<ArrayOrderBook>>"
  - "Mode-conditional initialization: Option<PaperExecutionEngine> vs Option<QuoteManager>"
  - "Stats output format with signal values for both paper and live modes"

# Metrics
duration: 7min
completed: 2026-02-16
---

# Phase 4 Plan 3: Integration Wiring Summary

**Full pipeline integration: shared TradeBuffer/TickerState, signal engine in strategy loop, paper mode with fill simulation and P&L, warmup gating, signal-enriched stats output**

## Performance

- **Duration:** 7 min
- **Started:** 2026-02-16T08:27:29Z
- **Completed:** 2026-02-16T08:34:23Z
- **Tasks:** 3
- **Files modified:** 6

## Accomplishments
- TradeBuffer and TickerState shared between feed and strategy via Arc<Mutex<>> with microsecond lock durations
- SignalEngine::update_from_data computes all signals without holding any locks (data extracted under brief lock scopes)
- Warmup gate prevents strategy from producing QuoteIntents until both EWMA volatility estimators are warm
- Paper trading mode runs full market-making pipeline: feed -> signals -> strategy -> risk -> paper execution -> fill sim -> P&L
- Stats output enriched with microprice, OFI, vol_fast, vol_slow, imbalance_5, and warmup status
- Paper mode starts without API credentials and without private WebSocket connection
- Live mode path fully preserved and backward compatible
- 260 tests pass, clippy clean

## Task Commits

Each task was committed atomically:

1. **Task 1: Share TradeBuffer and TickerState via Arc Mutex** - `cbd0547` (feat)
2. **Task 2: Signal engine and paper mode in strategy loop** - `6e4693c` (feat)
3. **Task 3: Update main.rs for paper trading mode** - `b7763a1` (feat)

## Files Created/Modified
- `src/feed/client.rs` - run_feed_shared accepts shared TradeBuffer/TickerState; new process_raw_message_shared and handle_message_shared with minimal lock scopes
- `src/feed/mod.rs` - Re-export Trade, TradeBuffer, TickerState for convenient access
- `src/engine/mod.rs` - Complete rewrite: signal engine integration, paper/live mode branching, warmup gate, enriched stats, trade logging on fills
- `src/signals/mod.rs` - Added update_from_data (lock-free signal computation), is_vol_fast_warm/is_vol_slow_warm helpers
- `src/signals/funding.rs` - Added FundingRateMonitor::set() for direct value injection
- `src/main.rs` - Paper mode startup path, shared TradeBuffer/TickerState creation, conditional private WS spawn, trade_log_dir creation

## Decisions Made
- **Lock-free signal computation:** SignalEngine::update_from_data accepts pre-extracted BBO values, mid_ticks, imbalances, and funding data. The strategy loop extracts these under brief lock scopes (microseconds) then calls update_from_data without any locks held. This avoids holding the book lock during OFI, EWMA, and imbalance computation.
- **Dummy channel for paper mode:** Instead of restructuring tokio::select! to conditionally include the order_rx branch, a dummy unbounded channel is created that never receives messages. This keeps the select! pattern clean and branchless.
- **Warmup log throttling:** The warmup status message logs every 5 seconds rather than every tick (100ms), preventing log flooding during the ~2 second warmup period.
- **Date string without chrono:** Trade log filenames use a date string computed via Howard Hinnant's civil calendar algorithm, avoiding a new dependency for a trivial date formatting need.

## Deviations from Plan

None - plan executed exactly as written. All three tasks completed as specified with no auto-fixes needed (previous plans had already resolved all blocking compilation issues).

## Issues Encountered
None - all changes compiled and tested on first pass. The signal engine, paper trading engine, and feed infrastructure from Plans 01 and 02 integrated cleanly.

## User Setup Required
None - no external service configuration required. Paper mode runs against live public market data without API credentials.

## Next Phase Readiness
- Phase 4 complete: all 5 success criteria satisfied
  1. Paper trading mode runs full pipeline without real orders (mode="paper" in config.toml)
  2. Fill simulation uses queue-based model with back-of-queue assumption (PaperExecutionEngine)
  3. P&L updates on simulated fills, trade log records events (JSONL with signal snapshots)
  4. All signals update per tick and visible in stats output (microprice, OFI, vol, imbalance)
  5. Warmup gate prevents strategy action until EWMA estimators warm (all_warm check)
- Ready for Phase 5 (Avellaneda-Stoikov pricing model): BookSignals available per tick for reservation pricing
- Ready for Phase 6 (optimization): shared state architecture supports SPSC upgrade path

## Self-Check: PASSED

All files verified present:
- FOUND: src/feed/client.rs
- FOUND: src/feed/mod.rs
- FOUND: src/engine/mod.rs
- FOUND: src/signals/mod.rs
- FOUND: src/signals/funding.rs
- FOUND: src/main.rs

All commits verified:
- FOUND: cbd0547 (Task 1)
- FOUND: 6e4693c (Task 2)
- FOUND: b7763a1 (Task 3)

---
*Phase: 04-paper-trading-and-signals*
*Completed: 2026-02-16*
