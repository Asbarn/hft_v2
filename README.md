# hft_v2 — Bybit market-making engine

[![ci](https://github.com/Asbarn/hft_v2/actions/workflows/ci.yml/badge.svg)](https://github.com/Asbarn/hft_v2/actions/workflows/ci.yml)

A low-latency market maker for Bybit V5 perpetual futures, written in Rust. It reconstructs the
order book from a live WebSocket feed, computes microstructure signals once per tick, quotes
both sides with an Avellaneda–Stoikov model, and passes every quote through a synchronous
pre-trade risk gate before it reaches the exchange.

The design constraint that shapes everything: **the strategy thread never allocates and never
locks.** Market data crosses from the feed task on a lock-free SPSC ring buffer, the strategy
thread is pinned to a dedicated core, and the whole tick-to-order path is instrumented with HDR
histograms so the cost of every stage is a measured number rather than a claim.

~18k lines of Rust across 58 files, 370 tests.

## Architecture

```
   Bybit V5 public WS                                   Bybit V5 REST
  (orderbook.50, publicTrade, tickers)              (orders, positions, DCP)
              |                                                 ^
              v                                                 |
  +---------------------------+                    +------------+-------------+
  |  Feed task (tokio)        |                    |  Execution task (tokio)  |
  |  - parse, sequence-check  |                    |  - order lifecycle FSM   |
  |  - array-indexed L2 book  |                    |  - amend / cancel-replace|
  |  - REST drift re-snapshot |                    |  - rate limiting         |
  |  - raw binary tick log    |                    |  - position reconcile    |
  +-----------+---------------+                    +------------^-------------+
              |  HotPathEvent                         QuoteCommand
              |  (SPSC, lock-free)                    (SPSC, lock-free)
              v                                                 |
  +-----------------------------------------------------------------------------+
  |  Strategy thread - pinned to one core, zero allocation                       |
  |                                                                              |
  |   signals ----------> strategy ----------> pre-trade risk gate ------------->|
  |   microprice          Avellaneda-Stoikov   kill switch, daily loss,          |
  |   OFI (stationarized) reservation price +  position limits, fat-finger,      |
  |   EWMA volatility     optimal spread,      self-match, rate limit,           |
  |   book imbalance      inventory skew,      stale feed, 5-sigma velocity,     |
  |   adverse selection   dynamic gamma        margin IM/MM tiers                |
  +-----------------------------------------------------------------------------+
              ^                                                  |
              |  fills / wallet (SPSC)                           |
  +-----------+---------------+                                  |
  |  Private WS               |<---------------------------------+
  |  - order + fill updates   |
  |  - margin state           |
  +---------------------------+
```

Everything on the hot path is integer ticks (`i64`), not floats: prices, quantities and P&L are
exact, and the book is an array indexed by tick offset for O(1) updates.

## Measured performance

Whole-run HDR histograms from a paper-trading session against the live `1000PEPEUSDT` mainnet
feed.

> **Measurement environment:** AMD Ryzen 7 PRO 8840U (8C/16T), Windows 11, strategy thread
> pinned to one core, release build (fat LTO, `codegen-units = 1`). A laptop under a desktop OS
> is not a colocated Linux box — read the medians as representative of the engine and the tails
> as dominated by OS scheduling.

25-minute run, 33,633 book updates, 554 quote refreshes, zero sequence gaps across 28 REST
drift checks.

| Stage | p50 | p90 | p99 | max | samples |
|---|---|---|---|---|---|
| `signal_compute` — microprice, OFI, EWMA vol, imbalance, toxicity | **1.0 µs** | 2.0 µs | 4.4 µs | 3.5 ms | 33,633 |
| `strategy_compute` — Avellaneda–Stoikov quote decision | **1.6 µs** | 2.5 µs | 5.6 µs | 81 µs | 554 |
| `risk_check` — full pre-trade gate | **2.0 µs** | 3.4 µs | 9.0 µs | 126 µs | 554 |
| **`tick_to_order`** — SPSC pop to risk-approved quote intent | **5.3 µs** | 8.8 µs | 35.5 µs | 189 µs | 554 |
| `io_to_strategy` — SPSC handoff, feed-task push to strategy pop | **0.7 µs** | 28.9 µs | 2.9 ms | 58 ms | 33,633 |

Recorded in nanoseconds and rounded here. The medians are the engine: a full tick-to-order
decision — signals, Avellaneda–Stoikov quoting and eleven risk checks — in **5.3 µs**, allocating
nothing.

The tails are the operating system, not the code. `io_to_strategy` measures only a ring-buffer
handoff, so its 0.7 µs median is the real cost; its millisecond p99 is the strategy thread being
descheduled by Windows while the feed task keeps producing. On a tuned Linux host with an
isolated core those tails compress sharply, and the medians would not move much.

`signal_compute` and `io_to_strategy` are sampled on every book update; the other three only
when the strategy actually re-quotes (a mid-price move of at least one tick), which is why their
sample counts are lower.

Reproduce with `cargo run --release` — paper mode needs no credentials. The engine prints a
`LATENCY (interval)` line every 5s, and a `LATENCY SUMMARY` covering the whole run once a minute
and at shutdown.

Network latency is a separate matter, measured in [`AWS_DEPLOYMENT.md`](./AWS_DEPLOYMENT.md):
**0.96 ms** RTT to Bybit from an AWS instance in `apse1-az2` — the availability zone Bybit's
matching engine runs in — against **350 ms** from a residential connection in Europe.

## What is implemented

**Feed and book** — Bybit V5 WebSocket (`orderbook.50`, `publicTrade`, `tickers`);
array-indexed L2 book with O(1) updates; snapshot plus incremental deltas; sequence-gap
detection with re-snapshot; periodic REST drift comparison; automatic reconnect; feed-staleness
detection; exchange clock sync; raw binary message log with nanosecond stamps for replay.

**Signals**, computed once per tick and shared by every strategy — microprice fair value;
order-flow imbalance, both raw (Cont et al. 2014) and log-stationarized (Wang et al. 2021);
fast/slow EWMA realized volatility (lambda 0.86 / 0.94); book imbalance at top-5 and top-10;
funding-rate tracking; an adverse-selection detector that measures fill toxicity by look-ahead
mid-price evaluation and widens the spread when recent fills were picked off; warmup gating so
no strategy trades on cold estimators.

**Strategy** — Avellaneda–Stoikov reservation price and optimal spread, with kappa derived from
observed spread bounds; risk aversion gamma that scales with inventory; OFI-based quote skew;
inventory limits with end-of-session flattening; a fee-aware minimum spread floor so quotes can
never sit inside the round-trip maker fee; quote refresh on tick-size tolerance. A simpler
fixed-spread quoter with inventory skew is included for comparison.

**Risk** — every quote passes a synchronous gate, in priority order: kill switch (manual and
automatic); margin monitoring with tiered IM/MM response (reduce limits, then cancel and unwind,
then emergency flatten); recoverable stale-feed and 5-sigma price-velocity breakers; a permanent
daily loss limit; per-strategy and aggregate position limits; fat-finger size and
price-deviation checks; client-side self-match prevention plus exchange SMP; order rate limiting
under Bybit's 10/sec cap.

**Execution and operations** — order lifecycle state machine; urgency-based placement using
PostOnly for guaranteed maker fees; amend with cancel-replace fallback; periodic position
reconciliation against the exchange; Bybit DCP (disconnect-cancel-all) as a network-failure
backstop; state persistence with crash recovery that reconciles against live exchange state on
restart; graceful shutdown that cancels orders and persists state.

**Paper trading** — a conservative fill simulator (back-of-queue position, fill probability,
simulated round-trip latency) driven by real trade volume from the live feed, with its own P&L
tracking and a JSONL trade log, so the full pipeline runs against live data without capital at
risk.

## Stack

Rust 2024 edition, `tokio`, `tokio-tungstenite` (rustls), `reqwest`, `rtrb` (lock-free SPSC),
`hdrhistogram`, `core_affinity`, `bincode` for state, `tracing`. Release profile uses fat LTO,
one codegen unit and `panic = "abort"`.

## Build and run

```bash
cargo build --release
cargo test                          # 369 tests
cargo test --features count-alloc   # + the zero-allocation hot-path proof
cargo clippy --all-targets --all-features -- -D warnings
```

`cargo run --release` starts in **paper mode against Bybit's demo endpoints**, the shipped
default: no credentials are needed and no orders leave the process, while market data is live
mainnet. Going live is two deliberate edits in `config.toml` — production endpoints and
`mode = "live"` — plus `BYBIT_API_KEY` and `BYBIT_API_SECRET` in `.env` (see `.env.example`).

Deployment, including why the instance belongs in `apse1-az2`, is in
[`AWS_DEPLOYMENT.md`](./AWS_DEPLOYMENT.md).

## Project status

**v1.0, shipped February 2026 as a paper-trading engine over live feeds.** All six planned
phases are complete, and the tests cover the book, signals, strategy, risk gate, execution state
machine, recovery, and the zero-allocation property of the hot path.

What it has and has not done with real money, stated plainly:

- It ran on **Bybit Demo Trading** against live mainnet market data from a colocated AWS
  Singapore instance — placing and filling orders, inventory oscillating within limits, realized
  result +15 ticks (about $0.0015 at ~$5.77 notional per side). That is a working round-trip
  loop, **not** a profitability result.
- Production endpoints and larger sizing were wired up in the final commit of that phase.
  **No material real-money fills are recorded**: a two-year sweep of the account's Bybit
  execution history shows no perpetual fills for this symbol.

The engineering is real and exercised; the edge is unproven. Nothing here should be read as a
claim that this strategy makes money.

Known limitations, deferred rather than hidden:

- **Queue position is modelled, not known.** Bybit's L2 feed is aggregated per price level, so
  the paper simulator assumes back-of-queue with a fixed fill probability. Validating that model
  against real fills is open work.
- **VPIN calibration for crypto perpetuals** was deferred; toxicity is measured by the simpler
  look-ahead adverse-selection detector described above.
- **REST drift checks are noisy from a distant host.** The periodic comparison fetches a REST
  snapshot and compares best bid/ask against the live book; at 350 ms RTT that snapshot is stale
  on arrival and reports drift often. Colocated, it is rare.
- **Single symbol, single venue.** Multi-symbol operation would need a book and strategy
  instance per symbol behind the same shared signal infrastructure.

## Licence

MIT or Apache-2.0, at your option.
