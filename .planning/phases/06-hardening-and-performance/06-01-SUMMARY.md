---
phase: 06-hardening-and-performance
plan: 01
subsystem: engine
tags: [rtrb, spsc, lock-free, std-thread, hot-path, zero-allocation]

# Dependency graph
requires:
  - phase: 05-avellaneda-stoikov-and-signal-refinement
    provides: "Strategy enum dispatch, SignalEngine, RiskManager, MarginMonitor, PaperExecutionEngine"
  - phase: 03-minimum-viable-market-maker
    provides: "QuoteManager, ExecutionEngine, KillSwitch, ArrayOrderBook"
provides:
  - "HotPathEvent Copy struct (5 event types: BookUpdate, TickerUpdate, WalletUpdate, FillUpdate, Shutdown)"
  - "QuoteCommand Copy struct (UpdateQuotes, CancelAll) for strategy-to-IO return path"
  - "strategy_hot_loop() running on dedicated std::thread with spin-loop SPSC consumption"
  - "run_execution_consumer() on tokio runtime polling QuoteCommand SPSC"
  - "run_feed_spsc() pushing HotPathEvent after each book update (zero strategy-thread mutex contention)"
  - "Three SPSC ring buffers: event (feed->strategy), command (strategy->exec), feedback (exec->strategy)"
  - "PerformanceConfig with spsc_capacity and strategy_core_id"
  - "TradeBuffer.cumulative_volume for trade_volume_since_last delta computation"
affects: [06-02-cpu-pinning, 06-03-latency-histograms]

# Tech tracking
tech-stack:
  added: [rtrb 0.3]
  patterns: [SPSC ring buffer for lock-free thread communication, flat Copy struct for cache-friendly event transfer, spin-loop with std::hint::spin_loop(), dual-consumer polling pattern]

key-files:
  created:
    - src/engine/hot_path.rs
  modified:
    - Cargo.toml
    - src/engine/mod.rs
    - src/main.rs
    - src/feed/client.rs
    - src/feed/trade_buffer.rs
    - src/config/settings.rs
    - src/config/validation.rs
    - config.toml
    - src/risk/kill_switch.rs
    - src/risk/margin_monitor.rs

key-decisions:
  - "Three SPSC buffers instead of two: feed->strategy, strategy->exec, exec->strategy (rtrb is single-producer, no cloning)"
  - "Flat Copy HotPathEvent struct (all fields present, discriminant selects meaningful ones) for zero-allocation SPSC transfer"
  - "Spin-loop on strategy thread with std::hint::spin_loop() -- lowest latency for event consumption"
  - "Feed extracts BBO/microprice/imbalances under brief lock then pushes via SPSC -- strategy thread never touches book mutex"
  - "Paper fill simulation uses synthetic trades from trade_volume_since_last rather than accessing TradeBuffer directly"
  - "KillSwitch::active_flag() exposes Arc<AtomicBool> for strategy thread -- only shared mutable state"

patterns-established:
  - "SPSC pattern: I/O thread extracts data under lock, pushes Copy event, strategy thread reads lock-free"
  - "Dual-consumer pattern: strategy_hot_loop polls feedback_consumer then event_consumer each iteration"
  - "Stats gating: check Instant::now() every 50 events to avoid syscall overhead on every tick"

# Metrics
duration: 11min
completed: 2026-02-16
---

# Phase 06 Plan 01: SPSC Thread Separation Summary

**Lock-free SPSC ring buffer (rtrb) replacing Arc<Mutex<ArrayOrderBook>> shared-state with dedicated std::thread strategy hot loop consuming HotPathEvent, producing QuoteCommand back to tokio runtime**

## Performance

- **Duration:** 11 min
- **Started:** 2026-02-16T16:42:41Z
- **Completed:** 2026-02-16T16:53:57Z
- **Tasks:** 4
- **Files modified:** 11

## Accomplishments
- Strategy hot loop runs on dedicated `std::thread` ("strategy-hot") consuming events from SPSC ring buffer with zero mutex contention
- I/O thread pushes pre-extracted book data (BBO, microprice, imbalances, trade volume delta) through SPSC after each book update
- QuoteCommand flows back from strategy thread to execution consumer on tokio runtime via second SPSC
- Third SPSC (feedback) carries FillUpdate and WalletUpdate from execution consumer back to strategy thread
- Kill switch AtomicBool is the only shared mutable state between threads
- All 328 existing tests pass unchanged -- zero regression

## Task Commits

Each task was committed atomically:

1. **Task 1a: rtrb dependency, performance config, SPSC data types** - `f6dc9b1` (feat)
2. **Task 1b: strategy_hot_loop implementation** - `d0013f8` (feat)
3. **Task 1c: run_execution_consumer on tokio side** - `3550818` (feat)
4. **Task 2: Wire SPSC channels in main.rs, feed SPSC push, std::thread spawn** - `08edd83` (feat)

## Files Created/Modified
- `src/engine/hot_path.rs` - HotPathEvent, QuoteCommand, strategy_hot_loop(), stats emission, date utils
- `src/engine/mod.rs` - run_execution_consumer(), deprecated run_strategy_loop
- `src/main.rs` - 3 SPSC ring buffers, std::thread::Builder spawn, SIGINT with thread join timeout
- `src/feed/client.rs` - run_feed_spsc(), connect_and_run_spsc(), handle_message_spsc() pushing HotPathEvent
- `src/feed/trade_buffer.rs` - cumulative_volume field and accessor for trade volume delta
- `src/config/settings.rs` - PerformanceConfig (strategy_core_id, spsc_capacity) with defaults
- `src/config/validation.rs` - spsc_capacity >= 64 and power of 2, strategy_core_id >= -1
- `config.toml` - [performance] section with commented defaults
- `src/risk/kill_switch.rs` - active_flag() exposing Arc<AtomicBool> for strategy thread
- `src/risk/margin_monitor.rs` - update_rates() for pre-parsed f64 values from SPSC
- `Cargo.toml` - rtrb 0.3 dependency

## Decisions Made
- Three SPSC buffers (not two): rtrb is single-producer so feed and execution consumer cannot share a producer. The feedback SPSC (capacity 256) carries fills and wallet updates from execution consumer back to strategy thread.
- Flat Copy struct for HotPathEvent: all 18 fields always present, event_type discriminant selects which are meaningful. Avoids enum overhead, keeps struct under 256 bytes (fits in 4 cache lines).
- Spin-loop with std::hint::spin_loop() on the strategy thread: lowest possible latency for event consumption. CPU pinning (Phase 6 Plan 2) will prevent scheduler interference.
- Feed extracts BBO, microprice, and imbalances under a brief lock on the I/O thread, then pushes via SPSC. The strategy thread never touches the book mutex.
- Paper fill simulation on strategy thread uses synthetic trades derived from trade_volume_since_last (cumulative delta from TradeBuffer) rather than accessing the TradeBuffer directly through a mutex.
- Old run_strategy_loop marked #[deprecated] but preserved for backward compatibility.

## Deviations from Plan

None - plan executed exactly as written.

## Issues Encountered
None

## User Setup Required
None - no external service configuration required.

## Next Phase Readiness
- SPSC thread separation complete, ready for CPU pinning (Plan 06-02)
- The strategy_core_id config field is already in place (-1 = no pinning by default)
- Latency histograms (Plan 06-03) can instrument the SPSC timestamps (epoch-relative nanoseconds already in events)
- All existing functionality preserved: paper mode and live mode work through the new architecture

## Self-Check: PASSED

All 11 key files verified present. All 4 commit hashes (f6dc9b1, d0013f8, 3550818, 08edd83) verified in git log.

---
*Phase: 06-hardening-and-performance*
*Completed: 2026-02-16*
