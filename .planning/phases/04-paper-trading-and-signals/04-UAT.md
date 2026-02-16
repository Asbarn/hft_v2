---
status: diagnosed
phase: 04-paper-trading-and-signals
source: 04-01-SUMMARY.md, 04-02-SUMMARY.md, 04-03-SUMMARY.md
started: 2026-02-16T12:30:00Z
updated: 2026-02-16T12:45:00Z
---

## Current Test

[testing complete]

## Tests

### 1. Paper mode starts without API credentials
expected: Run `cargo run` with `mode = "paper"` in config.toml. No API keys needed. Binary starts, logs "PAPER TRADING mode", connects to public WebSocket. No credential errors.
result: pass

### 2. Warmup gate activates on startup
expected: After the binary starts and receives market data, output shows warmup status messages (e.g., "Warming up signals" or similar) for the first ~2 seconds. During warmup, no QuoteIntents or strategy actions should occur.
result: issue
reported: "No warmup messages visible. Warmup gate works functionally (warm=yes in stats, signals populated) but the log message is throttled to 5 seconds while warmup completes in ~1.7 seconds, so the message never fires."
severity: minor

### 3. Signal values visible in stats output
expected: After warmup completes (~2 seconds), the periodic stats line includes signal values: microprice, ofi, vol_f, vol_s, imb5, and warm=true. All signal fields have non-zero/meaningful values (not all 0.000).
result: issue
reported: "All signal fields present and most are non-zero (microprice, vol_f, vol_s, imb5 all working). However ofi stays at 0.00 permanently across all stats lines, never becoming non-zero even in an active BTCUSDT market."
severity: major

### 4. No real orders submitted in paper mode
expected: While running in paper mode, no REST API calls are made to Bybit for order placement/cancellation. No private WebSocket connection is attempted. The binary only uses the public WebSocket for market data.
result: pass

### 5. Paper P&L tracking in stats output
expected: The stats line shows position (pos), realized P&L (rpnl), and unrealized P&L (upnl) from the paper trading engine. These values may be 0 if no fills have occurred, but the fields should be present.
result: pass

### 6. Trade log file created
expected: After running the binary for a while in paper mode, a JSON Lines file appears in the `./data/` directory (or wherever `trade_log_dir` points in config.toml). The filename contains the date (e.g., `paper_trades_20260216.jsonl`). If fills occurred, the file contains JSON entries with fields like timestamp_ms, event_type, side, price_ticks, qty_lots, and signal values.
result: pass

### 7. Config [signals] and [paper] sections load
expected: Config.toml has both `[signals]` (with ewma_fast_lambda, ewma_slow_lambda) and `[paper]` (with mode, fill_probability, latency_ms, trade_log_dir) sections. The binary loads them without errors on startup. Changing ewma_fast_lambda to a value >= ewma_slow_lambda and restarting should produce a validation error.
result: pass

### 8. Kill switch works in paper mode (Ctrl+C)
expected: While the binary runs in paper mode, pressing Ctrl+C triggers the kill switch. The binary logs "Kill switch triggered", performs cleanup, and shuts down cleanly within ~2 seconds.
result: pass

## Summary

total: 8
passed: 6
issues: 2
pending: 0
skipped: 0

## Gaps

- truth: "Warmup status messages are visible during the warmup period"
  status: failed
  reason: "User reported: No warmup messages visible. Warmup gate works functionally (warm=yes in stats, signals populated) but the log message is throttled to 5 seconds while warmup completes in ~1.7 seconds, so the message never fires."
  severity: minor
  test: 2
  root_cause: "5-second log throttle at src/engine/mod.rs:258 exceeds the ~1.7s warmup duration (17 ticks at 100ms). Message never fires before warmup completes."
  artifacts:
    - path: "src/engine/mod.rs"
      issue: "Line 258: last_warmup_log.elapsed().as_secs() >= 5 threshold too high"
  missing:
    - "Log immediately on first warmup tick (add warmup_logged_once flag), then throttle subsequent messages"
  debug_session: ".planning/debug/warmup-log-invisible.md"
- truth: "OFI signal updates per tick with non-zero values in an active market"
  status: failed
  reason: "User reported: ofi stays at 0.00 permanently across all stats lines, never becoming non-zero even in active BTCUSDT market. All other signals (microprice, vol_f, vol_s, imb5) work correctly."
  severity: major
  test: 3
  root_cause: "OFI computes instantaneous single-tick deltas that are near-zero in liquid BTCUSDT at 100ms intervals. Display format {:.2} truncates small values to 0.00. No accumulation/windowing implemented -- Cont et al. OFI is typically summed over a window, not used as raw single-tick values."
  artifacts:
    - path: "src/signals/ofi.rs"
      issue: "Computes instantaneous single-tick OFI with no accumulation or windowing"
    - path: "src/engine/mod.rs"
      issue: "Line 480: format!(\"{:.2}\") truncates small OFI values to 0.00"
  missing:
    - "Add rolling window accumulation or EWMA for OFI signal (standard practice per Cont et al.)"
    - "Increase display precision to {:.4} or use scientific notation to reveal small values"
  debug_session: ".planning/debug/ofi-always-zero.md"
