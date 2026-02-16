# Milestones

## v1.0 MVP (Shipped: 2026-02-16)

**Phases completed:** 6 phases (1-6), 20 plans, 349 tests
**Lines of code:** 16,760 Rust across 58 source files
**Timeline:** 2 days (2026-02-15 → 2026-02-16), 2.70 hours execution time
**Git range:** c1b7f99..9da02a6 (96 commits)

**Delivered:** Paper-trading Avellaneda-Stoikov market maker on Bybit perpetual futures with lock-free SPSC architecture, crash recovery, and full signal infrastructure.

**Key accomplishments:**
- Type-safe HFT foundation with integer-tick prices (i64), newtype wrappers, and zero-cost abstractions
- O(1) array-indexed order book with snapshot/delta support, BBO tracking, and enriched metrics (microprice, spread, imbalance)
- Full market-making pipeline: fixed-spread quoting with inventory skew, then Avellaneda-Stoikov dynamic pricing with OFI skew and dynamic gamma
- Complete signal infrastructure: microprice, OFI (raw + stationarized + windowed), EWMA volatility (fast/slow), book imbalance, funding rate, with warmup gating
- Lock-free SPSC architecture with CPU-pinned hot loop, zero heap allocation on hot path, HDR histogram latency instrumentation
- Production resilience: bincode state persistence, crash recovery with exchange reconciliation, Bybit DCP, graceful shutdown with order cancellation

**Phase breakdown:**
- Phase 1: Foundation and Connectivity (3 plans, 13 min)
- Phase 2: Order Book and Basic Execution (4 plans, 40 min)
- Phase 3: Minimum Viable Market Maker (3 plans, 26 min)
- Phase 4: Paper Trading Engine and Signal Infrastructure (4 plans, 33 min)
- Phase 5: Avellaneda-Stoikov and Signal Refinement (3 plans, 21 min)
- Phase 6: Hardening and Performance (3 plans, 30 min)

**Archives:** `.planning/milestones/v1.0-ROADMAP.md`, `.planning/milestones/v1.0-REQUIREMENTS.md`

---

