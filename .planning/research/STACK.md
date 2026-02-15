# Stack Research

**Domain:** High-Frequency Trading Engine (Rust, Crypto Perpetual Futures)
**Researched:** 2026-02-15
**Confidence:** MEDIUM (versions based on training data up to early 2025; live crate verification was unavailable -- run `cargo search <crate>` to confirm latest versions before adding to Cargo.toml)

## Methodology Note

WebSearch, WebFetch, and Bash were unavailable during this research session. All version numbers and capabilities are based on training data with a knowledge cutoff of ~May 2025. Confidence levels are adjusted accordingly. Before adding any dependency, verify the current version on crates.io.

---

## Recommended Stack

### Core Runtime & Async (Cold Path Only)

| Technology | Version | Purpose | Why Recommended | Confidence |
|------------|---------|---------|-----------------|------------|
| **tokio** | ~1.43 | Async runtime for WebSocket I/O, cold-path tasks | Industry standard async runtime. Use ONLY for cold-path: WebSocket feed ingestion, config reload, logging flush. Keep off hot path entirely. Multi-threaded runtime on separate cores from hot path. | HIGH |
| **Rust 2024 edition** | edition = "2024" | Language edition | Stabilized in Rust 1.85 (Feb 2025). Brings `gen` blocks, `async` closures, updated prelude. The CONCERNS.md incorrectly flags this as invalid -- it IS valid. | HIGH |

### WebSocket / Exchange Connectivity

| Technology | Version | Purpose | Why Recommended | Confidence |
|------------|---------|---------|-----------------|------------|
| **tokio-tungstenite** | ~0.24 | WebSocket client for Bybit feeds | Mature, well-maintained, native tokio integration. Supports wss:// (TLS via `native-tls` or `rustls` feature). Bybit WebSocket API uses standard WS protocol -- no need for exotic clients. Cold-path component. | MEDIUM |
| **rustls** | ~0.23 | TLS implementation | Pure-Rust TLS, no OpenSSL dependency. Use via `tokio-tungstenite`'s `rustls-tls-webpki-roots` feature flag. Avoids system OpenSSL version headaches on Windows. | MEDIUM |
| **reqwest** | ~0.12 | HTTP client for Bybit REST API | Needed for initial order book snapshot (Bybit L2 snapshots via REST before delta stream), API key auth endpoints. Use `rustls-tls` feature. Cold-path only. | MEDIUM |

**Gotcha:** Do NOT use `fastwebsockets` despite the name. It is a lower-level library from Deno meant for proxies/servers, not convenient for client usage. `tokio-tungstenite` is the right choice for a WS client connecting to exchange feeds.

### Lock-Free Data Structures & Concurrency

| Technology | Version | Purpose | Why Recommended | Confidence |
|------------|---------|---------|-----------------|------------|
| **crossbeam** | ~0.8 | Lock-free channels, epoch-based GC, utilities | The de-facto standard for lock-free concurrency in Rust. Use `crossbeam-channel` for MPSC between cold path (WS feed thread) and hot path. Use `crossbeam-utils` for `CachePadded` to prevent false sharing. Do NOT use `crossbeam-queue` on the hot path (it has CAS loops). | HIGH |
| **crossbeam-channel** | ~0.5 | Bounded MPSC channel | Fastest bounded channel in the Rust ecosystem. Use for cold-to-hot-path message passing (raw WS frames -> event loop). Bounded with power-of-2 capacity (e.g., 4096) to minimize allocation. | HIGH |

**What NOT to use for hot-path concurrency:**
- `std::sync::mpsc` -- slower than crossbeam, unbounded by default (heap allocation risk)
- `flume` -- good general-purpose but crossbeam-channel benchmarks faster for bounded SPSC/MPSC patterns
- `dashmap` -- concurrent HashMap with per-shard locks. NOT appropriate for hot-path order book. Hot path is single-threaded; use a plain `HashMap` or custom array-based structure. DashMap is only useful if multiple threads need concurrent map access, which our architecture explicitly avoids.

### SPSC Ring Buffers & Circular Buffers

| Technology | Version | Purpose | Why Recommended | Confidence |
|------------|---------|---------|-----------------|------------|
| **ringbuf** | ~0.4 | Lock-free SPSC ring buffer | True lock-free SPSC with `no_std` support. Use for the WS-reader-thread -> hot-path-thread data channel. Zero-copy capable via `Consumer::as_slices()`. Heap-backed variant (`HeapRb`) for dynamic sizing, stack-backed (`StaticRb`) for known-size buffers. | MEDIUM |
| **Custom circular buffer** | N/A | Rolling window for signal computation (EWMA history, trade buffers) | Build a simple `CircularBuffer<T, const N: usize>` with a fixed-size array and head pointer. Simpler, zero-allocation, and more cache-friendly than any generic crate. For EWMA/OFI/VPIN rolling windows you need array-backed O(1) push with oldest-eviction, not a general-purpose ring buffer. | HIGH |

**Gotcha with `ringbuf`:** The API changed significantly between 0.3 and 0.4. Version 0.4 renamed types (`Producer`/`Consumer` -> `Prod`/`Cons` in some contexts). Pin to a specific minor version and check the docs.

**Alternative considered:** `rtrb` (real-time ring buffer) -- simpler API, specifically designed for audio/real-time use. Worth evaluating if `ringbuf` 0.4's API feels over-engineered. `rtrb` ~0.3 is lock-free SPSC, cache-line padded, and battle-tested in audio. Slightly less feature-rich but cleaner for simple byte/struct passing.

### Order Book

| Technology | Version | Purpose | Why Recommended | Confidence |
|------------|---------|---------|-----------------|------------|
| **Custom implementation** | N/A | L2 order book with sub-microsecond updates | No crate matches HFT requirements. Build a custom order book using sorted price-level arrays (not BTreeMap). Use a fixed-size `Vec` with binary search for price levels, or a direct-indexed array if price tick granularity allows. Bybit USDT perpetuals have known tick sizes -- exploit this for array indexing. | HIGH |

**Why not existing crates:**
- `orderbook-rs`, `order-book` -- too simplistic, not optimized for L2 delta application or sub-us updates
- `BTreeMap<Price, Quantity>` -- heap allocations on insert, poor cache locality, ~200-500ns per operation vs ~20-50ns for array-based
- `HashMap<Price, Quantity>` -- better than BTreeMap but still has hash overhead and poor iteration order (need sorted levels for BBO)

**Recommended order book design:**
- Separate bid/ask sides, each a `Vec<PriceLevel>` sorted by price
- `PriceLevel = { price: i64, quantity: i64, count: u16 }` (fixed-point integers, not floats)
- Apply Bybit L2 deltas with binary search + in-place mutation
- Pre-allocate capacity (200 levels per side is generous for crypto)
- Track BBO (best bid/offer) as cached fields updated on every mutation

### Serialization & Parsing

| Technology | Version | Purpose | Why Recommended | Confidence |
|------------|---------|---------|-----------------|------------|
| **serde** | ~1.0 | Serialization framework | Needed for config deserialization (TOML), cold-path JSON parsing of REST responses. Do NOT use on hot path -- derive macros generate code with potential allocations. | HIGH |
| **serde_json** | ~1.0 | JSON parsing (cold path) | For Bybit REST API responses and initial snapshot parsing. Cold-path only. | HIGH |
| **simd-json** | ~0.14 | SIMD-accelerated JSON parsing (hot path) | Bybit WebSocket sends JSON (not binary). For hot-path parsing of WS messages (book deltas, trades), `simd-json` is 2-5x faster than `serde_json` using SIMD instructions. Requires mutable input buffer. Parse into borrowed types to avoid allocation. | MEDIUM |
| **toml** | ~0.8 | TOML config parsing | For strategy parameter configuration files. Cold-path, startup only. | HIGH |

**Hot-path parsing strategy:** Bybit sends JSON over WebSocket. The fastest approach:
1. Receive raw bytes from WS into a reusable buffer
2. Use `simd-json` to parse in-place (it mutates the input buffer, which is fine since we own it)
3. Extract only the fields needed (price, qty, side) using `simd-json`'s tape/borrowed API
4. Convert to fixed-point integers immediately
5. Total target: <5us per message

**Alternative to `simd-json`:** Hand-written zero-copy parser using `nom` or even manual byte scanning. For a known, stable JSON schema (Bybit's L2 delta format doesn't change often), a hand-rolled parser can be faster than any generic JSON parser. But `simd-json` is fast enough for crypto latencies and far more maintainable.

**What about `nom`?** Originally in the planned deps. `nom` is excellent for binary protocols but overkill for JSON. If Bybit ever offers a binary feed, `nom` would be the right tool. For JSON, use `simd-json`. Remove `nom` from the dependency list unless you plan custom binary protocol parsing.

### Fast Math & Fixed-Point Arithmetic

| Technology | Version | Purpose | Why Recommended | Confidence |
|------------|---------|---------|-----------------|------------|
| **Custom fixed-point** | N/A | Price/quantity representation | Use `i64` with implicit decimal scaling (e.g., price * 10^8). Avoids all floating-point comparison issues, NaN, and precision loss. Bybit prices have known decimal precision -- exploit this. | HIGH |
| **Custom EWMA** | N/A | Exponential weighted moving average | Trivially implementable: `ewma = alpha * value + (1 - alpha) * ewma`. One multiply, one multiply-add. No crate needed. Use `f64` for signal values (not prices). | HIGH |
| **libm** | ~0.2 | Math functions (`ln`, `exp`, `sqrt`) | Pure-Rust math library for `no_std` environments. Use for log-price calculations, volatility (sqrt), A-S spread formula. Avoids linking to system libm. Only needed if you want `no_std`; otherwise `f64::ln()` etc. from std work fine. | LOW |

**What NOT to use:**
- `rust_decimal` -- arbitrary-precision decimal. Way too slow for HFT (10-50x slower than i64 fixed-point). Only appropriate for accounting/reconciliation, not hot-path computation.
- `num-traits`, `num` -- generic numeric abstractions. Adds complexity without performance benefit when you know your types are `i64` and `f64`.

**Fast math gotcha:** For the Avellaneda-Stoikov reservation price formula `r = s - q * gamma * sigma^2 * T`, you need `exp()` and `ln()`. These are ~20-50ns on modern CPUs. If this becomes a bottleneck, use polynomial approximations (4th-order Chebyshev for `exp` is accurate to ~1e-7 and ~5ns). But profile first -- at crypto latencies, stdlib `f64::exp()` is almost certainly fast enough.

### CPU Affinity & Thread Pinning

| Technology | Version | Purpose | Why Recommended | Confidence |
|------------|---------|---------|-----------------|------------|
| **core_affinity** | ~0.8 | Pin threads to CPU cores | Simple API: `core_affinity::set_for_current(CoreId { id: N })`. Pin hot-path thread to an isolated core. Pin tokio runtime threads to different cores. | MEDIUM |

**Gotcha:** `core_affinity` is minimally maintained (last release ~2023). The API is simple and stable, and CPU affinity is a straightforward OS API wrapper, so low maintenance risk. However, verify it works correctly on your target platform.

**Alternative:** Use raw `libc::sched_setaffinity` on Linux or `SetThreadAffinityMask` on Windows via `winapi`/`windows` crate. More control, no extra dependency. Since you're on Windows for development but likely Linux for production, you may want a thin wrapper that handles both.

**Critical platform note:** The project is developed on Windows 11 but HFT engines typically deploy on Linux. CPU isolation (`isolcpus` kernel parameter, `taskset`) is Linux-specific. On Windows, `SetThreadAffinityMask` works but you cannot truly isolate cores from the OS scheduler. Plan for Linux deployment even if developing on Windows.

### Benchmarking & Profiling

| Technology | Version | Purpose | Why Recommended | Confidence |
|------------|---------|---------|-----------------|------------|
| **criterion** | ~0.5 | Statistical benchmarking | Gold standard for Rust microbenchmarks. Statistical analysis, regression detection, HTML reports. Use for signal computation, book update, and full-pipeline benchmarks. | HIGH |
| **hdrhistogram** | ~7.5 | Latency histograms | Records latency distributions with configurable precision. Essential for measuring p50/p99/p999 latencies in the live system. Use for tick-to-order latency tracking. | MEDIUM |
| **divan** | ~0.1 | Alternative benchmarking | Newer, simpler API than criterion. Attribute-based (`#[divan::bench]`). Faster iteration during development. Consider as criterion alternative if you prefer less boilerplate. | LOW |

**Gotcha with criterion:** Version 0.5 moved to `criterion2` or the `codspeed/criterion2-rs` fork after the original maintainer archived the repo. Verify which fork is active and maintained. The `criterion` on crates.io may be the original (archived ~2024) or the community fork. This needs live verification.

**Alternative: `divan`** -- a newer benchmarking framework with attribute macros. Simpler to write benchmarks but less mature than criterion. Use criterion for official benchmarks, but divan is acceptable for quick developer benchmarks during iteration.

### Observability & Logging

| Technology | Version | Purpose | Why Recommended | Confidence |
|------------|---------|---------|-----------------|------------|
| **tracing** | ~0.1 | Structured logging and instrumentation | Async-aware, structured, span-based. Use for cold-path logging. On hot path, use a lock-free approach: write events to a SPSC ring buffer, drain on a separate logging thread. Do NOT call `tracing::info!()` etc. on the hot path -- the subscriber dispatch has non-trivial overhead (~100-500ns). | HIGH |
| **tracing-subscriber** | ~0.3 | Log output formatting and filtering | Layer-based subscriber for console output, JSON formatting, file output. Cold-path configuration. | HIGH |
| **tracing-appender** | ~0.2 | Non-blocking file appender | Async file writing for trade logs, signal logs. Use `tracing_appender::non_blocking` to avoid blocking the logging thread on I/O. | HIGH |

**Hot-path observability pattern:**
```rust
// On hot path: write to pre-allocated metrics struct, NOT tracing
struct HotPathMetrics {
    tick_to_signal_ns: u64,
    signal_to_order_ns: u64,
    book_update_ns: u64,
    // ... recorded via rdtsc or Instant::now()
}
// Periodically (every N ticks), copy metrics to cold path via SPSC channel
// Cold path logs them via tracing
```

### Configuration

| Technology | Version | Purpose | Why Recommended | Confidence |
|------------|---------|---------|-----------------|------------|
| **toml** | ~0.8 | TOML config file parsing | With `serde` derive for typed config structs. Human-readable, good for strategy parameters. | HIGH |
| **serde** | ~1.0 | Deserialization framework | Powers TOML and JSON deserialization. | HIGH |

### Error Handling

| Technology | Version | Purpose | Why Recommended | Confidence |
|------------|---------|---------|-----------------|------------|
| **thiserror** | ~2.0 | Error type derivation | Derive `Error` trait implementations. Use for library-style error enums. Version 2.0 was released in late 2024 with breaking changes from 1.x (no longer requires `#[error(...)]` on every variant). | MEDIUM |
| **anyhow** | ~1.0 | Ergonomic error handling | Use in `main()` and cold-path application code. NOT on hot path (allocates on error creation). | HIGH |

### Supporting Libraries

| Library | Version | Purpose | When to Use | Confidence |
|---------|---------|---------|-------------|------------|
| **crossbeam-utils** | ~0.8 | `CachePadded<T>`, scoped threads | Wrap hot-path shared atomics in `CachePadded` to prevent false sharing. Included via `crossbeam` umbrella crate. | HIGH |
| **parking_lot** | ~0.12 | Faster Mutex/RwLock | For cold-path locks (config reload, state snapshots). 2-3x faster than std Mutex. NOT on hot path (hot path is single-threaded, no locks). | MEDIUM |
| **bytes** | ~1.0 | Efficient byte buffer | Used by tokio and tungstenite internally. May be useful for WS message buffer management. | MEDIUM |
| **chrono** | ~0.4 | Date/time for logging | Cold-path timestamps for logs and trade records. On hot path, use raw `std::time::Instant` or TSC for timing. | MEDIUM |
| **uuid** | ~1.0 | Order ID generation | Use `uuid::Uuid::new_v4()` for unique order identifiers. Cold-path (generate before sending to exchange). On hot path, use simple incrementing `u64` counter for internal order IDs. | LOW |
| **hmac** + **sha2** | ~0.12 / ~0.10 | HMAC-SHA256 for Bybit API auth | Bybit REST API requires HMAC-SHA256 signatures. Cold-path, used for authenticated endpoints (order placement in future live trading). | MEDIUM |

---

## What NOT to Use

| Avoid | Why | Use Instead |
|-------|-----|-------------|
| **dashmap** | Concurrent HashMap with sharded locks. Hot path is single-threaded -- no concurrent access needed. Adds unnecessary overhead vs plain `HashMap`. | `HashMap` or custom array-indexed structure for order book |
| **nom** | Parser combinator for binary protocols. Bybit uses JSON over WebSocket, not binary. Overkill and slower than `simd-json` for JSON. | `simd-json` for hot-path JSON parsing |
| **rust_decimal** | Arbitrary-precision decimal arithmetic. 10-50x slower than i64 fixed-point. | `i64` with implicit scaling factor |
| **fastwebsockets** | Low-level WS library from Deno project. Designed for proxies/servers, awkward for client usage. Missing auto-reconnect, TLS convenience. | `tokio-tungstenite` for WS client |
| **async-tungstenite** | Async-runtime-agnostic WS. Adds abstraction layer with no benefit since we're committed to tokio. | `tokio-tungstenite` (tokio-native) |
| **flume** | Good channel library but crossbeam-channel is faster for bounded channels in benchmarks. | `crossbeam-channel` |
| **std::sync::mpsc** | Slower than crossbeam, unbounded variant risks OOM. | `crossbeam-channel` (bounded) |
| **tokio on hot path** | Async runtime adds overhead (waker registration, task scheduling ~50-200ns per `.await`). Hot path must be synchronous. | Synchronous single-threaded event loop for hot path; tokio only for I/O threads |
| **`dyn Trait` on hot path** | Dynamic dispatch adds vtable indirection (~2-5ns) and prevents inlining. With only 3 known strategies, enum dispatch is free. | Enum dispatch with match arms |
| **`Box<dyn Error>`** | Heap allocation on error path. In HFT, even error paths should be fast. | `thiserror` enums (stack-allocated) |

---

## Alternatives Considered

| Category | Recommended | Alternative | When to Use Alternative |
|----------|-------------|-------------|-------------------------|
| Async runtime | tokio | async-std | Never for this project. tokio has larger ecosystem, better WS library support |
| WS client | tokio-tungstenite | fastwebsockets | Only if you need raw frame-level control for a custom binary protocol |
| SPSC ring buffer | ringbuf | rtrb | If ringbuf 0.4 API is too complex. rtrb has simpler API, designed for real-time audio (similar constraints to HFT) |
| JSON parsing (hot path) | simd-json | serde_json | Only if simd-json's mutable-buffer requirement is problematic. serde_json is 2-5x slower but simpler API |
| JSON parsing (hot path) | simd-json | Custom hand-rolled | If profiling shows JSON parsing is the bottleneck (>5us). Hand-roll parser for the 2-3 specific Bybit message types on the hot path |
| Benchmarking | criterion | divan | If criterion is archived/unmaintained. divan has nicer API but less statistical rigor |
| Error handling | thiserror | snafu | If you prefer context-based error handling. snafu is more verbose but adds context at error sites |
| CPU affinity | core_affinity | Raw libc/winapi | If core_affinity doesn't support your platform or you need finer control (e.g., NUMA node awareness) |
| Config | toml | figment | If you need layered config (file + env + CLI). figment supports multiple sources. Overkill for single TOML file. |

---

## Stack Patterns by Architecture Layer

### Hot Path Stack (Latency-Critical)
- **Language features:** `#[inline(always)]`, const generics, enum dispatch, zero-copy slices
- **Data structures:** Custom order book (array-based), `CircularBuffer<T, N>` (custom), fixed-point `i64`
- **Math:** stdlib `f64` ops, custom EWMA, polynomial approximations if profiling demands
- **Timing:** `std::time::Instant` (or `rdtsc` intrinsic on x86 for sub-ns precision)
- **Communication:** Read end of SPSC ring buffer (from cold path)
- **Allocation:** ZERO. Pre-allocate everything at startup. Use object pools for variable-size structures.

### Cold Path Stack (I/O, Logging, Config)
- **Runtime:** tokio (multi-threaded, pinned to non-hot-path cores)
- **WebSocket:** tokio-tungstenite + rustls
- **HTTP:** reqwest (for REST API calls)
- **Parsing:** serde_json (REST), simd-json (WS feed -- bridge to hot path)
- **Logging:** tracing + tracing-subscriber + tracing-appender
- **Config:** toml + serde
- **Auth:** hmac + sha2

### Bridge (Cold -> Hot)
- **Channel:** crossbeam-channel (bounded MPSC) OR ringbuf SPSC
- **Pattern:** Cold path thread reads WS, parses JSON, converts to internal event struct, pushes to ring buffer. Hot path thread polls ring buffer, processes event.

---

## Cargo.toml Skeleton

```toml
[package]
name = "hft_v2"
version = "0.1.0"
edition = "2024"

[dependencies]
# -- Cold path: async runtime & networking --
tokio = { version = "1", features = ["rt-multi-thread", "net", "time", "sync", "macros"] }
tokio-tungstenite = { version = "0.24", features = ["rustls-tls-webpki-roots"] }
reqwest = { version = "0.12", default-features = false, features = ["rustls-tls", "json"] }

# -- Concurrency & data structures --
crossbeam = "0.8"
crossbeam-channel = "0.5"
ringbuf = "0.4"

# -- Serialization & parsing --
serde = { version = "1", features = ["derive"] }
serde_json = "1"
simd-json = "0.14"
toml = "0.8"

# -- Observability --
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter", "json"] }
tracing-appender = "0.2"

# -- Error handling --
thiserror = "2"
anyhow = "1"

# -- CPU affinity --
core_affinity = "0.8"

# -- Metrics --
hdrhistogram = "7"

# -- Crypto auth --
hmac = "0.12"
sha2 = "0.10"

# -- Time --
chrono = { version = "0.4", default-features = false, features = ["clock"] }

# -- Concurrency utilities --
parking_lot = "0.12"

[dev-dependencies]
criterion = { version = "0.5", features = ["html_reports"] }

[[bench]]
name = "hot_path"
harness = false

[profile.release]
opt-level = 3
lto = "fat"
codegen-units = 1
panic = "abort"
strip = true

[profile.release.build-override]
opt-level = 3

[profile.bench]
opt-level = 3
lto = "thin"
```

**NOTE:** All version numbers above are based on training data (cutoff ~May 2025). Before adding to the real Cargo.toml, run `cargo search <crate_name>` to verify the latest version. Use `cargo add <crate>` which will automatically fetch the latest compatible version.

---

## Version Compatibility Notes

| Package | Compatible With | Notes |
|---------|-----------------|-------|
| tokio-tungstenite 0.24 | tokio 1.x | Ensure matching tokio major version |
| reqwest 0.12 | tokio 1.x | Uses tokio internally |
| simd-json 0.14 | serde 1.x | Implements serde Deserialize; requires `serde_impl` feature for serde integration |
| crossbeam 0.8 | Includes crossbeam-channel 0.5, crossbeam-utils 0.8 | Can use umbrella crate or individual sub-crates |
| criterion 0.5 | N/A | Check if this is the original (archived) or the community fork. If archived, use `criterion2` or `divan` |
| thiserror 2.0 | Rust 1.80+ | Breaking change from 1.x: different derive macro behavior |
| tracing 0.1 | tracing-subscriber 0.3 | These versions are paired; 0.1 is the stable tracing API despite the 0.x version |
| hmac 0.12 | sha2 0.10 | Both from RustCrypto project, versions must be from compatible release train |

---

## Platform-Specific Considerations

### Development (Windows 11)
- `core_affinity` works via `SetThreadAffinityMask` but cannot truly isolate cores
- `simd-json` requires SSE4.2 or AVX2 -- available on all modern x86_64 CPUs
- Build with `target-cpu=native` to enable SIMD: `RUSTFLAGS="-C target-cpu=native" cargo build --release`
- Windows Defender real-time scanning can add latency jitter -- exclude the build and runtime directories

### Production (Linux, recommended)
- Use `isolcpus` kernel parameter to reserve cores for hot path
- Use `taskset` or `core_affinity` to pin threads
- Disable hyperthreading on hot-path cores for consistent latency
- Use `SCHED_FIFO` real-time scheduling for hot-path thread
- Consider `mlockall()` to prevent page faults (via `libc` crate)
- Disable NUMA balancing if running on multi-socket systems

---

## Key Decisions & Rationale

### 1. simd-json over serde_json for Hot Path
Bybit sends JSON over WebSocket (no binary option for public feeds). JSON parsing is likely the single largest hot-path cost. `simd-json` uses SIMD instructions (SSE4.2/AVX2) to parse JSON 2-5x faster than `serde_json`. The tradeoff is it requires a mutable input buffer and has a slightly more complex API. Worth it for the latency reduction.

### 2. Custom Order Book over Any Crate
No existing Rust order book crate meets HFT requirements. The order book is the most performance-critical data structure -- it's updated on every tick and read by every signal computation. A custom implementation using sorted arrays with binary search, fixed-point prices, and pre-allocated memory is essential. This is a build-not-buy decision driven by performance requirements.

### 3. ringbuf over crossbeam-channel for Hot Path SPSC
For the specific cold-path-to-hot-path bridge, a SPSC ring buffer is faster than an MPSC channel because: (a) single producer/single consumer allows simpler atomics, (b) ring buffer has bounded memory with no allocation, (c) the hot path can do a non-blocking try_pop. `crossbeam-channel` is still useful for other communication (e.g., hot path -> logging thread), but the primary data feed should use SPSC.

### 4. Drop nom from Planned Dependencies
The project context listed `nom` as a planned dependency. Remove it. `nom` is a parser combinator library designed for binary protocols and custom formats. Bybit uses JSON -- use `simd-json` instead. If a binary feed becomes available in the future, reconsider `nom` at that point.

### 5. Drop dashmap from Planned Dependencies
The project context listed `dashmap` as a planned dependency. Remove it. The hot path is single-threaded by design -- concurrent data structures add overhead without benefit. Use plain `HashMap` for any lookup tables on the hot path, and `parking_lot::RwLock<HashMap<>>` for any cold-path shared state.

---

## Verification Checklist (Run Before Adding Dependencies)

```bash
# Verify latest versions (run these before creating Cargo.toml)
cargo search tokio --limit 1
cargo search tokio-tungstenite --limit 1
cargo search crossbeam --limit 1
cargo search ringbuf --limit 1
cargo search simd-json --limit 1
cargo search criterion --limit 1
cargo search core_affinity --limit 1
cargo search thiserror --limit 1
cargo search hdrhistogram --limit 1
cargo search tracing --limit 1

# Verify simd-json works with your CPU
# (requires SSE4.2 minimum; AVX2 preferred)
rustc --print cfg | grep target_feature

# Verify Rust edition 2024 support
rustc --edition 2024 --print edition
```

---

## Sources

- Training data knowledge (Rust ecosystem up to ~May 2025) -- MEDIUM confidence on versions
- Project context from `.planning/PROJECT.md` -- HIGH confidence on requirements
- Existing `Cargo.toml` confirming Rust 2024 edition and clean slate -- HIGH confidence
- General Rust HFT architecture patterns (Bilokon & Gunduz 2023, referenced in PROJECT.md) -- HIGH confidence on patterns

**Confidence summary:**
- HIGH: Architecture patterns, "what not to use" decisions, custom component recommendations
- MEDIUM: Specific crate version numbers (need live verification via `cargo search`)
- LOW: `core_affinity` maintenance status, `criterion` fork situation, `divan` maturity

---
*Stack research for: HFT Engine v2 (Rust, Bybit Perpetual Futures)*
*Researched: 2026-02-15*
