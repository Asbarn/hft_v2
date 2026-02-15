# Coding Conventions

**Analysis Date:** 2026-02-15

## Language & Edition

**Rust Edition:**
- Edition: 2024 (as specified in `Cargo.toml`)
- All code should target Rust 2024 syntax and features

## Naming Patterns

**Files:**
- Snake case for file names: `module_name.rs`
- Entry point: `main.rs` for binaries
- Module organization: one module per file or module directory with `mod.rs`

**Functions:**
- Snake case: `fn calculate_order_price()`, `fn process_market_data()`
- Internal helper functions can be prefixed with `_` if not intended for external use
- Async functions should follow the same convention but may be suffixed with `_async` for clarity

**Variables:**
- Snake case for mutable and immutable variables: `let order_id = 123`, `let mut market_state = State::new()`
- Constants and static variables: SCREAMING_SNAKE_CASE: `const MAX_ORDERS: usize = 10000`
- Private fields in structs use leading underscore if intentionally hidden: `_cache`

**Types & Traits:**
- PascalCase for structs, enums, traits: `OrderBook`, `MarketData`, `ExecutionEngine`
- Lifetime parameters in generics: `'a`, `'static`
- Type parameters: Single uppercase letters for simple cases (`T`), or descriptive (`TOrder`, `TMarket`)

**Module Names:**
- Snake case: `market_data`, `order_management`, `exchange_interface`
- Group related functionality in submodules: `order::execution`, `order::validation`

## Code Style

**Formatting:**
- Use `rustfmt` for all Rust code formatting
- Default Rust formatting rules apply - ensure code runs through `cargo fmt` before commit
- Line length: Follow rustfmt defaults (100 characters standard, configurable)
- Indentation: 4 spaces (Rust standard)

**Linting:**
- Use `cargo clippy` for linting warnings and best practices
- All clippy warnings should be addressed or explicitly `#[allow(...)]` with justification
- Common lints to follow: `#[warn(missing_docs)]` for public APIs in HFT context

## Documentation Comments

**Doc Comments:**
- Use `///` for documenting public items (functions, types, modules)
- Use `//!` for module-level documentation at the top of files
- Include examples in doc comments for complex types and functions

**Example Pattern:**
```rust
/// Executes an order on the market.
///
/// This function handles the core order execution logic for the trading system.
///
/// # Arguments
///
/// * `order` - The order to execute
/// * `market_data` - Current market data context
///
/// # Returns
///
/// Returns `Ok(ExecutionResult)` on successful execution, or `Err(ExecutionError)` if validation fails.
///
/// # Example
///
/// ```
/// let result = execute_order(&order, &market_data)?;
/// ```
pub fn execute_order(order: &Order, market_data: &MarketData) -> Result<ExecutionResult, ExecutionError> {
    // implementation
}
```

**Comments:**
- Use `//` for inline comments explaining WHY, not WHAT (code should be self-documenting)
- Avoid comments that simply repeat what the code does
- Document non-obvious performance implications or design decisions

## Import Organization

**Order:**
1. Standard library imports (`use std::...`)
2. External crate imports (alphabetically)
3. Internal crate imports (`crate::...` or relative paths)
4. Relative imports from parent/sibling modules

**Example:**
```rust
use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::Mutex;

use crate::order::Order;
use crate::market::MarketData;

use super::validation;
```

**Path Style:**
- Prefer absolute paths with `crate::` over relative imports for clarity
- Use glob imports (`use module::*;`) sparingly and only for frequently used types
- Group related imports together with blank lines between sections

## Error Handling

**Pattern:**
- Use `Result<T, E>` for fallible operations, not exceptions
- Define custom error types as enums when possible

**Example:**
```rust
#[derive(Debug)]
pub enum ExecutionError {
    InvalidOrderSize { requested: usize, max: usize },
    InsufficientLiquidity { requested: f64, available: f64 },
    MarketClosed,
    ValidationFailed(String),
}

pub fn execute_order(order: &Order) -> Result<ExecutionResult, ExecutionError> {
    if order.size == 0 {
        return Err(ExecutionError::InvalidOrderSize {
            requested: order.size,
            max: 1_000_000
        });
    }
    Ok(ExecutionResult::default())
}
```

**Panic Handling:**
- Avoid `panic!()` in library code; prefer returning `Result`
- Use `expect()` only for non-recoverable initialization errors with clear messages
- In binary code, panic only at the top-level error handler

## Type Annotations

**Explicit Types:**
- Always annotate function parameters and return types
- Use type inference for internal variables when obvious from context
- For HFT performance-critical code, explicitly specify numeric types to avoid type coercion

**Example:**
```rust
// Good - clear intent
fn calculate_spread(bid: f64, ask: f64) -> f64 {
    ask - bid
}

// Good - type inferred from context
let spread = ask - bid;  // Both are f64, so result is f64

// Avoid - unclear numeric type
let price = 100;  // Should be f64 or u64 depending on context
```

## Lifetimes

**Usage:**
- Use explicit lifetimes only when necessary for clarity
- Avoid over-complicating with lifetime parameters in high-frequency code paths
- Document lifetime requirements for shared data structures

## Async/Await

**Pattern:**
- Mark async functions with `async` keyword
- Use `.await` consistently for async operations
- Consider performance implications in hot paths; avoid unnecessary async overhead

**Example:**
```rust
pub async fn fetch_market_data(symbol: &str) -> Result<MarketData, FetchError> {
    // async implementation
}
```

## Memory Management

**Ownership Rules:**
- Follow Rust's ownership model strictly; don't work around it
- Use `Arc<T>` for shared ownership in concurrent contexts
- Use `Mutex` or `RwLock` for mutable shared state, not bare references
- Avoid `unsafe` unless absolutely necessary, with clear documentation

## Constant Definitions

**Location:**
- Define configuration constants at module or crate level
- Use `const` for compile-time constants
- Use `lazy_static!` or similar for runtime initialization of static values

**Example:**
```rust
pub const MAX_ORDER_SIZE: usize = 1_000_000;
pub const DEFAULT_TIMEOUT_MS: u64 = 5000;

lazy_static::lazy_static! {
    pub static ref CONFIG: Config = Config::load();
}
```

## Struct and Enum Design

**Structs:**
- Keep structs focused on a single responsibility
- Mark fields as `pub` only if part of public API; use `pub(crate)` or private otherwise
- Implement `Default` for commonly used structs

**Enums:**
- Use enums for representing state, results, or fixed sets of options
- Associate data with enum variants when relevant

**Example:**
```rust
pub enum OrderStatus {
    Pending,
    Executing,
    Filled { quantity: usize, price: f64 },
    Cancelled { reason: String },
}

pub struct Order {
    pub id: u64,
    pub symbol: String,
    status: OrderStatus,  // Private, accessed through methods
}
```

## Visibility

**Guidelines:**
- Default to private; make items public only when needed
- Use `pub(crate)` for internal API visibility
- Use `pub(super)` for parent module visibility
- Use `pub` for external API

## Testing Conventions

**Test Module Location:**
- Tests live in a `#[cfg(test)]` module within the same file or dedicated test files
- Test file naming: `{module}_test.rs` or integrate into module with `#[cfg(test)] mod tests { ... }`

**Test Function Naming:**
- Prefix with `test_` for simple tests
- Use descriptive names: `test_order_execution_with_insufficient_liquidity()`
- Structure: `test_{function}_{scenario}_{expected_outcome}`

---

*Convention analysis: 2026-02-15*
