# Codebase Structure

**Analysis Date:** 2026-02-15

## Directory Layout

```
hft_v2/
├── src/                    # Rust source code
│   └── main.rs            # Application entry point
├── target/                # Build artifacts (generated, not committed)
├── .planning/             # GSD documentation and planning
│   └── codebase/          # Analysis documents
├── Cargo.toml             # Project manifest and dependencies
├── Cargo.lock             # Locked dependency versions
└── hft_v2.iml             # IntelliJ IDEA project metadata
```

## Directory Purposes

**src/:**
- Purpose: All Rust source code for the HFT application
- Contains: Main binary code, modules (future), libraries (future)
- Key files: `src/main.rs` - application entry point

**target/:**
- Purpose: Build artifacts and compiled binaries
- Contains: Debug and release builds, dependencies compiled code
- Generated: Yes
- Committed: No (listed in .gitignore)

**.planning/codebase/:**
- Purpose: Architecture and implementation guidance documentation
- Contains: Analysis documents (ARCHITECTURE.md, STRUCTURE.md, etc.)
- Generated: No (manually written by developers and GSD tools)
- Committed: Yes

**Project Root:**
- Contains: Build configuration and project metadata
- Key files: `Cargo.toml` (dependencies, metadata), `Cargo.lock` (version lock)

## Key File Locations

**Entry Points:**
- `src/main.rs`: Binary entry point for HFT application; contains `fn main()`

**Configuration:**
- `Cargo.toml`: Project metadata, dependencies, build settings
- `Cargo.lock`: Locked versions of all dependencies

**Build Artifacts:**
- `target/debug/`: Debug builds (default from `cargo build`)
- `target/release/`: Optimized release builds (from `cargo build --release`)

**Core Logic:**
- `src/main.rs`: Currently contains all application code (to be modularized)

## Naming Conventions

**Files:**
- `main.rs`: Binary crate entry point (required by Cargo)
- `lib.rs`: Library crate entry point (future, if creating shared library)
- `module_name.rs`: Module files use snake_case
- `*.rs`: All Rust source files use `.rs` extension

**Directories:**
- `src/`: Source directory (required by Cargo convention)
- `src/submodule/`: Submodules use snake_case for directories
- `tests/`: Integration tests (future)
- `benches/`: Performance benchmarks (future)

**Modules (Future Pattern):**
- `src/market_data.rs` or `src/market_data/mod.rs` - market data handling
- `src/strategy.rs` - trading strategy logic
- `src/exchange.rs` - exchange API integration
- `src/order.rs` - order management and execution
- `src/position.rs` - position tracking and P&L
- `src/config.rs` - configuration loading
- `src/error.rs` - error types and handling

## Where to Add New Code

**New Feature (Trading Strategy):**
- Primary code: `src/strategy.rs` (new file) with strategy trait/implementations
- Associated types: `src/signal.rs` (new file) for signal types
- Tests: `src/strategy.rs` with `#[cfg(test)]` module or `tests/strategy_tests.rs`

**New Module/Component (Exchange Integration):**
- Implementation: `src/exchange/mod.rs` (new directory structure)
  - `src/exchange/api_client.rs` - HTTP/WebSocket client
  - `src/exchange/models.rs` - Order and market data types
  - `src/exchange/error.rs` - Exchange-specific errors
- Module declaration: Add `mod exchange;` to `src/main.rs`
- Tests: `tests/exchange_integration.rs` for integration tests

**Utilities (Shared Helpers):**
- Location: `src/utils.rs` or `src/helpers.rs` for small utilities
- Larger utilities: Create dedicated module `src/math.rs`, `src/time.rs`, etc.
- Shared types: `src/types.rs` or organize by domain (e.g., `src/market_data/types.rs`)

**Constants and Configuration:**
- Location: `src/config.rs` for application-level configuration
- Feature-specific: Place constants at top of relevant modules
- Magic numbers: Extract to `const` declarations with documentation

## Recommended Modularization Path

**Phase 1 - Core Structure:**
1. Create `src/error.rs` - Define `HftError` enum and error handling
2. Create `src/config.rs` - Load environment variables and configuration
3. Create `src/types.rs` - Common types used across modules

**Phase 2 - Market Data:**
1. Create `src/market_data/mod.rs` - Market data handling module
2. Create `src/market_data/tick.rs` - Tick data structures
3. Create `src/market_data/cache.rs` - In-memory market data cache

**Phase 3 - Exchange Integration:**
1. Create `src/exchange/mod.rs` - Exchange API module
2. Create `src/exchange/client.rs` - API client implementation
3. Create `src/exchange/models.rs` - Order and response types

**Phase 4 - Trading Logic:**
1. Create `src/order.rs` - Order management
2. Create `src/position.rs` - Position tracking
3. Create `src/strategy.rs` - Trading strategy implementations

**Phase 5 - Main Application:**
1. Refactor `src/main.rs` - Bootstrap and orchestration only
2. Create `src/app.rs` - Application state and event loop

## Special Directories

**target/:**
- Purpose: Cargo build output directory
- Generated: Yes (by `cargo build`)
- Committed: No (see .gitignore)
- Cleanup: `cargo clean` removes entire directory

**.planning/:**
- Purpose: GSD planning and analysis artifacts
- Generated: Partially (analysis documents auto-generated)
- Committed: Yes
- Contains: Architecture docs, phase plans, implementation notes

**.idea/:**
- Purpose: IntelliJ IDEA IDE configuration
- Generated: Yes (by IDE)
- Committed: Typically no (should be in .gitignore)
- Safety: IDE metadata, safe to regenerate

## Build Commands Reference

```bash
cargo build              # Compile in debug mode
cargo build --release   # Compile optimized release build
cargo run               # Build and run application
cargo test              # Run all tests
cargo clean             # Remove target/ directory
cargo check             # Fast syntax/type check without building
cargo fmt               # Format code with rustfmt
cargo clippy            # Lint code with clippy
```

---

*Structure analysis: 2026-02-15*
