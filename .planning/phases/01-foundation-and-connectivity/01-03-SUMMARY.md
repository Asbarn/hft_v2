---
phase: 01-foundation-and-connectivity
plan: 03
subsystem: feed
tags: [rust, websocket, tokio-tungstenite, bybit-v5, reconnection, heartbeat, clock-sync, futures-util]

# Dependency graph
requires:
  - phase: 01-01
    provides: "Cargo.toml with all Phase 1 dependencies, module stubs, core types"
  - phase: 01-02
    provides: "Config::load, init_logging, Credentials, build.rs git hash, config.toml"
provides:
  - "WsMessage and OrderbookData structs with serde Deserialize for all Bybit V5 WebSocket message types"
  - "Helper methods: is_pong, is_sub_response, is_snapshot, is_delta, is_server_restart"
  - "Clock sync: sync_clock fetches /v5/market/time and computes local-server offset via atomic global"
  - "server_time_ms() provides offset-adjusted timestamps for exchange-aligned timing"
  - "WebSocket client with automatic reconnection (exponential backoff 1s-30s with jitter)"
  - "Heartbeat ping loop sending Bybit V5 protocol pings every 20 seconds"
  - "main.rs application entry point wiring config, logging, credentials, clock sync, and feed"
  - "Graceful Ctrl+C shutdown via tokio::select! on tokio::signal::ctrl_c()"
  - "Live-verified connectivity to wss://stream.bybit.com/v5/public/linear with orderbook.50.BTCUSDT"
affects: [02-order-book, 03-market-making, 04-signals, 05-advanced-strategies, 06-optimization]

# Tech tracking
tech-stack:
  added: [futures-util]
  patterns: [ws-reconnection-with-exponential-backoff, heartbeat-ping-pong, clock-sync-offset, split-sink-stream-ownership, graceful-shutdown-tokio-select]

key-files:
  created:
    - src/feed/messages.rs
    - src/feed/client.rs
    - src/feed/heartbeat.rs
    - src/feed/clock.rs
    - src/main.rs
  modified:
    - src/feed/mod.rs
    - Cargo.toml
    - Cargo.lock

key-decisions:
  - "Sink ownership: heartbeat task exclusively owns the WebSocket sink; subscription sent before split -- simplest pattern for Phase 1 (no Arc<Mutex> needed)"
  - "Clock sync uses timeNano field (not timeSecond) for millisecond precision"
  - "Backoff resets after connection lasts >60 seconds (indicates successful establishment)"
  - "Jitter uses system time nanos as cheap randomness source (no rand crate dependency)"
  - "Delta messages logged at debug level to avoid flooding (50+ msg/sec at orderbook.50 depth)"
  - "WsMessage is flat catch-all struct with all fields optional -- avoids complex tagged enum for Phase 1"

patterns-established:
  - "WebSocket reconnection: outer loop with backoff + inner connect_and_run that returns on disconnect"
  - "Heartbeat: dedicated tokio::spawn task that owns sink, aborted when message loop exits"
  - "Message handling: pattern match on message type helpers, log at appropriate level per type"
  - "Startup sequence: config -> logging -> credentials -> clock sync -> feed (with tokio::select for Ctrl+C)"
  - "Clock sync: best-effort at startup (warn on failure, don't crash) -- non-critical for Phase 1"

# Metrics
duration: 5min
completed: 2026-02-15
---

# Phase 1 Plan 03: WebSocket Feed Summary

**Bybit V5 WebSocket client with orderbook.50.BTCUSDT subscription, automatic reconnection with exponential backoff, heartbeat ping/pong, clock synchronization, and full main.rs application wiring**

## Performance

- **Duration:** 5 min
- **Started:** 2026-02-15T14:37:42Z
- **Completed:** 2026-02-15T14:43:30Z
- **Tasks:** 2
- **Files modified:** 8

## Accomplishments
- Live-verified WebSocket connectivity to Bybit mainnet public stream with 50-level orderbook snapshots and deltas
- Subscription confirmation, snapshot with 50 bids/50 asks (best_bid=69108.60, best_ask=69108.70), and streaming deltas at ~50 msg/sec
- Heartbeat ping sent immediately on connect, pong received successfully
- Clock synchronized with Bybit server (offset=435ms, rtt=908ms)
- Startup logs display version 0.1.0, git hash 08b9402, exchange URLs, symbol config, credential presence
- 37 total unit tests (7 new: 5 message parsing + 2 clock offset)
- Clippy clean, zero warnings

## Task Commits

Each task was committed atomically:

1. **Task 1: Implement Bybit WebSocket message types and clock synchronization** - `6e78299` (feat)
2. **Task 2: Implement WebSocket client with reconnection, heartbeat, and main.rs wiring** - `27ad45d` (feat)

## Files Created/Modified
- `src/feed/mod.rs` - Feed module declaring messages, client, heartbeat, clock submodules
- `src/feed/messages.rs` - WsMessage and OrderbookData structs with serde Deserialize and 5 helper methods
- `src/feed/clock.rs` - Clock sync via /v5/market/time, atomic offset storage, server_time_ms() accessor
- `src/feed/heartbeat.rs` - Heartbeat ping sender every 20s using Bybit V5 protocol format
- `src/feed/client.rs` - WebSocket client with reconnection loop, subscription, and message handling
- `src/main.rs` - Application entry point: config -> logging -> credentials -> clock sync -> feed + Ctrl+C
- `Cargo.toml` - Added futures-util dependency for StreamExt/SinkExt
- `Cargo.lock` - Updated lockfile with futures-util resolution

## Decisions Made
- Sink ownership given exclusively to heartbeat task; subscription sent before stream split (simplest Phase 1 pattern, avoids Arc<Mutex> complexity)
- Clock sync uses `timeNano` field divided by 1,000,000 for millisecond precision (plan suggested `timeSecond` but nano is more precise)
- Backoff resets after connection lasts >60 seconds (distinguishes transient failures from stable connections)
- System time nanos used for jitter randomness (avoids pulling in rand crate for a single use)
- Delta messages at debug level, snapshots at info (prevents log flooding at 50+ msg/sec)
- WsMessage is a flat struct with all Optional fields rather than a tagged enum (simpler deserialization for Phase 1; can refactor later if needed)

## Deviations from Plan

### Auto-fixed Issues

**1. [Rule 1 - Bug] Used timeNano instead of timeSecond for clock sync**
- **Found during:** Task 1 (clock.rs implementation)
- **Issue:** Plan referenced `timeSecond` field from /v5/market/time response, but `timeNano` provides millisecond precision when divided by 1,000,000
- **Fix:** Changed to parse `result.timeNano` and divide by 1,000,000 instead of parsing `result.timeSecond` and multiplying by 1,000
- **Files modified:** src/feed/clock.rs
- **Verification:** Live test showed correct offset computation (435ms)
- **Committed in:** `6e78299` (Task 1 commit)

---

**Total deviations:** 1 auto-fixed (1 bug)
**Impact on plan:** Minor field name change for better precision. No scope creep.

## Issues Encountered
None.

## User Setup Required
None - connects to public Bybit mainnet WebSocket which requires no API keys.

## Next Phase Readiness
- All Phase 1 success criteria met:
  1. Binary connects to Bybit and prints raw L2 orderbook messages
  2. Configuration loads from TOML with validated exchange settings
  3. WebSocket auto-reconnects after disconnect with exponential backoff
  4. Startup logs display active config values and build metadata
  5. Clock sync computes offset from Bybit server time
  6. Heartbeat prevents connection timeout
  7. Graceful shutdown on Ctrl+C
- Ready for Phase 2: Order book construction from snapshot/delta messages
- WsMessage types ready for OrderbookData parsing in the book builder
- server_time_ms() ready for latency calculations

## Self-Check: PASSED

All 8 files verified present. Both commits verified in git log (6e78299, 27ad45d).

---
*Phase: 01-foundation-and-connectivity*
*Completed: 2026-02-15*
