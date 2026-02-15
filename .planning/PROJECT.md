# HFT Engine

## What This Is

A production-architecture Rust high-frequency trading engine with three core strategies — Market Making (Avellaneda-Stoikov), Momentum Trading (signal-based), and Scalping (mean-reversion) — targeting Bybit perpetual futures. Designed for sub-100us hot-path latency with zero heap allocation on the critical path. V1 delivers paper trading with queue-based fill simulation over live Bybit WebSocket feeds.

## Core Value

The shared signal infrastructure (microprice, OFI, VPIN, volatility) computed once per tick and consumed by all three strategies must be correct, fast (<10us), and zero-allocation — everything else builds on this foundation.

## Requirements

### Validated

(None yet — ship to validate)

### Active

- [ ] Shared signal infrastructure: microprice, OFI (raw + stationarized + multi-level), EWMA volatility (fast/slow), VPIN, book signals
- [ ] Market making strategy: Avellaneda-Stoikov with inventory management, VPIN-based spread widening, OFI skew, queue position awareness
- [ ] Momentum trading strategy: composite signal (trend + OFI + volume + imbalance persistence), entry/exit with stop loss, take profit, trailing stop, VPIN filter
- [ ] Scalping strategy: z-score mean reversion, consecutive tick reversal, spread capture, ultra-tight position management, regime filters
- [ ] Strategy orchestrator with market regime detection (QuietLiquid, Trending, Volatile, Illiquid, Toxic) and regime-based strategy routing
- [ ] Multi-layer risk management: per-strategy limits, aggregate limits, VPIN-dynamic limits, fat-finger checks, kill switch
- [ ] Order execution engine with urgency-based placement (passive/normal/aggressive/critical)
- [ ] Lock-free order book with <1us updates
- [ ] Bybit WebSocket market data feed (perpetual futures, L2 book snapshots + deltas)
- [ ] Paper trading mode with queue-based fill simulation from real book data
- [ ] Single-threaded CPU-pinned hot-path event loop (<50us tick-to-order)
- [ ] Common infrastructure: types, SPSC ring buffer, circular buffer, object pool, fast math (EWMA, log approx)
- [ ] Criterion benchmarks for signals, strategies, and full pipeline
- [ ] Configuration via TOML with all strategy parameters exposed

### Out of Scope

- Live trading / real order submission — v2 after paper trading validates strategies
- Multiple exchange support — Bybit only for v1; abstract gateway designed for future adapters
- RL-based parameter tuning (Falces Marin et al.) — v2 optimization after baseline strategies proven
- Backtesting framework with historical replay — separate tooling, not in v1 engine
- GUI / dashboard — CLI and log-based observability for v1
- Kernel bypass / DPDK networking — TCP sufficient for crypto latencies
- Persistent state / database — in-memory only for v1

## Context

**Domain:** High-frequency trading on crypto perpetual futures (Bybit USDT-M). Crypto HFT differs from equities: 24/7 markets, WebSocket-based feeds (not FIX/SIP), higher latency tolerance (~ms not ~us to exchange), but the engine itself targets sub-100us internal latency to maximize edge on signal computation and decision-making.

**Academic foundation:** 20+ papers (2020-2025) inform the mathematical models:
- Market making: Avellaneda-Stoikov (2008), validated by Parashar (2025), extended by Barzykin et al. (2025) for adverse selection
- Signals: Wang et al. (2021) stationarized OFI, Hu & Zhang (2025) OFI as OU process, Zhang et al. (2025) ClusterLOB
- Flow toxicity: Yildiz et al. (2020) and Kang et al. (2020) on VPIN
- Scalping: Baldauf & Mollner (2020), Aquilina et al. (2020) on microstructure mean-reversion
- Architecture: Bilokon & Gunduz (2023), Jain et al. (2025) event-driven HFT

**Existing codebase:** Bare Rust 2024 skeleton (main.rs only, zero dependencies). Starting fresh per this spec.

**Paper trading simulation:** Queue-based fill simulation — models queue position and fill probability from real L2 book data. More realistic than simple fill-on-cross, critical for validating market-making and scalping strategies where queue position dominates P&L.

## Constraints

- **Language**: Rust — non-negotiable for latency guarantees and zero-cost abstractions
- **Hot path**: Zero heap allocation, no dynamic dispatch, single-threaded CPU-pinned
- **Latency**: <50us tick-to-order on hot path (5us parse, 1us book update, 10us signals, 15us strategy, 5us risk, 5us serialization, 10us network)
- **Exchange**: Bybit perpetual futures WebSocket API for v1
- **Simulation**: Queue-based fill model (not simple price-crossing) for paper trading realism
- **Build**: `opt-level=3`, `lto="fat"`, `codegen-units=1`, `panic="abort"`, `target-cpu=native`

## Key Decisions

| Decision | Rationale | Outcome |
|----------|-----------|---------|
| Bybit as initial exchange | Good liquidity on perpetuals, well-documented WebSocket API | — Pending |
| Fresh start (ignore existing skeleton) | Existing code is bare; spec requires fundamentally different structure | — Pending |
| Queue-based fill simulation | Market making/scalping P&L dominated by queue position; simple sim would give misleading results | — Pending |
| Single-threaded hot path | Avoids lock contention, maximizes cache locality, proven pattern (Bilokon & Gunduz 2023) | — Pending |
| Enum dispatch over dyn Trait | Zero-cost on hot path; 3 known strategies don't need runtime extensibility | — Pending |
| EWMA over windowed statistics | O(1) update, no allocation, sufficient for HFT signal accuracy | — Pending |
| Stationarized OFI over raw OFI | Wang et al. (2021): stronger linear relationship with mid-price | — Pending |

---
*Last updated: 2026-02-15 after initialization*
