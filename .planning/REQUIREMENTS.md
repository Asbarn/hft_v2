# Requirements: HFT Engine

**Defined:** 2026-02-15
**Core Value:** A functional market maker on Bybit Demo Trading that validates the full pipeline — connectivity, execution, risk management, and strategy — with realistic paper trading results before any optimization

## v1 Requirements

Requirements for paper-trading-ready engine with market making on Bybit perpetual futures (Demo Trading environment).

### Core Infrastructure

- [ ] **INFRA-01**: Integer-tick price representation (i64) with conversion utilities — prevents f64 precision drift across all components
- [ ] **INFRA-02**: Core type definitions: Price, Quantity, OrderId, Side, Timestamp with zero-cost abstractions
- [ ] **INFRA-03**: SPSC ring buffer (rtrb) for lock-free communication between I/O thread and strategy thread
- [ ] **INFRA-04**: Enum-based strategy dispatch (no dyn Trait on hot path) for zero-cost polymorphism
- [ ] **INFRA-05**: Monotonic order ID generation: `{boot_epoch_ms}_{atomic_counter}`, collision-free across restarts, maps to Bybit `orderLinkId`
- [ ] **INFRA-06**: API key and secrets management: load from environment variables, .env file excluded from version control

### Order Book

- [ ] **BOOK-01**: Array-indexed L2 order book with price-to-index mapping for O(1) updates with zero allocation
- [ ] **BOOK-02**: Order book supports snapshot application (full book state from exchange)
- [ ] **BOOK-03**: Order book supports incremental delta updates
- [ ] **BOOK-04**: Order book exposes enriched metrics: mid-price, microprice, spread, imbalance, depth in single pass
- [ ] **BOOK-05**: Sequence gap handling: detect gaps via Bybit `u` field, trigger re-snapshot; handle `u=1` (server restart) as full overwrite

### Market Data

- [ ] **FEED-01**: Bybit V5 WebSocket client (tokio-tungstenite) connecting to perpetual futures L2 orderbook feed (`orderbook.50.{symbol}`, 20ms push)
- [ ] **FEED-02**: Message parser using serde_json with `#[derive(Deserialize)]` structs and `from_slice` on raw WebSocket bytes
- [ ] **FEED-03**: Book maintenance: correct application of snapshots + delta updates maintaining consistent book state
- [ ] **FEED-04**: Trade/ticker feed ingestion for signal computation
- [ ] **FEED-05**: Feed health monitoring: detect stale data (configurable threshold, suggest 5s), trigger kill switch on feed death
- [ ] **FEED-06**: Automatic reconnection with re-snapshot on WebSocket disconnect; heartbeat ping every 20 seconds
- [ ] **FEED-07**: Exchange clock synchronization: compute offset from Bybit server time endpoint, maintain for `recv_window` compliance
- [ ] **FEED-08**: Raw message logging: append all WebSocket messages with nanosecond timestamps to binary log for replay and debugging

### Signal Infrastructure

- [ ] **SIG-01**: Microprice fair value estimator: `(bid * ask_qty + ask * bid_qty) / (bid_qty + ask_qty)`, O(1) per tick
- [ ] **SIG-02**: Raw Order Flow Imbalance computed incrementally from book deltas (Cont et al. 2014)
- [ ] **SIG-03**: Stationarized OFI using log-transform on quantity components (Wang et al. 2021, Su et al. 2021: R² 84-86% for mid-price prediction)
- [ ] **SIG-04**: EWMA realized volatility with fast and slow estimators (lambda 0.86-0.94, Alexander et al. 2023 crypto-validated)
- [ ] **SIG-05**: Book imbalance signals at top-5 and top-10 levels
- [ ] **SIG-06**: BookSignals struct aggregating all signals, computed once per tick, consumed by all strategies
- [ ] **SIG-07**: All signal estimators expose `is_warm()` gate — strategies must not act on cold EWMA values after startup; SMA initialization during warmup period
- [ ] **SIG-08**: Funding rate monitoring from ticker stream — expose current rate and next settlement time for inventory cost awareness

### Market Making Strategy

**Approach: Fixed-spread market maker first (validates pipeline), then swap in Avellaneda-Stoikov as drop-in replacement.**

- [ ] **MM-01**: Fixed-spread quoting strategy: place bid/ask at mid +/- configurable offset, inventory-skewed
- [ ] **MM-02**: Avellaneda-Stoikov reservation price: `r = microprice - q * gamma * sigma^2 * tau` (replaces fixed-spread pricing)
- [ ] **MM-03**: A-S optimal spread: `delta = gamma * sigma^2 * tau + (2/gamma) * ln(1 + gamma/kappa)` with kappa derived from spread bounds (not online MLE)
- [ ] **MM-04**: OFI-based quote skewing: shift both quotes based on stationarized OFI direction and magnitude
- [ ] **MM-05**: Inventory management with hard position limits — cancel bid when max long reached, cancel ask when max short
- [ ] **MM-06**: Dynamic gamma adjustment: increase risk aversion as inventory approaches limits
- [ ] **MM-07**: Minimum spread floor (never quote tighter than configurable BPS threshold)
- [ ] **MM-08**: Quote refresh logic: only send new orders when price changes exceed tick size (avoid churn)
- [ ] **MM-09**: End-of-session inventory flattening as time-to-close approaches zero

### Risk Management

- [ ] **RISK-01**: Per-strategy position limits checked before every order emission
- [ ] **RISK-02**: Aggregate cross-strategy position limit
- [ ] **RISK-03**: Maximum daily loss limit (per-strategy and aggregate) — halt trading when breached
- [ ] **RISK-04**: Fat-finger checks: order size bounds, price deviation from market, side validation
- [ ] **RISK-05**: Kill switch with automatic triggers: max drawdown, feed death, rapid loss rate
- [ ] **RISK-06**: Kill switch with manual trigger (SIGINT handler, CLI command)
- [ ] **RISK-07**: Order rate limiting: track submission rate against Bybit's 10 orders/sec base-tier limit, back off before hitting error 10006
- [ ] **RISK-08**: Stale data detection: if order book hasn't updated in >N seconds (configurable, suggest 5s), cancel all orders
- [ ] **RISK-09**: Self-match prevention: never submit bid >= lowest resting ask or ask <= highest resting bid (client-side, in addition to Bybit SMP)
- [ ] **RISK-10**: Abnormal price velocity circuit breaker: halt all quoting if mid-price moves >5σ within configurable window
- [ ] **RISK-11**: Margin monitoring: read `accountIMRate`/`accountMMRate` from wallet WebSocket; tiered response (70% IM → reduce limits, 85% → cancel + unwind, 95% → emergency flatten)

### Order Execution

- [ ] **EXEC-01**: Order intent abstraction: strategies emit desired quotes, execution layer translates to concrete orders
- [ ] **EXEC-02**: Urgency-based order placement: Passive (join BBO), Normal (at BBO), Aggressive (cross 1-2 ticks), Critical (market order)
- [ ] **EXEC-03**: Order amendment via Bybit `order.amend` (preserves queue priority on size reduction) with cancel-replace fallback
- [ ] **EXEC-04**: Order lifecycle state machine: Created -> Sent -> Acked -> PartialFill -> Filled/Cancelled/Rejected
- [ ] **EXEC-05**: Order submission via REST API for Demo Trading (Demo Trading does not support WebSocket Trade API as of Jan 2025)
- [ ] **EXEC-06**: Position reconciliation: periodic comparison (30-60s) of internal state vs Bybit `GET /v5/position/list`

### Paper Trading Simulation

- [ ] **SIM-01**: Queue-based fill simulation: estimate queue position from total displayed qty at price level when order placed
- [ ] **SIM-02**: Conservative fill model: back-of-queue assumption, require `traded_volume_at_level > queue_position` before fill; reduce non-adverse fill probability to 30-50% (Lalor & Swishchuk 2024)
- [ ] **SIM-03**: Shadow order list maintained alongside real book data — fills reflect what would have happened
- [ ] **SIM-04**: Configurable latency injection: 50-200ms round-trip simulating Bybit API latency from non-colocated infrastructure
- [ ] **SIM-05**: Per-strategy and aggregate P&L tracking updated on every fill
- [ ] **SIM-06**: Trade log / audit trail: every order, fill, cancel, signal value logged with timestamps

### Operational Resilience

- [ ] **OPS-01**: Graceful shutdown on SIGTERM/SIGINT: cancel all resting orders, optionally flatten positions, persist state, close connections
- [ ] **OPS-02**: State persistence: save order IDs, position size, cumulative P&L to disk on every significant state change (bincode or JSON)
- [ ] **OPS-03**: Crash recovery: on restart, reconcile internal state against exchange via `GET /v5/position/list` and `GET /v5/order/realtime`
- [ ] **OPS-04**: Configure Bybit Disconnect Cancel All (DCP) with appropriate window (3-300s) as server-side safety net

### Event Loop & Performance

- [ ] **PERF-01**: Strategy thread with CPU pinning (core_affinity) processing: book update -> signals -> strategy -> risk -> execution
- [ ] **PERF-02**: Zero heap allocation on strategy hot path — verified by counting allocator in test builds
- [ ] **PERF-03**: HDR histogram latency tracking for pipeline stages

### Configuration & Observability

- [ ] **CFG-01**: TOML configuration file with sections for all strategy parameters, risk limits, exchange settings, signal parameters
- [ ] **CFG-02**: Configuration validation at startup with clear error messages for invalid values
- [ ] **CFG-03**: Runtime configuration display: log active config and git commit hash at startup for audit
- [ ] **OBS-01**: Structured logging via tracing crate with span-based context — zero-cost when disabled on hot path
- [ ] **OBS-02**: Periodic runtime statistics to stdout: position, P&L, signal values, strategy state (every 1-5s)

## v1.1 Requirements

Add after market making pipeline is proven via paper trading.

### Additional Strategies

- **MOM-01**: Momentum trading strategy with composite signal (trend + OFI + volume + imbalance persistence)
- **MOM-02**: Entry/exit with stop loss, take profit, trailing stop, time stop
- **MOM-03**: OFI confirmation requirement — only enter when OFI agrees with direction
- **SCALP-01**: Scalping strategy with z-score mean reversion from microprice EWMA
- **SCALP-02**: Consecutive tick reversal pattern detection and fade
- **SCALP-03**: Spread capture on widening events
- **SCALP-04**: Ultra-tight position management (1-3 tick profit target, 1-2 tick stop, <2s hold time)

### Orchestration

- **ORCH-01**: Market regime detection classifying into QuietLiquid, Trending, Volatile, Illiquid, Toxic
- **ORCH-02**: Regime-based strategy routing with configurable weight table per regime
- **ORCH-03**: Strategy priority and conflict resolution when multiple strategies signal on same instrument

### Advanced Signals & Risk

- **ASIG-01**: VPIN flow toxicity estimator with Bulk Volume Classification (simplified flag for v1, full continuous signal for v1.1)
- **ASIG-02**: Weighted microprice across top N levels with exponential decay
- **ASIG-03**: Multi-level OFI across top K levels with exponential decay
- **ASIG-04**: VPIN-based spread widening (Barzykin et al. 2025)
- **ARISK-01**: VPIN-dynamic position limits (reduce exposure as flow toxicity increases)
- **ARISK-02**: Adverse selection tracking in fills (detect when fills are disproportionately wrong-side)
- **ARISK-03**: Open interest change monitoring for liquidation cascade detection

### Performance Optimization

- **PERF-10**: Busy-spin polling on ring buffer (compile-time feature flag)
- **PERF-11**: simd-json or sonic-rs parser upgrade if serde_json proves to be bottleneck
- **PERF-12**: Object pool for zero-allocation order reuse
- **PERF-13**: Cache-line aligned hot-path structs (`#[repr(C, align(64))]`)
- **PERF-14**: Fast math utilities: fast log approximation, integer-based price arithmetic beyond basic EWMA
- **BENCH-01**: Criterion/divan benchmark suite for signals, strategies, and full pipeline
- **BENCH-02**: Performance regression detection in CI

### Exchange Upgrades

- **EXCH-01**: WebSocket Trade API for order entry (when Bybit enables for Demo Trading or for live trading migration)
- **EXCH-02**: Batch order operations (10-20 orders per request) for efficient quote management

## Out of Scope

| Feature | Reason |
|---------|--------|
| Live order submission | Unvalidated strategies + unproven risk = real money loss. v2 after paper trading proves profitability |
| Multi-exchange support | Multiplies complexity with zero value until single-exchange strategies proven |
| GUI / Web dashboard | Massive effort for visual layer. CLI + logging sufficient for v1 |
| Historical backtesting | Separate product. Paper trading on live data is more reliable for HFT |
| ML/RL parameter optimization | Premature — need baseline performance data first (months of signal/P&L data) |
| Persistent database | In-memory + file persistence sufficient for paper trading sessions |
| Kernel bypass / DPDK | Crypto exchange latency is 1-50ms. Internal optimization irrelevant until profitable |
| Multiple instruments | Prove pipeline on single instrument (BTCUSDT perp) before multiplying state |
| Funding rate arbitrage | Different strategy class requiring spot+perp coordination |
| Smart order routing | Only one exchange in v1 |
| Strategy hot-reload | Architecturally complex. Restart is cheap for paper trading |

## Traceability

| Requirement | Phase | Status |
|-------------|-------|--------|
| (populated during roadmap creation) | | |

**Coverage:**
- v1 requirements: 55 total
- Mapped to phases: 0 (pending roadmap)
- Unmapped: 55

---
*Requirements defined: 2026-02-15*
*Last updated: 2026-02-15 after expert review — added operational resilience, Bybit-specific requirements, simplified premature optimizations*
