---
phase: 05-avellaneda-stoikov-and-signal-refinement
plan: 03
subsystem: risk
tags: [margin-monitoring, wallet-websocket, risk-management, bybit-api, tiered-response, kill-switch]

# Dependency graph
requires:
  - phase: 05-avellaneda-stoikov-and-signal-refinement
    plan: 01
    provides: "AsConfig, StrategyConfig with avellaneda_stoikov field, conditional validation"
  - phase: 03-market-maker
    provides: "KillSwitch, RiskManager, QuoteIntent, private WS infrastructure"
provides:
  - "MarginMonitor struct with tiered action (Normal/ReduceLimits/CancelAndUnwind/EmergencyFlatten)"
  - "WalletData deserialization for Bybit wallet WS topic"
  - "MarginConfig struct with validated threshold ordering"
  - "Risk gate integration: margin check at priority 1.5 (after kill switch)"
  - "Wallet WS subscription alongside order.linear"
  - "REST get_wallet_balance for initial margin seeding"
  - "IM rate in stats output"
affects: [06-performance-optimization]

# Tech tracking
tech-stack:
  added: []
  patterns:
    - "Tiered margin response: ReduceLimits -> CancelAndUnwind -> EmergencyFlatten with progressive severity"
    - "Optional margin config with serde(default) for backward compatibility"
    - "REST seeding + WS delta pattern: seed initial state from REST, update via WS deltas"
    - "Explicit serde rename per field for camelCase with consecutive uppercase (IMRate/MMRate)"

key-files:
  created:
    - "src/risk/margin_monitor.rs"
  modified:
    - "src/risk/mod.rs"
    - "src/risk/pre_trade.rs"
    - "src/config/settings.rs"
    - "src/config/validation.rs"
    - "config.toml"
    - "src/feed/private_ws.rs"
    - "src/engine/mod.rs"
    - "src/execution/rest_client.rs"
    - "src/main.rs"

key-decisions:
  - "Explicit serde rename per field (not rename_all=camelCase) because camelCase mishandles IMRate -> imRate instead of the correct accountIMRate"
  - "Margin check at priority 1.5 (between kill switch and stale data) so emergency flatten fires before any other checks"
  - "REST seeding best-effort: failed wallet balance query logs warning and continues with zeros (WS will update on first trade)"
  - "Wallet channel is optional: only created when margin config exists, None for backward compatibility"
  - "Base max position stored separately so ReduceLimits -> Normal transition restores original limits"

patterns-established:
  - "Tiered risk response: monitor -> action enum -> risk gate -> engine behavior"
  - "REST+WS dual-source pattern for state that has no WS snapshot on subscribe"
  - "Optional subsystem activation via config presence (margin: Option<MarginConfig>)"

# Metrics
duration: 9min
completed: 2026-02-16
---

# Phase 5 Plan 3: Margin Monitoring (RISK-11) Summary

**Tiered margin monitoring with wallet WS integration: ReduceLimits at 70% IM, CancelAndUnwind at 85%, EmergencyFlatten at 95% with kill switch -- REST-seeded on startup, WS-updated in real-time**

## Performance

- **Duration:** 9 min
- **Started:** 2026-02-16T11:17:21Z
- **Completed:** 2026-02-16T11:26:16Z
- **Tasks:** 3
- **Files modified:** 10

## Accomplishments
- MarginMonitor with 4-tier action classification (Normal/ReduceLimits/CancelAndUnwind/EmergencyFlatten) based on account IM rate thresholds
- Private WS subscribes to "wallet" topic alongside "order.linear", forwarding WalletData via optional channel
- Risk gate integration: EmergencyFlatten triggers kill switch, CancelAndUnwind rejects all quotes, ReduceLimits halves effective position limits
- REST get_wallet_balance endpoint seeds initial margin state on startup (wallet WS has no snapshot on subscribe)
- Stats output includes IM rate when margin monitoring is active
- 20 new tests (14 margin monitor + 5 risk gate margin + 1 REST wallet balance = 309 total)

## Task Commits

Each task was committed atomically:

1. **Task 1: MarginMonitor struct, MarginConfig, wallet data parsing** - `edf9041` (feat)
2. **Task 2: Wallet WS subscription and message forwarding** - `53b03cc` (feat)
3. **Task 3: Risk gate integration and engine wiring** - `e41d02b` (feat)

## Files Created/Modified
- `src/risk/margin_monitor.rs` - MarginMonitor struct, MarginAction enum, WalletData deserialization, 14 tests
- `src/risk/mod.rs` - Added `pub mod margin_monitor` export
- `src/risk/pre_trade.rs` - MarginAction check at priority 1.5, MarginEmergency/MarginCancelUnwind rejections, set_margin_action/set_effective_max_position methods, 5 new tests
- `src/config/settings.rs` - MarginConfig struct, Option<MarginConfig> on RiskConfig with serde(default)
- `src/config/validation.rs` - Margin threshold ordering validation (reduce < cancel < emergency)
- `config.toml` - [risk.margin] section with default thresholds (70%/85%/95%, 0.5 factor)
- `src/feed/private_ws.rs` - wallet_tx parameter, dual-topic subscription, wallet message routing
- `src/engine/mod.rs` - MarginMonitor initialization, REST seeding, wallet_rx in select! loop, margin state update on each tick, IM rate in stats
- `src/execution/rest_client.rs` - WalletBalanceInfo/WalletBalance types, get_wallet_balance REST endpoint, deserialization test
- `src/main.rs` - Wallet channel creation, wallet_tx passed to private WS, wallet_rx passed to engine

## Decisions Made
- **Explicit serde rename:** Used `#[serde(rename = "accountIMRate")]` per field instead of `rename_all = "camelCase"` because camelCase transformation produces "accountImRate" for "accountIMRate" -- consecutive uppercase letters are not handled correctly by camelCase.
- **Priority 1.5 placement:** Margin check inserted between kill switch (1) and stale data (2) so emergency flatten fires immediately after verifying the kill switch isn't already active.
- **Best-effort REST seeding:** If get_wallet_balance fails on startup, the monitor starts with zeros (Normal action) and will be updated by the first wallet WS message after a trade occurs.
- **Optional wallet channel:** wallet_tx is only created when margin config exists in config.toml. Passing None to connect_private_ws subscribes only to "order.linear" (backward compatible).
- **Base position restoration:** base_max_position_lots stored separately from the mutable max on RiskManager, ensuring Normal tier restores full limits after a ReduceLimits episode.

## Deviations from Plan

None - plan executed exactly as written.

## Issues Encountered
None - all three tasks compiled and tested cleanly on first pass.

## User Setup Required
None - no external service configuration required. Margin monitoring activates automatically when [risk.margin] section is present in config.toml (which it now is by default).

## Next Phase Readiness
- Phase 05 plan 03 is the final plan in this phase -- all 3 plans complete
- A-S math (05-01), integration (05-02 pending), and margin monitoring (05-03) form the complete Avellaneda-Stoikov and signal refinement phase
- Margin monitor is ready for live testing: thresholds are conservative (70/85/95%) and the system degrades gracefully

## Self-Check: PASSED

- All key files exist (src/risk/margin_monitor.rs, src/risk/pre_trade.rs, src/engine/mod.rs, src/execution/rest_client.rs, src/main.rs, config.toml)
- All commits verified (edf9041, 53b03cc, e41d02b)
- 309 tests pass (289 existing + 20 new)
- Zero compiler warnings

---
*Phase: 05-avellaneda-stoikov-and-signal-refinement*
*Completed: 2026-02-16*
