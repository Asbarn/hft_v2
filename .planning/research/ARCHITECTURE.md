# Architecture Research: Rust HFT Crypto Trading Engine

**Domain:** High-frequency trading engine (crypto perpetual futures)
**Researched:** 2026-02-15
**Confidence:** MEDIUM (training data only -- WebSearch/WebFetch/Context7 unavailable for verification)

## Standard Architecture

### System Overview

```
                          COLD PATH (tokio runtime)                          HOT PATH (CPU-pinned thread)
 ====================================================      =====================================================

  +-----------------+     +------------------+                +-------------+     +-------------+
  | Bybit WS Feed   |---->| Market Data      |--- SPSC --->  | MD Decoder  |---->| Order Book  |
  | (tokio-tungstenite)|  | Normalizer       |   Ring Buf    | (zero-alloc)|    | (lock-free) |
  +-----------------+     +------------------+                +------+------+     +------+------+
                                                                     |                   |
  +-----------------+     +------------------+                       v                   v
  | Config Manager  |     | Credential Mgr   |               +-------------+     +-------------+
  | (TOML parsing)  |     | (env/file)       |               | Signal      |     | Book Signals|
  +-----------------+     +------------------+               | Engine      |     | (imbalance, |
                                                             | (microprice,|     |  spread)    |
  +-----------------+                                        |  OFI, VPIN, |     +------+------+
  | Telemetry       |<--- SPSC ----+                         |  volatility)|            |
  | (tracing spans, |   Ring Buf   |                         +------+------+            |
  |  metrics export)|              |                                |                   |
  +-----------------+              |                                v                   |
                                   |                         +-------------+            |
  +-----------------+              |                         | Strategy    |<-----------+
  | Paper Trade     |<--- SPSC ---+|                         | Orchestrator|
  | Fill Simulator  |   Ring Buf  ||                         | (regime     |
  | (queue model)   |             ||                         |  detection +|
  +--------+--------+             ||                         |  dispatch)  |
           |                      ||                         +------+------+
           +--- SPSC ------------>||                                |
               Ring Buf           ||                                v
                                  ||                         +-------------+
  +-----------------+             ||                         | Risk Manager|
  | Position/PnL    |<--- SPSC --+|                         | (pre-trade  |
  | Tracker         |   Ring Buf  |                          |  checks)    |
  +-----------------+             |                          +------+------+
                                  |                                 |
                                  |                                 v
                                  |                          +-------------+
                                  +<-------------------------| Execution   |
                                                             | Engine      |
                                                             | (order mgmt)|
                                                             +------+------+
                                                                    |
                                                              SPSC Ring Buf
                                                                    |
                                                                    v
                                                      (to Cold Path: paper trade sim
                                                       or future: exchange gateway)
```

### Component Responsibilities

| Component | Responsibility | Thread | Allocation Policy |
|-----------|----------------|--------|-------------------|
| **Bybit WS Feed** | Connect to Bybit WebSocket, receive raw JSON frames, reconnect on failure | Cold (tokio) | Heap OK -- off hot path |
| **Market Data Normalizer** | Parse JSON to internal binary format, serialize into SPSC ring buffer | Cold (tokio) | Heap OK -- produces compact binary events |
| **MD Decoder** | Deserialize binary events from ring buffer into stack-allocated structs | Hot | Zero-alloc -- reads from pre-allocated ring buffer |
| **Order Book** | Maintain L2 order book state from snapshots + deltas | Hot | Zero-alloc -- pre-allocated price level arrays |
| **Signal Engine** | Compute microprice, OFI (raw + stationarized + multi-level), EWMA volatility, VPIN | Hot | Zero-alloc -- all O(1) EWMA/running stats |
| **Book Signals** | Compute book imbalance, spread, depth signals directly from order book | Hot | Zero-alloc -- derived from book state |
| **Strategy Orchestrator** | Detect market regime, route tick to appropriate strategy(ies), collect orders | Hot | Zero-alloc -- enum dispatch, no dyn Trait |
| **Risk Manager** | Pre-trade checks: position limits, notional limits, rate limits, VPIN dynamic limits, fat finger | Hot | Zero-alloc -- numeric comparisons |
| **Execution Engine** | Convert strategy decisions to order actions (new/amend/cancel), manage order state machine | Hot | Zero-alloc -- pre-allocated order slots |
| **Paper Trade Fill Simulator** | Simulate fills using queue position model from real L2 data | Cold (dedicated) | Heap OK -- off hot path |
| **Position/PnL Tracker** | Track realized/unrealized P&L, position sizes, strategy-level accounting | Cold (dedicated) | Heap OK -- off hot path |
| **Telemetry** | Collect latency measurements, strategy metrics, export via tracing | Cold (dedicated) | Heap OK -- off hot path |
| **Config Manager** | Load TOML config, validate parameters, provide typed config structs | Cold (startup) | Heap OK -- startup only |

## Recommended Project Structure

```
src/
├── main.rs                    # Entry point: parse config, spawn threads, run event loop
├── lib.rs                     # Re-exports for benchmarks and tests
│
├── core/                      # Zero-allocation hot path primitives
│   ├── mod.rs
│   ├── types.rs               # Fundamental types: Price, Qty, Side, OrderId (newtypes over i64/u64)
│   ├── ring_buffer.rs         # SPSC ring buffer (power-of-2, cache-line padded)
│   ├── circular_buffer.rs     # Fixed-capacity circular buffer for rolling windows
│   ├── object_pool.rs         # Pre-allocated object pool for order slots
│   ├── fast_math.rs           # EWMA, fast_log, fast_exp, fixed-point helpers
│   └── clock.rs               # TSC-based or Instant-based timing
│
├── market_data/               # Market data ingestion and book management
│   ├── mod.rs
│   ├── feed.rs                # Bybit WebSocket connection (cold path, tokio)
│   ├── normalizer.rs          # JSON -> binary event conversion (cold path)
│   ├── events.rs              # Binary market data event types (Copy, stack-allocated)
│   ├── order_book.rs          # Lock-free L2 order book (hot path)
│   └── book_builder.rs        # Snapshot + delta application logic
│
├── signals/                   # Signal computation (all hot path, zero-alloc)
│   ├── mod.rs
│   ├── microprice.rs          # Volume-weighted microprice
│   ├── ofi.rs                 # Order flow imbalance (raw, stationarized, multi-level)
│   ├── vpin.rs                # Volume-synchronized probability of informed trading
│   ├── volatility.rs          # EWMA volatility (fast/slow)
│   ├── book_pressure.rs       # Book imbalance, spread, depth signals
│   └── signal_state.rs        # Aggregated signal snapshot (flat struct, no Vec)
│
├── strategy/                  # Trading strategies (hot path, enum dispatch)
│   ├── mod.rs                 # StrategyAction enum, Strategy enum (not trait object)
│   ├── orchestrator.rs        # Regime detection, strategy routing
│   ├── regime.rs              # Market regime classification (5 regimes)
│   ├── market_maker.rs        # Avellaneda-Stoikov market making
│   ├── momentum.rs            # Composite signal momentum
│   └── scalper.rs             # Mean-reversion scalping
│
├── risk/                      # Risk management (hot path)
│   ├── mod.rs
│   ├── pre_trade.rs           # Pre-trade risk checks
│   ├── limits.rs              # Position/notional/rate limits
│   └── kill_switch.rs         # Emergency shutdown logic
│
├── execution/                 # Order management (hot path state machine)
│   ├── mod.rs
│   ├── engine.rs              # Order state machine, action processing
│   ├── order.rs               # Order types and state transitions
│   └── urgency.rs             # Urgency-based placement logic
│
├── simulation/                # Paper trading (cold path)
│   ├── mod.rs
│   ├── fill_model.rs          # Queue-based fill probability model
│   ├── paper_exchange.rs      # Simulated exchange matching
│   └── position_tracker.rs    # Position and P&L accounting
│
├── gateway/                   # Exchange gateway abstraction
│   ├── mod.rs
│   ├── traits.rs              # Gateway trait (for future live trading)
│   ├── paper.rs               # Paper trading gateway (routes to simulation)
│   └── bybit.rs               # Future: live Bybit REST order submission
│
├── config/                    # Configuration (cold path, startup)
│   ├── mod.rs
│   ├── engine.rs              # Engine-level config (threads, buffer sizes)
│   ├── strategy.rs            # Strategy parameter configs
│   └── risk.rs                # Risk limit configs
│
├── telemetry/                 # Observability (cold path)
│   ├── mod.rs
│   ├── metrics.rs             # Latency histograms, counters
│   └── logging.rs             # tracing subscriber setup
│
└── event_loop.rs              # The hot path event loop (single function, CPU-pinned)
```

### Structure Rationale

- **core/:** Primitives used everywhere. Zero external dependencies. Must compile and test independently. This is the foundation everything else imports from.
- **market_data/:** Spans both cold path (feed, normalizer) and hot path (order_book). The boundary is the SPSC ring buffer -- cold path writes, hot path reads.
- **signals/:** Pure computation, no I/O, no allocation. Each signal is an independent module with a uniform `update(&mut self, ...) -> ()` interface. `signal_state.rs` aggregates all signals into a single flat struct passed by reference to strategies.
- **strategy/:** Enum-based dispatch. `Strategy` is an enum with 3 variants, not a trait object. The orchestrator calls `.on_tick()` which pattern-matches and invokes the appropriate strategy. No heap allocation, no vtable indirection.
- **risk/:** Deliberately separated from strategy -- risk checks are a gate between strategy decisions and execution. This boundary is critical: strategy proposes, risk disposes.
- **execution/:** Manages order state machine. Pre-allocates fixed-size order slots (e.g., 64 active orders max). No `Vec` growth on the hot path.
- **simulation/:** Entirely cold path. Receives order actions via SPSC, simulates fills, sends fill reports back via another SPSC. Architecturally identical to where a live exchange gateway would sit.
- **gateway/:** Abstraction layer. Paper trading gateway writes to simulation SPSC. Future live gateway writes to Bybit REST. Strategy/execution code does not know which is active.
- **event_loop.rs:** The entire hot path in one function. Reads from SPSC, updates book, computes signals, runs strategies, checks risk, submits to execution. Single file because this is the most performance-critical code and must be reasoned about as a unit.

## Architectural Patterns

### Pattern 1: Hot Path / Cold Path Separation

**What:** Partition the system into a latency-critical "hot path" (single-threaded, zero-alloc, CPU-pinned) and a "cold path" (async, heap-allocating, I/O-bound). Communication between them is exclusively via lock-free SPSC ring buffers.

**When to use:** Always in HFT. The hot path is the tick-to-order pipeline. Everything else is cold.

**Trade-offs:**
- Pro: Deterministic latency on hot path. No GC pauses (Rust has none anyway), no lock contention, no syscalls.
- Pro: Cold path can use ergonomic async Rust (tokio, serde_json, etc.) without affecting latency.
- Con: Complexity of managing two execution models. Data must be serialized across the boundary.
- Con: Debugging is harder -- two different threading models.

**Boundary rule:** If code touches the tick-to-order pipeline, it is hot path. If it does I/O, parsing, logging, or position tracking, it is cold path. No exceptions.

**Example (hot path event loop):**
```rust
/// The entire hot path. One function, one thread, one CPU core.
pub fn run_hot_path(
    md_consumer: Consumer<MarketEvent>,    // SPSC from cold path
    order_producer: Producer<OrderAction>,  // SPSC to cold path
    telemetry_producer: Producer<TelemetryEvent>,
    config: &EngineConfig,
) {
    // Pin to core
    core_affinity::set_for_current(config.hot_core_id);

    // Pre-allocate all state
    let mut book = OrderBook::new();
    let mut signals = SignalState::new(&config.signal_config);
    let mut orchestrator = StrategyOrchestrator::new(&config.strategy_config);
    let mut risk = RiskManager::new(&config.risk_config);
    let mut execution = ExecutionEngine::new();

    loop {
        // Busy-poll the ring buffer (no syscall, no sleep)
        match md_consumer.try_pop() {
            Some(event) => {
                let tick_start = Instant::now(); // or TSC read

                // 1. Update order book (~1us)
                book.apply(event);

                // 2. Compute signals (~10us)
                signals.update(&book, &event);

                // 3. Run strategies (~15us)
                let actions = orchestrator.on_tick(&book, &signals);

                // 4. Risk check (~5us)
                let approved = risk.check(&actions, &signals);

                // 5. Execute (~5us)
                for action in approved.iter() {
                    execution.process(action, &mut |order_action| {
                        let _ = order_producer.try_push(order_action);
                    });
                }

                // 6. Emit telemetry
                let latency = tick_start.elapsed();
                let _ = telemetry_producer.try_push(TelemetryEvent::TickLatency(latency));
            }
            None => {
                // Busy spin -- do NOT yield, do NOT sleep
                core::hint::spin_loop();
            }
        }
    }
}
```

**Confidence:** MEDIUM -- this pattern is well-established in HFT literature (Bilokon & Gunduz 2023, numerous open-source Rust trading systems) but specific implementation details come from training data.

### Pattern 2: Enum Dispatch (Zero-Cost Polymorphism)

**What:** Use Rust enums instead of trait objects (`dyn Trait`) for strategy dispatch. With 3 known strategies, enum dispatch compiles to a jump table or inlined match arms -- zero vtable overhead, zero heap indirection.

**When to use:** When the set of variants is known at compile time and small (< ~10). Perfect for fixed strategy sets.

**Trade-offs:**
- Pro: Zero overhead -- compiler can inline each arm.
- Pro: All strategies live on the stack, no Box allocation.
- Con: Adding a new strategy requires modifying the enum (recompile).
- Con: Cannot load strategies as plugins at runtime.

**Example:**
```rust
pub enum Strategy {
    MarketMaker(MarketMakerState),
    Momentum(MomentumState),
    Scalper(ScalperState),
}

/// Actions are also enums -- no heap allocation
pub enum StrategyAction {
    PlaceOrder { side: Side, price: Price, qty: Qty, urgency: Urgency },
    CancelOrder { order_id: OrderId },
    AmendOrder { order_id: OrderId, new_price: Price, new_qty: Qty },
    NoAction,
}

// Fixed-size array avoids Vec allocation
pub type ActionBuffer = ArrayVec<StrategyAction, 8>;

impl Strategy {
    #[inline(always)]
    pub fn on_tick(
        &mut self,
        book: &OrderBook,
        signals: &SignalState,
        actions: &mut ActionBuffer,
    ) {
        match self {
            Strategy::MarketMaker(s) => s.on_tick(book, signals, actions),
            Strategy::Momentum(s) => s.on_tick(book, signals, actions),
            Strategy::Scalper(s) => s.on_tick(book, signals, actions),
        }
    }
}
```

**Confidence:** HIGH -- this is idiomatic Rust and the performance characteristics are well-documented in the Rust reference.

### Pattern 3: SPSC Ring Buffer for Inter-Thread Communication

**What:** Single-Producer Single-Consumer lock-free ring buffer for passing data between the cold path and hot path. Power-of-2 capacity, cache-line padded head/tail pointers, no mutex, no syscall.

**When to use:** Every boundary between the hot path thread and any other thread.

**Trade-offs:**
- Pro: True lock-free -- one atomic load + one atomic store per operation.
- Pro: Cache-friendly -- sequential memory access, no pointer chasing.
- Pro: Bounded memory -- pre-allocated, no growth.
- Con: Fixed capacity -- if producer outpaces consumer, data is dropped (or producer must spin).
- Con: Single producer, single consumer only. Cannot fan-out without multiple buffers.

**Implementation approach:** Either use `rtrb` crate (real-time ring buffer, designed for audio/low-latency) or implement a custom one. Custom is recommended because:
1. The buffer carries `Copy` types only (no drop semantics needed).
2. We need exact control over cache-line padding.
3. Minimal code (~100 lines) means no external dependency risk.

**Example (custom SPSC):**
```rust
use std::sync::atomic::{AtomicUsize, Ordering};
use std::cell::UnsafeCell;

#[repr(align(64))]  // Cache line padding
pub struct Producer<T: Copy> {
    head: AtomicUsize,         // Written by producer, read by consumer
    _pad: [u8; 56],
    tail_cache: usize,         // Local cache of consumer's tail
    buffer: *mut RingBuffer<T>,
}

#[repr(align(64))]
pub struct Consumer<T: Copy> {
    tail: AtomicUsize,         // Written by consumer, read by producer
    _pad: [u8; 56],
    head_cache: usize,         // Local cache of producer's head
    buffer: *const RingBuffer<T>,
}

pub struct RingBuffer<T: Copy> {
    data: Box<[UnsafeCell<T>]>,  // Heap-allocated once at startup
    mask: usize,                  // capacity - 1 (power of 2)
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl<T: Copy> Producer<T> {
    #[inline(always)]
    pub fn try_push(&mut self, value: T) -> bool {
        let head = self.head.load(Ordering::Relaxed);
        let next_head = (head + 1) & self.mask;

        if next_head == self.tail_cache {
            // Refresh cached tail
            self.tail_cache = self.tail.load(Ordering::Acquire);
            if next_head == self.tail_cache {
                return false; // Full
            }
        }

        unsafe { *(*self.buffer).data[head].get() = value; }
        self.head.store(next_head, Ordering::Release);
        true
    }
}
```

**Confidence:** HIGH -- SPSC ring buffer design is well-established (LMAX Disruptor pattern adapted to Rust). The atomic ordering semantics (Acquire/Release) are standard for this pattern.

### Pattern 4: Pre-Allocated Lock-Free Order Book

**What:** L2 order book using pre-allocated arrays for price levels. No `BTreeMap`, no `HashMap`, no heap allocation on updates. Uses a fixed-size array indexed by price tick offset from a reference price.

**When to use:** When book updates must complete in <1us and you have bounded price range (true for crypto perpetuals which have price bands).

**Trade-offs:**
- Pro: O(1) insert/update/delete by price level index.
- Pro: Zero allocation -- array is pre-allocated at startup.
- Pro: Cache-friendly -- contiguous memory.
- Con: Wastes memory if price range is sparse (mitigated by reasonable tick range, e.g., 10,000 ticks).
- Con: Must handle reference price resets when price moves far from initial range.

**Design:**
```rust
const MAX_LEVELS: usize = 10_000; // 10K price levels each side

pub struct OrderBook {
    // Bids: indexed by offset from reference price (descending)
    bids: [PriceLevel; MAX_LEVELS],
    // Asks: indexed by offset from reference price (ascending)
    asks: [PriceLevel; MAX_LEVELS],

    // Best bid/ask cached for O(1) access
    best_bid_idx: usize,
    best_ask_idx: usize,

    // Reference price (center of the array)
    ref_price: Price,
    tick_size: Price,

    // Sequence tracking for delta application
    last_seq: u64,
}

#[derive(Copy, Clone)]
pub struct PriceLevel {
    pub price: Price,
    pub qty: Qty,
    pub order_count: u16,  // If exchange provides it
    pub active: bool,
}

impl OrderBook {
    #[inline(always)]
    pub fn update_bid(&mut self, price: Price, qty: Qty) {
        let idx = self.price_to_bid_idx(price);
        if idx < MAX_LEVELS {
            self.bids[idx] = PriceLevel { price, qty, order_count: 0, active: qty > Qty::ZERO };
            if idx < self.best_bid_idx && qty > Qty::ZERO {
                self.best_bid_idx = idx;
            }
        }
    }
}
```

**Confidence:** MEDIUM -- array-indexed order books are used in production HFT systems (common in equities). The exact sizing and reference-price-reset strategy needs tuning for Bybit's specific tick sizes and price ranges.

### Pattern 5: Paper Trading as Gateway Substitution

**What:** Paper trading is implemented as an alternative gateway, not as a separate mode flag threaded through the entire system. The hot path does not know whether it is paper trading or live trading. The gateway abstraction handles routing.

**When to use:** Always. This is the cleanest way to add paper/live switching without polluting hot path code.

**Trade-offs:**
- Pro: Hot path code is identical for paper and live. No `if paper_mode` checks.
- Pro: Validates the real execution pipeline -- paper trading exercises the same code path.
- Con: Paper trading fill simulation runs on cold path, so simulated fills arrive with SPSC latency (microseconds). Acceptable since real exchange fills also arrive asynchronously.

**Design:**
```
Hot Path                    Cold Path
+----------------+
| Execution      |--- OrderAction --->  SPSC ---> +-------------------+
| Engine         |                                 | Paper Exchange    |
|                |<-- FillReport  ---  SPSC <---   | (queue sim model) |
+----------------+                                 +-------------------+

                        OR (future live mode):

+----------------+
| Execution      |--- OrderAction --->  SPSC ---> +-------------------+
| Engine         |                                 | Bybit Gateway     |
|                |<-- FillReport  ---  SPSC <---   | (REST + WS)       |
+----------------+                                 +-------------------+
```

**Confidence:** HIGH -- gateway substitution is a standard pattern in trading system design. The queue-based fill simulation specifics are described in the project requirements.

### Pattern 6: Queue-Based Fill Simulation Model

**What:** Paper trading does not use simple "fill on price cross." Instead, it models queue position: when a limit order is placed, it joins the back of the queue at that price level. It fills only when sufficient volume trades through the queue ahead of it. This is critical for market making where most P&L depends on queue position.

**When to use:** Always for market making and scalping strategy validation. Momentum strategies with market orders can use simpler fill models but should still account for slippage.

**Components:**
- **Queue Position Tracker:** For each simulated resting order, track estimated queue position based on the real L2 book depth at the time of placement.
- **Fill Probability Model:** As real trades flow through (from trade stream or implied from book changes), decrement the queue position. Fill occurs when queue position reaches zero.
- **Slippage Model:** For aggressive/market orders, apply slippage based on actual book depth. Walk the book to compute realistic fill price.

**Confidence:** MEDIUM -- queue-based fill simulation is well-documented in academic literature, but the specific implementation for Bybit's data format (which provides limited trade data vs. full order-by-order feed) needs phase-specific research.

## Data Flow

### Primary Data Flow (Tick-to-Order Pipeline)

```
[Bybit WebSocket]
    |
    | (JSON over TLS -- cold path, tokio task)
    v
[Market Data Normalizer]
    |
    | Parses JSON, produces compact binary MarketEvent
    | MarketEvent variants: BookSnapshot, BookDelta, Trade
    | Each variant is Copy, fixed-size (e.g., 64 bytes)
    v
[SPSC Ring Buffer: md_events] -------- THREAD BOUNDARY --------
    |
    | (hot path thread reads via busy-poll)
    v
[Order Book Update]
    |
    | book.apply(event) -- O(1) array index update
    | Produces: updated best bid/ask, depth at N levels
    v
[Signal Computation]
    |
    | signals.update(&book, &event)
    | Computes: microprice, OFI, VPIN, volatility, book pressure
    | All O(1) EWMA updates, no allocation
    | Produces: SignalState (flat struct, all f64 fields)
    v
[Strategy Orchestrator]
    |
    | 1. Classify regime from signals
    | 2. Route to active strategies based on regime
    | 3. Each strategy produces ActionBuffer (ArrayVec<StrategyAction, 8>)
    | Enum dispatch -- no vtable, no heap
    v
[Risk Manager]
    |
    | Pre-trade checks on each StrategyAction:
    | - Position limit check
    | - Notional limit check
    | - Order rate limit check
    | - VPIN-based dynamic limit adjustment
    | - Fat finger check (price/size sanity)
    | Filters: approved actions pass, rejected actions logged
    v
[Execution Engine]
    |
    | Converts StrategyAction to OrderAction:
    | - Maps urgency to order type (limit passive / limit aggressive / IOC)
    | - Manages order state machine (New -> Sent -> Acked -> Filled/Cancelled)
    | - Pre-allocated order slots (no Vec growth)
    v
[SPSC Ring Buffer: order_actions] -------- THREAD BOUNDARY --------
    |
    | (cold path reads)
    v
[Gateway: Paper Exchange OR Bybit Live]
    |
    | Paper: queue-based fill simulation
    | Live (future): Bybit REST API order submission
    |
    | Produces FillReport
    v
[SPSC Ring Buffer: fill_reports] -------- THREAD BOUNDARY --------
    |
    | (hot path reads -- secondary poll in event loop)
    v
[Execution Engine]
    |
    | Updates order state machine with fill/ack/reject
    | Feeds fill info to strategies (position awareness)
    v
[SPSC Ring Buffer: telemetry_events] -------- THREAD BOUNDARY --------
    |
    v
[Position Tracker + Telemetry]
    |
    | Position/PnL accounting, latency metrics, strategy performance
```

### Secondary Data Flows

1. **Configuration flow:** TOML file -> Config structs -> passed by reference to all components at startup. Immutable after initialization.

2. **Fill report feedback:** Fill reports from gateway flow back to hot path via SPSC. The execution engine updates its order state machine. Strategy orchestrator receives position updates so strategies know current inventory (critical for Avellaneda-Stoikov's inventory penalty term).

3. **Telemetry flow:** Hot path emits lightweight telemetry events (tick latency, signal values, strategy decisions) into an SPSC ring buffer. A dedicated cold-path thread drains this buffer and formats it for tracing output. This means `tracing` macros are NEVER called on the hot path -- only the ring buffer push.

4. **Kill switch flow:** Risk manager can set an atomic flag (`AtomicBool`) that the event loop checks each iteration. If set, the hot path drains remaining events and shuts down gracefully. The kill switch can be triggered from any thread (it is the ONE shared atomic between threads, by design).

### Key Data Flow Principles

1. **Data flows one direction through the hot path.** Market data in, order actions out. No callbacks, no re-entrant calls.
2. **Every thread boundary is an SPSC ring buffer.** No mutexes, no channels, no shared memory (except the kill switch AtomicBool).
3. **Events are `Copy` types.** They are memcpy'd into/out-of ring buffers. No reference counting, no drop semantics.
4. **Backpressure is explicit.** If a ring buffer is full, the producer's `try_push` returns false. The hot path drops telemetry events silently. The cold path should log md_events overflow as a critical alert (we are losing market data).

## Thread Model

### Thread Layout

| Thread | Purpose | Core Affinity | Priority | Allocation |
|--------|---------|---------------|----------|------------|
| **Hot Path** | Event loop: book + signals + strategy + risk + execution | Pinned to isolated core (e.g., core 2) | Real-time (SCHED_FIFO if Linux) | Zero heap |
| **MD Feed** | tokio task: WebSocket recv + JSON parse + SPSC produce | Pinned to separate core (e.g., core 3) | Normal | Heap OK |
| **Paper Exchange** | Fill simulation, queue model updates | Any core | Normal | Heap OK |
| **Telemetry** | Drain telemetry SPSC, format tracing output | Any core | Low | Heap OK |
| **Main** | Startup, config, signal handling, graceful shutdown | Any core | Normal | Heap OK |

### Core Isolation Strategy (Linux)

On Linux, use `isolcpus` kernel parameter to isolate cores 2-3 from the scheduler. Pin the hot path to core 2 and the MD feed to core 3. This prevents OS scheduler jitter.

On Windows (current dev environment): Use `SetThreadAffinityMask` via `core_affinity` crate. Cannot fully isolate cores from the OS scheduler, but affinity reduces context switches significantly. Benchmark with and without to verify benefit.

**Confidence:** MEDIUM -- core isolation is Linux-specific. Windows support via `core_affinity` is available but the latency benefit is less dramatic than Linux `isolcpus` + `SCHED_FIFO`.

### Thread Startup Sequence

```
main() {
    1. Load and validate configuration
    2. Initialize tracing subscriber (cold path)
    3. Pre-allocate all SPSC ring buffers
    4. Spawn telemetry thread (drains telemetry SPSC)
    5. Spawn paper exchange thread (if paper mode)
    6. Spawn tokio runtime on separate thread for MD feed
    7. Wait for initial book snapshot from MD feed (via oneshot channel)
    8. Initialize hot path state with snapshot
    9. Pin hot path to designated core
    10. Enter hot path event loop (never returns until kill switch)
    11. On kill switch: drain buffers, log final state, exit
}
```

## Scaling Considerations

| Concern | Single Symbol | 3-5 Symbols | 10+ Symbols |
|---------|--------------|-------------|-------------|
| **Hot path** | One thread, one book, one signal state | One thread, multiple books + signal states (still fits in L1 cache) | Consider separate hot path threads per symbol group |
| **MD feed** | Single WebSocket connection | Multiple WebSocket streams, single tokio runtime | May need multiple tokio runtimes to avoid head-of-line blocking |
| **Ring buffers** | One MD SPSC, one order SPSC | One MD SPSC per symbol, shared order SPSC | MPSC for orders (or per-symbol SPSC with merge) |
| **Memory** | ~2MB (book arrays + signal state) | ~10MB | ~50MB+ |

### Scaling Priorities

1. **First bottleneck: Signal computation time.** If signals exceed the 10us budget, profile and optimize individual signals. EWMA is O(1) so this should not happen, but VPIN bucket updates and multi-level OFI can be expensive if not carefully implemented.

2. **Second bottleneck: Ring buffer throughput.** Bybit sends ~1000-5000 messages/second for active perpetuals. At 64 bytes per message, this is 64-320KB/s -- well within SPSC capacity. Bottleneck only occurs if the hot path falls behind (processing time > inter-message gap).

3. **Third bottleneck: Paper exchange simulation.** Queue model updates for multiple resting orders across multiple price levels. If this becomes slow, batch updates per tick rather than per-order.

## Anti-Patterns

### Anti-Pattern 1: Heap Allocation on the Hot Path

**What people do:** Use `String`, `Vec`, `HashMap`, `Box<dyn Trait>`, or `format!()` anywhere in the tick-to-order pipeline.
**Why it's wrong:** Each heap allocation is a syscall to the allocator (~100-500ns). Worse, it can trigger global allocator lock contention. At 50us total budget, a single allocation consumes 1-10% of the budget.
**Do this instead:** Pre-allocate all buffers at startup. Use `ArrayVec`, fixed-size arrays, and `Copy` types. Use newtypes over primitive integers for Price/Qty (not `Decimal` or `BigDecimal`). Use `#[global_allocator]` with a tracking allocator in debug builds to detect hot-path allocations.

### Anti-Pattern 2: Dynamic Dispatch on the Hot Path

**What people do:** Use `Box<dyn Strategy>` or `&dyn Strategy` for strategy polymorphism.
**Why it's wrong:** Virtual dispatch prevents inlining, adds pointer indirection, and can cause cache misses. With only 3 strategies, the compiler can inline all arms of an enum match.
**Do this instead:** Use `enum Strategy { MarketMaker(..), Momentum(..), Scalper(..) }` and `match` dispatch. Mark dispatch methods `#[inline(always)]`.

### Anti-Pattern 3: Using `tokio` or `async` on the Hot Path

**What people do:** Make the event loop an async function, await on channel receives, use `tokio::sync::mpsc`.
**Why it's wrong:** tokio's scheduler adds microseconds of overhead per task wake-up. `mpsc` channels use mutexes internally. The async state machine adds indirection and prevents the compiler from reasoning about the hot loop as a single function.
**Do this instead:** Hot path is a plain synchronous `loop {}` with busy-polling on SPSC ring buffers. tokio is confined to the cold path for WebSocket I/O only.

### Anti-Pattern 4: Shared Mutable State Between Threads

**What people do:** Use `Arc<Mutex<OrderBook>>` to share the order book between the MD feed thread and the strategy thread.
**Why it's wrong:** Mutex contention adds 100ns-10us per lock/unlock. Even `RwLock` has reader-side overhead. Under contention, latency spikes to milliseconds.
**Do this instead:** The order book lives exclusively on the hot path thread. Market data arrives via SPSC ring buffer as immutable events. The hot path thread is the sole writer to the book. No sharing, no locking.

### Anti-Pattern 5: Logging/Tracing on the Hot Path

**What people do:** Call `tracing::info!()` or `log::debug!()` inside the event loop.
**Why it's wrong:** Even with tracing, each macro call formats strings (heap allocation), acquires subscriber locks, and potentially does I/O. A single `tracing::info!()` can cost 1-10us.
**Do this instead:** Push a lightweight event (enum variant with numeric fields only) into the telemetry SPSC ring buffer. A cold-path thread formats and emits the actual log.

### Anti-Pattern 6: BTreeMap/HashMap for Order Book

**What people do:** Use `BTreeMap<Price, PriceLevel>` for the order book, which is a natural fit semantically.
**Why it's wrong:** BTreeMap operations are O(log n) with pointer chasing through tree nodes (cache misses). HashMap has amortized O(1) but occasional rehashing causes latency spikes and heap allocation.
**Do this instead:** Array-indexed order book with price offset as index. O(1) access, zero allocation, cache-line friendly. Pre-allocate for the expected price range.

### Anti-Pattern 7: Simple Fill-on-Cross Paper Trading

**What people do:** Simulate fills by checking if market price crosses the order price.
**Why it's wrong:** Massively overestimates market making profitability. In reality, limit orders at the best bid/ask may never fill because they are behind thousands of lots in the queue. Strategies backtested with fill-on-cross show fake profits that evaporate in production.
**Do this instead:** Queue-based fill simulation that models queue position and requires sufficient volume to trade through the queue before filling.

## Integration Points

### External Services

| Service | Integration Pattern | Thread | Notes |
|---------|---------------------|--------|-------|
| Bybit WebSocket (Market Data) | `tokio-tungstenite` WebSocket client, auto-reconnect with exponential backoff | Cold (tokio) | Must handle: L2 snapshot on connect, then incremental deltas. Sequence number validation critical. |
| Bybit REST (Future: Order Submission) | `reqwest` or `hyper` HTTP client with HMAC signing | Cold (tokio) | V1 does not use this. Architecture must support it without hot path changes. |
| Bybit WebSocket (Future: Order Updates) | Private WebSocket stream for fills/cancels | Cold (tokio) | V1 paper trading simulates this. Gateway abstraction hides the difference. |

### Internal Boundaries

| Boundary | Communication | Direction | Buffer Size | Event Type |
|----------|---------------|-----------|-------------|------------|
| MD Feed -> Hot Path | SPSC Ring Buffer | Unidirectional | 8192 slots | `MarketEvent` (Copy, 64 bytes) |
| Hot Path -> Paper Exchange | SPSC Ring Buffer | Unidirectional | 1024 slots | `OrderAction` (Copy, 48 bytes) |
| Paper Exchange -> Hot Path | SPSC Ring Buffer | Unidirectional | 1024 slots | `FillReport` (Copy, 64 bytes) |
| Hot Path -> Telemetry | SPSC Ring Buffer | Unidirectional | 4096 slots | `TelemetryEvent` (Copy, 32 bytes) |
| Any Thread -> Hot Path | `AtomicBool` | Unidirectional (write-once) | N/A | Kill switch flag |
| Startup -> Hot Path | Value passing (move semantics) | Once at startup | N/A | Config structs, initial book snapshot |

### Buffer Sizing Rationale

- **MD events (8192):** At 5000 messages/second and 50us processing time, the hot path processes 1 message every 200us. Bybit sends messages every 200us-1ms. 8192 slots = ~1.6 seconds of buffer at peak rate. Sufficient for transient hot-path stalls.
- **Order actions (1024):** Strategies generate at most ~10 actions per tick. At 5000 ticks/second, 1024 slots = ~20ms of buffer. Paper exchange should process faster than this.
- **Fill reports (1024):** Fills are rarer than order submissions. 1024 is generous.
- **Telemetry (4096):** Telemetry can be dropped without consequence. 4096 slots gives the telemetry thread ample time to drain.

## Suggested Build Order

The following ordering reflects hard dependencies between components. Each phase should be buildable and testable independently.

### Phase 1: Core Primitives
**Build:** `core/types.rs`, `core/ring_buffer.rs`, `core/circular_buffer.rs`, `core/fast_math.rs`, `core/object_pool.rs`, `core/clock.rs`
**Rationale:** Everything depends on these. The SPSC ring buffer must be correct and benchmarked before anything else uses it. Types (Price, Qty, Side) establish the vocabulary for the entire system.
**Testable:** Unit tests + criterion benchmarks for ring buffer throughput and latency.
**Depends on:** Nothing.

### Phase 2: Market Data and Order Book
**Build:** `market_data/events.rs`, `market_data/order_book.rs`, `market_data/book_builder.rs`
**Rationale:** The order book is the foundation of the hot path. Signals, strategies, and fill simulation all depend on it. Build and benchmark the book before anything consumes it.
**Testable:** Unit tests with synthetic book snapshots and deltas. Benchmark update latency.
**Depends on:** Phase 1 (types, fast_math).

### Phase 3: Signal Engine
**Build:** `signals/microprice.rs`, `signals/ofi.rs`, `signals/vpin.rs`, `signals/volatility.rs`, `signals/book_pressure.rs`, `signals/signal_state.rs`
**Rationale:** Signals are pure computation on book state. Can be developed and tested with synthetic book data from Phase 2 without any network connectivity.
**Testable:** Unit tests with known book states and expected signal outputs. Benchmark per-signal update cost.
**Depends on:** Phase 2 (order book provides input).

### Phase 4: Strategy Framework + Orchestrator
**Build:** `strategy/mod.rs` (enum + ActionBuffer), `strategy/regime.rs`, `strategy/orchestrator.rs`, `strategy/market_maker.rs`, `strategy/momentum.rs`, `strategy/scalper.rs`
**Rationale:** Strategies consume signals and book state. The orchestrator and regime detection can be tested with synthetic signal snapshots. Individual strategies can be unit-tested with known signal inputs and verified action outputs.
**Testable:** Unit tests per strategy with mock signal states. Integration test: book -> signals -> strategy -> actions.
**Depends on:** Phase 2 (order book), Phase 3 (signals).

### Phase 5: Risk Management + Execution Engine
**Build:** `risk/pre_trade.rs`, `risk/limits.rs`, `risk/kill_switch.rs`, `execution/engine.rs`, `execution/order.rs`, `execution/urgency.rs`
**Rationale:** Risk and execution sit at the end of the hot path pipeline. They consume strategy actions and produce order actions. Can be tested independently with synthetic action inputs.
**Testable:** Unit tests for limit checks, order state machine transitions. Integration test: full hot path pipeline with synthetic data.
**Depends on:** Phase 1 (types, object pool), Phase 4 (StrategyAction type).

### Phase 6: Paper Trading Simulation
**Build:** `simulation/fill_model.rs`, `simulation/paper_exchange.rs`, `simulation/position_tracker.rs`, `gateway/traits.rs`, `gateway/paper.rs`
**Rationale:** The paper exchange consumes OrderActions and produces FillReports. It needs the order book data (forwarded from hot path or reconstructed from the same MD feed). This is the first cross-thread integration.
**Testable:** Unit tests for fill model with synthetic order flow. Integration test: hot path -> SPSC -> paper exchange -> SPSC -> hot path.
**Depends on:** Phase 1 (ring buffer), Phase 2 (order book for fill model).

### Phase 7: Bybit WebSocket Feed + Cold Path Integration
**Build:** `market_data/feed.rs`, `market_data/normalizer.rs`, `config/`, `telemetry/`
**Rationale:** This connects the engine to real market data. It is the last phase because everything before it can be tested with synthetic data. This phase introduces tokio, serde_json, tokio-tungstenite as dependencies.
**Testable:** Integration test with Bybit testnet WebSocket. Verify book reconstruction matches Bybit's published snapshot.
**Depends on:** Phase 1 (ring buffer), Phase 2 (event types).

### Phase 8: Event Loop + Full System Integration
**Build:** `event_loop.rs`, `main.rs` orchestration
**Rationale:** The event loop wires everything together. By this phase, every component is individually tested and benchmarked. This phase is about integration: thread spawning, SPSC wiring, CPU pinning, graceful shutdown.
**Testable:** End-to-end test with Bybit testnet. Criterion benchmark for full pipeline latency.
**Depends on:** All prior phases.

### Dependency Graph

```
Phase 1 (Core Primitives)
    |
    +---> Phase 2 (Order Book)
    |         |
    |         +---> Phase 3 (Signals)
    |         |         |
    |         |         +---> Phase 4 (Strategies)
    |         |                   |
    |         |                   +---> Phase 5 (Risk + Execution)
    |         |
    |         +---> Phase 6 (Paper Trading) [also depends on Phase 1]
    |
    +---> Phase 7 (Bybit Feed + Config) [also depends on Phase 2 for event types]
    |
    +---> Phase 8 (Event Loop + Integration) [depends on ALL]
```

## Sources

- Bilokon, P. and Gunduz, Y. (2023) "Low-Latency Trading Systems in Rust" -- referenced in PROJECT.md, foundational for hot/cold path separation pattern. **Confidence: MEDIUM** (from training data, not re-verified).
- Jain et al. (2025) "Event-Driven HFT Architecture" -- referenced in PROJECT.md for event-driven pipeline design. **Confidence: MEDIUM** (from training data).
- LMAX Disruptor pattern (2011) -- foundational for SPSC ring buffer design. Well-documented and widely adopted. **Confidence: HIGH** (extensively documented, multiple sources in training data).
- Rust `core::sync::atomic` documentation -- Acquire/Release ordering semantics for lock-free data structures. **Confidence: HIGH** (Rust standard library documentation is stable and well-known).
- `core_affinity` crate -- CPU pinning in Rust. **Confidence: MEDIUM** (known crate, but could not verify current API or Windows support).
- `rtrb` crate -- real-time ring buffer. **Confidence: MEDIUM** (known crate for audio/real-time applications, but could not verify current API).
- Avellaneda, M. and Stoikov, S. (2008) -- market making model referenced in PROJECT.md. **Confidence: HIGH** (seminal paper, widely cited).
- Wang et al. (2021) -- stationarized OFI. **Confidence: MEDIUM** (referenced in PROJECT.md, from training data).

**Note:** WebSearch, WebFetch, and Context7 were all unavailable during this research session. All findings are based on training data. Specific library APIs, version numbers, and current crate status should be verified during implementation phases.

---
*Architecture research for: Rust HFT Crypto Trading Engine*
*Researched: 2026-02-15*
