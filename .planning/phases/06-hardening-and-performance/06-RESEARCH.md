# Phase 6: Hardening and Performance - Research

**Researched:** 2026-02-16
**Domain:** Thread architecture, lock-free communication, zero-allocation hot path, latency instrumentation, state persistence, crash recovery
**Confidence:** MEDIUM-HIGH

## Summary

Phase 6 transforms the engine from a tokio-task-based architecture with `Arc<Mutex<>>` shared state into a split-thread architecture: a CPU-pinned strategy thread processing the hot path (book update -> signals -> strategy -> risk -> execution intent), communicating with a tokio I/O thread via an SPSC ring buffer. The phase also adds state persistence for crash recovery, HDR histogram latency tracking, and configures Bybit's DCP (Disconnect Cancel All) as a server-side safety net.

The codebase is well-positioned for this transformation. The core data types (`Price`, `Quantity`, `Side`) are already `Copy` types using integer ticks/lots -- no heap allocation on the hot path for strategy computation. The main sources of allocation to eliminate are: (1) `serde_json` parsing of WS messages (stays on the I/O thread, not the hot path), (2) `String`/`format!` usage in stats logging (already on a timer-based cold path), and (3) the `Arc<Mutex<ArrayOrderBook>>` lock acquisition pattern replaced by SPSC. The `BookSignals` struct contains only `f64`, `Option<f64>`, `Option<u64>`, and `bool` fields -- all `Copy`, no allocations.

**Primary recommendation:** Use `rtrb` (v0.3.2) for the SPSC ring buffer, `core_affinity` (v0.8.3) for CPU pinning, `hdrhistogram` (v7.5.4) for latency tracking, `alloc_counter` (v0.0.4) for zero-allocation verification, and `bincode` (v2.0) for state persistence. The I/O thread remains on the tokio runtime; the strategy thread becomes a `std::thread` with a tight polling loop.

## Standard Stack

### Core
| Library | Version | Purpose | Why Standard |
|---------|---------|---------|--------------|
| `rtrb` | 0.3.2 | SPSC ring buffer for lock-free I/O-to-strategy communication | Wait-free, real-time safe, derived from crossbeam SPSC, `no_std` capable, 0.3.2 released Jan 2025 |
| `core_affinity` | 0.8.3 | CPU core pinning for the strategy thread | Cross-platform (Linux/macOS/Windows via SetThreadAffinityMask), simple 2-function API |
| `hdrhistogram` | 7.5.4 | HDR histogram for p50/p90/p99/p99.9 latency tracking | Port of Gil Tene's HdrHistogram, 3-6ns per record, fixed memory footprint, no allocations during recording |
| `bincode` | 2.0 | Binary serialization for state persistence to disk | Fast, compact encoding, native Encode/Decode traits (no serde overhead), well-maintained |
| `alloc_counter` | 0.0.4 | Zero-allocation verification on hot path | Global allocator wrapper, `deny_alloc`/`forbid_alloc` macros, `#[no_alloc]` function attribute |

### Supporting
| Library | Version | Purpose | When to Use |
|---------|---------|---------|-------------|
| `allocation-counter` | 0.2 | Alternative allocation counting for tests | If `alloc_counter` proves problematic; measures `count_total`/`bytes_total` |
| `std::time::Instant` | (stdlib) | Latency timestamps at pipeline stage boundaries | Always -- `Instant::now()` is the timestamp source for histogram recording |
| `std::thread` | (stdlib) | Dedicated strategy thread (not tokio task) | Strategy thread must be a real OS thread for CPU pinning |

### Alternatives Considered
| Instead of | Could Use | Tradeoff |
|------------|-----------|----------|
| `rtrb` | `ringbuf` (v0.4) | ringbuf supports direct access to inner data, but rtrb has simpler API and is better documented for real-time use |
| `core_affinity` | `core_affinity2` (fork) | core_affinity2 is a maintained fork; original v0.8.3 works and is more widely used |
| `bincode` | `serde_json` (already in deps) | JSON is human-readable but 5-10x slower and larger; bincode is appropriate for machine-consumed state files |
| `alloc_counter` | Custom `GlobalAlloc` wrapper | Hand-rolling means reimplementing thread-local counting; alloc_counter handles this correctly |
| `hdrhistogram` | `quanta` + custom | quanta provides fast timestamps but no histogram; hdrhistogram is purpose-built |

**Installation (additions to Cargo.toml):**
```toml
# Phase 6: Hardening and Performance
rtrb = "0.3"
core_affinity = "0.8"
hdrhistogram = "7.5"
bincode = { version = "2.0", features = ["derive"] }

[dev-dependencies]
alloc_counter = "0.0.4"
```

## Architecture Patterns

### Recommended Thread Architecture
```
main()
  |
  +-- tokio runtime (multi-thread)
  |     |
  |     +-- [task] Public WS feed
  |     |     Parses JSON -> produces BookUpdate/TradeUpdate/TickerUpdate
  |     |     Writes to SPSC Producer<HotPathEvent>
  |     |
  |     +-- [task] Private WS feed
  |     |     Order updates, wallet updates
  |     |     Writes to SPSC Producer<ColdPathEvent> (or tokio mpsc, non-critical)
  |     |
  |     +-- [task] Execution sender
  |           Reads QuoteIntent from strategy SPSC Consumer
  |           Calls REST API (async, network-bound)
  |
  +-- std::thread (CPU-pinned) -- THE HOT PATH
        |
        +-- Consumer<HotPathEvent> from SPSC
        +-- SignalEngine (owned, no sharing)
        +-- Strategy (owned)
        +-- RiskManager (owned)
        +-- HDR Histograms (owned)
        +-- KillSwitch (AtomicBool check only)
        +-- Produces QuoteIntent -> SPSC Producer to execution task
```

### Pattern 1: SPSC Ring Buffer for Book Updates
**What:** Replace `Arc<Mutex<ArrayOrderBook>>` with an SPSC ring buffer carrying pre-processed book snapshots
**When to use:** Every book update from the feed needs to reach the strategy thread
**Key insight:** The feed thread already extracts `BookMetrics` data under a brief lock. Instead, it can compute the needed values and push a compact `HotPathEvent` struct through the SPSC.

```rust
/// Event pushed from I/O thread to strategy thread via SPSC.
/// All fields are Copy -- zero allocation.
#[derive(Clone, Copy)]
pub struct HotPathEvent {
    pub event_type: HotPathEventType,
    pub timestamp_ns: u64,  // Instant::now() as nanos for latency tracking
    // Book data (pre-extracted on I/O thread)
    pub mid_ticks: i64,
    pub bid_price_ticks: i64,
    pub bid_qty: u64,
    pub ask_price_ticks: i64,
    pub ask_qty: u64,
    pub spread_ticks: i64,
    pub microprice: f64,
    pub imbalance: f64,
    pub imbalance_5: f64,
    pub imbalance_10: f64,
    // Ticker data (funding)
    pub funding_rate: f64,    // NaN = not available
    pub next_funding_time: u64, // 0 = not available
    pub update_id: u64,
}

#[derive(Clone, Copy, PartialEq)]
#[repr(u8)]
pub enum HotPathEventType {
    BookUpdate = 0,
    BookSnapshot = 1,
    Shutdown = 255,
}

// I/O thread (producer):
let (mut producer, consumer) = rtrb::RingBuffer::new(1024);

// After parsing book update and computing metrics:
let event = HotPathEvent { /* ... */ };
match producer.push(event) {
    Ok(()) => {},
    Err(rtrb::PushError::Full(_)) => {
        // Strategy thread is behind -- log warning, drop oldest
        tracing::warn!("SPSC full, strategy thread falling behind");
    }
}

// Strategy thread (consumer):
loop {
    match consumer.pop() {
        Ok(event) => {
            let recv_ts = Instant::now();
            // Record I/O -> strategy latency
            histograms.io_to_strategy.record(recv_ts - event.timestamp_ns);
            process_event(event);
        }
        Err(rtrb::PopError::Empty) => {
            // Spin or yield
            std::hint::spin_loop();
        }
    }

    // Check kill switch (atomic, no lock)
    if kill_switch.is_active() { break; }
}
```

### Pattern 2: CPU-Pinned Strategy Thread
**What:** Spawn the strategy thread as `std::thread::spawn`, pin to a specific core, run a tight polling loop
**When to use:** The strategy thread processes the hot path
**Key consideration on Windows:** `core_affinity::set_for_current()` uses `SetThreadAffinityMask` on Windows, which is fully supported.

```rust
use core_affinity::CoreId;

let consumer = /* SPSC consumer from ring buffer */;
let strategy_core = config.performance.strategy_core_id; // e.g., 2

let strategy_handle = std::thread::Builder::new()
    .name("strategy-hot".to_string())
    .spawn(move || {
        // Pin to specified core
        let core_id = CoreId { id: strategy_core };
        if !core_affinity::set_for_current(core_id) {
            tracing::warn!("Failed to pin strategy thread to core {}", strategy_core);
        }

        // Run hot loop
        run_strategy_hot_loop(consumer, /* ... */);
    })
    .expect("failed to spawn strategy thread");
```

### Pattern 3: Zero-Allocation Verification
**What:** Use `alloc_counter` in test/bench builds to assert the hot path makes zero heap allocations
**When to use:** Tests and benchmarks, gated behind a feature flag

```rust
// In Cargo.toml:
// [features]
// count-alloc = ["alloc_counter"]

#[cfg(feature = "count-alloc")]
use alloc_counter::AllocCounterSystem;
#[cfg(feature = "count-alloc")]
#[global_allocator]
static A: AllocCounterSystem = AllocCounterSystem;

#[cfg(feature = "count-alloc")]
#[test]
fn test_hot_path_zero_alloc() {
    // Pre-warm everything
    let mut signal_engine = SignalEngine::new(&config);
    let mut strategy = Strategy::FixedSpread(FixedSpreadState::new());
    let mut risk_manager = RiskManager::new(/* ... */);

    let event = HotPathEvent { /* test data */ };

    let (counts, _) = alloc_counter::count_alloc(|| {
        let signals = signal_engine.update_from_data(/* from event */);
        let intent = strategy.on_tick(&metrics, &signals, 0, &config);
        let _ = risk_manager.check_quote(&intent, mid_price, 0, false);
    });

    assert_eq!(counts.0, 0, "hot path allocated {} times", counts.0);
}
```

### Pattern 4: HDR Histogram Latency Tracking
**What:** Record nanosecond-precision latencies at each pipeline stage boundary
**When to use:** Every event processed on the hot path

```rust
use hdrhistogram::Histogram;

pub struct LatencyHistograms {
    /// I/O thread parse -> SPSC push
    pub parse_to_push: Histogram<u64>,
    /// SPSC push -> strategy thread pop
    pub io_to_strategy: Histogram<u64>,
    /// Signal computation
    pub signal_compute: Histogram<u64>,
    /// Strategy computation
    pub strategy_compute: Histogram<u64>,
    /// Risk check
    pub risk_check: Histogram<u64>,
    /// Full tick-to-order (end-to-end)
    pub tick_to_order: Histogram<u64>,
}

impl LatencyHistograms {
    pub fn new() -> Self {
        // sigfig=3 gives 0.1% precision, max=1_000_000_000 (1 second in nanos)
        let make = || Histogram::<u64>::new_with_bounds(1, 1_000_000_000, 3).unwrap();
        Self {
            parse_to_push: make(),
            io_to_strategy: make(),
            signal_compute: make(),
            strategy_compute: make(),
            risk_check: make(),
            tick_to_order: make(),
        }
    }

    pub fn report(&self) {
        tracing::info!(
            "LATENCY | tick_to_order p50={}us p90={}us p99={}us p99.9={}us",
            self.tick_to_order.value_at_quantile(0.50) / 1000,
            self.tick_to_order.value_at_quantile(0.90) / 1000,
            self.tick_to_order.value_at_quantile(0.99) / 1000,
            self.tick_to_order.value_at_quantile(0.999) / 1000,
        );
    }
}
```

### Pattern 5: State Persistence with bincode
**What:** Serialize engine state (positions, P&L, order IDs) to disk on every significant state change
**When to use:** After fills, on shutdown, periodically

```rust
use bincode::{Encode, Decode};

#[derive(Encode, Decode)]
pub struct PersistedState {
    pub version: u8,  // Schema version for forward compatibility
    pub position_lots: i64,
    pub realized_pnl_ticks: i64,
    pub daily_loss_ticks: i64,
    pub last_bid_order_link_id: [u8; 32],  // Fixed-size, no String allocation
    pub last_ask_order_link_id: [u8; 32],
    pub symbol: [u8; 16],
    pub timestamp_ms: u64,
}

impl PersistedState {
    pub fn save(&self, path: &str) -> anyhow::Result<()> {
        let bytes = bincode::encode_to_vec(self, bincode::config::standard())?;
        // Atomic write: write to temp, then rename
        let tmp_path = format!("{}.tmp", path);
        std::fs::write(&tmp_path, &bytes)?;
        std::fs::rename(&tmp_path, path)?;
        Ok(())
    }

    pub fn load(path: &str) -> anyhow::Result<Self> {
        let bytes = std::fs::read(path)?;
        let (state, _) = bincode::decode_from_slice(&bytes, bincode::config::standard())?;
        Ok(state)
    }
}
```

### Pattern 6: Crash Recovery and Exchange Reconciliation
**What:** On startup, load persisted state, then reconcile against exchange position/orders
**When to use:** Every engine startup in live mode

```rust
// 1. Load persisted state (if exists)
let persisted = match PersistedState::load("state/engine.bin") {
    Ok(state) => {
        tracing::info!(position = state.position_lots, "Loaded persisted state");
        Some(state)
    }
    Err(e) => {
        tracing::warn!(error = %e, "No persisted state, starting fresh");
        None
    }
};

// 2. Query exchange for current position and open orders
let exchange_position = rest_client.get_positions(&symbol).await?;
let open_orders = rest_client.get_open_orders(&symbol).await?;

// 3. Reconcile: exchange is source of truth
let actual_position = parse_exchange_position(&exchange_position, &symbol);
if let Some(ref state) = persisted {
    if state.position_lots != actual_position {
        tracing::warn!(
            persisted = state.position_lots,
            exchange = actual_position,
            "Position mismatch on restart, using exchange position"
        );
    }
}

// 4. Cancel any stale open orders from previous session
if !open_orders.is_empty() {
    tracing::warn!(count = open_orders.len(), "Found stale orders, cancelling all");
    rest_client.cancel_all_orders(&symbol).await?;
}
```

### Pattern 7: Bybit DCP Configuration
**What:** Configure Disconnect Cancel All as server-side safety net
**When to use:** Once on startup in live mode, after private WS connects

```rust
// POST /v5/order/disconnected-cancel-all
// Must subscribe to "dcp" topic on private WS first

// In private WS subscription:
let sub_topics = vec!["order.linear", "wallet", "dcp"];

// After private WS authenticated and subscribed:
let dcp_response = rest_client.set_dcp(config.dcp_window_secs).await?;
// config.dcp_window_secs: range [3, 300], recommended: 10-30
```

### Pattern 8: Graceful Shutdown Sequence
**What:** On SIGINT/SIGTERM: cancel all orders, persist state, close connections
**Windows note:** Windows does not have SIGTERM. Use `tokio::signal::ctrl_c()` (handles Ctrl+C / CTRL_C_EVENT) and optionally `tokio::signal::windows::ctrl_break()`.

```rust
// Shutdown sequence:
// 1. Set kill switch (AtomicBool) -- strategy thread stops immediately
// 2. Cancel all resting orders via REST (cancel_all_orders)
// 3. Persist state to disk
// 4. Wait for strategy thread to join (with timeout)
// 5. Close WebSocket connections
// 6. Flush log guard
```

### Anti-Patterns to Avoid
- **Sharing ArrayOrderBook via SPSC:** Do NOT send the entire `ArrayOrderBook` (160KB+) through the ring buffer. Extract only the needed metrics/data and send a compact `HotPathEvent` struct.
- **Calling async from strategy thread:** The CPU-pinned strategy thread must NEVER call async functions or `.await`. All async work (REST API calls, WS writes) must go through SPSC back to the tokio runtime.
- **Spin-locking on SPSC empty:** Use `std::hint::spin_loop()` for brief empty periods, but include a yield/park strategy for sustained idle to avoid burning 100% CPU.
- **Panicking in GlobalAlloc:** It is undefined behavior if a global allocator unwinds. The `alloc_counter` / `deny_alloc` approach uses `panic!()` which is safe only in test/bench -- never enable in production.
- **Atomic write without temp-and-rename:** Writing state directly to the target file risks corruption if the process crashes mid-write. Always write to a `.tmp` file and rename atomically.

## Don't Hand-Roll

| Problem | Don't Build | Use Instead | Why |
|---------|-------------|-------------|-----|
| SPSC ring buffer | Custom lock-free queue | `rtrb` 0.3.2 | Lock-free correctness is notoriously hard; memory ordering bugs are invisible until they corrupt data |
| CPU affinity | Raw `SetThreadAffinityMask` / `sched_setaffinity` | `core_affinity` 0.8.3 | Cross-platform abstraction over 3 OS APIs, tested on Windows/Linux/macOS |
| Latency histograms | Custom percentile tracking | `hdrhistogram` 7.5.4 | Constant-time recording, configurable precision, no allocation during recording, battle-tested (port of Gil Tene's Java original) |
| Allocation counting | Custom `GlobalAlloc` wrapper | `alloc_counter` 0.0.4 | Thread-local counting, `deny_alloc`/`forbid_alloc` macros, proper nesting support |
| Binary serialization | Custom byte packing | `bincode` 2.0 | Schema evolution, derive macros, varint encoding, zero-copy decode possible |
| Atomic file writes | Raw `std::fs::write` | temp file + `std::fs::rename` | rename is atomic on all major filesystems; direct write can leave partial data |

**Key insight:** Lock-free data structures, CPU affinity syscalls, and histogram implementations have subtle correctness requirements that are invisible in testing but catastrophic in production. Use the established crates.

## Common Pitfalls

### Pitfall 1: SPSC Buffer Sizing
**What goes wrong:** Ring buffer too small causes drops; too large wastes cache lines and adds latency.
**Why it happens:** Developers guess at capacity without measuring actual message rates.
**How to avoid:** Size the buffer to hold ~10ms of peak message rate. At 100 book updates/second, 1024 elements gives ~10 seconds of buffering. Monitor the "SPSC full" warning rate. Start with 1024 and tune.
**Warning signs:** Frequent "SPSC full" warnings in logs, or the strategy thread never reading events (consumer always empty).

### Pitfall 2: Strategy Thread Accidentally Allocating
**What goes wrong:** A single `format!()`, `tracing::info!()`, `to_string()`, or `Vec::push()` on the hot path allocates, breaking the zero-allocation guarantee.
**Why it happens:** Rust makes allocation invisible -- `String::from()`, `vec![]`, `Box::new()` all look like normal code.
**How to avoid:** (1) Use `alloc_counter`'s `deny_alloc()` wrapper in tests, (2) review all code paths on the strategy thread for heap allocation, (3) pre-allocate all buffers during initialization, (4) use `tracing` with care -- structured fields are fine but string interpolation allocates.
**Warning signs:** `alloc_counter` test fails; latency histogram shows occasional spikes (GC-like pauses don't exist in Rust but allocator contention can cause similar effects).

### Pitfall 3: Incorrect Latency Measurement
**What goes wrong:** Measuring wall-clock time instead of monotonic time, or measuring in wrong units, or coordinated omission.
**Why it happens:** Using `SystemTime` instead of `Instant`, or not accounting for the time events spend waiting in buffers.
**How to avoid:** Always use `std::time::Instant` for latency measurements. Stamp the event at creation time (I/O thread) and measure the delta at processing time (strategy thread). This captures true end-to-end latency including queue time.
**Warning signs:** Latency numbers that seem "too good" (measuring only compute, not queue wait) or negative values (clock issues).

### Pitfall 4: State File Corruption on Crash
**What goes wrong:** Process crashes mid-write, leaving a truncated or corrupt state file.
**Why it happens:** `std::fs::write()` is not atomic -- it can be interrupted.
**How to avoid:** Write-to-temp-then-rename pattern. Write to `state.bin.tmp`, then `std::fs::rename("state.bin.tmp", "state.bin")`. Rename is atomic on NTFS (Windows), ext4, APFS.
**Warning signs:** State file exists but bincode deserialization fails on startup.

### Pitfall 5: CPU Pinning to Wrong Core
**What goes wrong:** Pinning to core 0 (often used by OS/interrupts), or pinning to a hyperthreaded sibling of a busy core.
**Why it happens:** Using `CoreId { id: 0 }` without understanding the system topology.
**How to avoid:** Make the core ID configurable in `config.toml`. Default to a mid-range core (e.g., core 2 or 3). On production systems, check `core_affinity::get_core_ids()` and pick a core that isn't handling network interrupts.
**Warning signs:** Strategy thread latency spikes correlated with system load; `top` shows strategy thread migrating between cores (means pinning failed).

### Pitfall 6: DCP Window Too Short
**What goes wrong:** Brief network hiccups trigger DCP, cancelling all orders unnecessarily.
**Why it happens:** Setting `timeWindow` to 3 seconds (minimum) means any 3-second network blip cancels everything.
**How to avoid:** Use 10-30 seconds for the DCP window. This balances safety (orders cancelled if truly disconnected) with tolerance (brief network blips don't trigger). The default Bybit value of 10s is reasonable.
**Warning signs:** Orders unexpectedly cancelled during brief connectivity drops.

### Pitfall 7: Blocking the Tokio Runtime from the Strategy Thread
**What goes wrong:** Strategy thread tries to call async code, blocks the tokio runtime, or creates a nested runtime.
**Why it happens:** Existing code uses `async fn` for execution; refactoring to sync strategy thread requires careful boundary management.
**How to avoid:** The strategy thread communicates exclusively via SPSC ring buffers and atomic operations. Order submission goes through: strategy thread -> SPSC Producer<QuoteIntent> -> tokio task Consumer -> async REST call. Never call `block_on()` or `.await` from the strategy thread.
**Warning signs:** Panic: "Cannot start a runtime from within a runtime"; or strategy thread blocks indefinitely.

### Pitfall 8: Windows Signal Handling Differences
**What goes wrong:** Code assumes SIGTERM exists on Windows, fails to handle Ctrl+Break or service stop signals.
**Why it happens:** Unix-centric signal handling code.
**How to avoid:** Use `tokio::signal::ctrl_c()` which is cross-platform. On Windows, also consider `tokio::signal::windows::ctrl_break()` for Ctrl+Break handling. Do NOT try to handle SIGTERM on Windows -- it doesn't exist in the same way.
**Warning signs:** Engine doesn't shut down gracefully when run as a Windows service or when receiving Ctrl+Break.

## Code Examples

### Complete SPSC Setup Between I/O and Strategy Threads

```rust
use rtrb::RingBuffer;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

// Shared types
#[derive(Clone, Copy)]
struct HotPathEvent {
    timestamp_ns: u64,
    mid_ticks: i64,
    bid_price_ticks: i64,
    bid_qty: u64,
    ask_price_ticks: i64,
    ask_qty: u64,
    spread_ticks: i64,
    microprice: f64,
    imbalance_5: f64,
    imbalance_10: f64,
    funding_rate: f64,
    next_funding_time: u64,
}

fn setup_spsc() -> (rtrb::Producer<HotPathEvent>, rtrb::Consumer<HotPathEvent>) {
    RingBuffer::new(1024)
}

// Strategy thread main loop (simplified)
fn strategy_hot_loop(
    mut consumer: rtrb::Consumer<HotPathEvent>,
    kill_switch_active: Arc<AtomicBool>,
    mut signal_engine: SignalEngine,
    mut strategy: Strategy,
    mut risk_manager: RiskManager,
    mut histograms: LatencyHistograms,
) {
    let mut last_report = Instant::now();

    loop {
        // 1. Check kill switch (lock-free atomic)
        if kill_switch_active.load(Ordering::Acquire) {
            break;
        }

        // 2. Try to pop event from SPSC
        let event = match consumer.pop() {
            Ok(event) => event,
            Err(rtrb::PopError::Empty) => {
                std::hint::spin_loop();
                continue;
            }
        };

        let tick_start = Instant::now();

        // 3. Signal computation (all Copy types, no allocation)
        let signals = signal_engine.update_from_data(
            event.microprice,
            event.mid_ticks,
            event.bid_price_ticks,
            event.bid_qty,
            event.ask_price_ticks,
            event.ask_qty,
            event.imbalance_5,
            event.imbalance_10,
            if event.funding_rate.is_nan() { None } else { Some(event.funding_rate) },
            if event.next_funding_time == 0 { None } else { Some(event.next_funding_time) },
        );
        let signal_done = Instant::now();
        histograms.signal_compute.saturating_record(
            signal_done.duration_since(tick_start).as_nanos() as u64
        );

        // 4. Strategy tick
        // ... (compute QuoteIntent)

        // 5. Risk check
        // ... (check_quote)

        let tick_end = Instant::now();
        histograms.tick_to_order.saturating_record(
            tick_end.duration_since(tick_start).as_nanos() as u64
        );

        // 6. Periodic reporting (cold path, OK to allocate)
        if last_report.elapsed().as_secs() >= 5 {
            histograms.report();
            last_report = Instant::now();
        }
    }
}
```

### HDR Histogram Setup and Reporting
```rust
use hdrhistogram::Histogram;

fn make_histogram() -> Histogram<u64> {
    // Track latencies from 1ns to 1 second, with 3 significant figures
    Histogram::<u64>::new_with_bounds(1, 1_000_000_000, 3)
        .expect("histogram creation failed")
}

fn report_histogram(name: &str, hist: &Histogram<u64>) {
    if hist.len() == 0 { return; }
    tracing::info!(
        name = name,
        p50_us = hist.value_at_quantile(0.50) / 1000,
        p90_us = hist.value_at_quantile(0.90) / 1000,
        p99_us = hist.value_at_quantile(0.99) / 1000,
        p999_us = hist.value_at_quantile(0.999) / 1000,
        count = hist.len(),
        "Pipeline latency"
    );
}
```

### Graceful Shutdown with State Persistence (Windows-compatible)
```rust
// In main.rs:
tokio::select! {
    _ = strategy_result => {
        tracing::info!("Strategy thread exited");
    }
    _ = tokio::signal::ctrl_c() => {
        tracing::info!("Ctrl+C received, initiating graceful shutdown");

        // 1. Trigger kill switch (atomic, strategy thread sees immediately)
        kill_switch.trigger("SIGINT/Ctrl+C received");

        // 2. Cancel all resting orders (REST, async)
        if let Some(ref rc) = rest_client {
            if let Err(e) = rc.cancel_all_orders(&symbol).await {
                tracing::error!(error = %e, "Failed to cancel orders during shutdown");
            }
        }

        // 3. Persist state
        if let Err(e) = state.save("state/engine.bin") {
            tracing::error!(error = %e, "Failed to persist state during shutdown");
        }

        // 4. Wait for strategy thread with timeout
        let join_timeout = tokio::time::sleep(Duration::from_secs(2));
        tokio::select! {
            _ = join_timeout => {
                tracing::warn!("Strategy thread did not exit within 2 seconds");
            }
            // strategy_handle.join() -- need to bridge sync/async
        }

        // 5. Close WebSocket connections (handled by dropping tasks)
    }
}
```

## State of the Art

| Old Approach | Current Approach | When Changed | Impact |
|--------------|------------------|--------------|--------|
| `Arc<Mutex<T>>` shared state | SPSC ring buffer for hot-path data | HFT best practice | Eliminates mutex contention, enables CPU pinning, reduces tail latency |
| tokio task for strategy | `std::thread` with CPU pinning | Required for `core_affinity` | tokio tasks can't be pinned to cores; real threads can |
| No allocation tracking | `alloc_counter` in test builds | alloc_counter v0.0.4 | Proves zero-allocation guarantee statically in CI |
| `bincode` 1.x (serde-required) | `bincode` 2.0 (native traits) | bincode 2.0 release | Faster, no serde dependency, native Encode/Decode |
| No DCP | Bybit DCP v5 API | Bybit extended DCP to perps | Server-side safety net for disconnection |

**Deprecated/outdated:**
- `bincode` 1.x: Still works but 2.0 is preferred for new code; 1.x requires serde for everything
- `hdrsample`: Renamed to `hdrhistogram`; use `hdrhistogram` 7.x

## Open Questions

1. **SPSC back-pressure strategy when ring buffer is full**
   - What we know: `rtrb` returns `PushError::Full` when the buffer is full; the producer must decide what to do
   - What's unclear: Should we drop the event (lose a book update), overwrite the oldest (not natively supported by rtrb), or block (defeats the purpose)?
   - Recommendation: Drop the event and log a warning. Book updates are incremental -- missing one delta means slightly stale data until the next update. Size the buffer large enough (1024+) that this is rare. Monitor the drop rate.

2. **Strategy thread yield strategy when SPSC is empty**
   - What we know: Busy-spinning with `spin_loop()` keeps latency minimal but burns 100% CPU on one core
   - What's unclear: Whether `thread::yield_now()` or `thread::park_timeout()` would be better during sustained idle periods
   - Recommendation: Start with `spin_loop()` for minimum latency. Add a configurable idle timeout: after N consecutive empty pops, switch to `thread::park_timeout(Duration::from_micros(10))`. This trades a few microseconds of latency for significant CPU savings during quiet markets.

3. **Execution path from strategy thread back to tokio**
   - What we know: The strategy thread produces a `QuoteIntent`; the execution engine needs async REST calls
   - What's unclear: Should the return path use another SPSC (strategy -> execution), or a `std::sync::mpsc`, or something else?
   - Recommendation: Use a second SPSC ring buffer (strategy -> I/O) for the `QuoteIntent`. A tokio task on the I/O side polls this consumer and submits orders. This keeps the strategy thread fully synchronous.

4. **State persistence frequency**
   - What we know: OPS-02 says "on every significant state change"; writing to disk on every fill could be excessive
   - What's unclear: What counts as "significant"? Every fill? Every N fills? Every position change?
   - Recommendation: Persist on: (a) every fill that changes position, (b) graceful shutdown, (c) every 30 seconds (heartbeat). Use the temp-file-and-rename pattern so each write is atomic.

5. **ArrayOrderBook on the hot path**
   - What we know: The current strategy thread reads from `Arc<Mutex<ArrayOrderBook>>` to get BBO, imbalance, etc.
   - What's unclear: In the new SPSC architecture, does the strategy thread still need the full ArrayOrderBook, or just pre-extracted metrics?
   - Recommendation: The I/O thread should extract all needed data (BBO, top-5/top-10 levels for imbalance, microprice) and send it via the `HotPathEvent` struct. The strategy thread does NOT need the full ArrayOrderBook. This eliminates the need to share the 160KB+ book across threads entirely.

6. **`tracing` allocations on the hot path**
   - What we know: `tracing::debug!()` with structured fields (integers, floats) does NOT allocate in most subscriber configurations; but string interpolation does
   - What's unclear: Whether the specific `tracing-subscriber` setup in this project allocates during field formatting
   - Recommendation: On the hot path, avoid all `tracing` calls except at `trace` level (which is compiled out in release builds). Move stats logging to the periodic cold-path timer. If needed, tracing can be completely disabled on the hot path using a `cfg` flag.

## Sources

### Primary (HIGH confidence)
- [rtrb docs.rs](https://docs.rs/rtrb/0.3.2/rtrb/) - API docs, version 0.3.2
- [rtrb GitHub](https://github.com/mgeier/rtrb) - SPSC ring buffer, wait-free, no_std support, released Jan 2025
- [core_affinity docs.rs](https://docs.rs/core_affinity/0.8.3/core_affinity/) - API: `get_core_ids()`, `set_for_current(CoreId)`, Windows support confirmed
- [hdrhistogram docs.rs](https://docs.rs/hdrhistogram/7.5.4/hdrhistogram/) - Histogram API, `new_with_bounds()`, `value_at_quantile()`, 3-6ns per record
- [bincode GitHub](https://github.com/bincode-org/bincode) - v2.0, native Encode/Decode traits, migration guide from v1
- [Bybit DCP API](https://bybit-exchange.github.io/docs/v5/order/dcp) - POST `/v5/order/disconnected-cancel-all`, timeWindow [3,300]s, requires "dcp" topic subscription
- [alloc_counter docs.rs](https://docs.rs/alloc_counter/0.0.4/alloc_counter/) - `deny_alloc()`, `forbid_alloc()`, `#[no_alloc]` macro, AllocCounterSystem global allocator
- [allocation-counter GitHub](https://github.com/fornwall/allocation-counter) - Alternative: `measure()` returns AllocationInfo with count_total

### Secondary (MEDIUM confidence)
- [Tokio signal handling docs](https://docs.rs/tokio/latest/tokio/signal/index.html) - ctrl_c cross-platform, Windows-specific ctrl_break
- [Tokio graceful shutdown guide](https://tokio.rs/tokio/topics/shutdown) - CancellationToken pattern, shutdown coordination
- [Rust for HFT](https://lucasbardella.com/coding/2025/rust-for-hft) - Thread architecture patterns, SPSC usage, CPU pinning in trading systems
- [Rust Performance Book - Heap Allocations](https://nnethercote.github.io/perf-book/heap-allocations.html) - Allocation tracking and minimization techniques

### Tertiary (LOW confidence)
- [core_affinity2](https://lib.rs/crates/core_affinity2) - Maintained fork of core_affinity; may be needed if original has issues
- Optimizer may elide test allocations -- `alloc_counter` tests should use `black_box()` or volatile reads to prevent elision

## Metadata

**Confidence breakdown:**
- Standard stack: HIGH - All libraries are well-established, verified via docs.rs and GitHub
- Architecture: MEDIUM-HIGH - Thread-split architecture with SPSC is standard HFT practice; specific integration with this codebase's tokio setup needs careful implementation
- Pitfalls: HIGH - Drawn from documented issues in ring buffer sizing, allocation tracking, Windows signal handling, and state persistence
- DCP integration: MEDIUM - Bybit docs are clear on the API but runtime behavior (activation delay, edge cases) needs testing

**Research date:** 2026-02-16
**Valid until:** 2026-03-16 (30 days -- libraries are stable)
