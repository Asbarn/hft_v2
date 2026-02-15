# Project Research Summary

**Project:** HFT Engine v2 (Rust, Bybit Perpetual Futures)
**Domain:** High-frequency cryptocurrency trading engine
**Researched:** 2026-02-15
**Confidence:** MEDIUM

## Executive Summary

This is a professional-grade high-frequency trading engine for crypto perpetual futures with a <50us tick-to-order latency target. Expert implementations follow a hot-path/cold-path architecture pattern: a single-threaded, zero-allocation, CPU-pinned event loop for the latency-critical pipeline, communicating via lock-free SPSC ring buffers with async I/O threads handling WebSocket feeds and logging. The system requires three core strategies (Avellaneda-Stoikov market making, momentum trading, mean-reversion scalping) operating through a shared signal computation layer (microprice, OFI, VPIN, volatility), with queue-based paper trading simulation to validate profitability before live deployment.

The recommended approach is an 8-phase build starting with allocation-free primitives and lock-free data structures, progressing through order book construction, signal computation, strategy implementation, risk management, paper trading simulation, live feed integration, and finally full system integration. The critical architectural decision is maintaining strict separation between hot path (synchronous, no heap allocation, enum dispatch) and cold path (async tokio, JSON parsing, logging). Core technologies: Rust 2024 edition, tokio for I/O only, crossbeam-channel for inter-thread communication, simd-json for hot-path parsing, custom array-based order book, integer-tick price representation, and criterion for latency benchmarking.

The highest-risk pitfalls are: (1) accidental heap allocation on the hot path destroying latency guarantees, (2) floating-point precision errors corrupting signals and positions over time, (3) unrealistic fill simulation producing false confidence in strategy profitability, and (4) incorrect lock-free order book implementation under concurrent access. All four are preventable through: disciplined use of pre-allocated buffers with zero-allocation testing, integer-tick price representation from day one, queue-based fill modeling (not fill-on-cross), and questioning whether lock-free is necessary given the single-threaded hot path design.

## Key Findings

### Recommended Stack

The stack is cleanly divided between cold-path (async I/O, ergonomic libraries) and hot-path (zero-allocation primitives). WebSearch/WebFetch were unavailable, so all version numbers are based on training data (January 2025 cutoff) and require verification via `cargo search` before use.

**Core technologies:**
- **Rust 2024 edition** — Latest stable edition (Feb 2025), enables modern async/gen features, PROJECT.md incorrectly flags this as invalid but it IS valid
- **tokio + tokio-tungstenite + rustls** (cold path only) — Industry-standard async runtime for WebSocket I/O and config management, must NEVER touch the hot path
- **crossbeam-channel** (SPSC ring buffers) — Fastest bounded channel for cold-to-hot communication, superior to std::sync::mpsc and flume for this use case
- **simd-json** (hot path parsing) — 2-5x faster than serde_json using SIMD instructions, critical for parsing Bybit's JSON WebSocket messages within the 5us parsing budget
- **Custom order book** (array-based, fixed-size) — No existing crate meets sub-us update requirements; must build sorted price-level arrays with binary search and pre-allocated capacity
- **Fixed-point arithmetic** (i64 prices) — Bybit tick sizes are known; represent prices as integer ticks to avoid all floating-point comparison and accumulation errors
- **criterion + hdrhistogram** — Statistical benchmarking and latency distribution tracking; essential for validating the <50us budget throughout development

**What NOT to use:**
- dashmap (concurrent HashMap with locks, hot path is single-threaded), nom (parser combinator for binary protocols, Bybit uses JSON), rust_decimal (10-50x slower than i64 fixed-point), BTreeMap/HashMap for order book (too slow, poor cache locality), tokio on hot path (async overhead violates latency budget), any `Box<dyn Trait>` on hot path (vtable indirection prevents inlining).

### Expected Features

The feature landscape divides into three tiers: table stakes for a functional paper-trading HFT engine, competitive differentiators, and v2+ future features deliberately excluded from scope.

**Must have (table stakes):**
- WebSocket L2 orderbook feed from Bybit with snapshot+delta maintenance and sequence gap detection
- Lock-free orderbook (sub-us updates), microprice/OFI/VPIN/volatility signals (shared computation layer)
- Three strategies: Avellaneda-Stoikov market making with VPIN spread adjustment, momentum trading with OFI confirmation, mean-reversion scalping
- Queue-based paper trading fill simulation (not fill-on-cross) modeling queue position and fill probability
- Multi-strategy orchestration with market regime detection (QuietLiquid, Trending, Volatile, Illiquid, Toxic)
- Risk management: per-strategy and aggregate position limits, VPIN-dynamic limits, kill switch with multiple triggers
- Order management with intent abstraction and urgency-based placement
- TOML configuration, structured logging (tracing), latency metrics (HDR histograms), P&L tracking

**Should have (competitive differentiators):**
- Queue-position-aware fill simulation — most paper trading uses naive price-crossing which overestimates market-making profitability by orders of magnitude
- Stationarized OFI (Wang et al. 2021) — stronger linear relationship with price moves than raw OFI
- VPIN-dynamic risk limits — tighten limits when flow toxicity detected, prevents the #1 market-making killer (informed trader pick-off)
- Regime-aware strategy orchestration — prevents running market-making during crashes or momentum during range-bound consolidation
- CPU-pinned single-threaded hot path with core isolation — professional HFT pattern that most hobby bots skip
- Adverse selection tracking — detect when fills are disproportionately on the wrong side and adjust quotes asymmetrically

**Defer (v2+):**
- Live order submission to exchange (requires proven profitable paper trading first)
- Multi-exchange support (multiplies complexity, zero value until single-exchange proven)
- GUI/web dashboard (massive engineering effort, use structured logging + CLI for v1)
- Historical backtesting framework (paper trading on live data IS forward-testing, more reliable than backtesting for HFT)
- ML/RL parameter optimization (need baseline data from paper trading first)
- Multiple instruments simultaneously (doubles complexity, single instrument for v1)

### Architecture Approach

The architecture is a strict hot-path/cold-path separation with lock-free SPSC ring buffers at every thread boundary. The hot path is a single-threaded, zero-allocation, CPU-pinned event loop executing: read market data event from SPSC → update order book (1us) → compute signals (10us) → run strategies via enum dispatch (15us) → pre-trade risk checks (5us) → emit order actions to SPSC (5us). Total budget: <50us tick-to-order. The cold path runs a tokio multi-threaded runtime on separate cores handling WebSocket I/O, JSON parsing, paper exchange fill simulation, position/PnL tracking, and telemetry output. All data crossing thread boundaries is `Copy` types serialized through ring buffers—no shared memory except a single AtomicBool kill switch.

**Major components:**
1. **Market Data Pipeline** — Cold-path WebSocket client (tokio-tungstenite) receives JSON, normalizer parses to compact binary MarketEvent (64 bytes), SPSC producer writes to ring buffer; hot-path consumer deserializes to stack structs and applies to order book
2. **Signal Engine** — Hot-path zero-allocation modules computing microprice (O(1) from top-of-book), OFI raw/stationarized/multi-level (O(1) EWMA normalization), VPIN (volume buckets + rolling window), EWMA volatility (fast/slow), book imbalance; all signals aggregated into a flat SignalState struct passed by reference
3. **Strategy Orchestrator** — Enum dispatch (not trait objects) for three strategies, regime detection (rule-based classification from signal values), strategy routing based on regime, action buffer collection (ArrayVec, no Vec growth)
4. **Execution + Risk** — Pre-trade risk checks (position/notional/rate limits, fat-finger checks, VPIN-dynamic limits, kill switch gate), order state machine (pre-allocated slots, no Vec), intent-to-action translation with urgency levels, SPSC producer to gateway
5. **Paper Exchange (cold path)** — Queue-based fill simulator tracking estimated queue position per resting order, fill probability engine consuming real trade flow, simulated fills produce FillReports sent back to hot path via SPSC; architecturally identical to where a live exchange gateway would sit
6. **Observability** — Hot path emits lightweight TelemetryEvent structs to SPSC (never calls tracing macros directly), cold-path telemetry thread drains buffer and formats for tracing output, HDR histogram latency tracking, periodic CLI statistics summary

### Critical Pitfalls

Research identified 10 critical pitfalls and numerous moderate ones. The top 5 by impact-to-fix-cost ratio:

1. **Accidental heap allocation on hot path** — A single `Vec::push`, `String::format`, `Box::new`, or even a `tracing::info!()` macro introduces allocator calls (100-500ns each, worse under contention). Prevention: use `#[global_allocator]` with a counting allocator that panics on hot-path thread allocations during benchmarks. Pre-allocate all buffers at startup. Ban `String`, `Vec`, `Box`, `HashMap`, `format!()`, `.collect()` on hot path. Use ArrayVec, fixed arrays, and inline arrays. Logging: write raw events to SPSC ring buffer, format on cold thread.

2. **Floating-point precision destroys signal accuracy over time** — Using `f64` for prices causes comparison failures (`0.1 + 0.2 != 0.3`), catastrophic cancellation in OFI/VPIN subtraction (cumulative buy volume minus sell volume loses all significant digits after hours), EWMA drift from repeated rounding errors, position/PnL tracking divergence from exchange values. Prevention: store prices and quantities as integer ticks (i64 with implicit tick_size scaling). Order book keys by integer tick price. VPIN/OFI use Kahan summation or periodic resets. Position tracking uses integer lots. Convert to f64 only at I/O boundaries for display.

3. **Unrealistic fill simulation produces false confidence** — Fill-on-cross simulation massively overestimates market-making profitability because it ignores queue position (500 BTC may be ahead of you at the best bid), market impact (your order changes the microprice), adverse selection (fills are more likely when price moves against you), asymmetric fills (one side fills more due to adverse flow), cancel latency (orders may fill during the network round-trip for cancel requests). Prevention: implement queue-based fill model from day one (no "temporary" simpler model). Track queue position as `queue_ahead = total_qty_at_level - your_qty`. Fill only when `volume_traded >= queue_ahead + your_qty`. Model cancel latency (50-200ms). Walk the book for aggressive orders.

4. **Lock-free order book incorrectness under concurrent access** — Lock-free data structures are notoriously difficult: ABA problems, torn reads (seeing half-updated multi-word data), memory ordering bugs (Relaxed where Acquire/Release needed), memory reclamation races. Prevention: question whether lock-free is necessary given the single-threaded hot path. If only one thread writes and reads the book, a plain `Vec<PriceLevel>` is correct, simple, cache-friendly, and needs no locks. If a separate thread needs to read for monitoring, use double-buffering (writer updates back copy, atomically swaps pointer) not a general lock-free structure. If truly lock-free is required, use `crossbeam-epoch` for memory reclamation and `loom` for exhaustive concurrency testing.

5. **EWMA initialization bias** — EWMA initialized to zero is biased toward zero for ~3N observations (30 ticks for N=10 fast EWMA, 300 ticks for N=100 slow). During convergence, volatility estimates from single observations are meaningless, causing Avellaneda-Stoikov to quote absurdly tight spreads on startup. Prevention: track observation count per EWMA, expose `is_warm() -> bool`, gate signal generation until all EWMAs have received 2*N observations. Better: use SMA initialization (accumulate first N observations, compute SMA, then switch to EWMA recursion). Strategy orchestrator must not trade until ALL signals report warm.

## Implications for Roadmap

Based on research findings and dependency analysis, an 8-phase roadmap structure is recommended. Phase ordering reflects hard dependencies between components and the principle that every component should be independently testable with synthetic data before integration.

### Phase 1: Core Infrastructure & Primitives
**Rationale:** Everything depends on these. The SPSC ring buffer must be correct and benchmarked before anything else uses it. Types (Price, Qty, Side) establish the vocabulary for the entire system. Allocation-free discipline must be established from the first line of hot-path code—retrofitting is a near-complete rewrite.

**Delivers:**
- Core types (Price/Qty/Side as newtypes over i64/u64 with fixed-point arithmetic)
- SPSC ring buffer implementation (power-of-2 capacity, cache-line padded, zero-allocation)
- Circular buffer for rolling windows (EWMA history, trade buffers)
- Object pool for pre-allocated order slots
- Fast math utilities (EWMA update, fixed-point helpers)
- Clock/timing (rdtsc or Instant-based for latency measurement)
- Counting allocator setup for zero-allocation verification

**Addresses:** Pitfall #1 (heap allocation), Pitfall #3 (float precision), Pitfall #9 (latency measurement), Pitfall #2 (false sharing in ring buffer design)

**Stack elements:** Custom implementations, core Rust stdlib only, crossbeam-utils for CachePadded

**Research needed:** Standard patterns, skip `/gsd:research-phase`

---

### Phase 2: Order Book & Market Data Structures
**Rationale:** The order book is the foundation of the hot path. Signals, strategies, and fill simulation all depend on correct book state. Build and benchmark the book before anything consumes it. This phase also introduces the WebSocket feed (cold path) and market data event types (hot/cold boundary).

**Delivers:**
- Binary market data event types (BookSnapshot, BookDelta, Trade as Copy types)
- Lock-free L2 order book (array-based price levels, pre-allocated, <1us updates)
- Book builder logic (snapshot + delta application, sequence number validation)
- Bybit WebSocket client (tokio-tungstenite with reconnection logic, ping/pong handling)
- Market data normalizer (JSON parsing to binary events via simd-json on cold path)
- Feed health monitoring (staleness detection, sequence gap handling)

**Addresses:** Pitfall #6 (lock-free correctness), Pitfall #8 (WebSocket reconnection/sequence gaps), FEATURES.md table stakes (L2 feed, book maintenance, feed health)

**Stack elements:** tokio, tokio-tungstenite, rustls, simd-json, custom order book

**Research needed:** **Yes, Phase 2 needs research** — Bybit V5 API specifics (exact ping/pong protocol, sequence number format, snapshot/delta message schemas, reconnection behavior, rate limits). WebSearch/WebFetch were unavailable during project research, so Bybit integration details have LOW confidence and need verification against current official docs before implementation.

---

### Phase 3: Signal Computation Engine
**Rationale:** Signals are pure computation on book state. Can be developed and tested with synthetic book data from Phase 2 without any network connectivity. Each signal is independently testable with known inputs and expected outputs. Must establish O(1) incremental update patterns and warm-up tracking for EWMA-based signals.

**Delivers:**
- Microprice calculation (volume-weighted from top-of-book)
- OFI (Order Flow Imbalance): raw, stationarized (Wang et al. 2021), multi-level variants
- VPIN (Volume-synchronized Probability of Informed Trading) with volume bucketing and trade classification
- EWMA volatility (fast/slow windows with warm-up tracking and bias correction)
- Book pressure signals (bid/ask imbalance at multiple levels, spread, depth)
- SignalState aggregation struct (flat layout, passed by reference)
- Signal warm-up interface (`is_warm()` for EWMA gates)

**Addresses:** Pitfall #4 (EWMA initialization bias), FEATURES.md table stakes (signal infrastructure), differentiator (stationarized OFI)

**Stack elements:** Custom implementations with EWMA math, no external dependencies beyond Phase 1 primitives

**Research needed:** **Possibly Phase 3 needs research** — VPIN computation for crypto markets has nuances (volume bucket sizing, bulk volume classification vs. tick rule, appropriate window length for Bybit perpetuals). The academic literature (Yildiz et al. 2020, Kang et al. 2020) provides foundations but crypto-specific calibration may need deeper investigation. Consider `/gsd:research-phase` if VPIN implementation details are unclear during planning.

---

### Phase 4: Strategy Framework & Orchestrator
**Rationale:** Strategies consume signals and book state. The orchestrator and regime detection can be tested with synthetic signal snapshots. Individual strategies can be unit-tested with known signal inputs and verified action outputs. This phase establishes enum dispatch pattern and action buffer handling.

**Delivers:**
- Strategy enum (MarketMaker/Momentum/Scalper) with enum dispatch (not trait objects)
- StrategyAction enum and ActionBuffer (ArrayVec<StrategyAction, 8>, zero-alloc)
- Market regime detection (rule-based classification: QuietLiquid, Trending, Volatile, Illiquid, Toxic)
- Strategy orchestrator (regime detection → strategy routing → action collection)
- Avellaneda-Stoikov market making (reservation price, optimal spread, inventory penalty, VPIN spread adjustment, OFI skew)
- Momentum trading strategy (composite signal entry with OFI confirmation)
- Scalping strategy (z-score mean-reversion with tight exits)
- Per-strategy parameter configuration (TOML deserialization)

**Addresses:** FEATURES.md table stakes (all three strategies, orchestration, regime detection), Pitfall #10 (A-S model misapplication), differentiator (regime-aware orchestration)

**Stack elements:** serde + toml for config, custom implementations for strategy logic

**Research needed:** Standard patterns, skip `/gsd:research-phase` (academic foundations well-documented in PROJECT.md references)

---

### Phase 5: Risk Management & Execution Engine
**Rationale:** Risk and execution sit at the end of the hot-path pipeline. They consume strategy actions and produce order actions. Can be tested independently with synthetic action inputs. The kill switch design must be integrated into the event loop skeleton from Phase 1, but the full risk logic comes here.

**Delivers:**
- Pre-trade risk checks (position limits per-strategy and aggregate, notional limits, order size sanity checks)
- VPIN-dynamic risk limits (tighten when flow toxicity detected)
- Order rate limiting (prevent strategy bugs from spamming exchange)
- Kill switch (manual + automatic triggers: drawdown, VPIN threshold, feed death, rapid loss)
- Execution engine with order state machine (Created → Sent → Acked → Filled/Cancelled/Rejected)
- Order intent abstraction (strategies emit intents, execution translates to concrete orders)
- Cancel/replace logic (atomic cancel-replace for market-making quote updates)
- Urgency-based order placement (passive/normal/aggressive/critical urgency levels)
- Pre-allocated order slots (fixed-size array, no Vec growth on hot path)

**Addresses:** Pitfall #5 (kill switch race condition), FEATURES.md table stakes (risk management, order management)

**Stack elements:** Custom implementations, all hot-path zero-allocation logic

**Research needed:** Standard patterns, skip `/gsd:research-phase`

---

### Phase 6: Paper Trading Simulation
**Rationale:** The paper exchange consumes OrderActions and produces FillReports. It needs the order book data (forwarded from hot path or reconstructed from the same MD feed). This is the first cross-thread integration testing end-to-end SPSC communication. The queue-based fill model is the differentiating feature that prevents false confidence.

**Delivers:**
- Queue-based fill simulation (track estimated queue position per resting order, fill only when volume trades through)
- Fill probability engine (pro-rata or time-priority model, configurable)
- Simulated order book integration (shadow orders alongside real book, fill logic checks real trade flow)
- Simulated latency injection (configurable 1-10ms delay between intent and placement)
- Paper exchange gateway (consumes OrderAction SPSC, produces FillReport SPSC)
- Position tracker (per-strategy and aggregate position/PnL, running statistics)
- Trade log / audit trail (structured logging of every order, fill, cancel, signal snapshot)
- Gateway trait abstraction (paper vs. future live gateway substitution)

**Addresses:** Pitfall #7 (unrealistic fill simulation), FEATURES.md table stakes (paper trading with queue model), differentiator (queue-position-aware fills)

**Stack elements:** Custom implementations, Phase 1 ring buffers, Phase 2 order book for fill logic

**Research needed:** **Possibly Phase 6 needs research** — Queue-based fill simulation for Bybit's specific L2 data format (which provides depth but limited trade-by-trade granularity compared to full order-by-order feeds). The model must estimate queue position from aggregated L2 levels and infer fills from trade messages or book quantity changes. This may need phase-specific research into realistic queue models for crypto perpetuals. Consider `/gsd:research-phase` if fill model details are unclear.

---

### Phase 7: Configuration & Observability
**Rationale:** Config and observability are cross-cutting concerns but can be deferred until the core pipeline exists. This phase externalizes all hardcoded parameters and establishes production-ready logging/metrics.

**Delivers:**
- TOML configuration file structure (engine settings, strategy parameters, risk limits, signal config)
- Configuration validation at startup (range checks, type checks, cross-field validation)
- Structured logging setup (tracing + tracing-subscriber + tracing-appender)
- Telemetry collection (latency histograms via hdrhistogram, tick-to-order timing, signal compute timing)
- Hot-path telemetry via SPSC (TelemetryEvent ring buffer, cold-path formatting thread)
- Runtime statistics display (periodic CLI summary: position, P&L, signal values, regime, strategy states)
- Health checks (feed alive, event loop running, strategy active status)
- Performance metrics dashboard (p50/p90/p99/p99.9 latencies, signal values over time)

**Addresses:** FEATURES.md table stakes (TOML config, structured logging, performance metrics, observability)

**Stack elements:** toml, serde, tracing + tracing-subscriber + tracing-appender, hdrhistogram, chrono

**Research needed:** Standard patterns, skip `/gsd:research-phase`

---

### Phase 8: Event Loop & Full System Integration
**Rationale:** The event loop wires everything together. By this phase, every component is individually tested and benchmarked. This phase is about integration: thread spawning, SPSC wiring, CPU pinning, graceful shutdown, end-to-end validation.

**Delivers:**
- Hot-path event loop (single function, CPU-pinned thread executing the full tick-to-order pipeline)
- Main orchestration (config loading, thread spawning, ring buffer initialization, startup sequencing)
- Thread startup sequence (cold-path threads, tokio runtime, hot-path with initial book snapshot)
- CPU affinity and core isolation (core_affinity for hot path, tokio runtime on separate cores)
- Graceful shutdown (kill switch signal handling, buffer draining, final state logging)
- End-to-end integration testing (Bybit testnet WebSocket, full pipeline validation)
- Criterion benchmark suite (full pipeline latency, signal computation, book update, strategy execution)
- Zero-allocation verification in CI (counting allocator assertions in all benchmarks)

**Addresses:** All remaining integration concerns, full-system validation

**Stack elements:** core_affinity, all prior phases wired together

**Research needed:** Standard patterns, skip `/gsd:research-phase`

---

### Phase Ordering Rationale

- **Primitives first (Phase 1)** because changing price representation or ring buffer implementation later means rewriting everything. The allocation-free discipline must be established from day one.
- **Order book before signals (Phase 2 → 3)** because every signal depends on book state. Building signals without a correct book is impossible.
- **Signals before strategies (Phase 3 → 4)** because strategies consume signals. No point building strategies without the signal layer.
- **Strategies before risk (Phase 4 → 5)** because risk checks need to know what actions strategies propose. The dependency is clear.
- **Paper trading after risk (Phase 5 → 6)** because the fill simulator consumes the output of the full hot-path pipeline. It validates the entire stack end-to-end.
- **Config/observability deferred (Phase 7)** because hardcoded parameters are acceptable during component development. Externalization happens once the pipeline stabilizes.
- **Integration last (Phase 8)** because it requires all components to exist. The event loop is thin glue code that assumes every piece is individually validated.

This ordering maximizes parallel development potential (Phases 3-4 can partially overlap, Phases 6-7 can partially overlap) while respecting hard dependencies. Each phase delivers independently testable, benchmarkable units.

### Research Flags

**Phases needing deeper research during planning:**

- **Phase 2 (Market Data)** — Bybit V5 API specifics (WebSocket protocol details, message schemas, sequence number behavior, rate limits). Current research has LOW confidence on Bybit integration due to WebSearch/WebFetch unavailability. Must verify against official docs before implementation.

- **Phase 3 (Signals)** — VPIN computation calibration for crypto perpetuals (volume bucket sizing, window length, appropriate thresholds for "toxic flow" classification). Academic literature provides foundations but crypto-specific tuning may need empirical research or phase-specific investigation.

- **Phase 6 (Paper Trading)** — Queue-based fill model for Bybit's L2 data format (estimating queue position from aggregated depth levels, modeling fill probability without full order-by-order feed). The conceptual model is clear but implementation details for crypto exchange data may need deeper research.

**Phases with standard patterns (skip research-phase):**

- **Phase 1** — Core data structures and primitives follow well-established Rust patterns (SPSC ring buffer is LMAX Disruptor adapted to Rust, cache-line padding is documented, fixed-point arithmetic is straightforward).

- **Phase 4** — Strategy implementations follow academic papers directly (Avellaneda-Stoikov 2008, Wang et al. 2021 for OFI). The math is well-documented.

- **Phase 5** — Risk management patterns are standard trading system practices (position limits, fat-finger checks, kill switch state machines).

- **Phase 7** — Configuration and observability use established Rust crates (toml, tracing, hdrhistogram) with well-documented APIs.

- **Phase 8** — Event loop integration follows the architectural patterns established in prior phases. No novel components.

## Confidence Assessment

| Area | Confidence | Notes |
|------|------------|-------|
| Stack | MEDIUM | Rust ecosystem knowledge is HIGH, but specific version numbers and crate APIs are unverified (WebSearch unavailable). All versions based on training data (January 2025 cutoff). Run `cargo search` before adding dependencies. |
| Features | MEDIUM-HIGH | Feature landscape based on domain expertise of HFT systems and academic literature. Table stakes and differentiators are well-founded, but Bybit-specific feature feasibility (e.g., exact data availability for queue modeling) is unverified. |
| Architecture | HIGH | Hot/cold path separation, SPSC ring buffers, enum dispatch, zero-allocation patterns are well-established in production HFT systems. Architectural patterns are battle-tested (Bilokon & Gunduz 2023, LMAX Disruptor). |
| Pitfalls | MEDIUM-HIGH | Pitfalls are based on domain expertise (allocation issues, float precision, fill simulation realism, lock-free correctness) but Bybit-specific integration pitfalls (WebSocket protocol quirks, API rate limit behavior) are LOW confidence due to inability to verify current API docs. |

**Overall confidence:** MEDIUM

### Gaps to Address

Research identified several gaps requiring validation during planning or implementation:

- **Bybit V5 API current state** — All WebSocket protocol details (ping/pong format, exact message schemas for L2 orderbook snapshots/deltas, sequence number semantics, reconnection behavior, rate limit values, timestamp formats) have LOW confidence. The research synthesizer recommends running `/gsd:research-phase` for Phase 2 with WebSearch access to verify against official Bybit documentation at https://bybit-exchange.github.io/docs/v5/intro.

- **Crate version verification** — All version numbers in STACK.md (tokio ~1.43, tokio-tungstenite ~0.24, simd-json ~0.14, etc.) are based on training data. Run `cargo search <crate>` before adding to Cargo.toml. The `criterion` crate situation is unclear (original maintainer archived the repo ~2024, community forks may exist). Verify which version/fork is current.

- **VPIN calibration for crypto** — Academic literature provides the VPIN formula but appropriate parameter values (bucket size, window length, toxicity threshold) for Bybit BTCUSDT perpetuals are not established in research. This will require empirical tuning during Phase 3 implementation, possibly informed by analyzing live market data.

- **Queue model granularity** — Bybit provides aggregated L2 depth (total quantity at each price level) but not order-by-order data. Research assumes queue position can be estimated from depth levels and trade flow, but the exact model (pro-rata vs. time-priority approximation, how to infer fills from book quantity changes) needs validation during Phase 6.

- **Windows vs. Linux latency** — Development is on Windows 11 but HFT engines typically deploy on Linux. Windows cannot achieve true core isolation (no `isolcpus` equivalent). The research recommends documenting that Windows benchmarks are indicative only; production latency targets require Linux with kernel tuning (`isolcpus`, `nohz_full`, `SCHED_FIFO`).

- **Rust 2024 edition availability** — STACK.md confirms Rust 2024 edition was stabilized in Rust 1.85 (Feb 2025) and is valid despite CONCERNS.md flagging it as invalid. Verify the current rustc version supports it: `rustc --edition 2024 --print edition`.

## Sources

### Primary (HIGH confidence)
- **Rust standard library documentation** (`std::time`, `std::sync::atomic`, memory ordering semantics) — Stable, authoritative
- **IEEE 754 floating-point arithmetic specification** — Fundamental computer science, well-established
- **Avellaneda & Stoikov (2008) "High-frequency trading in a limit order book"** — Seminal paper for market-making strategy, widely cited, core to PROJECT.md
- **LMAX Disruptor pattern (2011)** — Foundational for SPSC ring buffer design, extensively documented
- **Rust ownership/borrowing semantics** — Core language features, stable since Rust 1.0

### Secondary (MEDIUM confidence)
- **Wang et al. (2021) "Order Flow Imbalance"** — Referenced in PROJECT.md for stationarized OFI methodology, academic publication
- **Yildiz et al. (2020) "VPIN and flow toxicity"** — VPIN computation and interpretation, academic foundation
- **Kang et al. (2020) "VPIN in crypto markets"** — Crypto-specific VPIN calibration, from PROJECT.md references
- **Barzykin et al. (2025) "Market making with adverse selection"** — AS-aware quoting, recent academic work
- **Bilokon & Gunduz (2023) "Event-driven HFT architecture"** — Referenced in PROJECT.md for architectural patterns, recent publication
- **crossbeam crate ecosystem** (crossbeam-channel, crossbeam-utils, crossbeam-epoch) — Well-known Rust concurrency libraries, training data knowledge
- **Criterion.rs benchmarking** — Standard Rust benchmarking framework, training data knowledge
- **Gil Tene "How NOT to Measure Latency"** — Well-established latency measurement methodology (coordinated omission, HDR histograms)

### Tertiary (LOW confidence, needs validation)
- **Bybit V5 API documentation** — All WebSocket protocol details, message schemas, rate limits, sequence number semantics. WebSearch/WebFetch were unavailable during research. Must verify against official docs at https://bybit-exchange.github.io/docs/v5/intro before Phase 2 implementation.
- **Specific crate version numbers** — tokio ~1.43, tokio-tungstenite ~0.24, simd-json ~0.14, etc. Based on training data with January 2025 cutoff. Verify with `cargo search` before use.
- **criterion crate maintenance status** — Research notes original maintainer archived the repo ~2024, possible community forks. Needs live verification. Alternative: use `divan` benchmarking framework.
- **core_affinity crate current status** — Last release ~2023 according to training data. API is simple and stable but cross-platform support (Windows vs. Linux) needs verification.
- **rtrb vs. ringbuf** — STACK.md mentions both as SPSC alternatives. `rtrb` may have simpler API but training data confidence on current versions is LOW.

---
*Research completed: 2026-02-15*
*Ready for roadmap: yes*
