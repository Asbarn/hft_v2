# Phase 4: Paper Trading Engine and Signal Infrastructure - Research

**Researched:** 2026-02-16
**Domain:** Signal computation (OFI, microprice, EWMA vol, book imbalance), queue-based fill simulation, paper trading engine
**Confidence:** HIGH

## Summary

Phase 4 introduces two orthogonal subsystems: (1) a signal computation engine that transforms raw book/trade data into actionable trading signals, and (2) a paper trading engine that simulates order fills locally against live market data without touching the exchange. Both are foundational for the Avellaneda-Stoikov strategy (Phase 5) and must be validated before risking capital.

The signal subsystem computes microprice (already exists in BookMetrics), raw OFI (Cont et al. 2014), stationarized log-OFI (Wang et al. 2021), EWMA realized volatility (fast/slow), and multi-level book imbalance. All signals aggregate into a single `BookSignals` struct computed once per tick. EWMA estimators require a warmup period where they use SMA initialization before the exponential weighting becomes meaningful; strategies must be gated behind `is_warm()` checks.

The paper trading subsystem maintains a shadow order list that mirrors what the strategy would send to the exchange. Fill simulation uses a queue-based model: when a paper order is placed, it assumes back-of-queue position (queue_ahead = total displayed quantity at that price level). A fill occurs only when cumulative traded volume at that level exceeds the queue-ahead quantity, with an additional non-adverse fill probability reduction (30-50% of fills that clear the queue are actually fillable, per Lalor & Swishchuk 2024). This is conservative by design -- paper trading should underperform rather than overperform live trading.

A critical constraint: Bybit provides L2 (aggregated depth) data, not L3 (order-by-order). Queue position estimation from L2 data is inherently approximate. The back-of-queue assumption is the most conservative approach and appropriate for simulation validation. Additionally, the existing ArrayOrderBook has no method to iterate N levels deep -- this must be added to support top-5 and top-10 imbalance signals.

**Primary recommendation:** Build signals as a pure struct (`BookSignals`) computed from `ArrayOrderBook` + previous state, with each estimator encapsulated in its own struct with `is_warm()` gate. Build the paper trading engine as a separate mode that replaces the `ExecutionEngine` + `QuoteManager` path with a `PaperExecutionEngine` that simulates fills locally using a `ShadowOrderBook`.

## Standard Stack

### Core (already in Cargo.toml, no new dependencies needed)
| Library | Version | Purpose | Why Standard |
|---------|---------|---------|--------------|
| tokio | 1.49 | Async runtime, timers | Already in use |
| serde / serde_json | 1.0 | Serialization for trade log | Already in use |
| tracing | 0.1 | Structured logging for audit trail | Already in use |
| tokio-util | 0.7 | CancellationToken | Already in use |

### No New Dependencies Needed
| Instead of | Why Not Needed |
|------------|----------------|
| `ta` crate (technical analysis) | EWMA is trivial to implement: `sigma2 = lambda * sigma2_prev + (1-lambda) * r2`. Hand-rolling is better because we need tick-space returns, warmup gating, and no allocation. |
| `ewma` crate | Same reason -- our EWMA is 5 lines of math, but needs custom warmup logic and i64 tick-space integration |
| `csv` crate for trade logging | JSON lines via serde_json is simpler, structured, and already used. Trade log is append-only. |
| `rand` crate | Latency injection uses deterministic configurable delay, not random. If randomization needed later, `fastrand` (no-std) is better. |

**No changes to Cargo.toml required for Phase 4.**

## Architecture Patterns

### Recommended Project Structure (New Files)
```
src/
├── signals/
│   ├── mod.rs              # BookSignals aggregate struct, SignalEngine
│   ├── ofi.rs              # OfiEstimator: raw OFI + stationarized log-OFI
│   ├── volatility.rs       # EwmaVolEstimator: fast + slow realized volatility
│   ├── book_imbalance.rs   # Multi-level book imbalance (top-5, top-10)
│   └── funding.rs          # FundingRateMonitor from ticker stream
│
├── paper/
│   ├── mod.rs              # Paper trading mode wiring
│   ├── shadow_order.rs     # Shadow order list and queue position tracking
│   ├── fill_sim.rs         # Queue-based fill simulation engine
│   ├── pnl.rs              # P&L tracker (per-strategy + aggregate)
│   └── trade_log.rs        # Audit trail: orders, fills, cancels with timestamps
│
├── book/
│   ├── book.rs             # (extend: add top_n_bids/asks iterators)
│   └── ...                 # (existing files unchanged)
│
├── config/
│   └── settings.rs         # (extend: add [signals] and [paper] config sections)
│
├── engine/
│   └── mod.rs              # (extend: add paper trading mode branch)
│
└── lib.rs                  # (extend: add signals and paper modules)
```

### Pattern 1: BookSignals as Immutable Snapshot
**What:** A single `BookSignals` struct aggregating all signals, computed once per strategy tick. Consumed immutably by all strategies and the stats output. Each individual estimator (OFI, volatility, etc.) is a separate struct with mutable state, but they produce an immutable `BookSignals` on each tick.
**When to use:** Every strategy tick. The signal engine takes a book reference + trade buffer + ticker state, updates all estimators, and produces `BookSignals`.
**Why:** Single allocation per tick, no redundant computation, clear ownership.

```rust
/// All signals computed for a single tick. Immutable once created.
pub struct BookSignals {
    /// Microprice in tick-space (f64 for sub-tick precision)
    pub microprice: f64,
    /// Raw Order Flow Imbalance (Cont et al. 2014)
    pub raw_ofi: f64,
    /// Stationarized OFI using log-transform (Wang et al. 2021)
    pub log_ofi: f64,
    /// EWMA realized volatility - fast (lambda ~0.86)
    pub vol_fast: f64,
    /// EWMA realized volatility - slow (lambda ~0.94)
    pub vol_slow: f64,
    /// Book imbalance at top-5 levels: (sum_bid_qty - sum_ask_qty) / (sum_bid_qty + sum_ask_qty)
    pub imbalance_5: f64,
    /// Book imbalance at top-10 levels
    pub imbalance_10: f64,
    /// Current funding rate (from ticker stream)
    pub funding_rate: Option<f64>,
    /// Next funding settlement time (ms since epoch)
    pub next_funding_time: Option<u64>,
    /// Whether all signal estimators are warm (safe to trade on)
    pub all_warm: bool,
}
```

### Pattern 2: EWMA Estimator with Warmup Gate
**What:** Each EWMA estimator has a warmup period during which it collects samples for SMA initialization. After warmup, it switches to exponential weighting. The `is_warm()` method gates strategy execution.
**When to use:** For any EWMA-based signal (volatility fast/slow). The warmup period is `ceil(1 / (1 - lambda))` samples, which for lambda=0.94 is ~17 samples and for lambda=0.86 is ~8 samples.
**Why:** Cold EWMA values are dominated by the initial condition and not reflective of actual volatility. Trading on cold values leads to mis-sized quotes.

```rust
pub struct EwmaVolEstimator {
    /// Decay factor (e.g., 0.94 for slow, 0.86 for fast)
    lambda: f64,
    /// Current variance estimate (sigma-squared)
    variance: f64,
    /// Number of updates received
    count: u64,
    /// Number of updates required before warm
    warmup_count: u64,
    /// SMA accumulator during warmup: sum of squared returns
    warmup_sum_sq: f64,
    /// Previous mid-price for return computation (in ticks)
    prev_mid_ticks: Option<i64>,
}

impl EwmaVolEstimator {
    pub fn new(lambda: f64) -> Self {
        // warmup_count = ceil(1 / (1 - lambda))
        let warmup = (1.0 / (1.0 - lambda)).ceil() as u64;
        Self {
            lambda,
            variance: 0.0,
            count: 0,
            warmup_count: warmup,
            warmup_sum_sq: 0.0,
            prev_mid_ticks: None,
        }
    }

    pub fn update(&mut self, mid_ticks: i64) {
        if let Some(prev) = self.prev_mid_ticks {
            let r = (mid_ticks - prev) as f64;  // return in ticks
            let r2 = r * r;

            self.count += 1;

            if self.count <= self.warmup_count {
                // SMA initialization phase
                self.warmup_sum_sq += r2;
                self.variance = self.warmup_sum_sq / self.count as f64;
            } else {
                // EWMA update: sigma2 = lambda * sigma2_prev + (1 - lambda) * r2
                self.variance = self.lambda * self.variance + (1.0 - self.lambda) * r2;
            }
        }
        self.prev_mid_ticks = Some(mid_ticks);
    }

    pub fn is_warm(&self) -> bool {
        self.count >= self.warmup_count
    }

    /// Current volatility estimate (standard deviation in ticks)
    pub fn volatility(&self) -> f64 {
        self.variance.max(0.0).sqrt()
    }
}
```

### Pattern 3: OFI from Book Deltas (Cont et al. 2014)
**What:** The Order Flow Imbalance is computed incrementally from consecutive best-bid/ask price+quantity observations. For each tick, compute the change in bid-side and ask-side "pressure" based on whether the price improved, stayed the same, or deteriorated.
**When to use:** Every time the book is updated (every strategy tick). Requires storing previous BBO state.

The OFI formula captures four effects per tick:

```rust
/// Incremental OFI computation from Cont et al. 2014.
///
/// delta_bid:
///   if bid_price > prev_bid_price:  +bid_qty          (new, better bid)
///   if bid_price == prev_bid_price: +(bid_qty - prev_bid_qty)  (size change at same price)
///   if bid_price < prev_bid_price:  -prev_bid_qty     (bid retreated)
///
/// delta_ask:
///   if ask_price < prev_ask_price:  -ask_qty          (new, better ask -- pressure on sellers)
///   if ask_price == prev_ask_price: -(ask_qty - prev_ask_qty)  (size change at same price)
///   if ask_price > prev_ask_price:  +prev_ask_qty     (ask retreated)
///
/// raw_ofi = delta_bid - delta_ask
///
/// Stationarized log-OFI (Wang et al. 2021):
///   Replace each quantity q in the formula with ln(1 + q) before computing.
///   This makes the indicator more robust to extreme size variations and
///   achieves R-squared ~84-86% for mid-price prediction vs ~33-43% for raw OFI.

pub struct OfiEstimator {
    prev_bid_price: Option<i64>,  // ticks
    prev_bid_qty: Option<u64>,    // lots
    prev_ask_price: Option<i64>,  // ticks
    prev_ask_qty: Option<u64>,    // lots
    cumulative_raw_ofi: f64,
    cumulative_log_ofi: f64,
}
```

### Pattern 4: Shadow Order Book for Paper Trading
**What:** A `ShadowOrderBook` maintains a list of paper orders (shadow orders) alongside the real book data. Each shadow order tracks: side, price, quantity, creation timestamp, and estimated queue-ahead quantity. Fill simulation checks each shadow order against cumulative traded volume at its price level.
**When to use:** Paper trading mode only. Replaces the `ExecutionEngine` path.

```rust
pub struct ShadowOrder {
    pub id: String,
    pub side: Side,
    pub price: Price,
    pub qty: Quantity,
    pub created_at: u64,        // ms since epoch
    pub queue_ahead: u64,       // lots ahead in queue when order was placed
    pub cum_traded_at_level: u64, // cumulative traded volume at this price since order placed
}

pub struct FillSimulator {
    /// Active shadow orders
    orders: Vec<ShadowOrder>,
    /// Non-adverse fill probability (0.3-0.5 per SIM-02)
    fill_probability: f64,
    /// Configurable latency injection (ms)
    latency_ms: u64,
}
```

### Pattern 5: Paper Trading as Alternative Engine Mode
**What:** The main strategy loop checks a config flag (`mode = "paper"` vs `mode = "live"`) and routes through either the real `ExecutionEngine` + `QuoteManager` path or the `PaperExecutionEngine` + `FillSimulator` path. Both paths consume the same `QuoteIntent` from the strategy.
**When to use:** Controlled by config. Paper mode for Phase 4 validation; live mode for production.

```rust
// In the strategy loop:
match config.mode {
    TradingMode::Paper => {
        paper_engine.reconcile_quotes(&intent, &book, timestamp);
        paper_engine.simulate_fills(&book, &trade_buffer, timestamp);
        pnl_tracker.update(&paper_engine.drain_fills());
    }
    TradingMode::Live => {
        quote_manager.reconcile(&intent, &mut execution_engine, best_bid, best_ask).await?;
    }
}
```

### Pattern 6: ArrayOrderBook Multi-Level Access
**What:** Extend `ArrayOrderBook` with methods to iterate the top-N bid and ask levels. Currently the book only exposes `best_bid()`, `best_ask()`, `best_bid_qty()`, `best_ask_qty()`, and `qty_at_bid(price)` / `qty_at_ask(price)`. For top-5/10 imbalance, we need `top_n_bids(n)` and `top_n_asks(n)`.
**Implementation:** Starting from `best_bid_offset`, scan forward through the bids array collecting non-zero levels until N are found. Same pattern for asks.

```rust
impl ArrayOrderBook {
    /// Return up to `n` best bid levels as (price, quantity) pairs.
    /// Prices are in descending order (best first).
    pub fn top_n_bids(&self, n: usize) -> Vec<(Price, Quantity)> {
        let mut result = Vec::with_capacity(n);
        if self.best_bid_offset >= BOOK_DEPTH {
            return result;
        }
        let mut idx = self.best_bid_offset;
        while idx < BOOK_DEPTH && result.len() < n {
            if self.bids[idx].as_raw() > 0 {
                result.push((self.bid_idx_to_price(idx), self.bids[idx]));
            }
            idx += 1;
        }
        result
    }

    /// Return up to `n` best ask levels as (price, quantity) pairs.
    /// Prices are in ascending order (best first).
    pub fn top_n_asks(&self, n: usize) -> Vec<(Price, Quantity)> {
        let mut result = Vec::with_capacity(n);
        if self.best_ask_offset >= BOOK_DEPTH {
            return result;
        }
        let mut idx = self.best_ask_offset;
        while idx < BOOK_DEPTH && result.len() < n {
            if self.asks[idx].as_raw() > 0 {
                result.push((self.ask_idx_to_price(idx), self.asks[idx]));
            }
            idx += 1;
        }
        result
    }
}
```

**Important:** These methods allocate a `Vec`. For the hot path, consider a stack-allocated `ArrayVec<[(Price, Quantity); 10]>` or pass a mutable slice to fill. However, at 100ms tick rate this is negligible. Optimize in Phase 6 if needed.

### Anti-Patterns to Avoid
- **Computing OFI from snapshots instead of deltas:** The Cont OFI formula requires consecutive BBO observations. If you compute it from two full book snapshots, you miss intermediate changes. Use the strategy tick's BBO readings which are consecutive by construction (100ms apart).
- **Trading on cold EWMA values:** Never produce a `QuoteIntent` when `all_warm == false` in `BookSignals`. The warmup gate must be enforced in the strategy, not just logged.
- **Storing OFI as a cumulative value without windowing:** Raw cumulative OFI grows without bound. Either (a) compute per-tick OFI and use it directly, or (b) maintain a rolling window of per-tick values and sum the window. The roadmap says "computed per tick" so use per-tick values.
- **Using f64 for queue position tracking:** Queue-ahead quantities should be tracked in u64 lots to match the book's Quantity type. Only convert to f64 at the fill probability computation boundary.
- **Simulating fills without latency injection:** SIM-04 requires 50-200ms configurable latency. An order placed at time T should not be eligible for fills until time T + latency_ms. Without this, paper trading overstates performance by assuming instantaneous order placement.

## Don't Hand-Roll

| Problem | Don't Build | Use Instead | Why |
|---------|-------------|-------------|-----|
| EWMA volatility | Custom windowed variance | Standard EWMA formula: `sigma2 = lambda * sigma2 + (1-lambda) * r2` | Well-proven, O(1) per update, no buffer needed after warmup |
| Log-transform for stationarized OFI | Custom normalization | `ln(1 + qty)` on each quantity term before OFI computation | Directly from Wang et al. 2021, achieves 84-86% R-squared |
| Microprice | New computation | Existing `BookMetrics::microprice` already computed | Already implemented and tested in Phase 2 |
| Trade log format | Custom binary format | JSON Lines (one JSON object per line, appended) | Human-readable, trivially parseable, serde_json already available |
| Configurable latency | Complex timing model | Simple `tokio::time::sleep(Duration::from_millis(latency_ms))` or timestamp comparison | Paper trading doesn't need nanosecond precision |

**Key insight:** All the signal math is simple enough to hand-roll (5-20 lines each). The complexity is in the integration: making sure all estimators update in the right order, share the right state, and gate correctly. The `BookSignals` aggregate pattern handles this.

## Common Pitfalls

### Pitfall 1: OFI Sign Convention Confusion
**What goes wrong:** The OFI signal has the wrong sign, causing the strategy to lean into adverse flow instead of away from it.
**Why it happens:** The Cont formula has four terms with indicator functions. The bid-side delta is positive when the bid improves (bullish), and the ask-side delta is negative when the ask improves (bearish). Getting the signs wrong on any of the four cases flips the signal.
**How to avoid:** Test with synthetic book data: create a scenario where only bids are increasing (clearly bullish), verify OFI is positive. Create a scenario where only asks are decreasing (also bullish), verify OFI is positive. Test the retreating cases too.
**Warning signs:** Strategy quotes in the wrong direction during trending markets.

### Pitfall 2: EWMA Warmup Not Gated
**What goes wrong:** Strategy starts quoting immediately with volatile/meaningless volatility estimates, leading to either extremely wide or extremely tight quotes.
**Why it happens:** The first EWMA update after a single return yields variance = r^2 of that single return, which could be 0 (no movement) or huge (one big tick).
**How to avoid:** `BookSignals.all_warm` must be false until ALL EWMA estimators report `is_warm() == true`. The strategy loop must check this and refuse to produce a `QuoteIntent` until warm. Log "warming up: X/Y estimators ready" periodically.
**Warning signs:** Huge P&L swing in the first seconds of operation; volatility estimate 10x-100x different from steady-state value.

### Pitfall 3: Queue Position Over-Optimism with L2 Data
**What goes wrong:** Paper trading shows much better fill rates than live trading because the queue model underestimates how many orders are ahead.
**Why it happens:** L2 data shows aggregate quantity at each level, not individual orders. When you "place" a paper order, you set queue_ahead = displayed_qty. But the real queue may have hidden orders, iceberg orders, and your queue position degrades as new orders arrive.
**How to avoid:** Use the back-of-queue assumption (queue_ahead = full displayed quantity). Apply the non-adverse fill probability reduction (30-50%). Accept that paper trading will underestimate fills, which is safer than overestimating.
**Warning signs:** Paper trading P&L significantly better than Phase 5 live trading P&L.

### Pitfall 4: Missing Trade Volume Tracking per Price Level
**What goes wrong:** Fill simulation doesn't track cumulative traded volume at each price level, so it can't determine when a shadow order would have been filled.
**Why it happens:** The existing `TradeBuffer` stores trades globally but doesn't partition by price level. The fill simulator needs per-level volume tracking.
**How to avoid:** In `FillSimulator`, maintain a `HashMap<i64, u64>` (price_ticks -> cumulative_traded_lots) that accumulates trade volume at each price level since each shadow order was placed. When `cum_traded_at_level > queue_ahead`, the order fills.
**Warning signs:** Shadow orders never filling, or filling on the wrong price movements.

### Pitfall 5: Funding Rate Not Parsed as Numeric
**What goes wrong:** Funding rate signal is stored as `Option<String>` in `TickerState` but the strategy needs `f64`. Parsing errors or None values during settlement windows cause panics or missed signals.
**Why it happens:** Bybit sends funding rate as a string (e.g., "0.0001"). During settlement transitions, the value may be absent or change format.
**How to avoid:** `TickerState` already has `funding_rate_f64()` which returns `Option<f64>`. Use this in the signal engine. Treat `None` as "unknown" rather than zero.
**Warning signs:** Panics on `unwrap()`, inventory cost calculations that ignore funding.

### Pitfall 6: Latency Injection Applied at the Wrong Point
**What goes wrong:** Latency is injected as a sleep in the event loop, blocking all signal computation and fill checking during the delay.
**Why it happens:** Naive implementation does `sleep(latency_ms)` before processing each order.
**How to avoid:** Latency should be a timestamp check, not a sleep. When a shadow order is created, set `eligible_at = now_ms + latency_ms`. During fill simulation, skip orders where `now_ms < eligible_at`. This is non-blocking.
**Warning signs:** Strategy loop running at lower frequency in paper mode vs live mode; signals updating less frequently.

### Pitfall 7: P&L Tracked in Dollars Instead of Ticks
**What goes wrong:** Floating-point drift in P&L accumulation over thousands of fills leads to incorrect daily loss limit decisions.
**Why it happens:** Converting to dollars on every fill and accumulating introduces rounding errors.
**How to avoid:** Track P&L in ticks (i64). P&L per fill = (fill_price_ticks - entry_price_ticks) * qty_lots * direction_sign. Convert to dollars only for display. This is consistent with the existing `RiskManager.daily_pnl_ticks` pattern.
**Warning signs:** Displayed P&L doesn't match manual calculation from trade log.

## Code Examples

### Order Flow Imbalance (Cont et al. 2014 + Wang et al. 2021)

```rust
// Source: Cont, Kukanov, Stoikov (2014) "The Price Impact of Order Book Events"
// and Wang et al. (2021) "High-frequency Statistical Arbitrage Strategy
// Based on Stationarized Order Flow Imbalance"

pub struct OfiEstimator {
    prev_bid_price: Option<i64>,
    prev_bid_qty: Option<u64>,
    prev_ask_price: Option<i64>,
    prev_ask_qty: Option<u64>,
}

impl OfiEstimator {
    pub fn new() -> Self {
        Self {
            prev_bid_price: None,
            prev_bid_qty: None,
            prev_ask_price: None,
            prev_ask_qty: None,
        }
    }

    /// Update with current BBO and return (raw_ofi, log_ofi) for this tick.
    /// Returns None if this is the first observation.
    pub fn update(
        &mut self,
        bid_price: i64,
        bid_qty: u64,
        ask_price: i64,
        ask_qty: u64,
    ) -> Option<(f64, f64)> {
        let result = if let (Some(pb), Some(qb), Some(pa), Some(qa)) = (
            self.prev_bid_price,
            self.prev_bid_qty,
            self.prev_ask_price,
            self.prev_ask_qty,
        ) {
            // Raw OFI: delta_bid - delta_ask
            let delta_bid = if bid_price > pb {
                bid_qty as f64
            } else if bid_price == pb {
                (bid_qty as f64) - (qb as f64)
            } else {
                -(qb as f64)
            };

            let delta_ask = if ask_price < pa {
                -(ask_qty as f64)
            } else if ask_price == pa {
                (ask_qty as f64) - (qa as f64)
            } else {
                qa as f64
            };

            let raw_ofi = delta_bid - delta_ask;

            // Log-OFI (Wang et al. 2021): replace qty with ln(1 + qty)
            let log_delta_bid = if bid_price > pb {
                (1.0 + bid_qty as f64).ln()
            } else if bid_price == pb {
                (1.0 + bid_qty as f64).ln() - (1.0 + qb as f64).ln()
            } else {
                -(1.0 + qb as f64).ln()
            };

            let log_delta_ask = if ask_price < pa {
                -(1.0 + ask_qty as f64).ln()
            } else if ask_price == pa {
                (1.0 + ask_qty as f64).ln() - (1.0 + qa as f64).ln()
            } else {
                (1.0 + qa as f64).ln()
            };

            let log_ofi = log_delta_bid - log_delta_ask;

            Some((raw_ofi, log_ofi))
        } else {
            None
        };

        self.prev_bid_price = Some(bid_price);
        self.prev_bid_qty = Some(bid_qty);
        self.prev_ask_price = Some(ask_price);
        self.prev_ask_qty = Some(ask_qty);

        result
    }
}
```

### EWMA Realized Volatility with Warmup

```rust
// Source: RiskMetrics methodology (J.P. Morgan 1996)
// Lambda values from Alexander et al. (2023) crypto portfolio analysis
// Fast: lambda=0.86 (responsive, ~8 sample warmup)
// Slow: lambda=0.94 (smooth, ~17 sample warmup)

pub struct EwmaVolEstimator {
    lambda: f64,
    variance: f64,
    count: u64,
    warmup_count: u64,
    warmup_sum_sq: f64,
    prev_mid_ticks: Option<i64>,
}

impl EwmaVolEstimator {
    pub fn new(lambda: f64) -> Self {
        let warmup = (1.0 / (1.0 - lambda)).ceil() as u64;
        Self {
            lambda, variance: 0.0, count: 0,
            warmup_count: warmup, warmup_sum_sq: 0.0,
            prev_mid_ticks: None,
        }
    }

    pub fn update(&mut self, mid_ticks: i64) {
        if let Some(prev) = self.prev_mid_ticks {
            let r = (mid_ticks - prev) as f64;
            let r2 = r * r;
            self.count += 1;

            if self.count <= self.warmup_count {
                self.warmup_sum_sq += r2;
                self.variance = self.warmup_sum_sq / self.count as f64;
            } else {
                self.variance = self.lambda * self.variance + (1.0 - self.lambda) * r2;
            }
        }
        self.prev_mid_ticks = Some(mid_ticks);
    }

    #[inline]
    pub fn is_warm(&self) -> bool { self.count >= self.warmup_count }

    #[inline]
    pub fn volatility(&self) -> f64 { self.variance.max(0.0).sqrt() }

    #[inline]
    pub fn variance(&self) -> f64 { self.variance.max(0.0) }
}
```

### Queue-Based Fill Simulation

```rust
// Source: Back-of-queue assumption standard in market microstructure
// Non-adverse fill reduction: Lalor & Swishchuk (2024)
// "Market Simulation under Adverse Selection"

pub struct ShadowOrder {
    pub id: String,
    pub side: Side,
    pub price: Price,
    pub qty: Quantity,
    pub created_at: u64,
    pub eligible_at: u64,        // created_at + latency_ms (SIM-04)
    pub queue_ahead_lots: u64,   // displayed qty at level when order placed (SIM-01)
}

pub struct SimulatedFill {
    pub order_id: String,
    pub side: Side,
    pub price: Price,
    pub qty: Quantity,
    pub fill_time: u64,
}

impl FillSimulator {
    /// Check if any shadow orders should fill, given current book and recent trades.
    ///
    /// For each active shadow order:
    /// 1. Skip if now_ms < eligible_at (latency not elapsed, SIM-04)
    /// 2. Accumulate traded volume at the order's price level
    /// 3. If cumulative_traded > queue_ahead, the order has reached the front
    /// 4. Apply non-adverse fill probability (SIM-02):
    ///    - Only fill with probability fill_probability (0.3-0.5)
    ///    - Deterministic approach: fill if cum_traded > queue_ahead / fill_probability
    ///    This is equivalent to requiring ~2-3x the volume to fill, modeling the
    ///    fact that many fills that "clear the queue" are adverse (price moved through)
    pub fn check_fills(
        &mut self,
        trades: &[Trade],
        now_ms: u64,
    ) -> Vec<SimulatedFill> {
        // ... implementation
    }
}
```

### Multi-Level Book Imbalance

```rust
// Source: Standard limit order book imbalance metric
// Extended to multiple depth levels for richer signal

/// Compute book imbalance at top-N levels.
/// Returns (sum_bid_qty - sum_ask_qty) / (sum_bid_qty + sum_ask_qty), range [-1, 1].
pub fn compute_imbalance_n(book: &ArrayOrderBook, n: usize) -> f64 {
    let bids = book.top_n_bids(n);
    let asks = book.top_n_asks(n);

    let sum_bid: u64 = bids.iter().map(|(_, q)| q.as_raw()).sum();
    let sum_ask: u64 = asks.iter().map(|(_, q)| q.as_raw()).sum();

    let total = sum_bid + sum_ask;
    if total == 0 {
        return 0.0;
    }
    (sum_bid as f64 - sum_ask as f64) / total as f64
}
```

### P&L Tracking

```rust
// Source: Standard mark-to-market P&L computation

pub struct PnlTracker {
    /// Net position in lots (signed: positive = long)
    position: i64,
    /// Volume-weighted average entry price in ticks (f64 for precision)
    avg_entry_ticks: f64,
    /// Cumulative realized P&L in ticks
    realized_pnl_ticks: i64,
    /// Trade counter
    trade_count: u64,
}

impl PnlTracker {
    pub fn on_fill(&mut self, side: Side, price_ticks: i64, qty_lots: u64) {
        let signed_qty = match side {
            Side::Buy => qty_lots as i64,
            Side::Sell => -(qty_lots as i64),
        };

        // If the fill reduces position, realize P&L
        if (self.position > 0 && signed_qty < 0) || (self.position < 0 && signed_qty > 0) {
            let closed_qty = signed_qty.unsigned_abs().min(self.position.unsigned_abs());
            let direction = if self.position > 0 { 1i64 } else { -1i64 };
            let pnl = direction * (price_ticks - self.avg_entry_ticks.round() as i64)
                * closed_qty as i64;
            self.realized_pnl_ticks += pnl;
        }

        // Update position and average entry
        let new_position = self.position + signed_qty;
        if new_position == 0 {
            self.avg_entry_ticks = 0.0;
        } else if new_position.signum() != self.position.signum() {
            // Position flipped: new entry at fill price
            self.avg_entry_ticks = price_ticks as f64;
        } else if new_position.unsigned_abs() > self.position.unsigned_abs() {
            // Position increased: weighted average entry
            let old_value = self.avg_entry_ticks * self.position.unsigned_abs() as f64;
            let new_value = price_ticks as f64 * qty_lots as f64;
            self.avg_entry_ticks = (old_value + new_value) / new_position.unsigned_abs() as f64;
        }
        // If position decreased, avg_entry stays the same

        self.position = new_position;
        self.trade_count += 1;
    }

    pub fn unrealized_pnl_ticks(&self, current_mid_ticks: i64) -> i64 {
        if self.position == 0 { return 0; }
        let direction = if self.position > 0 { 1i64 } else { -1i64 };
        direction * (current_mid_ticks - self.avg_entry_ticks.round() as i64)
            * self.position.unsigned_abs() as i64
    }
}
```

### Trade Log Audit Trail

```rust
// Source: Standard trade logging for regulatory and debugging purposes

use serde::Serialize;

#[derive(Serialize)]
pub struct TradeLogEntry {
    pub timestamp_ms: u64,
    pub event_type: &'static str,  // "ORDER", "FILL", "CANCEL"
    pub order_id: String,
    pub side: String,
    pub price_ticks: i64,
    pub qty_lots: u64,
    pub position_after: i64,
    pub realized_pnl_ticks: i64,
    pub unrealized_pnl_ticks: i64,
    /// Signal values at time of event
    pub microprice: f64,
    pub raw_ofi: f64,
    pub vol_fast: f64,
    pub vol_slow: f64,
}

// Append to file as JSON Lines (one JSON object per line):
// {"timestamp_ms":1708123456789,"event_type":"FILL",...}
// {"timestamp_ms":1708123456890,"event_type":"ORDER",...}
```

## Configuration Design

### New Config Sections
```toml
[signals]
# EWMA fast volatility decay factor (responsive to recent moves)
ewma_fast_lambda = 0.86
# EWMA slow volatility decay factor (smooths over longer horizon)
ewma_slow_lambda = 0.94
# Book imbalance depth levels
imbalance_levels = [5, 10]

[paper]
# Trading mode: "paper" or "live"
mode = "paper"
# Queue-based fill simulation: non-adverse fill probability (SIM-02)
# Range: 0.3-0.5. Lower = more conservative. Default 0.5.
fill_probability = 0.5
# Simulated round-trip latency in milliseconds (SIM-04)
# Simulates non-colocated Bybit API latency
latency_ms = 100
# Trade log output file path
trade_log_path = "./data/paper_trades.jsonl"
```

## State of the Art

| Old Approach | Current Approach | When Changed | Impact |
|--------------|------------------|--------------|--------|
| Fixed-spread quoting without signals | Signal-informed spread (vol, OFI) | Industry standard since 2010s | Strategies that adapt to market conditions outperform fixed strategies |
| Simple tick-counting for volatility | EWMA with dual time horizons | RiskMetrics 1996, crypto-validated 2023 | Fast lambda catches regime changes, slow lambda gives baseline |
| Full-position-queue fill simulation | Back-of-queue with adverse fill reduction | Lalor & Swishchuk 2024 | Paper trading no longer overestimates performance |
| Raw OFI (non-stationary) | Log-transformed stationarized OFI | Wang et al. 2021 | R-squared improvement from ~33-43% to 84-86% for mid-price prediction |
| Cumulative book imbalance (BBO only) | Multi-level imbalance (top-5, top-10) | Standard in HFT since 2015+ | Deeper imbalance captures order flow that BBO misses |

**Deprecated/outdated:**
- Using raw (non-stationarized) OFI alone: log-OFI dramatically outperforms. Still compute raw OFI for comparison, but rely on log-OFI for signal.
- Assuming front-of-queue fills in paper trading: leads to unrealistically good paper P&L that doesn't translate to live.

## Codebase Integration Points

### Existing Code to Extend

1. **`ArrayOrderBook` (book/book.rs):** Add `top_n_bids(n)` and `top_n_asks(n)` methods. The existing `best_bid_offset` / `best_ask_offset` provide the starting points for scanning.

2. **`BookMetrics` (book/metrics.rs):** The existing `microprice` and `imbalance` fields overlap with signals. `BookSignals` should consume `BookMetrics` and add the additional signal dimensions. Consider extending `BookMetrics` or having `BookSignals` wrap it.

3. **`TickerState` (feed/ticker_state.rs):** Already parses `funding_rate` and `next_funding_time` from the ticker stream. The signal engine reads these directly -- no modification needed.

4. **`TradeBuffer` (feed/trade_buffer.rs):** Already stores the last 1024 trades with `(timestamp, price, qty, side)`. The fill simulator needs to process recent trades to track volume at specific price levels. Use `TradeBuffer::iter()` to scan trades since each shadow order's creation time.

5. **`Strategy` enum (strategy/mod.rs):** `on_tick()` currently takes `BookMetrics`. It will need to take `BookSignals` (or `BookSignals` contains `BookMetrics`). The warmup gate should be checked before `on_tick()`.

6. **`engine/mod.rs` (run_strategy_loop):** The main loop needs a mode switch. In paper mode, replace `QuoteManager::reconcile()` with `PaperExecutionEngine::reconcile()` and add fill simulation + P&L tracking. The stats output branch needs to include signal values.

7. **`config/settings.rs`:** Add `SignalsConfig` and `PaperConfig` structs to the `Config` struct.

### Shared State Architecture

The current architecture uses `Arc<Mutex<ArrayOrderBook>>` shared between the feed task and strategy loop. Phase 4 does NOT change this pattern. The signal engine runs inside the strategy loop, reading the book under lock (briefly), computing signals, and releasing the lock.

For paper trading, the `TradeBuffer` and `TickerState` are currently owned by the feed task and not shared. Phase 4 needs to share them (or channel their data) to the strategy loop for:
- `TradeBuffer`: fill simulation needs recent trades per price level
- `TickerState`: funding rate signal needs current ticker data

Options:
1. **Share via `Arc<Mutex<>>`**: Same pattern as the book. Simple, consistent.
2. **Channel**: Feed sends trade/ticker events to strategy loop. More decoupled but adds complexity.

**Recommendation:** Use `Arc<Mutex<>>` for both, matching the existing book pattern. The lock duration is microseconds (read a few fields).

## Open Questions

1. **Non-Adverse Fill Probability Calibration**
   - What we know: Lalor & Swishchuk found ~80% adverse fill rates in CME futures, recommending p=0.2. Our requirement says 30-50%.
   - What's unclear: Whether crypto perpetuals on Bybit have the same adverse fill characteristics as CME futures. Crypto markets are less liquid but have wider spreads.
   - Recommendation: Start with `fill_probability = 0.5` (the most generous in the allowed range). Calibrate against live trading results in Phase 5.

2. **OFI at L2 vs L3 Granularity**
   - What we know: Bybit provides aggregated L2 depth (50 levels), not order-by-order L3. The Cont OFI formula was designed for L1/BBO data.
   - What's unclear: Whether computing OFI from L2 BBO provides the same predictive power as the original paper's L3 data.
   - Recommendation: Compute OFI from BBO (L1 equivalent from L2 data). This is what the original formula uses. Multi-level OFI extension is a Phase 5+ optimization.

3. **Warmup Duration in Real Markets**
   - What we know: EWMA warmup is ceil(1/(1-lambda)) = ~17 ticks for slow, ~8 for fast. At 100ms tick rate, warmup is ~2 seconds.
   - What's unclear: Whether 2 seconds is sufficient for meaningful volatility estimates after engine restart, especially during volatile markets.
   - Recommendation: Use a higher warmup floor (e.g., 50 ticks = 5 seconds minimum) to ensure the SMA initialization captures enough market variance. Make configurable.

4. **Trade Log Rotation**
   - What we know: JSON Lines trade log will grow indefinitely.
   - What's unclear: Whether to implement log rotation in Phase 4 or defer.
   - Recommendation: Defer rotation. Include date in filename (`paper_trades_20260216.jsonl`). Manual rotation via config restart is sufficient for paper trading validation.

## Sources

### Primary (HIGH confidence)
- Existing codebase analysis: all source files read directly, types/interfaces verified from code
- Cont, Kukanov, Stoikov (2014) "The Price Impact of Order Book Events" - Journal of Financial Econometrics 12(1):47-88 -- OFI formula and linear price impact model
- Wang et al. (2021) "High-frequency Statistical Arbitrage Strategy Based on Stationarized Order Flow Imbalance" - Procedia Computer Science -- log-OFI transform achieving 84-86% R-squared
- RiskMetrics (J.P. Morgan 1996) - EWMA volatility formula: sigma2 = lambda * sigma2 + (1-lambda) * r2
- Bybit V5 API docs: orderbook.50 subscription, ticker stream funding rate fields

### Secondary (MEDIUM confidence)
- Lalor & Swishchuk (2024) "Market Simulation under Adverse Selection" (arXiv:2409.12721) -- adverse fill probability p=0.2 for CME futures, adapted to 0.3-0.5 for crypto
- Alexander et al. (2023) "Assessing EWMA models for crypto portfolios" (Quantitative Finance) -- lambda 0.94 and 0.925 for crypto, adapted to 0.86/0.94 fast/slow pair
- Databento blog: "Getting queue position from L2 and order book data" -- L2 queue estimation methodology and limitations
- hftbacktest documentation: queue probability models (square, log, power) -- validated queue modeling approaches

### Tertiary (LOW confidence)
- Exact warmup floor recommendation (50 ticks) -- engineering judgment, needs validation
- Non-adverse fill probability for crypto perpetuals (0.3-0.5) -- extrapolated from CME futures research, crypto may differ significantly
- VPIN calibration for crypto perpetuals -- noted as lacking established parameters in roadmap research, deferred to empirical tuning

## Metadata

**Confidence breakdown:**
- Signal computation (OFI, microprice, EWMA): HIGH - well-established academic formulas with clear implementations
- Book imbalance extension: HIGH - trivial extension of existing ArrayOrderBook, patterns already established
- Queue-based fill simulation: MEDIUM - the queue model is well-understood but L2-only data introduces approximation; back-of-queue is conservative
- Paper trading integration: HIGH - architectural patterns clear from existing engine/mod.rs, clean mode switch
- Funding rate monitoring: HIGH - TickerState already parses funding data, just needs typed accessor in signals
- P&L tracking: HIGH - standard mark-to-market computation, consistent with existing tick-based arithmetic

**Research date:** 2026-02-16
**Valid until:** 2026-03-16 (stable domain, formulas are decades old, only Bybit API could change)
