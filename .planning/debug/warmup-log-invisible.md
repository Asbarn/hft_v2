---
status: resolved
trigger: "Investigate why warmup status messages are never visible to the user during the signal warmup period."
created: 2026-02-16T00:00:00Z
updated: 2026-02-16T00:00:00Z
---

## Current Focus

hypothesis: Warmup completes before 5-second throttle interval
test: Verify warmup timing math and log throttle timing
expecting: Warmup completes in ~1.7s, throttle requires 5s
next_action: Document findings

## Symptoms

expected: User should see warmup status messages during signal warmup period
actual: Warmup status messages never appear in logs
errors: None - logging code works, but throttle prevents visibility
reproduction: Run system, observe no warmup messages appear
started: Always been this way since warmup gate was added

## Eliminated

None - hypothesis confirmed on first investigation

## Evidence

- timestamp: 2026-02-16T00:00:00Z
  checked: src/engine/mod.rs:166, 258-264
  found: |
    Warmup log throttle code:
    - Line 166: `let mut last_warmup_log = std::time::Instant::now();`
    - Line 258: `if last_warmup_log.elapsed().as_secs() >= 5 {`
    - Throttle interval is 5 seconds (5000ms)
  implication: Log only fires if warmup takes >= 5 seconds

- timestamp: 2026-02-16T00:00:00Z
  checked: config.toml:56, src/signals/volatility.rs:22, 76, 83
  found: |
    Warmup timing math:
    - Tick interval: 100ms (config.toml:56)
    - Fast EWMA lambda=0.86: warmup_count = ceil(1/(1-0.86)) = 8 returns = 9 observations
    - Slow EWMA lambda=0.94: warmup_count = ceil(1/(1-0.94)) = 17 returns = 18 observations
    - Both must be warm: need 18 observations = 17 ticks at 100ms = 1700ms (~1.7 seconds)
  implication: Warmup completes in ~1.7 seconds, well before 5-second throttle

- timestamp: 2026-02-16T00:00:00Z
  checked: src/signals/mod.rs:102, 151
  found: |
    all_warm logic:
    - Line 102: `let all_warm = self.vol_fast.is_warm() && self.vol_slow.is_warm();`
    - Line 151: Same logic in update_from_data()
    - Both volatility estimators must reach their warmup_count
  implication: Confirmed that slow EWMA (17 returns) is the limiting factor

## Resolution

root_cause: |
  5-second log throttle interval exceeds actual warmup duration of ~1.7 seconds.

  The warmup gate code checks `last_warmup_log.elapsed().as_secs() >= 5` before logging,
  but EWMA warmup completes after only 17 ticks (slow lambda=0.94 needs 17 returns):
  - 17 ticks × 100ms tick_interval = 1700ms = 1.7 seconds
  - Throttle requires: 5000ms = 5.0 seconds
  - Result: Warmup completes before the throttle interval, so the log never fires

fix: Not applied (investigation only)

verification: Not applicable (investigation only)

files_changed: []

## Fix Options

**Option 1: Log immediately on first non-warm tick (recommended)**
```rust
// src/engine/mod.rs:257-265
if !signals.all_warm {
    // Log on first tick OR every 5 seconds
    if last_warmup_log.elapsed().as_secs() >= 5 || last_warmup_log.elapsed().is_zero() {
        tracing::info!(
            vol_fast_warm = signal_engine.is_vol_fast_warm(),
            vol_slow_warm = signal_engine.is_vol_slow_warm(),
            "Warming up signal estimators -- skipping strategy tick"
        );
        last_warmup_log = std::time::Instant::now();
    }
    last_signals = Some(signals);
    last_mid_price = Some(metrics.mid_price);
    last_spread_ticks = metrics.spread_ticks;
    continue;
}
```

Problem: `elapsed().is_zero()` doesn't exist. Need different approach.

**Better Option 1: Use a boolean flag**
```rust
// Add to state tracking (line 166):
let mut warmup_logged_once = false;

// In warmup gate (line 258):
if !signals.all_warm {
    if !warmup_logged_once || last_warmup_log.elapsed().as_secs() >= 5 {
        tracing::info!(
            vol_fast_warm = signal_engine.is_vol_fast_warm(),
            vol_slow_warm = signal_engine.is_vol_slow_warm(),
            "Warming up signal estimators -- skipping strategy tick"
        );
        last_warmup_log = std::time::Instant::now();
        warmup_logged_once = true;
    }
    // ... rest unchanged
}
```

**Option 2: Reduce throttle interval to 1 second**
```rust
// Line 258:
if last_warmup_log.elapsed().as_secs() >= 1 {  // Changed from 5 to 1
```

Simpler change but user sees multiple messages during 1.7s warmup.

**Recommendation: Option 1 (boolean flag)**
- User sees exactly one warmup message immediately
- No log spam during the brief warmup period
- Clear indication that warmup is happening
