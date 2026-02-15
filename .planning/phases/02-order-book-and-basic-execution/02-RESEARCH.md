# Phase 2: Order Book and Basic Execution - Research

**Researched:** 2026-02-15
**Domain:** Array-indexed L2 order book, Bybit V5 REST order API, order lifecycle state machine, trade/ticker feed ingestion, raw message logging
**Confidence:** HIGH (critical claims verified against live Bybit API, official docs, and crate documentation)

## Summary

Phase 2 transforms the raw WebSocket messages from Phase 1 into a maintained L2 order book, adds trade/ticker feed ingestion, builds a REST-based order execution layer for Bybit Demo Trading, and implements raw message logging for replay. The phase has four distinct sub-systems: (1) an array-indexed order book with O(1) updates and zero allocation, (2) book maintenance with sequence gap detection and automatic re-snapshot recovery, (3) an order execution engine using authenticated REST API calls with HMAC-SHA256 signing, and (4) trade/ticker feed parsing plus a binary append-only message log.

A critical finding from this research is that **BTCUSDT tick size is currently 0.10, not 0.01** as configured in the Phase 1 `config.toml`. This was verified via a live query to `GET /v5/market/instruments-info` on 2026-02-15. The `config.toml` must be corrected. With tick_size=0.10, the 50-level orderbook spans approximately 226 ticks total (106 bid ticks + 118 ask ticks observed). A 10,000-level array per side provides approximately 44x headroom for price movement before requiring a reference-price reset.

**Demo Trading limitations are significant for execution:** Bybit Demo Trading does NOT support WebSocket Trade API for order entry. All order submission must go through REST (`POST /v5/order/create` at `https://api-demo.bybit.com`). Private WebSocket streams (`wss://stream-demo.bybit.com/v5/private`) are available for order status updates. Rate limits for Demo Trading are the default tier (10 orders/sec for create on linear, 10/s for amend, 20/s for cancel) and cannot be upgraded.

**Primary recommendation:** Build the order book data structure first (Plan 02-01), then wire it to the feed with maintenance logic (Plan 02-02), then build the execution layer (Plan 02-03), and finally add trade/ticker feeds plus raw logging (Plan 02-04). The order book is the most architecturally critical component and blocks everything else.

## Standard Stack

### Core (Phase 2 Dependencies -- already in Cargo.toml)

| Library | Version | Purpose | Why Standard | Confidence |
|---------|---------|---------|--------------|------------|
| reqwest | 0.13 | Authenticated REST API calls to Bybit | Already in Cargo.toml from Phase 1; supports JSON body, custom headers | HIGH |
| hmac | 0.12 | HMAC-SHA256 for Bybit API signing | Already in Cargo.toml; stable release (0.13 is still RC) | HIGH |
| sha2 | 0.10 | SHA-256 hash for HMAC signing | Already in Cargo.toml; paired with hmac 0.12 | HIGH |
| hex | 0.4 | Lowercase hex encoding of HMAC signature | Already in Cargo.toml; Bybit requires lowercase hex | HIGH |
| serde | 1.0 | Serialization for REST request/response bodies | Already in Cargo.toml | HIGH |
| serde_json | 1.0 | JSON serialization for order submission | Already in Cargo.toml | HIGH |
| tokio | 1.49 | Async runtime for REST calls and feed management | Already in Cargo.toml | HIGH |
| tracing | 0.1 | Structured logging for order events and book state | Already in Cargo.toml | HIGH |

### Supporting (New to Phase 2 -- nothing new needed)

No new crate dependencies are required for Phase 2. All needed functionality (REST client, HMAC signing, hex encoding, JSON, async runtime) is already present in the Phase 1 Cargo.toml. The binary message log uses raw `std::fs::File` + `std::io::BufWriter` for append-only I/O -- no crate needed.

### Alternatives Considered

| Instead of | Could Use | Tradeoff |
|------------|-----------|----------|
| `std::fs::File` for binary log | `memmap2` for memory-mapped I/O | mmap adds complexity and crash-safety concerns; BufWriter is simpler and sufficient at 50 msg/sec |
| Manual HMAC signing | `bybit-rs` community crate | Unmaintained, adds dependency risk; signing is only ~20 lines of code |
| `reqwest` for REST | `hyper` directly | hyper is lower-level, more boilerplate; reqwest provides convenient JSON body + header API. Phase 6 can optimize if needed |
| Flat array order book | `BTreeMap<Price, Qty>` | BTreeMap is O(log n) with cache misses; array is O(1) with contiguous memory. For HFT, array wins |
| Manual rate limiter | `leaky-bucket` crate | Simple token bucket is ~30 lines; no need for external dependency for a single-counter pattern |

## Architecture Patterns

### Recommended Project Structure (Phase 2 Additions)

```
src/
├── core/
│   ├── types.rs               # Existing: Price, Quantity, Side, Timestamp
│   └── tick.rs                # Existing: OrderIdGenerator
│
├── book/                      # NEW: Order book module
│   ├── mod.rs
│   ├── level.rs               # PriceLevel struct (Price, Quantity, active flag)
│   ├── book.rs                # ArrayOrderBook: the core L2 data structure
│   ├── metrics.rs             # BookMetrics: mid-price, microprice, spread, imbalance
│   └── maintenance.rs         # BookMaintainer: snapshot/delta application, gap detection, re-snapshot
│
├── execution/                 # NEW: Order execution module
│   ├── mod.rs
│   ├── order.rs               # Order struct, OrderState enum (lifecycle state machine)
│   ├── engine.rs              # ExecutionEngine: intent-to-order translation, order tracking
│   ├── urgency.rs             # Urgency enum and placement logic
│   ├── rest_client.rs         # Authenticated Bybit REST API client (sign, submit, amend, cancel)
│   └── reconciliation.rs     # Position reconciliation against Bybit API
│
├── risk/                      # NEW: Risk checks relevant to Phase 2
│   ├── mod.rs
│   ├── rate_limiter.rs        # Token-bucket rate limiter for order submission
│   └── self_match.rs          # Self-match prevention (bid >= ask check)
│
├── feed/                      # MODIFIED: Extended for Phase 2
│   ├── client.rs              # Modified: dispatch to book maintainer, trade handler
│   ├── messages.rs            # Modified: add TradeData, TickerData structs
│   ├── health.rs              # NEW: Feed health monitor (stale data detection)
│   ├── raw_log.rs             # NEW: Binary append-only message logger
│   ├── heartbeat.rs           # Existing
│   └── clock.rs               # Existing
│
├── config/
│   └── settings.rs            # Modified: add execution config, book config sections
│
└── main.rs                    # Modified: wire book, execution, health monitor
```

### Pattern 1: Array-Indexed Order Book

**What:** Pre-allocate two fixed-size arrays (bids and asks), each indexed by tick offset from a reference price. A price maps to an index via `(price - ref_price) / tick_size`. Updates are O(1) array writes. No heap allocation on the update path.

**When to use:** Always for the L2 book. The 50-level Bybit feed spans ~226 ticks. A 10,000-level array provides 44x headroom and uses only 10,000 * 16 bytes = 160KB per side (320KB total) -- fits comfortably in L2 cache.

**Design decisions:**
- **Array size: 10,000 per side.** With tick_size=0.10, this covers $1,000 of price range per side. Even a 10% BTC move stays within bounds.
- **Reference price: set from first snapshot's mid-price.** Reset only when price moves beyond 80% of array bounds (rare, maybe once per session).
- **Best bid/ask tracking: scan from last known best on each update.** Since levels rarely skip more than 1-2 ticks, this is effectively O(1) amortized. Do NOT maintain a linked list -- the scan is cheaper given cache locality.
- **Zero-quantity means empty level.** No separate `active` flag needed -- Quantity(0) is the sentinel.

**Example:**
```rust
// Source: custom design, validated against Bybit data format
const BOOK_DEPTH: usize = 10_000;

pub struct ArrayOrderBook {
    bids: [Quantity; BOOK_DEPTH],  // Index 0 = ref_price, Index N = ref_price - N ticks
    asks: [Quantity; BOOK_DEPTH],  // Index 0 = ref_price, Index N = ref_price + N ticks
    ref_price: Price,              // Center price (set from snapshot mid)
    best_bid_offset: usize,        // Offset from ref_price to best bid
    best_ask_offset: usize,        // Offset from ref_price to best ask
    last_update_id: u64,           // Bybit 'u' field for gap detection
    last_seq: u64,                 // Bybit 'seq' field
    last_update_ts: u64,           // For stale data detection
    is_initialized: bool,          // True after first snapshot applied
}

impl ArrayOrderBook {
    /// Convert a price to bid array index. Bids are below ref_price.
    /// bid_index = ref_price_ticks - price_ticks
    #[inline(always)]
    fn price_to_bid_idx(&self, price: Price) -> Option<usize> {
        let offset = self.ref_price.as_ticks() - price.as_ticks();
        if offset >= 0 && (offset as usize) < BOOK_DEPTH {
            Some(offset as usize)
        } else {
            None
        }
    }

    /// Convert a price to ask array index. Asks are above ref_price.
    /// ask_index = price_ticks - ref_price_ticks
    #[inline(always)]
    fn price_to_ask_idx(&self, price: Price) -> Option<usize> {
        let offset = price.as_ticks() - self.ref_price.as_ticks();
        if offset >= 0 && (offset as usize) < BOOK_DEPTH {
            Some(offset as usize)
        } else {
            None
        }
    }

    /// Apply a single price level update. O(1).
    #[inline]
    pub fn update_bid(&mut self, price: Price, qty: Quantity) {
        if let Some(idx) = self.price_to_bid_idx(price) {
            self.bids[idx] = qty;
            // Update best_bid_offset if this is a better (smaller offset) bid
            if qty.as_raw() > 0 && idx < self.best_bid_offset {
                self.best_bid_offset = idx;
            }
            // If clearing the best bid, scan forward to find new best
            if qty.as_raw() == 0 && idx == self.best_bid_offset {
                self.scan_best_bid();
            }
        }
    }
}
```

### Pattern 2: Order Lifecycle State Machine (Enum-Based)

**What:** Model the order lifecycle as a Rust enum with explicit state transitions. Invalid transitions are prevented at compile time by matching on the current state. Each state carries relevant data (timestamps, exchange IDs).

**When to use:** Every order tracked by the execution engine.

**State transitions:**
```
Created --> Sent --> Acked --> PartialFill --> Filled
                          \-> Rejected         \-> Cancelled
                 \-> Rejected
Acked --> Cancelled (cancel request)
PartialFill --> Cancelled (cancel request)
```

**Example:**
```rust
// Source: custom design based on EXEC-04 requirement
pub enum OrderState {
    /// Order created locally, not yet submitted to exchange
    Created {
        created_at: Timestamp,
    },
    /// Order submitted to exchange REST API, awaiting acknowledgement
    Sent {
        created_at: Timestamp,
        sent_at: Timestamp,
    },
    /// Exchange acknowledged the order (orderId assigned)
    Acked {
        created_at: Timestamp,
        sent_at: Timestamp,
        acked_at: Timestamp,
        exchange_order_id: String,
    },
    /// Partially filled
    PartialFill {
        created_at: Timestamp,
        sent_at: Timestamp,
        acked_at: Timestamp,
        exchange_order_id: String,
        filled_qty: Quantity,
        avg_fill_price: Price,
    },
    /// Fully filled (terminal)
    Filled {
        filled_at: Timestamp,
        exchange_order_id: String,
        filled_qty: Quantity,
        avg_fill_price: Price,
    },
    /// Cancelled (terminal)
    Cancelled {
        cancelled_at: Timestamp,
        exchange_order_id: Option<String>,
        filled_qty: Quantity,  // May have partial fill before cancel
    },
    /// Rejected by exchange (terminal)
    Rejected {
        rejected_at: Timestamp,
        reason: String,
    },
}

impl OrderState {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Filled { .. } | Self::Cancelled { .. } | Self::Rejected { .. })
    }

    pub fn is_active(&self) -> bool {
        matches!(self, Self::Acked { .. } | Self::PartialFill { .. })
    }
}
```

### Pattern 3: Authenticated REST Client with HMAC-SHA256

**What:** A reusable REST client that handles Bybit V5 API authentication (HMAC-SHA256 signing, timestamp injection, recv_window). All order operations go through this client.

**Signing procedure (verified against official docs):**
1. Get current timestamp in milliseconds (adjusted by clock offset)
2. Construct signing string:
   - GET: `{timestamp}{api_key}{recv_window}{query_string}`
   - POST: `{timestamp}{api_key}{recv_window}{json_body}`
3. HMAC-SHA256 the string with api_secret as key
4. Convert to lowercase hex
5. Set headers: `X-BAPI-API-KEY`, `X-BAPI-TIMESTAMP`, `X-BAPI-SIGN`, `X-BAPI-RECV-WINDOW`

**Example:**
```rust
// Source: Bybit V5 Integration Guide (https://bybit-exchange.github.io/docs/v5/guide)
use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

pub struct BybitRestClient {
    client: reqwest::Client,
    base_url: String,       // "https://api-demo.bybit.com"
    api_key: String,
    api_secret: String,
    recv_window: u64,       // 5000
}

impl BybitRestClient {
    fn sign(&self, timestamp_ms: u64, payload: &str) -> String {
        let sign_str = format!(
            "{}{}{}{}",
            timestamp_ms, self.api_key, self.recv_window, payload
        );
        let mut mac = HmacSha256::new_from_slice(self.api_secret.as_bytes())
            .expect("HMAC key length is always valid");
        mac.update(sign_str.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    pub async fn place_order(&self, request: &PlaceOrderRequest) -> Result<PlaceOrderResponse> {
        let timestamp = crate::feed::clock::server_time_ms();
        let body = serde_json::to_string(request)?;
        let signature = self.sign(timestamp, &body);

        let resp = self.client.post(format!("{}/v5/order/create", self.base_url))
            .header("X-BAPI-API-KEY", &self.api_key)
            .header("X-BAPI-TIMESTAMP", timestamp.to_string())
            .header("X-BAPI-SIGN", &signature)
            .header("X-BAPI-RECV-WINDOW", self.recv_window.to_string())
            .header("Content-Type", "application/json")
            .body(body)
            .send().await?;

        let response: ApiResponse<PlaceOrderResponse> = resp.json().await?;
        // Check retCode == 0
        Ok(response.result)
    }
}
```

### Pattern 4: Token-Bucket Rate Limiter

**What:** A simple in-process rate limiter that tracks order submission rate and blocks/delays submissions before hitting Bybit's rate limit (error 10006). No external crate needed -- it is a sliding window counter.

**Rate limits (verified via Bybit docs):**
- Order create (linear): 10/s per UID (base tier, Demo Trading)
- Order amend: 10/s per UID
- Order cancel: 20/s per UID

**Example:**
```rust
pub struct RateLimiter {
    window_ms: u64,         // 1000 (1 second)
    max_requests: u32,      // 10 for order create
    timestamps: Vec<u64>,   // Circular buffer of request timestamps
    head: usize,
}

impl RateLimiter {
    /// Returns true if request can proceed, false if rate limited.
    pub fn try_acquire(&mut self) -> bool {
        let now = Timestamp::now().as_millis();
        // Purge old entries
        let cutoff = now.saturating_sub(self.window_ms);
        while self.count > 0 && self.timestamps[self.oldest()] < cutoff {
            self.advance_oldest();
        }
        if self.count < self.max_requests as usize {
            self.record(now);
            true
        } else {
            false
        }
    }
}
```

### Pattern 5: Feed Health Monitor

**What:** A component that tracks the timestamp of the last received WebSocket message. If no message arrives within a configurable threshold (5 seconds), it triggers a warning and can activate a kill switch.

**Design:** Store `last_update_ts: Instant` and check on each tick whether `elapsed() > threshold`. In Phase 2, log a warning. In Phase 3, this will trigger the kill switch.

### Pattern 6: Raw Message Binary Log

**What:** Append every raw WebSocket message to a binary log file with a nanosecond timestamp header. Format: `[8 bytes: timestamp_nanos][4 bytes: msg_len][msg_len bytes: raw message]`. No compression, no framing beyond length-prefix.

**When to use:** Always. This provides replay capability for debugging, backtesting, and regression testing.

**Design:** Use `std::fs::File` with `BufWriter` (8KB or 64KB buffer). Flush on a timer (1 second) or when buffer is >50% full. The write happens on the WebSocket reader thread (cold path) -- it is not on the hot path.

### Anti-Patterns to Avoid

- **BTreeMap for order book:** O(log n) with cache misses per update. Use array indexing.
- **String allocation in order state:** Store exchange_order_id as a fixed-size array (`[u8; 36]`) or `ArrayString<36>` instead of `String` in the hot-path order struct. For Phase 2 (cold path), `String` is acceptable.
- **Polling REST for order status:** Use the private WebSocket stream for order updates. REST polling wastes rate limit budget.
- **Ignoring `u=1` snapshots:** Server restart snapshots must overwrite the entire book. Treating them as normal deltas corrupts state.
- **Not pre-validating orders before submission:** Self-match prevention and rate limiting must run BEFORE the REST call, not after rejection.

## Don't Hand-Roll

| Problem | Don't Build | Use Instead | Why |
|---------|-------------|-------------|-----|
| HMAC-SHA256 signing | Custom crypto | `hmac` + `sha2` + `hex` crates | Cryptographic correctness is critical; these are well-audited |
| JSON serialization | Manual string building | `serde_json` with derive macros | Correct escaping, type safety, error handling |
| HTTP client | Raw TCP + TLS | `reqwest` with `rustls` | TLS, connection pooling, redirect handling, timeout management |
| WebSocket management | Raw frame handling | `tokio-tungstenite` | Protocol-level ping/pong, fragmentation, close handling |
| Order ID generation | Manual counter | Existing `OrderIdGenerator` from Phase 1 | Already tested, collision-free, fits Bybit's 36-char limit |

**Key insight:** The order book array implementation and the rate limiter ARE worth hand-rolling -- they are simple (30-100 lines each), performance-critical, and have no complex edge cases that a library would handle better.

## Common Pitfalls

### Pitfall 1: Incorrect Tick Size in Configuration

**What goes wrong:** The `config.toml` has `tick_size = 0.01` but Bybit BTCUSDT linear perpetual actually uses `tick_size = 0.10` as of 2026-02-15 (verified via live API query). All price-to-tick conversions produce 10x too many ticks, and the array-indexed book is 10x larger than needed.
**Why it happens:** Bybit changed BTCUSDT tick size from 0.01 to 0.10 (multiple announcements in Sep-Dec 2025). The Phase 1 research documented 0.01.
**How to avoid:** Fix `config.toml` to `tick_size = 0.10`. Better: query `GET /v5/market/instruments-info` at startup and validate/override the configured tick_size against the exchange's authoritative value.
**Warning signs:** Prices parse to very large tick counts. Array indices are sparse (lots of empty levels between populated ones).

### Pitfall 2: Applying Deltas Before First Snapshot

**What goes wrong:** Delta messages arrive before the initial snapshot after subscribing. Applying deltas without a baseline produces garbage book state.
**Why it happens:** Network timing -- deltas can arrive before or interleaved with the snapshot response.
**How to avoid:** The `BookMaintainer` must buffer/discard all messages until the first snapshot is received and applied. Only then begin processing deltas. The `is_initialized` flag on the book gates this.
**Warning signs:** Book shows negative quantities, missing levels, or NaN metrics immediately after connection.

### Pitfall 3: Sequence Gap Goes Undetected

**What goes wrong:** A delta with `u` value that skips over one or more expected updates arrives. If applied naively, the book is missing intermediate state changes and is now inconsistent.
**Why it happens:** Network packet loss, WebSocket reconnection, or Bybit server-side issues.
**How to avoid:** Track `last_update_id`. On each delta, verify `delta.u == last_update_id + 1` (or appropriate gap check). On gap detection, request a fresh snapshot via REST `GET /v5/market/orderbook?category=linear&symbol=BTCUSDT&limit=50` and reinitialize the book. Also detect `u=1` (server restart) which requires full overwrite.
**Warning signs:** Book state diverges from periodic REST snapshot comparison. Spread becomes unrealistically wide or negative.
**Important nuance:** The official Bybit docs do NOT explicitly document monotonic `u` increment for level 50 data. The docs say "if you receive a new snapshot message, reset your local orderbook." The safest approach: (a) reset on any new snapshot, (b) treat `u=1` as server restart, (c) periodically compare against REST snapshot for drift detection.

### Pitfall 4: REST Order Submission Treated as Synchronous

**What goes wrong:** The code assumes `POST /v5/order/create` returning `retCode: 0` means the order is filled or even active. It only means the exchange ACCEPTED the request. The order may still be rejected by the matching engine.
**Why it happens:** The Bybit docs explicitly state "This request is asynchronous so please use the websocket to confirm the order status."
**How to avoid:** On successful REST response, transition order to `Sent` state. Only transition to `Acked` when the private WebSocket order stream confirms the order is `New`. Only transition to `Filled` when a fill message arrives.
**Warning signs:** Orders appear stuck in intermediate states. Position reconciliation shows discrepancies.

### Pitfall 5: Clock Drift Causes Authentication Failures

**What goes wrong:** REST API calls fail with authentication errors because `timestamp` header is outside the `recv_window` tolerance.
**Why it happens:** The clock offset computed in Phase 1 drifts over time. Windows system clocks can drift several seconds per hour.
**How to avoid:** Re-sync clock periodically (every 5-10 minutes). Use the already-implemented `server_time_ms()` function from `feed::clock` for all timestamps. Set `recv_window_ms = 5000` (already configured).
**Warning signs:** Intermittent 401/authentication errors on REST calls, especially after running for >30 minutes.

### Pitfall 6: Self-Match Prevention Fails Under Race Conditions

**What goes wrong:** A bid is submitted at or above the best ask (or vice versa), creating a self-trade. While Bybit has server-side SMP (CancelBySmp), relying on it wastes rate limit budget and creates unnecessary order churn.
**Why it happens:** Between reading the book's best ask and submitting the bid, the market moves and the ask drops below the intended bid price.
**How to avoid:** Client-side pre-check: never submit bid >= best_ask or ask <= best_bid. Use a safety margin of 1 tick. Accept that this is a heuristic -- the exchange SMP is the safety net. Configure Bybit SMP as `CancelTaker` (preserve resting maker orders).
**Warning signs:** Orders being cancelled with `cancelType: CancelBySmp`. Excessive order churn.

### Pitfall 7: Rate Limiter Off-By-One at Window Boundary

**What goes wrong:** The rate limiter allows exactly 10 requests in a 1-second window, but if the window boundary falls between two rapid requests, the 11th may still get through and trigger error 10006.
**Why it happens:** Bybit uses a rolling window, but the local implementation may use a fixed window.
**How to avoid:** Implement a sliding window (circular buffer of timestamps) and leave a safety margin -- limit to 8 requests/sec instead of 10, giving 20% headroom. Monitor the `X-Bapi-Limit-Status` response header to track actual remaining quota.
**Warning signs:** Occasional error 10006 responses despite rate limiting appearing to work.

### Pitfall 8: Demo Trading 7-Day Order Retention

**What goes wrong:** After 7 days of running, historical order queries return empty results because Demo Trading only retains orders for 7 days.
**Why it happens:** Bybit documentation states "Orders generated in demo trading keep 7 days."
**How to avoid:** Maintain local order history in the application. Do not rely solely on exchange for historical order state. This is relevant for position reconciliation.
**Warning signs:** Position reconciliation drifts because exchange order history is incomplete.

## Code Examples

### Example 1: Bybit REST API Order Submission

```rust
// Source: Bybit V5 Place Order (https://bybit-exchange.github.io/docs/v5/order/create-order)
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceOrderRequest {
    pub category: &'static str,     // "linear"
    pub symbol: String,              // "BTCUSDT"
    pub side: String,                // "Buy" or "Sell"
    pub order_type: String,          // "Limit" or "Market"
    pub qty: String,                 // "0.001" (string, not number)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<String>,       // "69100.0" (required for Limit)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_in_force: Option<String>, // "GTC", "IOC", "FOK", "PostOnly"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_link_id: Option<String>, // Our OrderIdGenerator output (max 36 chars)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reduce_only: Option<bool>,
    pub position_idx: u8,            // 0 for one-way mode
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceOrderResult {
    pub order_id: String,
    pub order_link_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiResponse<T> {
    pub ret_code: i32,
    pub ret_msg: String,
    pub result: T,
    pub time: u64,
}
```

### Example 2: Bybit REST API Order Amendment

```rust
// Source: Bybit V5 Amend Order (https://bybit-exchange.github.io/docs/v5/order/amend-order)
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AmendOrderRequest {
    pub category: &'static str,     // "linear"
    pub symbol: String,
    // Either orderId or orderLinkId required
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_link_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qty: Option<String>,         // Amend quantity (preserves queue priority on reduction)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<String>,       // Amend price (loses queue priority)
}
// Note: Only unfilled or partially filled orders can be amended.
// Size reduction preserves queue priority. Price change does NOT.
// If amend fails, fall back to cancel + replace as two separate operations.
```

### Example 3: Position Reconciliation

```rust
// Source: Bybit V5 Position/List (https://bybit-exchange.github.io/docs/v5/position)
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionInfo {
    pub symbol: String,
    pub side: String,             // "Buy", "Sell", or "None"
    pub size: String,             // Position size as string
    pub avg_price: String,        // Average entry price
    pub position_value: String,   // Notional value
    pub unrealised_pnl: String,
    pub cum_realised_pnl: String,
    pub leverage: String,
    pub position_status: String,  // "Normal", "Liq", "Adl"
}

// Reconciliation: GET /v5/position/list?category=linear&symbol=BTCUSDT
// Compare internal position tracking against exchange-reported position.
// Run every 30-60 seconds. Log warning on mismatch.
// If mismatch persists for 2+ cycles, trust exchange and reset internal state.
```

### Example 4: Trade Feed Message (Public WebSocket)

```rust
// Source: Bybit V5 Public Trade (https://bybit-exchange.github.io/docs/v5/websocket/public/trade)
// Topic: "publicTrade.BTCUSDT"
// Push: real-time

#[derive(Debug, Deserialize)]
pub struct TradeMessage {
    pub topic: String,           // "publicTrade.BTCUSDT"
    #[serde(rename = "type")]
    pub msg_type: String,        // "snapshot"
    pub ts: u64,                 // System timestamp ms
    pub data: Vec<TradeData>,    // Array of trades (up to 1024 per message)
}

#[derive(Debug, Deserialize)]
pub struct TradeData {
    #[serde(rename = "T")]
    pub timestamp: u64,          // Execution timestamp ms
    pub s: String,               // Symbol
    #[serde(rename = "S")]
    pub side: String,            // "Buy" or "Sell" (taker side)
    pub v: String,               // Quantity traded (string)
    pub p: String,               // Execution price (string)
    pub i: String,               // Trade ID
    #[serde(rename = "BT")]
    pub is_block_trade: bool,    // Block trade indicator
    pub seq: u64,                // Cross sequence number
    #[serde(rename = "L")]
    pub tick_direction: Option<String>, // Price direction (perps/futures only)
}
```

### Example 5: Ticker Feed Message (Public WebSocket)

```rust
// Source: Bybit V5 Public Ticker (https://bybit-exchange.github.io/docs/v5/websocket/public/ticker)
// Topic: "tickers.BTCUSDT"
// Push: 100ms for linear perpetuals
// Behavior: first message is snapshot, subsequent are delta (missing fields = unchanged)

#[derive(Debug, Deserialize)]
pub struct TickerMessage {
    pub topic: String,           // "tickers.BTCUSDT"
    #[serde(rename = "type")]
    pub msg_type: String,        // "snapshot" or "delta"
    pub ts: u64,                 // System timestamp ms
    pub cs: u64,                 // Cross sequence
    pub data: TickerData,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TickerData {
    pub symbol: Option<String>,
    pub last_price: Option<String>,
    pub mark_price: Option<String>,
    pub index_price: Option<String>,
    pub bid1_price: Option<String>,  // Best bid
    pub bid1_size: Option<String>,
    pub ask1_price: Option<String>,  // Best ask
    pub ask1_size: Option<String>,
    pub funding_rate: Option<String>,
    pub next_funding_time: Option<String>,
    pub open_interest: Option<String>,
    pub volume24h: Option<String>,
    pub turnover24h: Option<String>,
    pub high_price24h: Option<String>,
    pub low_price24h: Option<String>,
    pub prev_price24h: Option<String>,
}
// Note: In delta messages, fields not present = unchanged from last snapshot.
// All fields are Option<String> to handle this.
```

### Example 6: Raw Binary Message Log Format

```rust
// Custom format: [8B timestamp_nanos][4B msg_len][msg_len B raw_message]
// No framing overhead beyond the 12-byte header per message.
// Reader can seek by scanning headers.

use std::io::{BufWriter, Write};
use std::fs::OpenOptions;
use std::time::SystemTime;

pub struct RawMessageLogger {
    writer: BufWriter<std::fs::File>,
}

impl RawMessageLogger {
    pub fn new(path: &str) -> std::io::Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        Ok(Self {
            writer: BufWriter::with_capacity(64 * 1024, file), // 64KB buffer
        })
    }

    pub fn log_message(&mut self, raw: &[u8]) -> std::io::Result<()> {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("time before epoch")
            .as_nanos() as u64;
        self.writer.write_all(&nanos.to_le_bytes())?;
        self.writer.write_all(&(raw.len() as u32).to_le_bytes())?;
        self.writer.write_all(raw)?;
        Ok(())
    }

    pub fn flush(&mut self) -> std::io::Result<()> {
        self.writer.flush()
    }
}
```

### Example 7: HMAC-SHA256 Signing Implementation

```rust
// Source: Bybit V5 Integration Guide (https://bybit-exchange.github.io/docs/v5/guide)
use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// Sign a Bybit V5 API request.
/// For POST: payload = json body string
/// For GET: payload = query string (without leading ?)
pub fn sign_request(
    timestamp_ms: u64,
    api_key: &str,
    api_secret: &str,
    recv_window: u64,
    payload: &str,
) -> String {
    // Construct: timestamp + api_key + recv_window + payload
    let to_sign = format!("{}{}{}{}", timestamp_ms, api_key, recv_window, payload);

    let mut mac = HmacSha256::new_from_slice(api_secret.as_bytes())
        .expect("HMAC can take key of any size");
    mac.update(to_sign.as_bytes());

    // Convert to lowercase hex
    hex::encode(mac.finalize().into_bytes())
}
```

## Bybit V5 API Reference (Phase 2 Specific)

### REST Endpoints Used in Phase 2

| Endpoint | Method | Auth | Purpose | Rate Limit |
|----------|--------|------|---------|------------|
| `/v5/order/create` | POST | Yes | Place new order | 10/s (linear, base tier) |
| `/v5/order/amend` | POST | Yes | Amend existing order | 10/s |
| `/v5/order/cancel` | POST | Yes | Cancel order | 20/s |
| `/v5/order/realtime` | GET | Yes | Query active orders | Not specified |
| `/v5/position/list` | GET | Yes | Position reconciliation | Not specified |
| `/v5/market/orderbook` | GET | No | Snapshot for re-snapshot recovery | 600/5s per IP |
| `/v5/market/instruments-info` | GET | No | Verify tick_size at startup | 600/5s per IP |

### WebSocket Topics Used in Phase 2

| Topic | Type | Push Freq | Purpose |
|-------|------|-----------|---------|
| `orderbook.50.BTCUSDT` | Public | 20ms | L2 book snapshots + deltas (existing from Phase 1) |
| `publicTrade.BTCUSDT` | Public | Real-time | Trade feed for signal computation (FEED-04) |
| `tickers.BTCUSDT` | Public | 100ms | Ticker for funding rate, mark price (FEED-04) |

### Private WebSocket (for order tracking)

**Authentication:**
```json
{
    "op": "auth",
    "args": ["api_key", expires_timestamp, "signature"]
}
```
Where signature = HMAC-SHA256(`"GET/realtime{expires}"`, api_secret), lowercase hex.

**Order status topic:** Subscribe to `order` topic after authentication.

### Key Order Parameters

| Parameter | Value | Notes |
|-----------|-------|-------|
| `category` | `"linear"` | Always for BTCUSDT perpetual |
| `positionIdx` | `0` | One-way mode (simplest) |
| `timeInForce` | `"GTC"`, `"IOC"`, `"PostOnly"` | GTC for passive, IOC for aggressive, PostOnly for maker-only |
| `smpType` | `"CancelTaker"` | Recommended: preserve resting maker orders |
| `orderLinkId` | Output of `OrderIdGenerator::next_id()` | Max 36 chars, maps to our internal order ID |

### Error Codes Relevant to Phase 2

| Code | Message | Cause | Handling |
|------|---------|-------|----------|
| 10006 | "Too many visits!" | Rate limit exceeded | Back off, retry after `X-Bapi-Limit-Reset-Timestamp` |
| 10001 | "params error" | Invalid request body | Check serialization, field names |
| 110001 | "Order does not exist" | Cancel/amend on nonexistent order | Order may have already filled/cancelled |
| 110012 | "Order qty remaining" issue | Amend quantity issue | Fall back to cancel + replace |
| 170131 | "Margin not enough" | Insufficient demo margin | Request more demo funds |

### BTCUSDT Instrument Specifications (Verified 2026-02-15)

| Parameter | Value | Source |
|-----------|-------|--------|
| tickSize | 0.10 | Live API: `GET /v5/market/instruments-info` |
| minPrice | 0.10 | Live API |
| maxPrice | 1,999,999.80 | Live API |
| minOrderQty | 0.001 | Live API |
| maxOrderQty | 1,190.000 | Live API |
| maxMktOrderQty | 119.000 | Live API |
| qtyStep | 0.001 | Live API |
| minNotionalValue | 5 | Live API |
| priceScale | 2 | Live API (2 decimal places in price strings) |
| leverageFilter | 1-100x | Live API |
| fundingInterval | 480 min (8h) | Live API |

**Critical:** The current `config.toml` has `tick_size = 0.01` which is WRONG. It must be updated to `tick_size = 0.10`.

## State of the Art

| Old Approach | Current Approach | When Changed | Impact |
|--------------|------------------|--------------|--------|
| BTCUSDT tick_size = 0.01 | tick_size = 0.10 | Sep-Dec 2025 (multiple Bybit announcements) | All price-to-tick math changes; 10x fewer ticks per dollar; config must be updated |
| WebSocket Trade API for Demo | REST-only for Demo Trading | Documented as of Jan 2025 | Must use REST for order submission in Demo Trading; adds latency vs WS |
| rate limit: 10 orders/sec (base) | 20/s for create (linear), 10/s for amend | Verified Feb 2026 | Linear create limit is 20/s, not 10/s as stated in requirements; provides more headroom |

**Note on rate limits:** The research revealed that linear order creation has a 20/s limit at UTA2.0 Pro tier, but the Demo Trading base tier is documented as 10/s. The RISK-07 requirement states 10/s which aligns with the conservative assumption. Use 10/s as the limit and monitor via response headers.

**Deprecated/outdated:**
- `tick_size = 0.01` for BTCUSDT: Was correct pre-September 2025. Now 0.10.
- Relying solely on `u` field for gap detection: Official docs do not guarantee monotonic increment for level 50. Periodic REST comparison is the robust approach.

## Open Questions

1. **Is `u` field monotonically incrementing for orderbook.50 deltas?**
   - What we know: Official docs guarantee `u=1` means server restart. The `seq` field is described for cross-level comparison. Docs say "if you receive a new snapshot message, reset your local orderbook."
   - What's unclear: Whether consecutive delta messages always have `u_new == u_old + 1` for level 50. This is documented for level 200+ but not explicitly for level 50.
   - Recommendation: Track `u` values and log gaps. Implement periodic REST snapshot comparison (every 30-60 seconds) as the authoritative drift detection. If `u` gaps are observed, trigger re-snapshot. This is the belt-and-suspenders approach.

2. **Private WebSocket authentication timing with Demo Trading**
   - What we know: Private WebSocket at `wss://stream-demo.bybit.com/v5/private` requires auth. The auth signature uses `GET/realtime{expires}`.
   - What's unclear: Whether the `expires` timestamp has the same clock sync requirement as REST, and the exact window tolerance.
   - Recommendation: Use `server_time_ms() + 10000` (10 seconds ahead) for the expires parameter. If auth fails, re-sync clock and retry.

3. **Order amend failure modes on Demo Trading**
   - What we know: Amend preserves queue priority on size reduction. Cannot amend filled/cancelled orders.
   - What's unclear: Whether Demo Trading has any additional restrictions on amend operations not present in live trading.
   - Recommendation: Implement cancel-replace as fallback. If amend returns an unexpected error, cancel the original order and place a new one.

4. **Optimal re-snapshot recovery strategy**
   - What we know: REST `GET /v5/market/orderbook?limit=50` provides a fresh snapshot. The WebSocket will also eventually send a new snapshot (especially after reconnection).
   - What's unclear: Whether requesting a REST snapshot during active WebSocket delivery causes consistency issues (REST snapshot may be slightly older than the latest delta).
   - Recommendation: On gap detection, set `is_initialized = false`, discard subsequent deltas, request REST snapshot, apply it as new baseline, resume delta processing. The REST snapshot's `u` value establishes the new baseline for gap tracking.

5. **Reference price reset strategy for array book**
   - What we know: With 10,000 levels per side at tick=0.10, we have $1,000 of range per side. BTC moves ~$500-2000/day.
   - What's unclear: How often reference price reset will be needed in practice, and what the cost is (must zero the arrays).
   - Recommendation: Set threshold at 80% of array bounds (8,000 ticks from ref). On trigger, recenter to current mid-price. Use `memset` (or Rust equivalent `fill`) to zero arrays -- this is very fast for 160KB. Log the event. Expect this at most once per 4-8 hours of continuous operation.

## Sources

### Primary (HIGH confidence)
- Live API query: `GET /v5/market/instruments-info?category=linear&symbol=BTCUSDT` -- tick_size=0.10 confirmed (2026-02-15)
- Live API query: `GET /v5/market/orderbook?category=linear&symbol=BTCUSDT&limit=50` -- 50-level depth spans ~226 ticks (2026-02-15)
- [Bybit V5 Place Order](https://bybit-exchange.github.io/docs/v5/order/create-order) -- Required params, timeInForce values, market order IOC conversion
- [Bybit V5 Amend Order](https://bybit-exchange.github.io/docs/v5/order/amend-order) -- Queue priority preservation on size reduction confirmed
- [Bybit V5 Cancel Order](https://bybit-exchange.github.io/docs/v5/order/cancel-order) -- Cancel params, async nature
- [Bybit V5 Rate Limits](https://bybit-exchange.github.io/docs/v5/rate-limit) -- Per-UID limits: 10/s create (base), 10/s amend, 20/s cancel; error 10006; response headers
- [Bybit V5 Integration Guide](https://bybit-exchange.github.io/docs/v5/guide) -- HMAC signing procedure: `timestamp + api_key + recv_window + payload`
- [Bybit V5 Demo Trading](https://bybit-exchange.github.io/docs/v5/demo) -- WS Trade not supported, 7-day order retention, REST-only order submission
- [Bybit V5 Orderbook WebSocket](https://bybit-exchange.github.io/docs/v5/websocket/public/orderbook) -- Delta rules, `u=1` handling, push frequencies, re-snapshot behavior
- [Bybit V5 Public Trade WebSocket](https://bybit-exchange.github.io/docs/v5/websocket/public/trade) -- Trade message format, up to 1024 trades per message
- [Bybit V5 Ticker WebSocket](https://bybit-exchange.github.io/docs/v5/websocket/public/ticker) -- Snapshot/delta behavior, 100ms push for linear
- [Bybit V5 Enum Reference](https://bybit-exchange.github.io/docs/v5/enum) -- Order status values: New, PartiallyFilled, Filled, Cancelled, Rejected
- [Bybit V5 Self-Match Prevention](https://bybit-exchange.github.io/docs/v5/smp) -- CancelMaker, CancelTaker, CancelBoth modes
- [Bybit V5 WebSocket Connect](https://bybit-exchange.github.io/docs/v5/ws/connect) -- Private auth: `GET/realtime{expires}` HMAC signature
- [Bybit V5 Open Orders](https://bybit-exchange.github.io/docs/v5/order/open-order) -- GET /v5/order/realtime, order status values
- [Bybit V5 Position List](https://bybit-exchange.github.io/docs/v5/position) -- GET /v5/position/list, response fields
- [Bybit V5 REST Orderbook](https://bybit-exchange.github.io/docs/v5/market/orderbook) -- GET /v5/market/orderbook for re-snapshot, limit 1-500 for linear

### Secondary (MEDIUM confidence)
- [WK Selph - How to Build a Fast Limit Order Book](https://gist.github.com/halfelf/db1ae032dc34278968f8bf31ee999a25) -- Array-indexed design rationale, O(1) lookup pattern
- [Low-Latency Logging in Rust](https://ochagavia.nl/blog/low-latency-logging-in-rust/) -- SPSC queue logging, deferred I/O, timestamp strategies
- [Rust State Machine Patterns](https://hoverbear.org/blog/rust-state-machine-pattern/) -- Enum-based state machine design
- [hftbacktest](https://github.com/nkaz001/hftbacktest) -- Reference Rust HFT project with Bybit L2 book support
- [tiagosiebler/orderbooks](https://github.com/tiagosiebler/orderbooks) -- Reference Node.js Bybit orderbook maintenance

### Tertiary (LOW confidence)
- Bybit tick size change announcements (Sep-Dec 2025) -- Multiple announcements exist but individual pages returned 403; the API query confirms the outcome
- Exact `u` field monotonicity for level 50 data -- Not explicitly documented; inferred from general behavior

## Metadata

**Confidence breakdown:**
- Order book architecture: HIGH -- array-indexed design validated against live Bybit data (226 ticks for 50 levels, 10K array provides 44x headroom)
- Bybit REST API: HIGH -- all endpoints, signing, rate limits verified against official V5 documentation
- Bybit feed maintenance: MEDIUM -- `u` field gap detection for level 50 not explicitly documented; periodic REST comparison compensates
- Order lifecycle: HIGH -- enum-based state machine matches Bybit's documented order statuses (New, PartiallyFilled, Filled, Cancelled, Rejected)
- Raw logging: MEDIUM -- binary format design is standard practice but not verified against any specific library
- Rate limiting: HIGH -- limits and error codes verified against official docs; response headers documented for monitoring

**Critical config fix required:** `config.toml` tick_size must change from 0.01 to 0.10.

**Research date:** 2026-02-15
**Valid until:** 2026-03-15 (Bybit API is stable; tick size changes are announced in advance)
