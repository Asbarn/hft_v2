---
status: diagnosed
trigger: "OFI stays at 0.00 permanently in stats output, even in active BTCUSDT market"
created: 2026-02-16T00:00:00Z
updated: 2026-02-16T00:00:00Z
---

## Current Focus

hypothesis: OFI estimator receives identical BBO data on consecutive strategy ticks because the order book snapshot/delta updates happen to leave the BBO level unchanged between the 100ms tick samples, even though other levels change (explaining why imbalance_5 varies)
test: Add debug logging to print bid_price_ticks, bid_qty, ask_price_ticks, ask_qty on each OFI update call
expecting: If values are identical across consecutive ticks, confirms the hypothesis
next_action: Awaiting user decision on instrumentation

## Symptoms

expected: OFI should oscillate around zero with occasional non-zero spikes reflecting order flow pressure changes
actual: ofi=0.00 in every stats output line
errors: None -- no errors or warnings
reproduction: Run the strategy loop in paper mode against live BTCUSDT, observe stats output
started: Since implementation

## Eliminated

- hypothesis: OfiEstimator reset on every tick (recreated each iteration)
  evidence: SignalEngine created once at engine/mod.rs:61, reused across all ticks. OfiEstimator is a field of SignalEngine, persists across ticks. No Copy/Clone derive on OfiEstimator.
  timestamp: 2026-02-16

- hypothesis: Type mismatch or parameter ordering error in update_from_data call
  evidence: Rust's type system enforces correctness. bid_price_ticks:i64, bid_qty:u64, ask_price_ticks:i64, ask_qty:u64 all match the function signature at signals/mod.rs:125-136. Tuple destructuring at engine/mod.rs:208-229 verified element-by-element.
  timestamp: 2026-02-16

- hypothesis: raw_ofi overwritten or zeroed after computation
  evidence: Grep for raw_ofi shows no mutation after creation. BookSignals has no methods that modify it. It flows from ofi.update() return -> BookSignals field -> last_signals -> stats format string.
  timestamp: 2026-02-16

- hypothesis: OfiEstimator always returns None (first-observation logic)
  evidence: After first call, all four prev_* fields are set to Some() at ofi.rs:64-67. Second call matches (Some,Some,Some,Some) arm at ofi.rs:46. Returns Some((raw_ofi, log_ofi)).
  timestamp: 2026-02-16

- hypothesis: Integer overflow or precision loss in computation
  evidence: All quantities are u64 cast to f64 independently. BTCUSDT quantities (<100K lots) are well within f64 precision. No overflow possible.
  timestamp: 2026-02-16

- hypothesis: Second SignalEngine instance or double-update consuming OFI state
  evidence: Only one SignalEngine::new() in production code (engine/mod.rs:61). Only one call to signal_engine.update_from_data() per tick (engine/mod.rs:243).
  timestamp: 2026-02-16

- hypothesis: Stats display captures stale/uninitialized signals
  evidence: last_signals is set to Some(signals) on EVERY code path through the tick handler (lines 266, 279, 304, 396). Stats fires on separate interval, reads whatever last_signals contains. After first tick, always Some.
  timestamp: 2026-02-16

- hypothesis: OFI values are non-zero but too small, rounded to 0.00 by {:.2} format
  evidence: Even a 1-lot change in bid_qty with same price gives delta_bid=1.0, which formats as "1.00". Price changes give delta values equal to full BBO quantities (hundreds or thousands of lots). Would not round to 0.00.
  timestamp: 2026-02-16

## Evidence

- timestamp: 2026-02-16
  checked: OFI algorithm in src/signals/ofi.rs
  found: Algorithm is correct Cont et al. (2014) implementation. First call returns None, subsequent calls return Some((raw_ofi, log_ofi)). Unit tests verify positive/negative/zero OFI for various BBO transitions.
  implication: Algorithm itself is not the problem.

- timestamp: 2026-02-16
  checked: Data flow from book -> engine -> signal_engine -> OFI estimator
  found: engine/mod.rs:208-254 extracts BBO under lock, passes to update_from_data. signals/mod.rs:139-142 passes to ofi.update(). Types all match (i64, u64, i64, u64).
  implication: Data flow is correct, no type confusion or parameter reordering.

- timestamp: 2026-02-16
  checked: Stats display at engine/mod.rs:476-511
  found: Uses format!("{:.2}", sig.raw_ofi) where sig comes from last_signals. No transformation or filtering applied.
  implication: Display is faithful to the computed value.

- timestamp: 2026-02-16
  checked: Book update path from WebSocket
  found: BookMaintainer receives snapshots/deltas via handle_orderbook_message (maintenance.rs:99), applies to shared ArrayOrderBook. Feed client calls this at client.rs:557 and client.rs:742.
  implication: Book is being updated from live data.

- timestamp: 2026-02-16
  checked: OFI computation for same-BBO scenario
  found: If bid_price, bid_qty, ask_price, ask_qty are all identical between two consecutive calls to ofi.update(), then delta_bid=0, delta_ask=0, raw_ofi=0. The estimator stores prev_* = current values, so the NEXT call with different values WOULD produce non-zero OFI.
  implication: OFI is 0.0 only when BBO is unchanged between consecutive strategy ticks. For OFI to be ALWAYS 0.0, BBO would need to be unchanged on EVERY pair of consecutive ticks.

- timestamp: 2026-02-16
  checked: Whether other working signals prove BBO is changing
  found: microprice depends on BBO prices AND quantities (metrics.rs:36-43). vol_fast/vol_slow depend on mid_ticks which depends on BBO prices. imbalance_5 depends on top-5 level quantities. If microprice varies, at least one of (bid_price, ask_price, bid_qty, ask_qty) is changing.
  implication: BBO IS changing between ticks, so OFI should be non-zero at least some of the time. This contradicts the observed behavior.

## Resolution

root_cause: INVESTIGATION INCONCLUSIVE -- No code-level defect identified. All code paths, types, parameter ordering, and algorithms have been verified as correct. The most likely remaining explanations require runtime instrumentation to confirm:

  (1) MOST LIKELY: The OFI values ARE non-zero but are very small relative to the display format. While a 1-lot change gives delta=1.0, if bid and ask deltas are similar in magnitude but opposite in sign, the OFI (delta_bid - delta_ask) could be near zero. In a liquid market like BTCUSDT, symmetric order flow is common. The {:.2} format would display values in (-0.005, 0.005) as "0.00". However, this would need to be true on EVERY stats interval, which seems unlikely.

  (2) POSSIBLE: There is a runtime issue where the book state does not actually change between consecutive strategy ticks despite the WebSocket feed being active. This could happen if there's a locking contention issue where the book update and strategy tick are serialized in a way that the strategy always reads the same book state. However, this would also affect other signals.

  (3) UNLIKELY BUT POSSIBLE: The OFI values oscillate rapidly between positive and negative, and by coincidence the stats interval always captures a tick where OFI happened to be 0.0 or near-zero. This is extremely unlikely for every stats line.

fix: Not applied (investigation only mode)
verification: N/A
files_changed: []
