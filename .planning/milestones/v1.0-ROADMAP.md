# Roadmap: HFT Engine

## Overview

Build a paper-trading market-making engine on Bybit perpetual futures in six phases following the dependency chain: types -> config -> logging -> connectivity -> market data -> order book -> signals -> strategy -> execution -> risk check -> paper trading. The strategy is to deliver a working fixed-spread market maker first (validates the entire pipeline end-to-end), then swap in Avellaneda-Stoikov pricing as a drop-in replacement. Each phase delivers an independently testable, runnable capability that builds on the previous.

## Phases

**Phase Numbering:**
- Integer phases (1, 2, 3): Planned milestone work
- Decimal phases (2.1, 2.2): Urgent insertions (marked with INSERTED)

Decimal phases appear between their surrounding integers in numeric order.

- [x] **Phase 1: Foundation and Connectivity** - Core types, configuration, logging, and live Bybit WebSocket feed
- [x] **Phase 2: Order Book and Basic Execution** - L2 order book with sub-microsecond updates and order lifecycle management
- [x] **Phase 3: Minimum Viable Market Maker** - Fixed-spread quoting with inventory management and risk checks on live data
- [x] **Phase 4: Paper Trading Engine and Signal Infrastructure** - Queue-based fill simulation and shared signal computation layer
- [x] **Phase 5: Avellaneda-Stoikov and Signal Refinement** - Academic market-making model replaces fixed-spread, full signal suite operational
- [x] **Phase 6: Hardening and Performance** - State persistence, crash recovery, SPSC ring buffer, CPU pinning, latency instrumentation

## Phase Details

### Phase 1: Foundation and Connectivity
**Goal**: The engine connects to Bybit, receives live market data, and has the type system and configuration that every subsequent component builds on
**Depends on**: Nothing (first phase)
**Requirements**: INFRA-01, INFRA-02, INFRA-05, INFRA-06, FEED-01, FEED-02, FEED-06, FEED-07, CFG-01, CFG-02, CFG-03, OBS-01
**Success Criteria** (what must be TRUE):
  1. Running the binary connects to Bybit Demo Trading WebSocket and prints raw L2 orderbook messages to structured log output
  2. Configuration loads from a TOML file with validated exchange settings, symbol, and API credentials (from environment variables)
  3. Core types (Price as i64 ticks, Quantity, OrderId, Side, Timestamp) compile and pass unit tests for conversion and arithmetic
  4. WebSocket automatically reconnects after disconnect and resumes receiving data within seconds
  5. Startup logs display active configuration values and build metadata for audit
**Plans**: 3 plans in 3 waves (sequential)

Plans:
- [x] 01-01-PLAN.md -- Core types and integer-tick price representation (TDD, Wave 1)
- [x] 01-02-PLAN.md -- TOML configuration, secrets management, and structured logging (Wave 2)
- [x] 01-03-PLAN.md -- Bybit WebSocket client with reconnection and clock sync (Wave 3)

### Phase 2: Order Book and Basic Execution
**Goal**: Live Bybit data maintains a correct, fast L2 order book, and the order execution layer can submit and track orders through their lifecycle
**Depends on**: Phase 1
**Requirements**: BOOK-01, BOOK-02, BOOK-03, BOOK-04, BOOK-05, FEED-03, FEED-04, FEED-05, FEED-08, EXEC-01, EXEC-02, EXEC-03, EXEC-04, EXEC-05, EXEC-06, RISK-07, RISK-09
**Success Criteria** (what must be TRUE):
  1. The order book maintains correct state from Bybit snapshots and delta updates, verified by periodic comparison against a fresh snapshot
  2. Order book exposes mid-price, microprice, spread, and imbalance metrics updated on every tick
  3. Sequence gaps in the Bybit feed trigger automatic re-snapshot and the book recovers without manual intervention
  4. A test order can be submitted to Bybit Demo Trading via REST API, tracked through Created->Sent->Acked->Filled/Cancelled states, and its final state matches the exchange
  5. Feed health monitoring detects stale data (no update for 5+ seconds) and logs a warning
**Plans**: 4 plans in 3 waves

Plans:
- [x] 02-01-PLAN.md -- Array-indexed L2 order book with snapshot/delta support and BookMetrics (TDD, Wave 1)
- [x] 02-02-PLAN.md -- Book maintenance, sequence gap handling, REST re-snapshot, and feed health monitoring (Wave 2)
- [x] 02-03-PLAN.md -- Order execution engine with HMAC-SHA256 REST client, lifecycle tracking, rate limiter, self-match prevention (Wave 1)
- [x] 02-04-PLAN.md -- Trade/ticker feed ingestion, raw binary message logging, and main.rs integration (Wave 3)

### Phase 3: Minimum Viable Market Maker
**Goal**: A fixed-spread market maker quotes on Bybit Demo Trading with inventory management and risk controls -- the first end-to-end validation of the full pipeline
**Depends on**: Phase 2
**Requirements**: MM-01, MM-05, MM-07, MM-08, INFRA-04, RISK-01, RISK-02, RISK-03, RISK-04, RISK-05, RISK-06, RISK-08, RISK-10, OBS-02
**Success Criteria** (what must be TRUE):
  1. The engine places bid and ask limit orders at mid-price +/- a configurable fixed spread on Bybit Demo Trading
  2. Quotes automatically skew away from the side where inventory is approaching the configured position limit
  3. Orders cancel on the appropriate side when hard position limits are reached
  4. The kill switch fires (cancels all orders) when triggered by SIGINT, max drawdown, or stale data -- and the engine shuts down cleanly
  5. Periodic stdout output shows current position, unrealized P&L, spread, and quote prices every few seconds
**Plans**: 3 plans in 3 waves (sequential)

Plans:
- [x] 03-01-PLAN.md -- Fixed-spread quoting strategy with inventory skew, Strategy enum, and config extensions (Wave 1)
- [x] 03-02-PLAN.md -- Risk management layer: pre-trade gate, kill switch, price velocity, daily loss (Wave 2)
- [x] 03-03-PLAN.md -- QuoteManager, private WebSocket, strategy event loop, and live Demo Trading (Wave 3)

### Phase 4: Paper Trading Engine and Signal Infrastructure
**Goal**: The engine runs against live data in paper-trading mode with queue-based fill simulation, and all signals (microprice, OFI, volatility, book signals) are computed per tick
**Depends on**: Phase 3
**Requirements**: SIM-01, SIM-02, SIM-03, SIM-04, SIM-05, SIM-06, SIG-01, SIG-02, SIG-03, SIG-04, SIG-05, SIG-06, SIG-07, SIG-08
**Success Criteria** (what must be TRUE):
  1. Paper trading mode runs the full market-making pipeline without submitting real orders, using queue-based fill simulation against live book data
  2. Fill simulation models queue position (back-of-queue assumption) and only fills when traded volume exceeds queue-ahead quantity
  3. Per-strategy and aggregate P&L updates on every simulated fill, and a trade log records every order, fill, and cancel with timestamps
  4. All signals (microprice, raw OFI, stationarized OFI, EWMA volatility fast/slow, book imbalance at 5 and 10 levels) update per tick and are visible in periodic output
  5. Signal warmup gates prevent the strategy from acting until all EWMA estimators report warm
**Plans**: 4 plans in 2 waves

Plans:
- [x] 04-01-PLAN.md -- Signal computation engine: OFI, EWMA volatility, book imbalance, funding rate, BookSignals aggregate (TDD, Wave 1)
- [x] 04-02-PLAN.md -- Paper trading engine: shadow orders, queue-based fill simulation, P&L tracking, trade log (Wave 1)
- [x] 04-03-PLAN.md -- Integration: shared state wiring, signal engine in strategy loop, paper trading mode, stats output (Wave 2)
- [x] 04-04-PLAN.md -- Gap closure: windowed OFI accumulation and warmup log visibility fix (Wave 3)

### Phase 5: Avellaneda-Stoikov and Signal Refinement
**Goal**: The market maker uses Avellaneda-Stoikov reservation pricing with OFI skew and dynamic gamma, replacing the fixed-spread model with academically-grounded quoting
**Depends on**: Phase 4
**Requirements**: MM-02, MM-03, MM-04, MM-06, MM-09, RISK-11
**Success Criteria** (what must be TRUE):
  1. The market maker computes reservation price using the A-S formula (r = microprice - q * gamma * sigma^2 * tau) and optimal spread, observable in periodic output
  2. OFI-based quote skewing shifts both bid and ask based on stationarized OFI direction and magnitude
  3. Gamma increases automatically as inventory approaches position limits (dynamic risk aversion)
  4. End-of-session inventory flattening narrows quotes and increases aggressiveness as tau approaches zero
  5. Margin monitoring reads Bybit account IM/MM rates and reduces position limits or triggers emergency flatten at configured thresholds
**Plans**: 3 plans in 3 waves (sequential)

Plans:
- [x] 05-01-PLAN.md -- A-S pure math: reservation price, optimal spread, kappa, dynamic gamma, tau, flattening, OFI skew (TDD, Wave 1)
- [x] 05-03-PLAN.md -- Margin monitoring: wallet WS, MarginMonitor, tiered risk response (Wave 2, depends on 05-01)
- [x] 05-02-PLAN.md -- Strategy enum integration, on_tick() signature, config validation, engine wiring (Wave 3, depends on 05-01 + 05-03)

### Phase 6: Hardening and Performance
**Goal**: The engine is resilient to crashes, restarts cleanly, uses lock-free SPSC communication between threads, pins the hot path to a CPU core, and has latency instrumentation proving the performance budget
**Depends on**: Phase 5
**Requirements**: OPS-01, OPS-02, OPS-03, OPS-04, INFRA-03, PERF-01, PERF-02, PERF-03
**Success Criteria** (what must be TRUE):
  1. Graceful shutdown on SIGTERM/SIGINT cancels all resting orders, persists state (positions, P&L, order IDs) to disk, and closes connections
  2. After a crash and restart, the engine reconciles internal state against Bybit position and order endpoints and resumes trading without manual intervention
  3. The hot-path event loop runs on a CPU-pinned thread communicating with the I/O thread via SPSC ring buffer, with no shared mutable state except the kill switch atomic
  4. Zero heap allocations on the hot path verified by a counting allocator that panics on allocation during benchmark runs
  5. HDR histogram latency tracking reports p50/p90/p99/p99.9 for each pipeline stage, and the full tick-to-order path stays under 50us at p99
**Plans**: 3 plans in 3 waves (sequential)

Plans:
- [x] 06-01-PLAN.md -- SPSC ring buffer integration, HotPathEvent/QuoteCommand types, std::thread strategy loop, feed-to-SPSC push (Wave 1)
- [x] 06-02-PLAN.md -- CPU pinning via core_affinity, HDR histogram latency instrumentation, zero-allocation verification test (Wave 2, depends on 06-01)
- [x] 06-03-PLAN.md -- State persistence with bincode, crash recovery, Bybit DCP, enhanced graceful shutdown (Wave 2, depends on 06-01)

## Progress

**Execution Order:**
Phases execute in numeric order: 1 -> 2 -> 3 -> 4 -> 5 -> 6

| Phase | Plans Complete | Status | Completed |
|-------|----------------|--------|-----------|
| 1. Foundation and Connectivity | 3/3 | Complete | 2026-02-15 |
| 2. Order Book and Basic Execution | 4/4 | Complete | 2026-02-15 |
| 3. Minimum Viable Market Maker | 3/3 | Complete | 2026-02-16 |
| 4. Paper Trading Engine and Signal Infrastructure | 4/4 | ✓ Complete | 2026-02-16 |
| 5. Avellaneda-Stoikov and Signal Refinement | 3/3 | ✓ Complete | 2026-02-16 |
| 6. Hardening and Performance | 3/3 | ✓ Complete | 2026-02-16 |
