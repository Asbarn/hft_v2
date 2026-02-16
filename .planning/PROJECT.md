# HFT Engine

## What This Is

A production-architecture Rust high-frequency trading engine for Bybit perpetual futures, delivering Avellaneda-Stoikov market making with paper trading over live WebSocket feeds. Features integer-tick pricing, lock-free SPSC architecture with CPU-pinned hot path, comprehensive signal infrastructure (microprice, OFI, EWMA volatility), and crash recovery with exchange reconciliation. V1.0 shipped as paper trading; v1.1 targets additional strategies and live trading preparation.

## Core Value

The shared signal infrastructure (microprice, OFI, EWMA volatility) computed once per tick and consumed by all strategies must be correct, fast (<10us), and zero-allocation -- everything else builds on this foundation.

## Requirements

### Validated

- ✓ INFRA-01: Integer-tick price representation (i64) -- v1.0
- ✓ INFRA-02: Core type definitions (Price, Quantity, OrderId, Side, Timestamp) -- v1.0
- ✓ INFRA-03: SPSC ring buffer (rtrb) lock-free I/O-to-strategy communication -- v1.0
- ✓ INFRA-04: Enum-based strategy dispatch (zero-cost polymorphism) -- v1.0
- ✓ INFRA-05: Monotonic order ID generation (boot_epoch_ms + atomic counter) -- v1.0
- ✓ INFRA-06: API key/secrets from environment variables -- v1.0
- ✓ BOOK-01: Array-indexed L2 order book with O(1) updates -- v1.0
- ✓ BOOK-02: Snapshot application -- v1.0
- ✓ BOOK-03: Incremental delta updates -- v1.0
- ✓ BOOK-04: Enriched metrics (mid-price, microprice, spread, imbalance) -- v1.0
- ✓ BOOK-05: Sequence gap handling with re-snapshot -- v1.0
- ✓ FEED-01: Bybit V5 WebSocket client (orderbook.50) -- v1.0
- ✓ FEED-02: serde_json message parser -- v1.0
- ✓ FEED-03: Book maintenance (snapshot + delta consistency) -- v1.0
- ✓ FEED-04: Trade/ticker feed ingestion -- v1.0
- ✓ FEED-05: Feed health monitoring (stale data detection) -- v1.0
- ✓ FEED-06: Automatic reconnection with re-snapshot -- v1.0
- ✓ FEED-07: Exchange clock synchronization -- v1.0
- ✓ FEED-08: Raw message logging (binary, nanosecond timestamps) -- v1.0
- ✓ SIG-01: Microprice fair value estimator -- v1.0
- ✓ SIG-02: Raw OFI (Cont et al. 2014) -- v1.0
- ✓ SIG-03: Stationarized OFI (Wang et al. 2021 log-transform) -- v1.0
- ✓ SIG-04: EWMA realized volatility (fast/slow, lambda 0.86/0.94) -- v1.0
- ✓ SIG-05: Book imbalance at top-5 and top-10 levels -- v1.0
- ✓ SIG-06: BookSignals aggregate struct -- v1.0
- ✓ SIG-07: Signal warmup gating (is_warm() on all estimators) -- v1.0
- ✓ SIG-08: Funding rate monitoring from ticker stream -- v1.0
- ✓ MM-01: Fixed-spread quoting with inventory skew -- v1.0
- ✓ MM-02: Avellaneda-Stoikov reservation price -- v1.0
- ✓ MM-03: A-S optimal spread with kappa from spread bounds -- v1.0
- ✓ MM-04: OFI-based quote skewing -- v1.0
- ✓ MM-05: Inventory management with hard position limits -- v1.0
- ✓ MM-06: Dynamic gamma (risk aversion scales with inventory) -- v1.0
- ✓ MM-07: Minimum spread floor -- v1.0
- ✓ MM-08: Quote refresh logic (tick-size tolerance) -- v1.0
- ✓ MM-09: End-of-session inventory flattening -- v1.0
- ✓ RISK-01: Per-strategy position limits -- v1.0
- ✓ RISK-02: Aggregate cross-strategy position limit -- v1.0
- ✓ RISK-03: Maximum daily loss limit -- v1.0
- ✓ RISK-04: Fat-finger checks -- v1.0
- ✓ RISK-05: Kill switch (automatic triggers) -- v1.0
- ✓ RISK-06: Kill switch (manual SIGINT trigger) -- v1.0
- ✓ RISK-07: Order rate limiting (Bybit 10/sec) -- v1.0
- ✓ RISK-08: Stale data detection with order cancellation -- v1.0
- ✓ RISK-09: Self-match prevention (client-side + exchange SMP) -- v1.0
- ✓ RISK-10: Price velocity circuit breaker (5-sigma) -- v1.0
- ✓ RISK-11: Margin monitoring (IM/MM tiered response) -- v1.0
- ✓ EXEC-01: Order intent abstraction -- v1.0
- ✓ EXEC-02: Urgency-based order placement -- v1.0
- ✓ EXEC-03: Order amendment with cancel-replace fallback -- v1.0
- ✓ EXEC-04: Order lifecycle state machine -- v1.0
- ✓ EXEC-05: REST API order submission (Demo Trading) -- v1.0
- ✓ EXEC-06: Position reconciliation (periodic REST check) -- v1.0
- ✓ SIM-01: Queue-based fill simulation -- v1.0
- ✓ SIM-02: Conservative fill model (back-of-queue, fill probability) -- v1.0
- ✓ SIM-03: Shadow order list -- v1.0
- ✓ SIM-04: Configurable latency injection -- v1.0
- ✓ SIM-05: Per-strategy and aggregate P&L tracking -- v1.0
- ✓ SIM-06: Trade log / audit trail -- v1.0
- ✓ OPS-01: Graceful shutdown (cancel orders, persist state) -- v1.0
- ✓ OPS-02: State persistence (bincode to disk) -- v1.0
- ✓ OPS-03: Crash recovery (exchange reconciliation) -- v1.0
- ✓ OPS-04: Bybit DCP (Disconnect Cancel All) -- v1.0
- ✓ PERF-01: CPU-pinned strategy thread -- v1.0
- ✓ PERF-02: Zero heap allocation on hot path (counting allocator verified) -- v1.0
- ✓ PERF-03: HDR histogram latency tracking -- v1.0
- ✓ CFG-01: TOML configuration with all parameters -- v1.0
- ✓ CFG-02: Configuration validation at startup -- v1.0
- ✓ CFG-03: Runtime config display with build metadata -- v1.0
- ✓ OBS-01: Structured logging via tracing crate -- v1.0
- ✓ OBS-02: Periodic runtime statistics output -- v1.0

### Active

(To be defined in next milestone -- see `/gsd:new-milestone`)

### Out of Scope

- Live trading / real order submission -- v2 after paper trading validates strategies
- Multiple exchange support -- Bybit only; abstract gateway designed for future adapters
- RL-based parameter tuning -- v2 optimization after baseline strategies proven
- Backtesting framework -- separate tooling, not in engine
- GUI / dashboard -- CLI and log-based observability sufficient
- Kernel bypass / DPDK -- TCP sufficient for crypto latencies
- Multiple instruments -- prove on BTCUSDT perp first
- Funding rate arbitrage -- different strategy class
- Smart order routing -- single exchange
- Strategy hot-reload -- restart is cheap for paper trading

## Context

**Shipped v1.0** with 16,760 LOC Rust across 58 source files, 349 passing tests.

**Tech stack:** Rust 2024, tokio (async I/O), tokio-tungstenite (WebSocket), serde/serde_json (serialization), rtrb (SPSC ring buffer), core_affinity (CPU pinning), hdrhistogram (latency), bincode (state persistence), tracing (logging), HMAC-SHA256 (Bybit auth).

**Architecture:** Two-thread model -- tokio async thread handles all I/O (WebSocket feeds, REST orders, wallet updates), strategy std::thread runs the CPU-pinned hot loop. Connected by three SPSC ring buffers (feed->strategy, strategy->exec, exec->strategy). Kill switch is only shared mutable state (AtomicBool).

**Paper trading:** Queue-based fill simulation with back-of-queue assumption. Fills require traded volume > queue position, with configurable fill probability (30-50%). More realistic than simple fill-on-cross.

**Known limitations:**
- Reconciler position uses i64 lots with 1000x multiplier for lot_size=0.001 -- needs parameterization for other symbols
- VPIN signal deferred to v1.1 (referenced in requirements but not implemented in v1.0)
- Queue model for Bybit L2 data (aggregated depth, not order-by-order) is a simplification

## Constraints

- **Language**: Rust -- non-negotiable for latency guarantees and zero-cost abstractions
- **Hot path**: Zero heap allocation, no dynamic dispatch, single-threaded CPU-pinned
- **Latency**: <50us tick-to-order on hot path
- **Exchange**: Bybit perpetual futures WebSocket API
- **Simulation**: Queue-based fill model for paper trading realism
- **Build**: `opt-level=3`, `lto="fat"`, `codegen-units=1`, `panic="abort"`, `target-cpu=native`

## Key Decisions

| Decision | Rationale | Outcome |
|----------|-----------|---------|
| Bybit as initial exchange | Good liquidity on perpetuals, well-documented WebSocket API | ✓ Good -- V5 API worked well |
| Fresh start (ignore existing skeleton) | Existing code is bare; spec requires fundamentally different structure | ✓ Good -- clean architecture |
| Queue-based fill simulation | Market making P&L dominated by queue position; simple sim would give misleading results | ✓ Good -- realistic paper trading |
| Single-threaded hot path | Avoids lock contention, maximizes cache locality (Bilokon & Gunduz 2023) | ✓ Good -- zero mutex on hot path |
| Enum dispatch over dyn Trait | Zero-cost on hot path; known strategies don't need runtime extensibility | ✓ Good -- zero overhead strategy dispatch |
| EWMA over windowed statistics | O(1) update, no allocation, sufficient for HFT signal accuracy | ✓ Good -- used for vol and OFI |
| Stationarized OFI over raw OFI | Wang et al. (2021): stronger linear relationship with mid-price | ✓ Good -- log-transform dampens outliers |
| Fixed-spread first, then A-S | Validates pipeline before model complexity | ✓ Good -- caught integration issues early |
| Signals deferred to Phase 4 | Fixed-spread quoting needs only mid-price | ✓ Good -- kept Phase 3 focused |
| SPSC/CPU pinning last (Phase 6) | Get correctness first, optimize thread architecture last | ✓ Good -- clean refactor |
| Integer-tick P&L (i64) | Prevents f64 drift across all financial calculations | ✓ Good -- zero precision issues |
| Kappa from spread bounds (not MLE) | Simpler calibration, Hummingbot-validated approach | ✓ Good -- avoids online estimation |
| Bincode for state persistence | Compact, fast, zero-allocation serialization | ✓ Good -- atomic temp-file-rename pattern |
| Exchange as source of truth on recovery | If persisted state disagrees with exchange, exchange wins | ✓ Good -- safe recovery semantics |

---
*Last updated: 2026-02-16 after v1.0 milestone*
