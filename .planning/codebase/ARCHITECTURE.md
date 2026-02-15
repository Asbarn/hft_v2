# Architecture

**Analysis Date:** 2026-02-15

## Pattern Overview

**Overall:** Bare minimum single-binary CLI application

**Key Characteristics:**
- Monolithic structure with single entry point
- No current layering or modularization
- Flat module organization ready for expansion
- Foundation for High-Frequency Trading (HFT) system

## Layers

Currently, the codebase has not yet implemented distinct layers. This section describes the recommended architecture for growth:

**Recommended Layer Structure:**

**CLI/Entry Point Layer:**
- Purpose: Command-line interface and application bootstrap
- Location: `src/main.rs`
- Contains: Application entry point, configuration parsing, command dispatch
- Depends on: Business logic layer
- Used by: Cargo runtime

**Business Logic Layer:**
- Purpose: Core trading logic and market data processing
- Location: `src/` (to be expanded with modules like `market_data.rs`, `trading_strategy.rs`, `order_manager.rs`)
- Contains: Algorithm implementations, order management, position tracking
- Depends on: Data layer and exchange connectors
- Used by: CLI layer

**Exchange/API Layer:**
- Purpose: Communication with external trading venues
- Location: `src/` (to be expanded with modules like `exchange.rs`, `api_client.rs`)
- Contains: API clients, WebSocket handlers, order submission
- Depends on: HTTP/WebSocket libraries
- Used by: Business logic layer

**Data Layer:**
- Purpose: Market data aggregation and caching
- Location: `src/` (to be expanded with modules like `data_handler.rs`, `cache.rs`)
- Contains: OHLC bars, tick data, order books
- Depends on: Exchange API layer
- Used by: Business logic layer

## Data Flow

**Market Data Ingestion:**

1. Exchange API client connects to market data feeds (WebSocket/REST)
2. Raw market data received from exchange
3. Data handler processes and normalizes ticks
4. Market data cache updated with current state
5. Trading strategy subscribes to and consumes normalized data

**Order Execution:**

1. Trading strategy generates trading signals
2. Order manager formats order request
3. Exchange API client submits order to venue
4. Order confirmation/fill received from exchange
5. Position tracker updates internal state
6. Logging records execution details

**State Management:**
- In-memory storage for current market state, open positions, and cash balance
- Event-driven updates as new market data and order fills arrive
- No persistent state layer currently (recommended for production)

## Key Abstractions

**Trading Strategy Abstraction (planned):**
- Purpose: Encapsulate algorithmic decision-making independent of venue
- Examples: `src/strategy.rs` (future), `src/signals.rs` (future)
- Pattern: Trait-based interface allowing multiple strategy implementations

**Market Data Abstraction (planned):**
- Purpose: Unified interface to heterogeneous market data sources
- Examples: `src/market_data.rs` (future), `src/normalizer.rs` (future)
- Pattern: Adapter pattern for different exchange APIs

**Order Management Abstraction (planned):**
- Purpose: Abstract order lifecycle tracking across multiple venues
- Examples: `src/order.rs` (future), `src/position.rs` (future)
- Pattern: State machine pattern for order states

## Entry Points

**Binary Executable:**
- Location: `src/main.rs`
- Triggers: `cargo run` or direct binary execution
- Responsibilities:
  - Initialize application components
  - Parse command-line arguments
  - Bootstrap market data feeds
  - Enter trading loop
  - Graceful shutdown handling

## Error Handling

**Strategy:** Result-based error handling using Rust's Result type

**Patterns (recommended for implementation):**
- Use `Result<T, E>` for fallible operations
- Define custom error enum: `enum HftError { ... }`
- Implement `From` traits for error conversion
- Log errors with context before propagating
- Never panic in production paths (reserved for debugging)

## Cross-Cutting Concerns

**Logging:** Not yet implemented - recommend using `tracing` or `log` crate for structured logging throughout data flow

**Validation:** Not yet implemented - should validate:
- Market data prices and volumes (detect stale/invalid ticks)
- Order parameters (quantity, price limits)
- Configuration values at startup

**Authentication:** Not yet implemented - will need:
- API key management for exchange connections
- Secure credential storage (environment variables or credential files)
- Rate limiting awareness

---

*Architecture analysis: 2026-02-15*
