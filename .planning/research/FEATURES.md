# Feature Research

**Domain:** High-frequency crypto trading engine (Rust, Bybit perpetual futures)
**Researched:** 2026-02-15
**Confidence:** MEDIUM (based on training data domain knowledge; WebSearch/WebFetch unavailable for verification)

> **Confidence note:** All findings derive from training data knowledge of HFT systems, crypto exchange APIs, academic market microstructure literature, and production trading system patterns. WebSearch and WebFetch were unavailable during this research session. Recommendations should be validated against current Bybit API documentation and recent HFT engineering resources before implementation.

---

## Feature Landscape

### Table Stakes (Users Expect These)

"User" here means the developer/operator running the engine. Missing any of these means the engine cannot function as a paper-trading-ready HFT system.

#### 1. Market Data Infrastructure

| Feature | Why Expected | Complexity | Notes |
|---------|--------------|------------|-------|
| WebSocket L2 orderbook feed (Bybit) | Cannot trade without book data; L2 depth required for all three strategies | MEDIUM | Bybit provides 25/50/200 level snapshots + delta updates. Need robust reconnection logic. |
| Orderbook maintenance (snapshot + delta apply) | Raw deltas are useless without correct local book state; stale book = catastrophic signal errors | HIGH | Must handle sequence gaps, re-snapshot on desync. This is where most exchange connector bugs live. |
| Trade/ticker feed ingestion | Momentum and scalping need last-trade data; market making needs trade flow for adverse selection | LOW | Simpler than book maintenance -- append-only stream. |
| Normalized market data types | All strategies consume the same book/trade types; raw exchange JSON must be parsed once into zero-copy structs | MEDIUM | Define `OrderBook`, `BookLevel`, `Trade`, `Ticker` types. Parse from Bybit JSON into fixed-layout structs. |
| Feed health monitoring | Stale data = phantom signals = phantom P&L in paper trading; must detect and halt on feed death | MEDIUM | Track last-update timestamp per feed. Alert/kill if gap exceeds threshold (e.g., 5s for active market, configurable). |
| Message parsing (<5us target) | Hot-path budget allocates 5us to parsing; slower parsing blows the 50us tick-to-order budget | HIGH | Use `simd-json` or hand-rolled parser. Avoid `serde_json` on hot path. Pre-allocate parse buffers. |

#### 2. Signal Infrastructure (Shared Computation Layer)

| Feature | Why Expected | Complexity | Notes |
|---------|--------------|------------|-------|
| Microprice calculation | Core fair-value estimate consumed by all three strategies; without it, quoting/entry levels are blind | LOW | `microprice = (bid * ask_qty + ask * bid_qty) / (bid_qty + ask_qty)` at top-of-book. O(1) per tick. |
| Order Flow Imbalance (OFI) -- raw | Measures directional pressure from book changes; fundamental signal for momentum and market making | MEDIUM | Track `delta_bid_qty` and `delta_ask_qty` across ticks. Requires previous book state comparison. |
| OFI stationarized (Wang et al. 2021) | Raw OFI is non-stationary and noisy; stationarized version has stronger linear relationship with mid-price moves | MEDIUM | Normalize by rolling mean/std of OFI. EWMA-based normalization keeps it O(1). |
| Multi-level OFI | Top-of-book OFI misses depth dynamics; multi-level (top 5-10) captures broader pressure | MEDIUM | Sum OFI across N levels with decay weights. More informative but slightly more compute. |
| VPIN (Volume-synchronized PIN) | Measures flow toxicity -- probability of informed trading. Critical for market-making spread widening and kill switch | HIGH | Requires volume bucketing, trade classification (bulk volume classification or tick rule), rolling window of N buckets. Most complex signal. |
| EWMA volatility (fast/slow) | Spread sizing in market making, regime detection, position sizing all need volatility estimate | LOW | Two EWMA trackers (e.g., alpha=0.06 fast, alpha=0.01 slow). O(1) update per tick. Well-understood. |
| Book imbalance signals | Bid/ask size ratios at multiple levels; quick read on immediate directional pressure | LOW | `imbalance = bid_qty / (bid_qty + ask_qty)` at top N levels. Trivial computation. |
| Signal computation pipeline (<10us) | Budget is 10us for all signals combined; must be achievable with zero-alloc EWMA/incremental updates | HIGH | Architecture concern: signals must share state efficiently. Struct-of-arrays layout, not array-of-structs. |

#### 3. Strategy Engine

| Feature | Why Expected | Complexity | Notes |
|---------|--------------|------------|-------|
| Avellaneda-Stoikov market making | Core strategy #1. Computes optimal bid/ask quotes given inventory, volatility, risk aversion | HIGH | Requires: reservation price calculation, optimal spread formula, inventory penalty. Parameters: gamma (risk aversion), sigma (volatility), T (horizon), k (order arrival intensity). |
| Momentum trading (signal-based with OFI confirmation) | Core strategy #2. Composite signal entry with confirmation filters | MEDIUM | Combine trend, OFI, volume signals into composite score. Entry when score exceeds threshold AND OFI confirms direction. Simpler than market making. |
| Scalping (mean-reversion) | Core strategy #3. Z-score deviation capture with ultra-tight exits | MEDIUM | Track microprice deviation from EWMA, enter on extreme z-scores, exit on reversion. Requires fast position management. |
| Strategy trait/enum interface | Strategies must be pluggable (enum dispatch for zero-cost) with common lifecycle: on_book_update, on_trade, generate_orders | MEDIUM | Enum dispatch (not dyn Trait) for hot-path. Common `StrategyAction` return type (Vec of order intents). |
| Per-strategy position tracking | Each strategy must track its own position, P&L, and exposure independently | MEDIUM | Separate `StrategyState` per strategy. Aggregate view for risk layer. |
| Strategy parameter configuration | All strategy parameters must be exposed via TOML config, not hardcoded | LOW | Serde deserialization of strategy params from config file. Validated at startup. |

#### 4. Strategy Orchestration

| Feature | Why Expected | Complexity | Notes |
|---------|--------------|------------|-------|
| Market regime detection | Strategies perform differently in different regimes; running market-making in a trending crash is catastrophic | HIGH | Classify into: QuietLiquid, Trending, Volatile, Illiquid, Toxic. Use spread, volatility, VPIN, volume as inputs. Can be rule-based v1 (no ML). |
| Regime-based strategy routing | Enable/disable/adjust strategies based on detected regime | MEDIUM | Routing table: e.g., market making ON in QuietLiquid, OFF in Toxic. Momentum ON in Trending. Configurable. |
| Strategy priority/conflict resolution | When multiple strategies want to trade the same instrument, who wins? | MEDIUM | Priority ordering + aggregate position limits. Market making is continuous; momentum/scalping are opportunistic. |
| Orchestrator event loop | Single-threaded loop: receive tick -> update book -> compute signals -> run strategies -> check risk -> emit orders | MEDIUM | This IS the hot path. Must be the thinnest possible coordinator. No allocation, no branching on rare paths. |

#### 5. Risk Management

| Feature | Why Expected | Complexity | Notes |
|---------|--------------|------------|-------|
| Per-strategy position limits | Prevent any single strategy from accumulating excessive exposure | LOW | Max position size per strategy. Checked before order emission. Simple comparison. |
| Aggregate position limits | Total cross-strategy exposure must be bounded | LOW | Sum of absolute positions across strategies vs. max. |
| Max drawdown limit (per-strategy and aggregate) | Stop trading before losses become catastrophic | MEDIUM | Track peak equity, current equity, drawdown = (peak - current) / peak. Halt at threshold. |
| Fat-finger / order sanity checks | Prevent obviously wrong orders: absurd size, price far from market, wrong side | LOW | Pre-flight checks: order size < max, price within N% of mid, side matches intent. |
| Kill switch (manual and automatic) | Immediate halt of all trading activity; non-negotiable safety feature | MEDIUM | Automatic triggers: max drawdown, VPIN threshold, feed death, rapid loss. Manual: CLI command or signal. Must cancel all pending orders. |
| Rate limit awareness | Bybit has API rate limits; exceeding them = temporary ban = lost market data = cascade failure | MEDIUM | Track order submission rate. Throttle or queue when approaching limits. Different limits for different endpoints. |
| Order rate limiting | Prevent strategy bugs from spamming thousands of orders per second | LOW | Simple counter with time window. Alert if exceeded. |

#### 6. Order Management

| Feature | Why Expected | Complexity | Notes |
|---------|--------------|------------|-------|
| Order lifecycle state machine | Orders have states: Created -> Sent -> Acked -> PartialFill -> Filled / Cancelled / Rejected. Must track all transitions. | MEDIUM | Enum-based state machine. Paper trading simplifies this (no real exchange ack latency variance). |
| Order intent abstraction | Strategies emit "intents" (desired quotes), not raw orders. Execution layer translates to actual order operations. | MEDIUM | Decouples strategy logic from order mechanics. Intent: "I want to be long 0.1 BTC at 50000". Execution: "Cancel existing buy, place new limit at 50000". |
| Cancel/replace logic | Market making requires continuous quote updates; cancel-replace must be atomic and efficient | MEDIUM | For paper trading: immediate cancel-replace. For live: must handle cancel-reject races. Design the abstraction now. |
| Urgency-based order placement | Different situations need different aggression: passive (join bid), normal (at mid), aggressive (cross spread), critical (market order) | MEDIUM | Map urgency levels to price offsets. Market making uses passive. Stop-loss uses critical. |
| Position reconciliation | Internal position state must match "exchange" state (or simulated state in paper mode) | MEDIUM | After every fill, verify internal position matches expected. Halt on discrepancy. |

#### 7. Paper Trading / Simulation

| Feature | Why Expected | Complexity | Notes |
|---------|--------------|------------|-------|
| Queue-based fill simulation | THE differentiating simulation feature. Models queue position for limit orders; fill probability depends on how deep in queue you are. | HIGH | When limit order placed: estimate queue position from current book depth. Fill only when sufficient volume trades through your level AND your queue position. Much more realistic than simple price-crossing. |
| Fill probability modeling | Not all limit orders at a price fill; must model the probability based on queue depth and trade flow | HIGH | Inputs: queue position, volume trading at level, total queue depth. Simplest: pro-rata fill. Better: time-priority with estimated position. |
| Simulated order book integration | Paper orders must live alongside real book data; fills must reflect what would have happened given real market activity | HIGH | Maintain shadow order list. On each trade event, check if trade price matches or crosses any shadow order, then apply queue logic. |
| Simulated latency injection | Real trading has ~1-10ms exchange latency; paper trading with zero latency gives unrealistic edge | MEDIUM | Configurable delay between order intent and order "placement" in simulation. Prevents assuming instant queue-front fills. |
| P&L tracking and reporting | Must track per-strategy and aggregate P&L, win rate, Sharpe, max drawdown, trade count, avg hold time | MEDIUM | Running statistics updated on each fill. Periodic reporting to log/console. End-of-session summary. |
| Trade log / audit trail | Every order, fill, cancel, signal value must be logged for post-session analysis | MEDIUM | Structured logging of all events with timestamps, signal snapshots, strategy state. Essential for debugging strategies. |

#### 8. Observability

| Feature | Why Expected | Complexity | Notes |
|---------|--------------|------------|-------|
| Structured logging (tracing) | Must see what the engine is doing: signal values, strategy decisions, order actions, risk events | MEDIUM | Use `tracing` crate. Span-based logging with levels. Hot-path logging must be zero-cost when disabled (tracing achieves this). |
| Performance metrics (latency histograms) | Must verify the engine meets latency targets; detect degradation | MEDIUM | Track tick-to-order latency, signal compute time, parse time. HDR histogram or simple percentile tracking. |
| Runtime statistics display | Operator needs to see: position, P&L, signal values, regime, strategy states at a glance | LOW | Periodic (1s or 5s) summary line to stdout. Not a GUI -- formatted text output. |
| Health checks | Is the feed alive? Is the event loop running? Are strategies active? | LOW | Simple heartbeat tracking. Log warnings on anomalies. |

#### 9. Configuration

| Feature | Why Expected | Complexity | Notes |
|---------|--------------|------------|-------|
| TOML configuration file | All parameters externalized: strategy params, risk limits, exchange settings, signal params | LOW | Single `config.toml` with sections per component. Loaded and validated at startup. |
| Configuration validation at startup | Catch invalid parameters before the engine starts trading | LOW | Range checks, type checks, cross-field validation (e.g., fast EWMA alpha > slow EWMA alpha). |
| Runtime parameter display | Log the active configuration at startup for audit purposes | LOW | Pretty-print config on startup. Include version/commit hash. |

#### 10. Core Infrastructure

| Feature | Why Expected | Complexity | Notes |
|---------|--------------|------------|-------|
| Lock-free orderbook data structure | Book updates must be <1us; standard HashMap/BTreeMap too slow with allocation overhead | HIGH | Array-based price level storage with price-to-index mapping. Pre-allocated. Sorted by price. |
| SPSC ring buffer | Communication between I/O thread (WebSocket reader) and hot-path event loop without locks | MEDIUM | Single-producer single-consumer lockless queue. Standard HFT pattern. Can use existing crate or hand-roll for zero-dep. |
| Object pool / arena allocator | Avoid heap allocation on hot path for transient objects (order intents, signal snapshots) | MEDIUM | Pre-allocate pool of reusable objects. Reset instead of drop+alloc. |
| Circular buffer for time series | Rolling windows for signals (OFI history, trade history, volatility samples) | LOW | Fixed-size ring buffer with head pointer. O(1) push, O(1) access to recent N items. |
| Fast math utilities | EWMA update, fast log/exp approximation, integer-based price representation | MEDIUM | Avoid f64 division on hot path where possible. Use fixed-point or integer ticks for price comparisons. |
| Timestamp handling (exchange + local) | Correlate exchange timestamps with local monotonic clock; needed for latency measurement and feed staleness | LOW | Use `std::time::Instant` for local, exchange timestamp from message. Track delta. |

---

### Differentiators (Competitive Advantage)

Features that elevate this from "basic trading bot" to "serious HFT engine." Not required for paper trading to function, but significantly improve quality of results and future live-trading readiness.

| Feature | Value Proposition | Complexity | Notes |
|---------|-------------------|------------|-------|
| Queue-position-aware fill simulation | Most paper trading engines use naive price-crossing fills, which massively overestimates market-making profitability. Queue-based simulation gives realistic P&L estimates. | HIGH | This is listed in table stakes because the project requires it, but it IS a differentiator vs. typical systems. The key insight: market making backtest without queue modeling is fiction. |
| VPIN-dynamic risk limits | Rather than static risk limits, dynamically tighten limits when VPIN indicates toxic flow. Prevents the #1 market-making killer: getting picked off by informed traders. | MEDIUM | When VPIN > threshold: widen spreads, reduce position limits, potentially halt market making entirely. Continuous, not binary. |
| Multi-strategy orchestration with regime awareness | Most engines run strategies independently. Regime-aware orchestration prevents conflicting signals and allocates capital to strategies suited to current conditions. | HIGH | Rule-based v1 is achievable. The value is avoiding the "market maker runs during crash" scenario that wipes out months of profits. |
| Stationarized OFI (Wang et al. 2021) | Raw OFI is noisy and non-stationary. Stationarized OFI has empirically stronger predictive power for short-term price moves. Academic edge over naive implementations. | MEDIUM | The academic literature supports this. Implementation is straightforward (rolling normalization) but the insight is non-obvious. |
| Adverse selection awareness in market making | Detect when fills are disproportionately on the wrong side (informed flow). Adjust quotes asymmetrically using OFI skew. | MEDIUM | Track fill-side imbalance. If most fills are on one side, skew reservation price against that side. Barzykin et al. (2025) formalization. |
| CPU-pinned single-threaded hot path | Eliminates context switching, maximizes cache locality. Professional HFT pattern that most hobby engines skip. | MEDIUM | `core_affinity` crate for CPU pinning. Isolate hot-path core from OS scheduler interference. Measurable latency improvement. |
| Criterion benchmarks for signal/strategy pipeline | Continuous performance regression detection. Ensures the <50us budget is maintained as code evolves. | MEDIUM | Benchmark each signal, each strategy, and full pipeline. CI integration prevents performance regressions. |
| Configurable latency injection for simulation realism | Model the fact that real order placement has network latency. Without this, paper trading assumes impossibly fast execution. | LOW | Simple configurable delay (1-10ms) between intent and simulated placement. Small effort, big realism improvement. |
| Hot-path allocation tracking | Detect any accidental heap allocation on the critical path during development/testing | LOW | Use `dhat` or custom allocator wrapper in test builds. Fail tests if hot-path allocates. Prevents performance regressions. |

---

### Anti-Features (Deliberately NOT Building in V1)

| Feature | Why Requested | Why Problematic | Alternative |
|---------|---------------|-----------------|-------------|
| Live order submission to exchange | "Why paper trade when you can trade for real?" | Unvalidated strategies + unproven risk management + bugs = real money loss. Paper trading must prove strategies profitable first. | Queue-based paper simulation over live data. Design the gateway abstraction for v2 live trading. |
| Multi-exchange support | "Arbitrage across exchanges!" | Multiplies complexity (different APIs, different book formats, different rate limits, clock sync). Zero value until single-exchange strategies are proven. | Abstract the exchange gateway trait now, but only implement Bybit. Other exchanges are v2+. |
| GUI / Web dashboard | "I want to see charts and positions in real-time" | Massive engineering effort for a visual layer. Adds latency if embedded. Distracts from core engine quality. | Structured logging + periodic CLI summary output. Post-session analysis in separate tools (Python notebooks, Grafana on exported metrics). |
| Backtesting with historical replay | "Need to backtest before paper trading" | Full backtesting framework is a separate product. Order book replay requires massive data storage. Backtesting market making without queue simulation is misleading. | Paper trade on live data instead. This IS forward-testing, which is more reliable than backtesting for HFT strategies. Historical analysis can be done in separate Python tooling. |
| ML/RL-based parameter optimization | "Use reinforcement learning to tune parameters" | Premature optimization. Need baseline strategy performance data first. RL on top of unproven signals = optimizing noise. | Manual parameter tuning informed by paper trading results. Collect the data now, apply RL in v2 when you have months of signal/P&L data. |
| Database / persistent storage | "Store trade history, market data, etc." | Adds I/O latency on hot path if done synchronously. Async persistence adds complexity. In-memory is sufficient for paper trading sessions. | Log everything to structured files (append-only). Load nothing on startup. Post-session analysis reads logs. |
| Kernel bypass / DPDK networking | "Need the lowest possible latency" | Crypto exchange latency is ~1-10ms over the internet. Kernel bypass saves ~50us on network I/O. The internal engine latency target (<50us) is already well below exchange latency. Diminishing returns. | Standard TCP with tokio. Focus on internal latency (signal computation, strategy logic) where the real edge lives for crypto HFT. |
| Multiple instruments simultaneously | "Trade BTC and ETH at the same time" | Doubles all state management, signal computation, risk management complexity. Cross-instrument correlation adds another dimension. | Single instrument (e.g., BTCUSDT perp) for v1. Prove the pipeline works for one instrument before multiplying. |
| Funding rate arbitrage | "Capture funding rate on perps" | Different strategy class entirely. Requires spot + perp coordination, basis tracking, margin management. Orthogonal to the three core strategies. | Out of scope. Could be a separate strategy module in v2 if the infrastructure supports it. |
| Smart order routing (SOR) | "Route to best venue" | Only one exchange in v1. SOR is meaningless with a single venue. | Not applicable until multi-exchange is added. |
| Auto-recovery from crashes | "Engine should restart and resume trading" | Requires persistent state, position reconciliation with exchange, order recovery. Complex and dangerous if done wrong (double-ordering). | Clean shutdown + manual restart. Log enough state to understand what happened. Automatic recovery is a v2 concern after live trading. |
| Strategy hot-reload | "Change parameters without restarting" | Hot-reloading in a zero-alloc hot path is architecturally complex. Config changes could create inconsistent state mid-tick. | Restart the engine with new config. Paper trading sessions are cheap to restart. Not a concern until live trading. |

---

## Feature Dependencies

```
[WebSocket Feed (Bybit)]
    |
    v
[Message Parser] -----> [Feed Health Monitor]
    |
    v
[Orderbook Maintenance]
    |
    v
[Signal Infrastructure]
    |--- Microprice (requires: book top-of-book)
    |--- OFI raw (requires: book delta tracking)
    |--- OFI stationarized (requires: OFI raw + EWMA normalizer)
    |--- OFI multi-level (requires: book multi-level data)
    |--- VPIN (requires: trade feed + volume bucketing)
    |--- EWMA volatility (requires: microprice or mid-price stream)
    |--- Book imbalance (requires: book top N levels)
    |
    v
[Market Regime Detection] (requires: volatility, VPIN, spread, volume signals)
    |
    v
[Strategy Orchestrator] (requires: regime detection, all signals)
    |--- Avellaneda-Stoikov MM (requires: microprice, volatility, OFI, VPIN, book state)
    |--- Momentum Trading (requires: OFI, trend signal, volume, VPIN filter)
    |--- Scalping (requires: microprice, z-score, book imbalance, regime filter)
    |
    v
[Risk Management Layer] (requires: per-strategy positions, aggregate state, VPIN)
    |--- Per-strategy limits
    |--- Aggregate limits
    |--- Fat-finger checks
    |--- Kill switch (requires: feed health, drawdown tracker, VPIN threshold)
    |
    v
[Order Management] (requires: risk-approved order intents)
    |--- Order intent -> concrete order translation
    |--- Cancel/replace logic
    |--- Urgency-based pricing
    |
    v
[Paper Trading Simulation] (requires: order management, real book data, trade feed)
    |--- Queue position estimation
    |--- Fill probability engine
    |--- Simulated fills -> position updates
    |
    v
[Position & P&L Tracking] (requires: fill events)
    |
    v
[Observability] (cross-cutting: logging, metrics, statistics at every layer)
```

### Dependency Notes

- **Orderbook must exist before signals:** Every signal depends on book state. Book maintenance is the foundation.
- **Signals must exist before strategies:** Strategies consume signals. No point building strategies without the signal layer.
- **Regime detection requires signals:** It classifies based on signal values (volatility, VPIN, spread). Build after signals.
- **Risk requires positions:** Risk checks need to know current exposure. Position tracking feeds risk.
- **Paper simulation requires everything above:** It sits at the bottom of the stack, consuming real data and simulated order state.
- **VPIN is the most complex signal:** Volume bucketing + trade classification + rolling window. Schedule extra time.
- **Kill switch is cross-cutting:** Needs feed health, drawdown tracking, VPIN threshold, manual trigger. Must be able to halt the entire pipeline.

---

## MVP Definition

### Launch With (v1.0 -- Paper Trading Ready)

- [x] **WebSocket L2 book feed from Bybit** -- without data, nothing works
- [x] **Orderbook maintenance with snapshot + delta** -- correct book state is the foundation
- [x] **Trade feed ingestion** -- needed for VPIN and momentum signals
- [x] **Core signal infrastructure** (microprice, OFI raw/stationarized, EWMA volatility, book imbalance) -- strategies need signals
- [x] **VPIN computation** -- critical for market making risk and regime detection
- [x] **At least one strategy fully implemented** (Avellaneda-Stoikov market making) -- proves the pipeline end-to-end
- [x] **Basic risk management** (position limits, fat-finger checks, kill switch) -- safety net
- [x] **Order management with intent abstraction** -- decouples strategy from execution
- [x] **Queue-based paper trading simulation** -- the core deliverable
- [x] **P&L tracking and trade logging** -- must measure strategy performance
- [x] **TOML configuration** -- all parameters externalized
- [x] **Structured logging** -- must be able to debug strategy behavior
- [x] **Single-threaded hot-path event loop** -- the architectural pattern

### Add After Validation (v1.x -- All Three Strategies + Refinement)

- [ ] **Momentum trading strategy** -- add once signal infrastructure and orchestrator are proven
- [ ] **Scalping strategy** -- add once position management for ultra-short holds is validated
- [ ] **Market regime detection** -- add once enough signal history validates the classification rules
- [ ] **Strategy orchestrator with regime routing** -- add once all three strategies exist and regime detection works
- [ ] **VPIN-dynamic risk limits** -- add once baseline VPIN thresholds are calibrated from paper trading data
- [ ] **Adverse selection tracking in fills** -- add once fill data from paper simulation is available to analyze
- [ ] **Multi-level OFI** -- add once single-level OFI is validated against paper P&L
- [ ] **Latency injection in simulation** -- add once basic fill simulation is working and needs realism tuning
- [ ] **Criterion benchmark suite** -- add once the hot path is complete and needs regression protection
- [ ] **Performance metrics (latency histograms)** -- add once the pipeline is complete enough to measure end-to-end

### Future Consideration (v2+)

- [ ] **Live trading with real order submission** -- only after paper trading proves profitability
- [ ] **Multi-exchange support** -- only after single-exchange strategies are stable
- [ ] **Multiple instruments** -- only after single-instrument pipeline is battle-tested
- [ ] **Historical backtesting framework** -- separate tooling, not core engine
- [ ] **RL/ML parameter optimization** -- requires months of paper trading data
- [ ] **Persistent storage / database** -- needed for live trading audit trail
- [ ] **Auto-recovery and state persistence** -- needed for live trading reliability
- [ ] **Web dashboard / monitoring UI** -- nice-to-have once live trading is running

---

## Feature Prioritization Matrix

| Feature | User Value | Implementation Cost | Priority |
|---------|------------|---------------------|----------|
| WebSocket feed + book maintenance | HIGH | MEDIUM | P1 |
| Message parser (<5us) | HIGH | HIGH | P1 |
| Core signal infrastructure | HIGH | MEDIUM | P1 |
| VPIN computation | HIGH | HIGH | P1 |
| Avellaneda-Stoikov market making | HIGH | HIGH | P1 |
| Basic risk management + kill switch | HIGH | MEDIUM | P1 |
| Order intent abstraction | HIGH | MEDIUM | P1 |
| Queue-based fill simulation | HIGH | HIGH | P1 |
| P&L tracking + trade log | HIGH | LOW | P1 |
| TOML configuration | MEDIUM | LOW | P1 |
| Structured logging (tracing) | MEDIUM | LOW | P1 |
| Single-threaded event loop | HIGH | MEDIUM | P1 |
| Lock-free orderbook | HIGH | HIGH | P1 |
| SPSC ring buffer | HIGH | MEDIUM | P1 |
| Momentum trading strategy | HIGH | MEDIUM | P2 |
| Scalping strategy | HIGH | MEDIUM | P2 |
| Market regime detection | HIGH | HIGH | P2 |
| Strategy orchestrator | HIGH | MEDIUM | P2 |
| VPIN-dynamic risk limits | MEDIUM | MEDIUM | P2 |
| Multi-level OFI | MEDIUM | LOW | P2 |
| Adverse selection tracking | MEDIUM | MEDIUM | P2 |
| Criterion benchmarks | MEDIUM | MEDIUM | P2 |
| Latency injection simulation | LOW | LOW | P2 |
| Performance metrics (histograms) | MEDIUM | MEDIUM | P2 |
| CPU pinning | LOW | LOW | P2 |
| Hot-path allocation tracking | LOW | LOW | P2 |
| Live trading gateway | HIGH | HIGH | P3 |
| Multi-exchange support | MEDIUM | HIGH | P3 |
| Multiple instruments | MEDIUM | HIGH | P3 |
| Historical backtesting | MEDIUM | HIGH | P3 |
| RL parameter optimization | LOW | HIGH | P3 |

**Priority key:**
- P1: Must have for paper trading launch (v1.0)
- P2: Should have, add after core pipeline works (v1.x)
- P3: Future consideration, v2+

---

## Competitor / Reference System Feature Analysis

| Feature | Hummingbot | Jesse | Custom C++ HFT | Our Approach |
|---------|------------|-------|-----------------|--------------|
| Language | Python/Cython | Python | C++ | Rust -- better than Python for latency, safer than C++ for correctness |
| Market making | Avellaneda-Stoikov (basic) | No built-in | Custom, proprietary | Avellaneda-Stoikov with OFI skew + VPIN adaptation |
| Signal infrastructure | Basic (spread, mid) | TA indicators | Custom, shared memory | Shared microprice/OFI/VPIN/vol computed once per tick |
| Fill simulation | Price-crossing only | Price-crossing only | Queue-based (proprietary) | Queue-based with position estimation -- matches professional grade |
| Regime detection | None | None | Custom | Rule-based classification from signal values |
| Risk management | Basic position limits | Stop-loss only | Multi-layer, proprietary | Multi-layer: per-strategy, aggregate, VPIN-dynamic, kill switch |
| Latency | ~10-100ms (Python) | ~50-200ms (Python) | <10us | <50us target -- 100x better than Python, 5x worse than optimized C++ but sufficient for crypto |
| Order management | Simple | Simple | Sophisticated | Intent-based with urgency levels |
| Observability | Dashboard | Dashboard | Proprietary | Structured logging + CLI metrics (v1), dashboard (v2) |
| Configuration | YAML | YAML | Custom | TOML with full validation |

**Key competitive advantages of our approach:**
1. Queue-based fill simulation (professional-grade, not available in open-source Python bots)
2. Shared signal infrastructure with zero-allocation hot path (no Python equivalent)
3. Academic foundation (OFI stationarization, VPIN, Avellaneda-Stoikov with extensions)
4. Multi-strategy orchestration with regime awareness (not found in open-source alternatives)

---

## Sources

- Avellaneda, M. & Stoikov, S. (2008). "High-frequency trading in a limit order book." *Quantitative Finance*. [Foundation for market making strategy]
- Wang, Y. et al. (2021). "Order Flow Imbalance." [Stationarized OFI methodology]
- Yildiz, S. et al. (2020). "VPIN and flow toxicity." [VPIN computation and interpretation]
- Kang, H. et al. (2020). "VPIN in crypto markets." [Crypto-specific VPIN calibration]
- Barzykin, A. et al. (2025). "Market making with adverse selection." [AS-aware quoting]
- Bilokon, P. & Gunduz, C. (2023). "Event-driven HFT architecture." [Single-threaded event loop pattern]
- Baldauf, M. & Mollner, J. (2020). "High-frequency trading and market microstructure." [Scalping mean-reversion foundation]
- Bybit V5 API documentation (bybit-exchange.github.io/docs/v5/) -- **needs fresh verification** [Exchange integration details]
- Training data domain knowledge of HFT system engineering patterns -- **MEDIUM confidence, needs validation against current sources**

---
*Feature research for: HFT crypto trading engine (Rust, Bybit perpetual futures)*
*Researched: 2026-02-15*
