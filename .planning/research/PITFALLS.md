# Pitfalls Research

**Domain:** Rust HFT crypto trading engine (Bybit perpetual futures)
**Researched:** 2026-02-15
**Confidence:** MEDIUM (based on domain expertise; WebSearch/WebFetch unavailable for verification)

**Note on sources:** WebSearch and WebFetch were denied during this research session. All findings are based on Rust systems programming expertise, HFT domain knowledge, numerical computing fundamentals, and the project specification in PROJECT.md. Confidence is capped at MEDIUM because real-time verification against Bybit's current API docs and community post-mortems was not possible. Items marked LOW require validation against official Bybit V5 API documentation before implementation.

---

## Critical Pitfalls

Mistakes that cause rewrites, capital loss, or fundamental correctness failures.

### Pitfall 1: Accidental Heap Allocation on the Hot Path

**What goes wrong:**
A single `Vec::push`, `String::format`, `Box::new`, `.collect()`, `to_string()`, or even a `log!()` macro with formatting on the hot path introduces a global allocator call (`malloc`/`free`). On Linux this hits `mmap` syscalls; on Windows it hits `HeapAlloc`. Either way, you go from <1us operations to 1-50us jitter per allocation, sometimes worse under contention. Your p99 latency explodes even when p50 looks fine.

**Why it happens:**
Rust's ergonomic APIs hide allocation. `format!()` allocates a `String`. `.collect::<Vec<_>>()` allocates a `Vec`. `impl Into<String>` at API boundaries silently calls `.to_string()`. Even `Result::map_err(|e| format!("...{e}"))` allocates on the error path, which is fine until error-path code gets copy-pasted into the hot path. Trait objects (`Box<dyn Error>`) allocate. Closures that capture owned data allocate.

**How to avoid:**
- Use `#[global_allocator]` with a custom allocator that panics or logs on the hot-path thread. In development, replace the allocator with one that records the callsite of every allocation. At minimum, set up a "counting allocator" wrapper that increments an atomic counter per allocation, and assert it is zero during hot-path execution.
- Pre-allocate all buffers at startup. Use fixed-size arrays, `ArrayVec`, `SmallVec` (stack-only mode), or pre-allocated ring buffers.
- Ban `String`, `Vec`, `Box`, `format!()`, `.collect()`, `HashMap`, `BTreeMap` on the hot path. Use `&str`, `&[T]`, fixed arrays, and inline arrays instead.
- Use `#[inline(always)]` judiciously on hot-path functions to let the compiler optimize, but verify with disassembly that no hidden allocations remain.
- Logging on hot path: write raw bytes to a pre-allocated SPSC ring buffer; a separate thread formats and flushes. Never use `tracing` or `log` macros directly on the hot path.

**Warning signs:**
- p99 latency is 5-10x worse than p50.
- Latency spikes correlate with log output or error conditions.
- `perf record` / `VTune` shows time in `__libc_malloc`, `HeapAlloc`, or `GlobalAlloc::alloc`.
- Criterion benchmarks show bimodal distribution.

**Phase to address:**
Phase 1 (Core Infrastructure). The allocation-free discipline must be established from the first line of hot-path code. Retrofitting is a near-complete rewrite. Set up the counting allocator in Phase 1 and run it in every benchmark from day one.

---

### Pitfall 2: False Sharing Between Cache Lines

**What goes wrong:**
Two pieces of data accessed by different logical concerns (e.g., the order book's bid side and ask side, or a signal value and its update counter) land on the same 64-byte cache line. When one is written, the other's cache line is invalidated even though its data has not changed. On hot-path tight loops, this causes L1 cache miss storms, turning <1ns accesses into 20-70ns round-trips to L3 or cross-core snooping.

**Why it happens:**
Rust structs pack fields tightly by default (`repr(Rust)` allows reordering for size optimization but not cache-line alignment). Developers place related-but-independently-accessed fields in the same struct. Common example: putting `best_bid` and `best_ask` adjacent in an `OrderBook` struct -- they are updated by different message types but sit on the same cache line.

**How to avoid:**
- Use `#[repr(C)]` with explicit padding to separate hot fields onto different cache lines:
  ```rust
  #[repr(C)]
  struct HotData {
      value: u64,
      _pad: [u8; 56], // pad to 64 bytes
      other_value: u64,
      _pad2: [u8; 56],
  }
  ```
- Use `crossbeam_utils::CachePadded<T>` or write your own `#[repr(align(64))]` wrapper.
- Profile with `perf stat` checking `L1-dcache-load-misses` and `LLC-load-misses` counters. On Windows, use VTune or `xperf`.
- For SPSC ring buffers: the producer's write index and the consumer's read index MUST be on separate cache lines. This is the single most common false-sharing bug in lock-free queues.

**Warning signs:**
- Latency does not improve (or worsens) when you add CPU pinning.
- `perf stat` shows unexpectedly high L1d cache miss rates (>5% on hot-path code).
- Moving to single-threaded improves latency (eliminates cross-core invalidation).

**Phase to address:**
Phase 1 (Core Infrastructure) when implementing SPSC ring buffers and data structures. Phase 2 (Order Book) when laying out bid/ask arrays. Verify with cache miss benchmarks before moving to signal computation.

---

### Pitfall 3: Floating-Point Precision Destroys Signal Accuracy Over Time

**What goes wrong:**
Using `f64` for price representation and arithmetic accumulation causes:
1. **Price comparison failures**: `0.1 + 0.2 != 0.3` in IEEE 754. Limit order matching using `==` on `f64` prices silently misses fills.
2. **Catastrophic cancellation in OFI/VPIN**: Subtracting two nearly-equal large sums (e.g., cumulative buy volume minus cumulative sell volume) loses all significant digits. VPIN computation after hours of trading produces noise, not signal.
3. **EWMA drift**: Repeated multiply-and-add operations accumulate rounding error. After millions of ticks, EWMA values drift measurably from the true value.
4. **Position/PnL tracking error**: Accumulating thousands of small fills with `f64` produces position sizes that differ from the exchange's view by meaningful amounts.

**Why it happens:**
`f64` has 15-17 significant decimal digits. Crypto prices like `BTCUSDT = 67234.50` use 7 significant digits, leaving only 8-10 digits for arithmetic precision. After thousands of additions, relative error accumulates. Developers assume "64-bit is precise enough" without analyzing error propagation.

**How to avoid:**
- **Prices and quantities**: Store as integer ticks. Bybit provides tick sizes (e.g., 0.50 for BTCUSDT). Represent price as `i64` in units of tick_size. Convert to/from f64 only at I/O boundaries (display, API serialization).
- **Order book levels**: Key by integer tick price, not f64. Comparison is exact. Arithmetic on prices uses integer math.
- **VPIN/OFI accumulation**: Use Kahan summation (compensated summation) or recompute from a recent window rather than accumulating indefinitely. Reset accumulators periodically.
- **EWMA**: Use the standard recursive formula `ewma = alpha * x + (1 - alpha) * ewma_prev`. Pre-compute `1 - alpha` as a constant to avoid repeated subtraction. For `alpha` values near 0 or 1, verify precision with known test sequences.
- **Position tracking**: Track position as integer lots. Track PnL with integer-tick arithmetic. Convert to display currency only for output.

**Warning signs:**
- Paper trading PnL diverges from expected values over multi-hour runs.
- Signals produce unexpected values after long uptime (compare fresh-start vs. long-running values).
- Order book price lookups return "level not found" for prices that visibly exist.
- Unit tests pass for small sequences but fail on 1M+ tick sequences.

**Phase to address:**
Phase 1 (Types/Infrastructure). The integer-tick representation must be the foundational type. Changing price representation later means rewriting every component. This is the single highest-cost-to-fix pitfall if deferred.

---

### Pitfall 4: EWMA Initialization Bias

**What goes wrong:**
EWMA (Exponential Weighted Moving Average) is initialized to zero or to the first observation. With `alpha = 2/(N+1)` for an N-period EWMA:
- **Zero initialization**: The EWMA is heavily biased toward zero for the first ~3N observations. A "fast" EWMA (N=10) takes ~30 ticks to converge. A "slow" EWMA (N=100) takes ~300 ticks. During this convergence period, signals computed from EWMA differences (e.g., MACD-like trend signals, volatility estimates) are completely wrong. The engine may trade aggressively on startup noise.
- **First-observation initialization**: Better, but the EWMA still has an effective sample size of 1. Volatility estimates from a single observation are meaningless.

**Why it happens:**
Textbook EWMA formulas assume infinite history. Implementations start somewhere. Nobody thinks about the first 5 minutes of trading because "it's just a warm-up" -- but the engine starts trading immediately.

**How to avoid:**
- **Warm-up period**: Track the number of observations fed to each EWMA. Expose an `is_warm() -> bool` method. Do not generate signals until all EWMAs are warm (have received at least 2*N observations for an N-period EWMA).
- **SMA initialization**: Accumulate the first N observations in a buffer, compute the SMA, then switch to EWMA recursion starting from the SMA value. This eliminates the cold-start bias entirely.
- **Bias correction**: Apply the standard bias correction factor: `ewma_corrected = ewma / (1 - (1-alpha)^n)` where n is the number of observations. This is what pandas uses internally.
- **Strategy gate**: The strategy orchestrator must gate signal consumption on warm-up status. No orders until ALL required signals report warm.

**Warning signs:**
- Strategy produces wildly different behavior in the first few minutes after startup vs. steady state.
- Backtesting (if added later) shows unrealistic early profits or losses.
- Volatility estimates are near-zero on startup, causing the Avellaneda-Stoikov model to quote absurdly tight spreads.

**Phase to address:**
Phase 3 (Signal Computation). Must be designed into the signal interface from the start. The `Signal` trait (or enum) should include warm-up status. Strategy phase must respect it.

---

### Pitfall 5: Kill Switch Race Condition

**What goes wrong:**
The kill switch (emergency shutdown that cancels all orders and flattens positions) races with the order submission path. Sequence:
1. Kill switch triggers (drawdown limit hit).
2. Kill switch sends "cancel all" to exchange.
3. Meanwhile, the strategy loop (already computing on stale pre-kill data) submits a new order.
4. The new order arrives at the exchange AFTER the cancel-all.
5. The engine thinks it is flat, but it has an open position.
6. Losses continue to accumulate.

In paper trading mode, the race is between the kill switch setting a "halted" flag and the fill simulator processing queued events. If the simulator is mid-tick when the kill switch fires, it may fill orders that should have been killed.

**Why it happens:**
In a single-threaded event loop, this specific race should not happen IF the kill switch is checked synchronously at the right point in the loop. But the danger comes from:
1. Async order submission: if orders are sent via an async channel to a networking thread, the kill switch sets a flag but previously-enqueued orders are already in the channel.
2. Non-atomic state transitions: the kill switch sets `is_halted = true` but the risk check for the in-flight order already passed.
3. Network latency: even after sending cancel-all, existing orders may fill during the network round-trip.

**How to avoid:**
- **Synchronous kill in event loop**: The kill switch check must be the FIRST thing in every tick of the event loop, BEFORE processing any new market data or computing signals. If triggered, skip all strategy/order logic.
- **Order generation gating**: The order generation function must re-check the kill switch AFTER computing the order but BEFORE enqueuing it for submission. Double-gate: once at loop start, once at submission.
- **Sequence numbers on orders**: Every order gets a monotonic sequence number. The kill switch records the sequence number at trigger time. The networking thread drops any order with sequence number <= kill_sequence.
- **Cancel-then-verify loop**: After sending cancel-all, poll order status until confirmed flat. Do not trust a single cancel-all response.
- **Paper trading**: The fill simulator must check the kill switch before processing each fill event, not just at tick boundaries.

**Warning signs:**
- Integration testing shows orders submitted after kill switch in logs (even once = critical bug).
- Position is non-zero after kill switch reports "halted and flat."
- PnL continues changing after halt.

**Phase to address:**
Phase 5 (Risk Management). But the event loop design in Phase 1 must accommodate synchronous kill-switch checking. The loop skeleton should have the kill-switch check point from day one, even if the actual logic comes later.

---

### Pitfall 6: Lock-Free Order Book Incorrectness Under Concurrent Access

**What goes wrong:**
Lock-free data structures are notoriously difficult to get right. Common failures in lock-free order books:
1. **ABA problem**: A CAS (compare-and-swap) succeeds because the value returned to the original, but the underlying state has changed. Price level pointers get recycled and the book corrupts.
2. **Torn reads**: Reading a multi-word price level (price + quantity + count) without proper atomic ordering sees half-updated data. The engine sees a level with the old price but new quantity.
3. **Memory ordering bugs**: Using `Ordering::Relaxed` where `Ordering::Acquire`/`Release` is needed. Values are written but not visible to the reading thread. The order book appears stale or inconsistent.
4. **Memory reclamation**: `Drop`ping a removed price level while another thread still holds a reference. Use-after-free in unsafe code, or the safe equivalent: the level is recycled and reused while a reader is mid-read.

**Why it happens:**
The project spec calls for a "lock-free order book." Lock-free programming requires deep understanding of memory ordering, the C++11 memory model (which Rust adopts), and formal correctness arguments. Most implementations have subtle bugs that only manifest under high contention or specific timing.

**How to avoid:**
- **Question the requirement**: The hot path is single-threaded. If the order book is only mutated and read from the same thread (the event loop), it does not need to be lock-free at all. A plain `Vec<PriceLevel>` with sorted insert is correct, simple, and cache-friendly. Lock-free is only needed if a separate thread reads the book (e.g., for monitoring or a REST API snapshot).
- **If truly needed**: Use epoch-based reclamation (`crossbeam-epoch`) or hazard pointers. Do not hand-roll memory reclamation.
- **Single-writer pattern**: If only one thread writes and one reads, an SPSC-friendly design (e.g., double-buffering the book) is far simpler than a general lock-free structure. Writer updates a "back" copy, then atomically swaps a pointer. Reader always sees a consistent snapshot.
- **Extensive testing**: Use `loom` (Rust's concurrency testing tool) to exhaustively explore interleavings. `loom` is specifically designed to find memory-ordering bugs that stress testing cannot.
- **Fallback**: A `parking_lot::RwLock<OrderBook>` with the write lock held only during the ~1us update is perfectly acceptable. At sub-us contention windows, lock overhead is negligible compared to correctness risk.

**Warning signs:**
- Order book occasionally shows negative quantities, zero-price levels, or levels that should have been removed.
- Signals computed from the book produce NaN or extreme values intermittently.
- Bug is not reproducible -- classic sign of a concurrency/ordering issue.

**Phase to address:**
Phase 2 (Order Book). Critical design decision: determine whether lock-free is actually necessary given the single-threaded hot path. If the monitoring/snapshot use case requires concurrent reads, use double-buffering, not a general lock-free structure.

---

### Pitfall 7: Paper Trading Fill Simulation Gives False Confidence

**What goes wrong:**
The fill simulator produces unrealistically optimistic results, leading developers to believe a strategy is profitable when it would lose money live. Specific failure modes:
1. **Ignoring queue position**: Assuming a limit order fills as soon as the price touches your level. In reality, there may be 500 BTC ahead of you in the queue. Market-making profitability is dominated by queue position, not by price prediction.
2. **No market impact**: The simulator does not model that your own order changes the book. Placing a large bid pulls the microprice up, worsening your fill price on the ask side.
3. **Ignoring adverse selection**: Limit orders fill disproportionately when the market moves against you (the "winner's curse"). A fill at your bid likely means the price is falling through it. The simulator should fill limit orders more often when the subsequent price movement is adverse.
4. **Symmetric fills**: Filling both sides of a market-making spread equally. In practice, one side fills more often (the side facing adverse flow), creating inventory that must be liquidated at a loss.
5. **Immediate cancellation**: Assuming cancels are instant. In reality, cancel requests have network latency. During that latency, the order may fill.
6. **Zero slippage on market orders**: Aggressive/market orders in the simulator cross at the BBO. In reality, they may walk the book, especially on thinner perp books.

**Why it happens:**
Building a realistic fill simulator is almost as hard as building the trading engine itself. Developers start with "fill on price cross" to get something working, then never improve it because the strategy "looks profitable."

**How to avoid:**
- **Queue-based model (as specified)**: The project already plans this. Implement it from day one -- do not start with a simpler model "temporarily." Track estimated queue position as `queue_ahead = total_quantity_at_level - your_quantity`. Fill only when `volume_traded_through_level >= queue_ahead + your_quantity`.
- **Adverse selection modeling**: After a fill, check the next N ticks. Track the conditional distribution of price movement given a fill vs. given no fill. If fills consistently precede adverse moves, the model is too optimistic.
- **Book walk for aggressive orders**: When simulating aggressive order fills, walk through book levels consuming liquidity until the order is filled. Report the volume-weighted average price, not the BBO.
- **Cancel latency**: Model a configurable cancel latency (e.g., 50-200ms for Bybit). During this window, the order is still "live" and can fill.
- **No self-impact shortcut**: In paper trading, since your orders are not on the real book, you cannot directly model market impact. But you can discount fill probability by a factor proportional to your order size relative to the level's total size.
- **Validation**: Compare paper trading statistics (fill rate, average fill price, inventory distribution) against known live trading benchmarks from academic literature. If your market-making strategy shows >80% fill rate on limit orders with positive PnL, the simulator is almost certainly too optimistic.

**Warning signs:**
- Paper trading shows consistent profitability across all market regimes (real strategies have losing regimes).
- Fill rate on limit orders exceeds 50% (suspicious for queue-based simulation on liquid markets).
- Sharpe ratio in paper trading is >3 (almost never sustainable live).
- Strategy performance does not degrade when you widen spreads (should worsen fill rate).

**Phase to address:**
Phase 6 (Paper Trading). But the fill simulation design must be considered in Phase 2 (Order Book) since the book structure must support queue position tracking. The book must expose `total_quantity_at_price(price)` and `volume_traded_through_price(price, since_timestamp)`.

---

### Pitfall 8: Bybit WebSocket Reconnection and Sequence Gaps

**What goes wrong:**
1. **Silent disconnection**: The WebSocket connection drops (Bybit sends no close frame -- the TCP connection just goes stale). The engine continues using the last-known book state, which grows increasingly stale. Stale book -> wrong signals -> wrong orders.
2. **Sequence gaps**: Bybit L2 orderbook delta messages may include sequence numbers. If the engine misses messages (network blip, processing too slow), the book state becomes inconsistent. Applying a delta to a stale base produces garbage.
3. **Subscription loss on reconnect**: After reconnecting, the engine must resubscribe to all topics. If resubscription fails silently or partially, some data feeds go dark. The engine trades on incomplete data.
4. **Rate limiting during reconnect storms**: If the engine reconnects aggressively (tight retry loop), Bybit may rate-limit or ban the IP. Now the engine is completely disconnected.
5. **Snapshot/delta ordering**: After subscribing, the engine may receive deltas before the initial snapshot. Applying deltas without a base snapshot corrupts the book.

**Why it happens:**
WebSocket connections over the internet are inherently unreliable. Crypto exchanges have frequent maintenance windows, rate limit changes, and API updates. Bybit specifically is known to occasionally push large batches of delta messages that must be processed quickly. (LOW confidence -- unable to verify current Bybit behavior.)

**How to avoid:**
- **Heartbeat monitoring**: Bybit's WebSocket requires responding to ping frames. Implement a watchdog timer: if no message (data or ping) is received within 2x the expected ping interval (verify current interval in Bybit docs -- training data suggests 20-30 seconds), consider the connection dead and reconnect.
- **Sequence number validation**: Track sequence numbers on every delta message. If `received_seq != expected_seq`, discard the current book, unsubscribe, resubscribe, and wait for a fresh snapshot. Do not attempt to "repair" a gap.
- **Snapshot-first protocol**: After subscribing to orderbook, buffer all deltas until the initial snapshot arrives. Apply only deltas with sequence numbers > snapshot's sequence number.
- **Exponential backoff on reconnect**: Use exponential backoff with jitter (base 1s, max 30s) for reconnection attempts. After 5 failures, enter a "degraded" mode that halts trading but continues attempting to reconnect.
- **Full resubscription on reconnect**: After any reconnection, resubscribe to ALL topics. Do not assume subscriptions persist across connections.
- **Book staleness detection**: The event loop should check book freshness every tick. If the most recent book update is older than a configurable threshold (e.g., 5 seconds), halt trading and wait for fresh data.

**Warning signs:**
- Order book quantities are negative or price levels exist that should not (corrupted state from missed deltas).
- Signals spike or NaN after a network blip.
- Log shows long gaps (>5s) between book updates.
- Reconnection happens but trading does not resume (subscription loss).

**Phase to address:**
Phase 2 (Market Data Feed). The WebSocket client must handle reconnection, sequence validation, and snapshot ordering from its first implementation. These are not "nice to have" -- they are correctness requirements. Build them as part of the initial WebSocket client, not as an afterthought.

---

### Pitfall 9: Latency Measurement That Lies

**What goes wrong:**
The engine reports sub-50us tick-to-order latency, but the measurement is wrong:
1. **Measuring the wrong thing**: Timing from "market data parsed" to "order struct created" instead of from "bytes received on socket" to "bytes written to socket." Missing the parse and serialization steps that dominate real latency.
2. **Excluding tail latency**: Reporting mean or median. The mean might be 30us but p99 is 500us due to allocator jitter, GC-like behavior in the global allocator, or OS scheduler preemption. p99.9 matters more than p50 for HFT.
3. **Warm cache bias**: Benchmarks run in tight loops with hot caches. Real-world latency includes cold cache effects from context switches and non-trading work between ticks.
4. **Clock source issues**: Using `std::time::Instant` which on Windows uses `QueryPerformanceCounter` (good, ~100ns resolution) but on some Linux VMs uses `clock_gettime(CLOCK_MONOTONIC)` which may have poor resolution. Worse, using `SystemTime` which has microsecond granularity and clock drift.
5. **Coordinated omission**: During a latency spike, the benchmark is stalled, so it measures fewer iterations during the slow period, under-counting the impact of the spike on overall latency distribution.

**Why it happens:**
Latency measurement is subtle. Developers want to see good numbers. `Instant::now()` is easy to use but leads to measuring what is convenient, not what matters.

**How to avoid:**
- **Measure end-to-end**: Start timestamp at `recv()` (socket read) or at the WebSocket frame boundary. End timestamp at `send()` (socket write) for paper trading, or at "order bytes written to send buffer" for live. Everything between these points is hot-path latency.
- **Record distributions, not averages**: Use HDR Histogram (the `hdrhistogram` crate) to record latency values. Report p50, p90, p99, p99.9, and max. A single p99.9 spike matters more than 1000 good p50 readings.
- **Avoid coordinated omission**: Use the approach from Gil Tene's work -- record expected timestamps and measure gaps. If a tick takes 500us instead of 100us, the next 4 "expected" ticks are also late.
- **Use `rdtsc` on hot path**: For sub-microsecond timing, `std::time::Instant` overhead (~15-25ns per call) is significant. Use `core::arch::x86_64::_rdtsc()` (unsafe, but one instruction). Calibrate TSC frequency at startup. This is the standard approach in production HFT.
- **Benchmark with realistic patterns**: Criterion benchmarks should include cold-cache scenarios (flush caches between iterations) and realistic data patterns (not just best-case uniform ticks).

**Warning signs:**
- Reported latency is consistently suspiciously low (e.g., 5us tick-to-order with JSON parsing -- probably not measuring parsing).
- Latency does not increase when you add signal computation (probably not measuring it end-to-end).
- Production behavior does not match benchmark numbers.
- p99 is more than 3x p50 (something is causing tail spikes that the benchmark may be hiding).

**Phase to address:**
Phase 1 (Core Infrastructure). The latency measurement harness should be built alongside the event loop. Every subsequent phase validates its latency budget against this harness. If measurement is wrong, every subsequent phase's latency claims are wrong.

---

### Pitfall 10: Avellaneda-Stoikov Model Misapplication in Crypto

**What goes wrong:**
The Avellaneda-Stoikov (A-S) model assumes:
1. Mid-price follows arithmetic Brownian motion with constant volatility (sigma).
2. Order arrival is a Poisson process with exponential fill probability.
3. The market maker's inventory follows a continuous process.
4. There is a terminal time T at which the market maker must liquidate.

In crypto perpetual futures:
- Volatility is highly non-stationary (regime changes within minutes).
- Order arrival is bursty and autocorrelated (not Poisson).
- Perpetual futures have no terminal time T (continuous trading 24/7).
- Funding rate mechanics create periodic inventory pressure unrelated to the model.
- The model does not account for adverse selection (toxic flow detection).

Blindly applying the textbook A-S formula produces quotes that are too tight in volatile regimes (getting run over by momentum) and too wide in quiet regimes (getting no fills).

**Why it happens:**
The A-S model is elegant and well-known. It is the "hello world" of market-making models. Developers implement it faithfully from the paper without adapting it to crypto market microstructure.

**How to avoid:**
- **Dynamic sigma**: Replace constant sigma with EWMA volatility (fast window ~30s, slow window ~5min). Re-compute optimal spread every tick. This is already planned in the project spec.
- **VPIN spread adjustment**: Widen spreads when VPIN is high (toxic flow detected). The project spec includes this. Critical: the VPIN-to-spread mapping must be calibrated empirically, not set arbitrarily.
- **OFI skew**: Shift the mid-price used for quoting by an OFI-proportional amount. When order flow is net buying, shift quotes up (more aggressive asks, more passive bids). The project spec includes this.
- **Rolling T**: Since perpetuals have no terminal time, use a rolling horizon (e.g., T = 5 minutes ahead, continuously reset). The inventory penalty gamma becomes a tunable parameter rather than derived from a fixed T.
- **Regime-gated parameters**: Different A-S parameters (gamma, sigma, k, A) for each detected regime. The project's regime detection (QuietLiquid, Trending, Volatile, Illiquid, Toxic) should map to parameter sets.
- **Kill quoting in Toxic regime**: When the regime detector flags Toxic, the market-making strategy should widen to "stub" quotes (far from mid) or stop quoting entirely. Being market-making in toxic flow is pure loss.

**Warning signs:**
- Market-making PnL is consistently negative in trending markets (getting picked off).
- Inventory accumulates in one direction and does not mean-revert (model not adapting).
- Spreads are tighter than the exchange's fee tier (guaranteed loss per round-trip).
- Fill rate is very high (>60%) -- you are providing free liquidity to informed traders.

**Phase to address:**
Phase 4 (Strategy Implementation). But the signal infrastructure (Phase 3) must provide all the inputs the adapted model needs (EWMA volatility, VPIN, OFI, regime). If signals are not ready, the strategy cannot be properly parameterized.

---

## Technical Debt Patterns

Shortcuts that seem reasonable but create long-term problems.

| Shortcut | Immediate Benefit | Long-term Cost | When Acceptable |
|----------|-------------------|----------------|-----------------|
| Using `f64` for prices | Simple arithmetic, no conversion code | Comparison bugs, accumulation drift, exchange value mismatch | Never on hot path. Only acceptable in display/logging code. |
| `println!` instead of structured logging | Quick debugging output | Blocks hot-path thread on stdout flush, no log levels, no structured fields for analysis | Only during initial skeleton development. Must replace before benchmarking. |
| Simple fill-on-cross simulation | Get paper trading running fast | False confidence in strategy profitability, misleading backtest results | Never. Queue-based from day one (project spec already requires this). |
| `tokio::spawn` for everything | Easy concurrency | Hidden allocation per spawn, task scheduling jitter on hot path, loss of deterministic ordering | Only for I/O tasks (WebSocket, monitoring). Never on the hot path. |
| `HashMap` for order book levels | O(1) lookup by price | Hash computation overhead (~20ns), poor cache locality (pointer chasing), allocation on insert | Never for hot-path book. Acceptable for monitoring/snapshot copies. |
| Skipping `loom` testing for lock-free code | Faster development | Undetected concurrency bugs that only manifest under production load | Never, if using lock-free structures. If using single-threaded book, not applicable. |
| Hardcoded strategy parameters | Quick iteration | Cannot tune without recompilation, no A/B testing, no live parameter adjustment | Only in Phase 3-4 prototyping. Must externalize to TOML config before Phase 6. |

## Integration Gotchas

Common mistakes when connecting to Bybit and other external services.

| Integration | Common Mistake | Correct Approach |
|-------------|----------------|------------------|
| Bybit WebSocket | Sending subscribe before connection is fully authenticated | Wait for auth success response before subscribing to private topics (orderbook is public, but order updates are private) |
| Bybit WebSocket | Not handling the `op: "ping"` / `op: "pong"` protocol correctly | Bybit sends periodic pings; respond with pong within the timeout window or connection is terminated. Verify exact format in current V5 docs. (LOW confidence on exact format) |
| Bybit REST (for snapshots) | Using REST for initial book snapshot without rate limit awareness | Bybit has per-endpoint rate limits. Requesting snapshots on reconnection storms can exhaust limits. Cache the limit, backoff gracefully. |
| Bybit order creation | Not handling `retCode` field in responses | Bybit API returns `retCode: 0` for success and non-zero for errors. Many error codes indicate transient issues (rate limit, server busy) that should be retried. Others (insufficient margin) should not. |
| Bybit WebSocket | Subscribing to too many topics on one connection | Bybit has per-connection topic limits (verify current limit in docs). Split across multiple connections if subscribing to many symbols. For single-symbol, this is unlikely to be an issue. |
| Bybit timestamps | Assuming exchange timestamps are in milliseconds | Bybit V5 API uses millisecond timestamps in some fields and string timestamps in others. Verify each field. Using wrong units produces time calculations off by 1000x. (LOW confidence -- must verify per-field) |
| TLS/network | Not using connection pooling for REST calls | Each REST call creates a new TLS handshake (~50-100ms). Use a persistent HTTP client with connection keep-alive. `reqwest` with default settings does this, but verify. |

## Performance Traps

Patterns that work at small scale but fail as tick rate increases.

| Trap | Symptoms | Prevention | When It Breaks |
|------|----------|------------|----------------|
| Vec-based order book with linear search | Works for 10 levels | Use a sorted array with binary search or a BTreeMap-like structure. For fixed max levels (e.g., 25 bid + 25 ask), a sorted fixed-size array is optimal. | >50 levels or >10k updates/sec |
| Logging every tick synchronously | Unnoticeable at 10 ticks/sec | Use SPSC ring buffer for log events. Logging thread formats/writes asynchronously. | >100 ticks/sec (typical for active perps) |
| Recomputing all signals on every tick | Fine for 3 signals | Each signal should have an `update(new_tick)` method that does O(1) incremental computation, not O(N) recomputation from history. EWMA is naturally O(1). OFI diffs are O(1). | >10 signals or >1k ticks/sec |
| JSON deserialization with serde on hot path | Fast enough for 10 msg/sec | Use `simd-json` or manual parsing with `serde_json::from_slice` on pre-allocated buffers. Avoid `serde_json::from_str` which requires UTF-8 validation. Consider raw byte parsing for known-format messages. | >1k messages/sec with sub-50us budget |
| String-keyed lookups (symbol names) | Invisible overhead at startup | Intern symbol strings at startup. Use integer symbol IDs on the hot path. Map `"BTCUSDT" -> SymbolId(0)` once, then pass `SymbolId` everywhere. | Any hot-path usage (each string comparison is ~10-50ns for typical symbol lengths) |
| Computing `ln()` or `exp()` on hot path | Accurate but slow (~20ns each) | Use fast approximations. `ln` via bit manipulation (Carmack-style), `exp` via Schraudolph's method. Or precompute lookup tables for the limited range needed. | When total signal budget is <10us and you need 5+ transcendentals per tick |
| Cloning data between pipeline stages | Rust's ownership makes this tempting | Pass references or use a single pre-allocated "tick context" struct that all stages borrow. The event loop owns the context; stages take `&TickContext` or `&mut TickContext`. | Any hot-path clone of a struct >64 bytes |

## Security Mistakes

Domain-specific security issues for a crypto trading engine.

| Mistake | Risk | Prevention |
|---------|------|------------|
| Storing API keys in config files checked into git | Key exposure -> unauthorized trading, fund theft | Use environment variables or a separate `.env` file in `.gitignore`. For production, use OS keychain or vault. Never log API keys. |
| Not validating WebSocket message origin | Man-in-the-middle could inject fake market data, causing the engine to trade on false signals | Always use `wss://` (TLS). Verify the server certificate. Pin the certificate if possible. |
| Fat-finger protection missing on order size | A bug produces an order for 1000 BTC instead of 0.001 BTC. Even in paper trading, this masks strategy bugs. | Implement max order size, max position size, and max order value checks in the risk layer. These must be hard limits that cannot be overridden by strategy logic. |
| No API key permission scoping | Using a key with withdrawal permissions for a trading bot | Create Bybit API keys with ONLY trading permissions. No withdrawal, no transfer, no sub-account management. Read-only key for market data if possible. |
| Logging full order/position details to unsecured log files | Logs reveal trading strategy, position, and potentially API keys if accidentally logged | Sanitize logs. Never log API secrets. Log order IDs and status, not full request payloads. |
| No rate limit awareness in order submission | Rapid order submission exceeds exchange limits -> temporary IP ban -> cannot cancel existing orders -> unmanaged exposure | Implement local rate limiting that mirrors exchange limits with safety margin (80% of actual limit). Track per-second and per-minute counters. |

## "Looks Done But Isn't" Checklist

Things that appear complete but are missing critical pieces.

- [ ] **Order book**: Has bid/ask arrays -- but does it handle depth updates that DELETE a level (quantity=0)? Does it handle out-of-order updates? Does it correctly handle price levels that did not previously exist?
- [ ] **EWMA signals**: Produces values -- but does it have warm-up tracking? Does `is_warm()` gate downstream consumers? Does it handle the first tick correctly (divide-by-zero on first volatility calc)?
- [ ] **WebSocket client**: Connects and receives data -- but does it handle reconnection with resubscription? Does it validate sequence numbers? Does it handle partial JSON messages (TCP framing)?
- [ ] **Kill switch**: Sets a boolean flag -- but does it actually prevent new orders from being submitted? Does it cancel existing open orders? Does it verify that cancellation succeeded?
- [ ] **Risk manager**: Checks position limits -- but does it account for pending (submitted but not confirmed) orders? Does it handle the case where two fill messages arrive in rapid succession?
- [ ] **Paper trading fills**: Orders fill at the right price -- but does the fill simulator model queue position? Does it track fills-per-level-per-side to detect adverse selection? Does it model cancel latency?
- [ ] **VPIN computation**: Produces a value -- but does it use volume buckets (correct) or time buckets (incorrect)? Does it handle the bucket boundary correctly when a trade spans two buckets?
- [ ] **OFI stationarization**: Computes diffs -- but does it handle the first diff correctly (no previous tick)? Does it handle exchange disconnection (large time gap between ticks creating a spurious large diff)?
- [ ] **Configuration**: TOML loads and parses -- but are values validated at startup (e.g., alpha in (0,1), position limits > 0, tick size > 0)? Does invalid config fail loudly at startup rather than silently producing wrong behavior?
- [ ] **Latency measurement**: Reports numbers -- but is it measuring from socket read to socket write? Does it report p99.9, not just mean? Is it using HDR histogram?

## Recovery Strategies

When pitfalls occur despite prevention, how to recover.

| Pitfall | Recovery Cost | Recovery Steps |
|---------|---------------|----------------|
| Hot-path allocation discovered | MEDIUM | Profile with allocation-counting allocator to find all sites. Replace with pre-allocated alternatives. Regression-test with zero-allocation assertion. Typically 1-3 days per offending module. |
| Float precision errors in prices | HIGH | Must change price representation from f64 to integer ticks across entire codebase. Every function that touches price must change. 1-2 week refactor depending on codebase size. |
| EWMA cold-start producing bad trades | LOW | Add warm-up counter and `is_warm()` gate. Retroactively add to all EWMA instances. ~1 day fix, but requires re-validating all signal outputs. |
| Kill switch race condition | HIGH | Must redesign order submission pipeline to include synchronous kill-switch gates. May require rethinking async/sync boundary. 3-5 days including testing. |
| Corrupted order book from sequence gaps | MEDIUM | Add sequence validation and full-book rebuild on gap detection. ~2 days to implement, but must test all edge cases (partial gaps, duplicate sequences, sequence resets). |
| Unrealistic fill simulation | HIGH | Retrofitting queue-based simulation into a fill-on-cross simulator requires changing the book interface, fill event model, and position tracking. 1-2 weeks. This is why the project spec mandates queue-based from day one. |
| Bybit reconnection failures | MEDIUM | Add connection state machine (Disconnected -> Connecting -> Authenticating -> Subscribing -> Active). Add watchdog timer. ~2-3 days. |
| Latency measurement was wrong | LOW | Fix measurement points. Re-run all benchmarks. Update latency budget. ~1 day, but may reveal that actual latency exceeds budget, triggering optimization work. |

## Pitfall-to-Phase Mapping

How roadmap phases should address these pitfalls.

| Pitfall | Prevention Phase | Verification |
|---------|------------------|--------------|
| Hot-path allocation | Phase 1: Core Infrastructure | Zero-allocation assertion in every Criterion benchmark. Counting allocator in CI. |
| False sharing | Phase 1: Core Infrastructure, Phase 2: Order Book | `perf stat` cache miss benchmarks. Manual review of struct layouts with `#[repr(C)]`. |
| Float precision | Phase 1: Types/Infrastructure | Unit tests comparing integer-tick arithmetic against f64 arithmetic over 1M operations. Price comparison tests. |
| EWMA initialization bias | Phase 3: Signal Computation | Test signals with known input sequences. Verify first 3N outputs are gated. Compare warm vs. cold outputs. |
| Kill switch race | Phase 5: Risk Management (design in Phase 1) | Integration test: trigger kill switch mid-tick, verify no subsequent orders. Stress test with rapid kill/resume cycles. |
| Lock-free book correctness | Phase 2: Order Book | `loom` testing if lock-free. Property-based testing (apply random updates, verify invariants). Compare against reference `BTreeMap` implementation. |
| Unrealistic fills | Phase 6: Paper Trading | Compare fill statistics against academic benchmarks. Test: widening spread should decrease fill rate. Test: fill-given-adverse-move ratio should be >0.5. |
| WebSocket reconnection | Phase 2: Market Data Feed | Integration test: kill connection mid-stream, verify reconnection and book rebuild. Inject sequence gaps, verify book reset. |
| Latency measurement | Phase 1: Core Infrastructure | Validate measurement by inserting known-duration busy loops. Cross-check Criterion output against manual `rdtsc` timing. |
| A-S model misapplication | Phase 4: Strategies | Test with synthetic data in different regimes. Verify spread widens in Volatile regime. Verify quoting halts in Toxic regime. |
| Bybit API specifics | Phase 2: Market Data Feed | Test against Bybit testnet. Verify ping/pong handling. Verify subscription lifecycle. Document exact API behavior vs. assumptions. |

## Rust-Specific Pitfalls (Additional)

### Dynamic Dispatch on Hot Path (`Box<dyn Trait>`)

**What goes wrong:** Using `Box<dyn Strategy>` or `Box<dyn Signal>` on the hot path introduces vtable indirection (cache miss on the vtable pointer) and prevents inlining. Each virtual call is ~5-10ns overhead, and the compiler cannot optimize across the call boundary.

**How to avoid:** The project spec already mandates enum dispatch. Use `enum Strategy { MarketMaking(MM), Momentum(Mom), Scalping(Scalp) }` with a `match` in the hot loop. The compiler inlines each arm and optimizes each strategy's code independently.

**Phase to address:** Phase 4 (Strategies). Enforce from the trait design phase.

---

### `std::collections::HashMap` on Hot Path

**What goes wrong:** `HashMap` uses SipHash (cryptographic-grade, ~30ns per hash) for DOS resistance. On the hot path, this is pure waste. Additionally, `HashMap` allocates on growth, has poor cache locality (open addressing with random probing), and resizing causes latency spikes.

**How to avoid:** For fixed, small key sets (e.g., mapping symbol strings to IDs), use a perfect hash or a simple array indexed by a pre-assigned integer ID. For order tracking, use a `Vec` with order-ID-as-index if IDs are dense, or `FxHashMap` (from the `rustc-hash` crate) which uses a fast, non-cryptographic hash.

**Phase to address:** Phase 1 (Types). Establish the pattern of integer IDs for all hot-path lookups.

---

### Unbounded Channels as Message Queues

**What goes wrong:** Using `tokio::sync::mpsc::unbounded_channel` or `std::sync::mpsc::channel` between threads. These allocate per message (linked-list based). Under high throughput, this becomes a steady stream of allocations. Also, `mpsc` channels may block on receive if the queue is empty, adding latency jitter.

**How to avoid:** Use fixed-size SPSC ring buffers (the project spec already plans this). Pre-allocate the ring at startup. The producer overwrites old data if the consumer is slow (decide whether overwrite or backpressure is appropriate per channel).

**Phase to address:** Phase 1 (Core Infrastructure). Ring buffer is a foundational data structure.

---

### Windows-Specific: Thread Scheduling and Timer Resolution

**What goes wrong:** The project is developed on Windows 11 (per env context). Windows has a default timer resolution of ~15.6ms. `std::thread::sleep(Duration::from_micros(100))` may sleep for 15ms. The OS scheduler may preempt the hot-path thread for 15ms to run other processes. CPU pinning on Windows requires `SetThreadAffinityMask` which is not exposed by `std`.

**How to avoid:**
- Call `timeBeginPeriod(1)` via `winapi` or `windows` crate at startup to set timer resolution to 1ms. This affects system-wide power consumption but is necessary for sub-ms timing.
- For CPU pinning on Windows, use the `core_affinity` crate or direct `SetThreadAffinityMask` calls via FFI.
- For production deployment, strongly consider running on Linux where `isolcpus`, `nohz_full`, `rcu_nocbs`, and `SCHED_FIFO` provide much tighter latency control than anything available on Windows.
- For development on Windows, accept that latency benchmarks will have higher variance and occasional 15ms+ spikes from OS scheduling. Benchmarks on Windows are indicative but not representative of production Linux performance.

**Phase to address:** Phase 1 (Event Loop). Document the Windows development vs. Linux production latency difference. Set up CI benchmarks on a Linux box if possible.

---

## Sources

- Rust standard library documentation (`std::time`, `std::sync::atomic`, `std::alloc`) -- HIGH confidence
- IEEE 754 floating-point arithmetic specification -- HIGH confidence
- Avellaneda & Stoikov (2008) "High-frequency trading in a limit order book" -- HIGH confidence
- Wang et al. (2021) stationarized OFI -- MEDIUM confidence (from project's academic references)
- Project specification (`PROJECT.md`) -- HIGH confidence
- Rust `crossbeam` documentation (crossbeam-epoch, crossbeam-utils) -- MEDIUM confidence (from training data, not verified against current version)
- Bybit V5 API documentation -- LOW confidence (unable to verify current docs; all Bybit-specific claims should be validated against https://bybit-exchange.github.io/docs/v5/intro)
- Gil Tene's "How NOT to Measure Latency" -- HIGH confidence (well-established methodology)
- Criterion.rs benchmarking practices -- MEDIUM confidence (from training data)
- `loom` concurrency testing tool -- MEDIUM confidence (from training data)
- Windows timer resolution behavior (`timeBeginPeriod`) -- MEDIUM confidence (well-known Windows behavior)

---
*Pitfalls research for: Rust HFT crypto trading engine (Bybit perpetual futures)*
*Researched: 2026-02-15*
