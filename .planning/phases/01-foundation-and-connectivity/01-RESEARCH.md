# Phase 1: Foundation and Connectivity - Research

**Researched:** 2026-02-15
**Domain:** Rust core types, TOML configuration, structured logging, Bybit V5 WebSocket connectivity
**Confidence:** HIGH (all critical claims verified against official docs, Context7, and crates.io)

## Summary

Phase 1 builds three independent pillars: (1) core types with integer-tick price representation, (2) TOML configuration with secrets management and structured logging, and (3) a Bybit WebSocket client with automatic reconnection and clock synchronization. Every subsequent phase depends on these foundations.

The Bybit V5 WebSocket API for linear perpetual futures is well-documented and stable. The key insight is that **Demo Trading uses mainnet public market data streams** (`wss://stream.bybit.com/v5/public/linear`) -- there is no separate demo WebSocket for public data. The demo-specific endpoint (`wss://stream-demo.bybit.com`) is only for private streams (order updates, position changes). This simplifies Phase 1 significantly: we connect to the production public WebSocket for orderbook data, and only need demo credentials later (Phase 2+) for order submission via REST.

The Rust ecosystem for this phase is mature and well-proven. `tokio-tungstenite` 0.28.0 with `rustls-tls-webpki-roots` handles TLS WebSocket connections. `tracing` 0.1.44 with `tracing-subscriber` 0.3.22 provides structured logging. `toml` 1.0.1 with `serde` handles configuration. All versions verified on crates.io as of 2026-02-15.

**Primary recommendation:** Start with core types (Plan 01-01), then configuration+logging (Plan 01-02), then WebSocket client (Plan 01-03). Each plan is independently compilable and testable.

## Standard Stack

### Core (Phase 1 Dependencies)

| Library | Version | Purpose | Why Standard | Confidence |
|---------|---------|---------|--------------|------------|
| tokio | 1.49.0 | Async runtime for WebSocket I/O | Industry standard; powers tokio-tungstenite | HIGH |
| tokio-tungstenite | 0.28.0 | WebSocket client for Bybit feeds | Mature, native tokio integration, TLS via rustls | HIGH |
| serde | 1.0.228 | Serialization/deserialization framework | Universal Rust standard | HIGH |
| serde_json | 1.0.149 | JSON parsing for WebSocket messages | Standard JSON crate, used with serde derive | HIGH |
| toml | 1.0.1 | TOML config file parsing | Stable, serde-compatible, just reached 1.0 | HIGH |
| tracing | 0.1.44 | Structured logging framework | Async-aware, span-based, zero-cost when disabled | HIGH |
| tracing-subscriber | 0.3.22 | Log output formatting and filtering | Paired with tracing 0.1, layer-based composition | HIGH |
| tracing-appender | 0.2.4 | Non-blocking file appender | Async file writing for trade logs | HIGH |
| thiserror | 2.0.18 | Error type derivation | Current stable, derive Error trait | HIGH |
| anyhow | 1.0.101 | Ergonomic error handling for application code | For main() and cold-path error handling | HIGH |
| dotenvy | 0.15.7 | Load .env files for secrets | Well-maintained fork of dotenv | HIGH |
| reqwest | 0.13.2 | HTTP client for Bybit REST endpoints | Needed for server time sync; now uses rustls by default | HIGH |

### Supporting

| Library | Version | Purpose | When to Use | Confidence |
|---------|---------|---------|-------------|------------|
| hmac | 0.12.1 | HMAC-SHA256 for API authentication | Signing REST requests for authenticated endpoints | HIGH |
| sha2 | 0.10.8 | SHA-256 hash implementation | Paired with hmac for Bybit API auth | HIGH |
| chrono | 0.4.x | Date/time for log formatting | Cold-path timestamps for logs | MEDIUM |

**Note on hmac/sha2:** The latest published versions are 0.13.0-rc.5 and 0.11.0-rc.5 respectively (release candidates). Use the stable 0.12.1/0.10.8 versions for Phase 1. These are sufficient for HMAC-SHA256 signing. Upgrade to 0.13/0.11 after they reach stable.

**Note on reqwest:** Version 0.13.2 is a major version bump from the 0.12.x series. It now uses `rustls` as default TLS (no more `native-tls` default). Feature flags changed: use `json` for JSON support, `rustls` (now default) for TLS. No need for explicit `rustls-tls` feature anymore.

### Alternatives Considered

| Instead of | Could Use | Tradeoff |
|------------|-----------|----------|
| tokio-tungstenite | fastwebsockets | Lower-level, designed for servers/proxies, not convenient for client reconnection patterns |
| toml 1.0.1 | config (crate) | config supports layered configs (file + env + CLI). Overkill for single TOML file. |
| dotenvy | std::env only | dotenvy loads .env files automatically; without it, must export vars manually in every shell |
| tracing | log + env_logger | log lacks span-based context, async awareness, and zero-cost-when-disabled on hot path |
| reqwest | ureq | ureq is synchronous/blocking -- simpler but incompatible with tokio async context |

### Installation

```toml
[dependencies]
# Async runtime
tokio = { version = "1.49", features = ["rt-multi-thread", "net", "time", "sync", "macros", "signal"] }

# WebSocket
tokio-tungstenite = { version = "0.28", features = ["rustls-tls-webpki-roots"] }

# HTTP client (for REST: server time, future order submission)
reqwest = { version = "0.13", default-features = false, features = ["rustls", "json"] }

# Serialization
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
toml = "1.0"

# Observability
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter", "json"] }
tracing-appender = "0.2"

# Error handling
thiserror = "2.0"
anyhow = "1.0"

# Secrets
dotenvy = "0.15"

# Crypto auth (for REST API signing)
hmac = "0.12"
sha2 = "0.10"

[profile.release]
opt-level = 3
lto = "fat"
codegen-units = 1
panic = "abort"
strip = true
```

## Architecture Patterns

### Recommended Project Structure (Phase 1 Scope)

```
src/
├── main.rs                    # Entry point: load config, init logging, spawn WS, run
├── lib.rs                     # Re-exports for tests
│
├── core/                      # Foundation types (Plan 01-01)
│   ├── mod.rs
│   ├── types.rs               # Price, Quantity, OrderId, Side, Timestamp newtypes
│   └── tick.rs                # Tick size config, Price<->f64 conversion utilities
│
├── config/                    # Configuration (Plan 01-02)
│   ├── mod.rs
│   ├── settings.rs            # Top-level Config struct with all sections
│   ├── exchange.rs            # Exchange-specific config (endpoints, symbols)
│   ├── credentials.rs         # API key/secret loading from env vars
│   └── validation.rs          # Startup validation with clear error messages
│
├── logging/                   # Structured logging (Plan 01-02)
│   ├── mod.rs
│   └── setup.rs               # tracing subscriber initialization
│
└── feed/                      # Market data feed (Plan 01-03)
    ├── mod.rs
    ├── client.rs              # Bybit WebSocket client with reconnection
    ├── messages.rs            # Bybit V5 message types (serde Deserialize)
    ├── heartbeat.rs           # Ping/pong management
    └── clock.rs               # Exchange clock synchronization
```

### Pattern 1: Newtype Pattern for Core Types

**What:** Wrap primitive types (i64, u64) in newtype structs with explicit conversion methods. Prevents mixing Price with Quantity, ensures integer-tick arithmetic everywhere on the hot path.

**When to use:** Always for Price, Quantity, OrderId. These types flow through every component.

**Example:**
```rust
/// Price in integer ticks. 1 tick = tick_size (e.g., 0.01 USDT for BTCUSDT).
/// All arithmetic operates on ticks. Convert to/from f64 only at I/O boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Price(i64);

impl Price {
    pub const ZERO: Price = Price(0);

    /// Create from raw tick count
    #[inline(always)]
    pub const fn from_ticks(ticks: i64) -> Self {
        Price(ticks)
    }

    /// Convert a float price to ticks given a tick size
    /// Example: from_f64(67234.50, 0.01) => Price(6723450)
    pub fn from_f64(price: f64, tick_size: f64) -> Self {
        Price((price / tick_size).round() as i64)
    }

    /// Convert back to f64 for display/serialization
    pub fn to_f64(self, tick_size: f64) -> f64 {
        self.0 as f64 * tick_size
    }

    /// Raw tick value
    #[inline(always)]
    pub const fn as_ticks(self) -> i64 {
        self.0
    }
}

// Arithmetic on ticks (not on prices directly)
impl std::ops::Sub for Price {
    type Output = i64; // Difference of two prices is a tick count, not a Price
    fn sub(self, rhs: Self) -> i64 {
        self.0 - rhs.0
    }
}
```

### Pattern 2: Configuration with Validation-on-Load

**What:** Deserialize TOML into typed structs, then run validation that produces clear error messages before any component starts.

**When to use:** At startup. Fail fast with actionable errors.

**Example:**
```rust
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Config {
    pub exchange: ExchangeConfig,
    pub logging: LoggingConfig,
    pub symbols: Vec<SymbolConfig>,
}

#[derive(Debug, Deserialize)]
pub struct ExchangeConfig {
    pub ws_url: String,
    pub rest_url: String,
    pub recv_window_ms: u64,
}

#[derive(Debug, Deserialize)]
pub struct SymbolConfig {
    pub name: String,       // e.g., "BTCUSDT"
    pub tick_size: f64,     // e.g., 0.01
    pub lot_size: f64,      // e.g., 0.001
}

impl Config {
    pub fn load(path: &str) -> anyhow::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let config: Config = toml::from_str(&content)?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.exchange.ws_url.is_empty(), "exchange.ws_url must not be empty");
        anyhow::ensure!(self.exchange.recv_window_ms >= 1000 && self.exchange.recv_window_ms <= 10000,
            "exchange.recv_window_ms must be 1000-10000, got {}", self.exchange.recv_window_ms);
        for sym in &self.symbols {
            anyhow::ensure!(sym.tick_size > 0.0, "tick_size must be > 0 for symbol {}", sym.name);
            anyhow::ensure!(sym.lot_size > 0.0, "lot_size must be > 0 for symbol {}", sym.name);
        }
        Ok(())
    }
}
```

### Pattern 3: WebSocket Client with Reconnection Loop

**What:** Wrap the WebSocket connection in a loop that handles disconnection, exponential backoff, resubscription, and heartbeat management. The reconnection loop is the outer structure; message processing is the inner loop.

**When to use:** Always for exchange WebSocket connections. Disconnections are inevitable.

**Example structure:**
```rust
pub async fn run_ws_feed(config: &ExchangeConfig, /* channels */) -> anyhow::Result<()> {
    let mut backoff = Duration::from_secs(1);
    let max_backoff = Duration::from_secs(30);

    loop {
        match connect_and_subscribe(config).await {
            Ok(ws_stream) => {
                backoff = Duration::from_secs(1); // Reset on successful connect
                if let Err(e) = process_messages(ws_stream, /* channels */).await {
                    tracing::warn!(error = %e, "WebSocket disconnected, will reconnect");
                }
            }
            Err(e) => {
                tracing::error!(error = %e, backoff_secs = backoff.as_secs(),
                    "Failed to connect, retrying");
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(max_backoff);
    }
}

async fn connect_and_subscribe(config: &ExchangeConfig)
    -> anyhow::Result<WebSocketStream<MaybeTlsStream<TcpStream>>>
{
    let (ws_stream, _response) = connect_async(&config.ws_url).await?;
    // Subscribe to orderbook
    let sub_msg = serde_json::json!({
        "op": "subscribe",
        "args": ["orderbook.50.BTCUSDT"]
    });
    ws_stream.send(Message::Text(sub_msg.to_string())).await?;
    Ok(ws_stream)
}
```

### Pattern 4: Structured Logging Initialization

**What:** Set up tracing with layered subscribers: console output with env filter, optional JSON file output, non-blocking writers.

**Example:**
```rust
use tracing_subscriber::{fmt, EnvFilter, prelude::*};

pub fn init_logging() {
    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,hft_v2=debug"));

    let fmt_layer = fmt::layer()
        .with_target(true)
        .with_thread_ids(true)
        .with_level(true);

    tracing_subscriber::registry()
        .with(env_filter)
        .with(fmt_layer)
        .init();
}
```

### Anti-Patterns to Avoid

- **Storing API keys in config files:** Keys go in environment variables or .env file (excluded from VCS). Config file stores everything else.
- **Using f64 for price comparison or accumulation:** Integer ticks from day one. Convert at I/O boundaries only.
- **Blocking the async runtime with synchronous I/O:** Config loading is synchronous at startup (fine); everything after must be async or on a dedicated thread.
- **Hardcoding Bybit endpoints:** Put WebSocket URL, REST URL, and symbol in config. Support switching between mainnet and testnet via config.
- **Skipping ping/pong management:** Bybit disconnects after 10 minutes without heartbeat. Implement ping every 20 seconds.

## Don't Hand-Roll

| Problem | Don't Build | Use Instead | Why |
|---------|-------------|-------------|-----|
| TLS WebSocket connection | Raw TCP + TLS + WS upgrade | `tokio-tungstenite` with `rustls-tls-webpki-roots` feature | TLS handshake, certificate validation, and WebSocket upgrade protocol are error-prone |
| JSON deserialization | Manual byte parsing | `serde_json::from_slice` with derive structs | Phase 1 is correctness-focused; optimization (simd-json) comes later |
| TOML config parsing | Manual file parsing | `toml` crate with `serde::Deserialize` derive | Handles all TOML edge cases, type coercion, error messages |
| .env file loading | Manual file reading and parsing | `dotenvy` crate | Handles quoting, escaping, multi-line values, comments |
| Structured logging | Custom println-based logging | `tracing` + `tracing-subscriber` | Span-based context, async-aware, filterable, zero-cost when disabled |
| HMAC-SHA256 signing | Manual crypto implementation | `hmac` + `sha2` crates | Cryptographic correctness is critical for API authentication |
| Exponential backoff | Manual sleep loop with counter | Manual implementation is fine (simple enough) | Only ~10 lines of code; no crate needed for basic backoff |

**Key insight:** Phase 1 prioritizes correctness over performance. Use `serde_json` (not `simd-json`) for WebSocket message parsing. The performance optimization belongs in Phase 6 after the pipeline works correctly.

## Common Pitfalls

### Pitfall 1: Float Price Representation Infects the Codebase

**What goes wrong:** Starting with `f64` prices "to keep it simple" and planning to convert to integer ticks later. Every component that touches prices must change. Conversion bugs introduce silent precision errors.
**Why it happens:** Bybit sends prices as strings in JSON (e.g., `"67234.50"`). The natural instinct is to parse to `f64`. But `f64` comparison (`==`) fails for accumulated prices.
**How to avoid:** Parse price strings directly to integer ticks in the message parser. `Price::from_str("67234.50", tick_size=0.01)` -> `Price(6723450)`. The `Price` type is defined before anything else.
**Warning signs:** Code uses `f64` for price comparison anywhere. `assert_eq!(price1, price2)` on f64 values.

### Pitfall 2: Bybit Demo Trading Endpoint Confusion

**What goes wrong:** Using `wss://stream-demo.bybit.com` for public market data. This endpoint only supports private streams. The engine connects but receives no orderbook data. Developer thinks the API is broken.
**Why it happens:** Confusing "demo trading" (simulated orders) with "demo market data" (does not exist -- demo uses real market data).
**How to avoid:** Use `wss://stream.bybit.com/v5/public/linear` for public market data always (both demo and live). Use `wss://stream-demo.bybit.com/v5/private` only for private streams with demo API keys. Use `https://api-demo.bybit.com` for demo REST API (order submission).
**Warning signs:** WebSocket connects but no subscription confirmation or data arrives on the demo endpoint.

### Pitfall 3: Missing Heartbeat Causes Silent Disconnection

**What goes wrong:** The WebSocket connection drops after ~10 minutes. No close frame is sent. The engine sits idle waiting for data that will never come.
**Why it happens:** Bybit requires application-level ping/pong (JSON `{"op":"ping"}`), not just WebSocket protocol-level ping frames. If no ping-pong AND no stream data within 10 minutes, connection is terminated.
**How to avoid:** Send `{"req_id": "hb", "op": "ping"}` every 20 seconds. Monitor for pong response. If no data AND no pong within 30 seconds, consider connection dead and trigger reconnection.
**Warning signs:** Engine works for ~10 minutes then stops receiving data without any error logged.

### Pitfall 4: Snapshot/Delta Ordering Race on Subscription

**What goes wrong:** After subscribing to `orderbook.50.BTCUSDT`, delta messages may arrive before the initial snapshot. Applying deltas without a base snapshot produces a garbage order book.
**Why it happens:** The subscription response and first snapshot are not guaranteed to arrive before deltas in all network conditions.
**How to avoid:** After subscribing, buffer all incoming messages. Wait for the first message with `"type": "snapshot"`. Discard any delta messages received before the snapshot. Only after applying the snapshot, begin processing deltas in order.
**Warning signs:** Order book has nonsensical state (negative quantities, missing levels) immediately after connection.

### Pitfall 5: Clock Drift Causes recv_window Authentication Failures

**What goes wrong:** REST API requests fail with authentication errors because the local system clock is offset from Bybit's server time by more than `recv_window` (default 5 seconds).
**Why it happens:** The authentication requires `server_time - recv_window <= timestamp < server_time + 1000`. Windows system clocks can drift by several seconds. VMs and WSL environments have worse drift.
**How to avoid:** At startup, call `GET /v5/market/time` to compute `offset = server_time_ms - local_time_ms`. Apply this offset to all authenticated request timestamps. Periodically re-sync (every 5-10 minutes). Use a generous `recv_window` of 5000ms.
**Warning signs:** REST API returns authentication errors intermittently, especially after the system has been running for a while.

### Pitfall 6: Connection Storm on Reconnection

**What goes wrong:** After a disconnection, the engine reconnects aggressively in a tight loop. Bybit rate-limits WebSocket connections to 500 per 5-minute window. Hitting this limit means the engine cannot reconnect at all.
**Why it happens:** Simple retry loops without backoff. Or backoff that resets too quickly. Multiple components each trying to reconnect independently.
**How to avoid:** Exponential backoff starting at 1 second, doubling up to 30 seconds, with random jitter. Single reconnection manager (not per-component). Log each reconnection attempt with the attempt number and backoff duration.
**Warning signs:** Log shows rapid reconnection attempts. Bybit starts rejecting connections. Engine enters a state where it cannot reconnect for minutes.

### Pitfall 7: Server Restart (u=1) Not Handled

**What goes wrong:** Bybit sends a snapshot message with `u=1` indicating a server-side restart. If the engine treats this as a normal delta or ignores it, the order book becomes inconsistent.
**Why it happens:** The `u` field meaning is not obvious from the field name alone.
**How to avoid:** Check every incoming message: if `u == 1` and type is `snapshot`, this is a server restart signal. Reset the entire local order book and apply this snapshot as the new baseline.
**Warning signs:** Order book state diverges from reality after a Bybit maintenance event. Signals spike or produce NaN values.

## Bybit V5 WebSocket API Reference (Verified)

### Endpoints

| Environment | Public Linear WS | Private WS | REST API |
|-------------|------------------|------------|----------|
| Mainnet | `wss://stream.bybit.com/v5/public/linear` | `wss://stream.bybit.com/v5/private` | `https://api.bybit.com` |
| Demo Trading | Same as mainnet (public data is shared) | `wss://stream-demo.bybit.com/v5/private` | `https://api-demo.bybit.com` |
| Testnet | `wss://stream-testnet.bybit.com/v5/public/linear` | `wss://stream-testnet.bybit.com/v5/private` | `https://api-testnet.bybit.com` |

**Critical:** For Phase 1 (public market data only), use `wss://stream.bybit.com/v5/public/linear` regardless of demo/live mode.

### Subscription Format

```json
{
    "req_id": "sub_ob",
    "op": "subscribe",
    "args": ["orderbook.50.BTCUSDT"]
}
```

Available orderbook depth levels for linear:
- Level 1: 10ms push frequency
- Level 50: 20ms push frequency
- Level 200: 100ms push frequency
- Level 500: 100ms push frequency (not documented for linear, verify)

**Phase 1 uses Level 50** (20ms push, ~50 messages/second).

### Message Format

**Snapshot:**
```json
{
    "topic": "orderbook.50.BTCUSDT",
    "type": "snapshot",
    "ts": 1716863719031,
    "cts": 1716863718905,
    "data": {
        "s": "BTCUSDT",
        "b": [["67234.50", "1.234"], ["67234.00", "0.500"]],
        "a": [["67235.00", "0.800"], ["67235.50", "2.100"]],
        "u": 230704,
        "seq": 1432604333
    }
}
```

**Delta:**
```json
{
    "topic": "orderbook.50.BTCUSDT",
    "type": "delta",
    "ts": 1716863719051,
    "cts": 1716863718925,
    "data": {
        "s": "BTCUSDT",
        "b": [["67234.50", "1.500"]],
        "a": [["67236.00", "0.000"]],
        "u": 230705,
        "seq": 1432604334
    }
}
```

**Field definitions:**
- `ts`: System timestamp (milliseconds) -- when the message was generated
- `cts`: Matching engine timestamp (milliseconds) -- correlates with trade channel
- `s`: Symbol name
- `b`: Bids array `[[price_string, size_string], ...]`
- `a`: Asks array `[[price_string, size_string], ...]`
- `u`: Update ID -- monotonically increasing. `u=1` indicates server restart (reset book)
- `seq`: Cross-sequence number -- enables comparison across different depth subscriptions

**Delta rules:**
- Size of `"0"` or `"0.000"` means DELETE that price level
- Non-zero size means INSERT or UPDATE at that price level
- Prices and sizes are **strings**, not numbers

### Heartbeat Protocol

**Send (every 20 seconds):**
```json
{"req_id": "hb_1", "op": "ping"}
```

**Receive:**
```json
{
    "success": true,
    "ret_msg": "pong",
    "conn_id": "abc123...",
    "op": "ping"
}
```

**Timeout behavior:** Without ping-pong AND without stream data, connection drops after 10 minutes.

### REST API: Server Time

**Endpoint:** `GET /v5/market/time` (no authentication required)

**Response:**
```json
{
    "retCode": 0,
    "retMsg": "OK",
    "result": {
        "timeSecond": "1688639403",
        "timeNano": "1688639403423213947"
    }
}
```

### REST API Authentication (for future phases)

**Required headers:**
- `X-BAPI-API-KEY`: API key
- `X-BAPI-TIMESTAMP`: UTC timestamp in milliseconds
- `X-BAPI-SIGN`: HMAC-SHA256 signature (lowercase hex)
- `X-BAPI-RECV-WINDOW`: Validity window in ms (default 5000)

**Signing string construction:**
- GET: `{timestamp}{api_key}{recv_window}{query_string}`
- POST: `{timestamp}{api_key}{recv_window}{json_body}`

**Timestamp rule:** `server_time - recv_window <= timestamp < server_time + 1000`

### Rate Limits

| Resource | Limit | Notes |
|----------|-------|-------|
| HTTP requests per IP | 600 per 5 seconds | Across all endpoints |
| WebSocket connections | 500 per 5-minute window | Per WebSocket domain |
| Market data WS per IP | 1000 connections | Maximum simultaneous |
| Order creation | 10/s per UID (base tier) | Not relevant for Phase 1 |

### WebSocket Connection Limits

- Max 500 connections per 5 minutes per domain
- No documented limit on args per subscription for futures
- Max 21,000 character length for args array
- One WebSocket connection per public channel type (linear, spot, inverse, option)

## Code Examples

### Example 1: Integer-Tick Price Type with Bybit String Parsing

```rust
use std::fmt;

/// Price represented as integer ticks.
/// 1 tick = the instrument's minimum price increment.
/// For BTCUSDT linear perp: tick_size = 0.01, so Price(6723450) = $67,234.50
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Price(i64);

impl Price {
    pub const ZERO: Self = Self(0);

    #[inline(always)]
    pub const fn from_ticks(ticks: i64) -> Self {
        Self(ticks)
    }

    #[inline(always)]
    pub const fn as_ticks(self) -> i64 {
        self.0
    }

    /// Parse a price string from Bybit (e.g., "67234.50") directly to ticks.
    /// tick_size_recip = 1.0 / tick_size (precomputed for performance).
    /// Example: from_str("67234.50", 100.0) => Price(6723450)
    pub fn from_str(s: &str, tick_size_recip: f64) -> Self {
        let f: f64 = s.parse().expect("invalid price string");
        Self((f * tick_size_recip).round() as i64)
    }

    /// Convert to f64 for display. tick_size is the instrument's minimum increment.
    pub fn to_f64(self, tick_size: f64) -> f64 {
        self.0 as f64 * tick_size
    }
}

impl fmt::Display for Price {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Price({})", self.0)
    }
}
```

### Example 2: Bybit WebSocket Message Deserialization

```rust
use serde::Deserialize;

/// Top-level WebSocket message wrapper
#[derive(Debug, Deserialize)]
pub struct WsMessage {
    pub topic: Option<String>,
    #[serde(rename = "type")]
    pub msg_type: Option<String>,   // "snapshot" or "delta"
    pub ts: Option<u64>,            // System timestamp ms
    pub cts: Option<u64>,           // Matching engine timestamp ms
    pub data: Option<OrderbookData>,
    // For subscription responses and pong
    pub op: Option<String>,
    pub success: Option<bool>,
    pub ret_msg: Option<String>,
    pub conn_id: Option<String>,
    pub req_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct OrderbookData {
    pub s: String,                       // Symbol
    pub b: Vec<[String; 2]>,             // Bids: [[price, size], ...]
    pub a: Vec<[String; 2]>,             // Asks: [[price, size], ...]
    pub u: u64,                          // Update ID
    pub seq: u64,                        // Cross sequence
}

impl WsMessage {
    /// Check if this is a pong response
    pub fn is_pong(&self) -> bool {
        self.op.as_deref() == Some("ping") && self.success == Some(true)
    }

    /// Check if this is a subscription confirmation
    pub fn is_sub_response(&self) -> bool {
        self.op.as_deref() == Some("subscribe")
    }

    /// Check if this is a snapshot (including server restart u=1)
    pub fn is_snapshot(&self) -> bool {
        self.msg_type.as_deref() == Some("snapshot")
    }

    /// Check if this is a delta update
    pub fn is_delta(&self) -> bool {
        self.msg_type.as_deref() == Some("delta")
    }
}
```

### Example 3: WebSocket Connection with Reconnection

```rust
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};
use futures_util::{StreamExt, SinkExt};
use std::time::Duration;

pub async fn run_feed(ws_url: &str, symbol: &str) -> anyhow::Result<()> {
    let mut backoff = Duration::from_secs(1);
    let max_backoff = Duration::from_secs(30);
    let mut attempt = 0u32;

    loop {
        attempt += 1;
        tracing::info!(attempt, url = ws_url, "Connecting to Bybit WebSocket");

        match connect_async(ws_url).await {
            Ok((ws_stream, response)) => {
                tracing::info!(status = %response.status(), "WebSocket connected");
                backoff = Duration::from_secs(1);
                attempt = 0;

                let (mut write, mut read) = ws_stream.split();

                // Subscribe to orderbook
                let sub = serde_json::json!({
                    "req_id": "sub_ob",
                    "op": "subscribe",
                    "args": [format!("orderbook.50.{}", symbol)]
                });
                write.send(Message::Text(sub.to_string())).await?;

                // Spawn heartbeat task
                let heartbeat_write = /* share write half */;
                let heartbeat = tokio::spawn(async move {
                    let mut interval = tokio::time::interval(Duration::from_secs(20));
                    loop {
                        interval.tick().await;
                        let ping = r#"{"req_id":"hb","op":"ping"}"#;
                        if heartbeat_write.send(Message::Text(ping.to_string())).await.is_err() {
                            break;
                        }
                    }
                });

                // Process messages
                while let Some(msg) = read.next().await {
                    match msg {
                        Ok(Message::Text(text)) => {
                            // Parse and process
                            let ws_msg: WsMessage = serde_json::from_str(&text)?;
                            // ... handle snapshot, delta, pong, etc.
                        }
                        Ok(Message::Close(frame)) => {
                            tracing::warn!(?frame, "WebSocket close frame received");
                            break;
                        }
                        Err(e) => {
                            tracing::error!(error = %e, "WebSocket error");
                            break;
                        }
                        _ => {} // Binary, Ping, Pong frames
                    }
                }

                heartbeat.abort();
                tracing::warn!("WebSocket disconnected, will reconnect");
            }
            Err(e) => {
                tracing::error!(error = %e, attempt, "Connection failed");
            }
        }

        // Add jitter: backoff +/- 20%
        let jitter = backoff.mul_f64(0.8 + rand::random::<f64>() * 0.4);
        tracing::info!(backoff_ms = jitter.as_millis(), "Waiting before reconnect");
        tokio::time::sleep(jitter).await;
        backoff = (backoff * 2).min(max_backoff);
    }
}
```

### Example 4: Clock Synchronization

```rust
/// Compute the offset between local time and Bybit server time.
/// Returns offset_ms such that: server_time_ms ~= local_time_ms + offset_ms
pub async fn sync_clock(rest_url: &str) -> anyhow::Result<i64> {
    let client = reqwest::Client::new();
    let url = format!("{}/v5/market/time", rest_url);

    let before_ms = chrono::Utc::now().timestamp_millis();
    let resp: serde_json::Value = client.get(&url).send().await?.json().await?;
    let after_ms = chrono::Utc::now().timestamp_millis();

    let server_time_sec: &str = resp["result"]["timeSecond"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing timeSecond in response"))?;
    let server_time_ms = server_time_sec.parse::<i64>()? * 1000;

    // Estimate one-way latency as half the round-trip
    let rtt_ms = after_ms - before_ms;
    let local_at_server = before_ms + rtt_ms / 2;
    let offset_ms = server_time_ms - local_at_server;

    tracing::info!(
        server_time_ms,
        local_time_ms = local_at_server,
        offset_ms,
        rtt_ms,
        "Clock synchronized with Bybit"
    );

    Ok(offset_ms)
}
```

### Example 5: Monotonic Order ID Generation

```rust
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Generates order IDs in the format: {boot_epoch_ms}_{counter}
/// Collision-free across restarts (boot_epoch_ms changes each run).
/// Maps to Bybit orderLinkId (max 36 chars).
pub struct OrderIdGenerator {
    boot_epoch_ms: u64,
    counter: AtomicU64,
}

impl OrderIdGenerator {
    pub fn new() -> Self {
        let boot_epoch_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before unix epoch")
            .as_millis() as u64;
        Self {
            boot_epoch_ms,
            counter: AtomicU64::new(0),
        }
    }

    /// Generate next order ID. Thread-safe via atomic increment.
    /// Returns a string like "1708012345678_42" (fits in 36 chars).
    pub fn next_id(&self) -> String {
        let seq = self.counter.fetch_add(1, Ordering::Relaxed);
        format!("{}_{}", self.boot_epoch_ms, seq)
    }

    /// Get the raw components for internal use (avoids String allocation).
    pub fn next_raw(&self) -> (u64, u64) {
        let seq = self.counter.fetch_add(1, Ordering::Relaxed);
        (self.boot_epoch_ms, seq)
    }
}
```

### Example 6: TOML Configuration File

```toml
# hft_v2 configuration

[exchange]
# WebSocket for public market data (always mainnet for public feeds)
ws_public_url = "wss://stream.bybit.com/v5/public/linear"
# REST API base URL (use api-demo.bybit.com for demo trading)
rest_url = "https://api-demo.bybit.com"
# WebSocket for private streams (use stream-demo.bybit.com for demo)
ws_private_url = "wss://stream-demo.bybit.com/v5/private"
# recv_window for authenticated REST requests (ms)
recv_window_ms = 5000

[symbol]
name = "BTCUSDT"
tick_size = 0.01
lot_size = 0.001

[logging]
# RUST_LOG-style filter directive
level = "info,hft_v2=debug"
# Enable JSON file logging
json_file = false
# Log file path (only used if json_file = true)
log_dir = "./logs"
```

### Example 7: Startup Configuration Display with Build Metadata

```rust
/// Log active configuration and build metadata at startup.
pub fn log_startup_info(config: &Config) {
    // Build metadata via env! macros (set at compile time)
    let version = env!("CARGO_PKG_VERSION");
    let git_hash = option_env!("GIT_HASH").unwrap_or("unknown");

    tracing::info!(
        version,
        git_hash,
        exchange.ws_url = %config.exchange.ws_public_url,
        exchange.rest_url = %config.exchange.rest_url,
        symbol = %config.symbol.name,
        tick_size = config.symbol.tick_size,
        "HFT Engine starting"
    );

    // Log non-secret config values
    tracing::info!(
        recv_window_ms = config.exchange.recv_window_ms,
        log_level = %config.logging.level,
        "Configuration loaded"
    );

    // Verify credentials are present (don't log the values!)
    let has_api_key = std::env::var("BYBIT_API_KEY").is_ok();
    let has_api_secret = std::env::var("BYBIT_API_SECRET").is_ok();
    tracing::info!(has_api_key, has_api_secret, "Credential check");
}
```

## State of the Art

| Old Approach | Current Approach | When Changed | Impact |
|--------------|------------------|--------------|--------|
| toml 0.8.x | toml 1.0.1 (TOML spec 1.1.0) | Recent | API is stable; `toml::from_str` is the primary entry point. No breaking changes from 0.8. |
| reqwest 0.12 (native-tls default) | reqwest 0.13 (rustls default) | Recent | Default TLS changed from native-tls to rustls. Feature flags changed. Use `features = ["rustls", "json"]`. |
| hmac 0.12 / sha2 0.10 | hmac 0.13-rc / sha2 0.11-rc | In progress | RC versions available but NOT yet stable. Stick with 0.12/0.10 for production code. |
| tokio-tungstenite 0.24 | tokio-tungstenite 0.28 | Recent | Version bumped with tungstenite 0.28. `connect_async` API is stable. Feature flag `rustls-tls-webpki-roots` unchanged. |
| Rust 2021 edition | Rust 2024 edition | Feb 2025 (Rust 1.85) | Reserves `gen` keyword. Adds `async` closures. Updated prelude with `Future` and `IntoFuture`. No breaking impact on Phase 1 code. |

**Deprecated/outdated:**
- `dotenv` crate: unmaintained. Use `dotenvy` (well-maintained fork).
- `tokio-tungstenite` feature `rustls-tls-native-roots`: still works but `rustls-tls-webpki-roots` is preferred (does not depend on system certificate store, more portable).
- `thiserror` 1.x: superseded by 2.x with simplified derive syntax. Use 2.0.18.

## Open Questions

1. **Bybit orderbook.50 delta sequence validation for linear**
   - What we know: `u` is an update ID that increments monotonically. `u=1` means server restart.
   - What's unclear: The official docs do not explicitly state whether gaps in `u` for level 50 require a re-snapshot (they do for level 200+). The safe assumption is to re-snapshot on any gap.
   - Recommendation: For Phase 1, log `u` values and detect gaps. In Phase 2 (book maintenance), implement re-snapshot on gap detection. For now, just print raw messages.

2. **WebSocket message size for orderbook.50 snapshot**
   - What we know: Level 50 provides up to 50 bid + 50 ask levels per snapshot.
   - What's unclear: Maximum message size in bytes. Important for pre-allocating read buffers.
   - Recommendation: Use tokio-tungstenite's default buffer sizes initially. Monitor actual message sizes in logs. Optimize in Phase 2 if needed.

3. **reqwest 0.13 compatibility with tokio 1.49**
   - What we know: reqwest 0.13 is new. It should be compatible with tokio 1.x.
   - What's unclear: Whether there are any breaking changes in the json/rustls feature interaction.
   - Recommendation: Test compilation early in Plan 01-02. If issues arise, fall back to reqwest 0.12 with explicit `rustls-tls` feature.

4. **Git hash injection at compile time**
   - What we know: CFG-03 requires logging the git commit hash at startup.
   - What's unclear: Best mechanism for Rust 2024 edition.
   - Recommendation: Use a `build.rs` script that runs `git rev-parse --short HEAD` and sets it as a compile-time environment variable via `cargo:rustc-env`. Alternative: use the `vergen` crate.

## Sources

### Primary (HIGH confidence)
- [Bybit V5 WebSocket Orderbook Documentation](https://bybit-exchange.github.io/docs/v5/websocket/public/orderbook) -- Message format, subscription topics, delta rules, push frequencies
- [Bybit V5 WebSocket Connect Documentation](https://bybit-exchange.github.io/docs/v5/ws/connect) -- Endpoints, ping/pong, connection limits, authentication
- [Bybit Demo Trading Documentation](https://bybit-exchange.github.io/docs/v5/demo) -- Demo endpoints, limitations, public data sharing with mainnet
- [Bybit Integration Guide](https://bybit-exchange.github.io/docs/v5/guide) -- HMAC signing, recv_window, authentication headers
- [Bybit Rate Limit Documentation](https://bybit-exchange.github.io/docs/v5/rate-limit) -- Per-UID, per-IP limits, WebSocket connection limits
- [Bybit Server Time Endpoint](https://bybit-exchange.github.io/docs/v5/market/time) -- Response format, nanosecond precision
- [Bybit REST Orderbook Endpoint](https://bybit-exchange.github.io/docs/v5/market/orderbook) -- Snapshot via REST, depth limits, response format
- crates.io version verification (2026-02-15) -- All crate versions confirmed via `cargo search`
- Context7: `/websites/rs_tokio-tungstenite_0_28_0` -- connect_async API, TLS configuration, close handling
- Context7: `/websites/rs_tracing` -- Event recording, span creation, subscriber setup
- Context7: `/websites/rs_tracing-subscriber` -- Layer composition, EnvFilter, JSON formatting
- Context7: `/websites/rs_toml` -- TOML deserialization with serde derive, struct validation

### Secondary (MEDIUM confidence)
- [Rust 2024 Edition Announcement](https://blog.rust-lang.org/2025/02/20/Rust-1.85.0/) -- Edition features and keyword reservations
- [tokio-tungstenite GitHub repository](https://github.com/snapview/tokio-tungstenite) -- Feature flags, examples
- [Bybit API FAQ](https://bybit-exchange.github.io/docs/faq) -- General guidance on orderbook management

### Tertiary (LOW confidence)
- [rust-bybit crate](https://crates.io/crates/rust-bybit) -- Community Rust Bybit connector, has local_orderbook example. Not verified for correctness or currency. Do not depend on it, but may be useful as reference.

## Metadata

**Confidence breakdown:**
- Standard stack: HIGH -- all versions verified on crates.io, APIs verified via Context7 and official docs
- Architecture patterns: HIGH -- standard Rust patterns (newtypes, serde derive, tracing layers) with verified library APIs
- Bybit API specifics: HIGH -- all endpoints, message formats, and protocols verified against official V5 documentation
- Pitfalls: HIGH -- based on verified API behavior (heartbeat timeout, endpoint confusion, u=1 handling)
- Open questions: MEDIUM -- edge cases that need runtime verification (delta gap behavior, message sizes)

**Rust toolchain:** rustc 1.92.0 (stable-x86_64-pc-windows-msvc), fully supports Rust 2024 edition

**Research date:** 2026-02-15
**Valid until:** 2026-03-15 (Bybit API is stable; crate versions may bump but APIs are backward-compatible)
