# Testing Patterns

**Analysis Date:** 2026-02-15

## Test Framework

**Runner:**
- Built-in Rust test framework via `cargo test`
- Edition: 2024
- No external testing frameworks currently configured

**Assertion Library:**
- Standard Rust assertions: `assert!`, `assert_eq!`, `assert_ne!`
- Recommend adding `pretty_assertions` crate for better diff output in future
- Error messages: Use `assert!()` with explicit messages for clarity

**Run Commands:**
```bash
cargo test                    # Run all tests
cargo test -- --nocapture    # Run with output printing
cargo test -- --test-threads=1  # Run sequentially (useful for integration tests)
cargo watch -x test           # Watch mode (requires cargo-watch)
cargo tarpaulin               # Coverage (requires cargo-tarpaulin)
```

## Test File Organization

**Location:**
- Tests are co-located with implementation code using `#[cfg(test)] mod tests { ... }`
- Integration tests can be placed in `tests/` directory at crate root
- Unit tests: in same file as code being tested
- Integration tests: in `tests/` directory

**Naming:**
- Test files: `{feature}_test.rs` or integrated as `#[cfg(test)] mod tests`
- Test modules: `mod tests` for grouped unit tests
- Test functions: `test_{function_name}_{scenario}`

**Directory Structure:**
```
hft_v2/
├── src/
│   ├── main.rs              # Binary entry point
│   ├── order/
│   │   ├── mod.rs          # Order module
│   │   ├── execution.rs     # Execution logic + #[cfg(test)] tests
│   │   └── validation.rs    # Validation logic + #[cfg(test)] tests
│   ├── market/
│   │   ├── mod.rs
│   │   └── data.rs
│   └── lib.rs              # Library entry point (if needed)
└── tests/
    ├── integration_test.rs   # Integration tests
    └── e2e_test.rs          # End-to-end tests
```

## Test Structure

**Unit Test Pattern:**
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_execute_order_with_valid_input() {
        // Arrange
        let order = Order::new(1, "AAPL", 100, 150.50);
        let market_data = create_test_market_data();

        // Act
        let result = execute_order(&order, &market_data);

        // Assert
        assert!(result.is_ok());
        let execution = result.unwrap();
        assert_eq!(execution.status, ExecutionStatus::Success);
    }

    #[test]
    fn test_execute_order_with_invalid_size() {
        // Arrange
        let order = Order::new(1, "AAPL", 0, 150.50);  // Invalid: 0 size

        // Act
        let result = execute_order(&order, &create_test_market_data());

        // Assert
        assert!(result.is_err());
        match result.unwrap_err() {
            ExecutionError::InvalidOrderSize { .. } => (),  // Expected
            _ => panic!("Unexpected error type"),
        }
    }
}
```

**Setup/Teardown:**
- Use helper functions for test data creation (test fixtures)
- Setup: Create fixtures before test runs
- Teardown: Rust's Drop trait handles automatic cleanup
- Avoid global state; prefer immutable fixtures

**Fixture Pattern:**
```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_order() -> Order {
        Order::new(1, "AAPL", 100, 150.50)
    }

    fn create_test_market_data() -> MarketData {
        MarketData {
            bid: 150.40,
            ask: 150.60,
            timestamp: SystemTime::now(),
        }
    }

    #[test]
    fn test_something() {
        let order = create_test_order();
        let market = create_test_market_data();
        // test code
    }
}
```

**Assertion Pattern:**
```rust
// Simple assertions
assert!(condition);
assert_eq!(actual, expected);
assert_ne!(actual, unexpected);

// With custom messages
assert_eq!(result.len(), 3, "Expected 3 orders but got {}", result.len());

// Option/Result assertions
assert!(option.is_some());
assert!(result.is_ok());
assert_eq!(result.unwrap(), expected_value);
```

## Mocking

**Framework:**
- `mockall` crate for trait-based mocking (recommended for HFT)
- `mocktopus` for ad-hoc mocking
- Manual mocks using test-specific traits

**Pattern - Trait-Based Mocking with `mockall`:**
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use mockall::predicate::*;
    use mockall::mock;

    mock! {
        MarketDataProvider {}
        impl MarketDataProvider for MarketDataProvider {
            fn get_price(&self, symbol: &str) -> f64;
        }
    }

    #[test]
    fn test_with_mocked_market_data() {
        let mut mock_provider = MockMarketDataProvider::new();
        mock_provider
            .expect_get_price()
            .with(eq("AAPL"))
            .times(1)
            .returning(|_| 150.50);

        let result = execute_order(&mock_provider);
        assert!(result.is_ok());
    }
}
```

**What to Mock:**
- External dependencies: market data providers, exchange APIs, databases
- Time-dependent operations: use mock clocks for testing time-based logic
- Random/non-deterministic operations: seed RNG or provide test values

**What NOT to Mock:**
- Core business logic: test directly, don't mock away the feature
- Validation functions: test actual validation, not mocks
- Error handling: test real error paths, not mocked errors
- Struct behavior: test real implementations unless external

## Fixtures and Factories

**Test Data Creation:**
```rust
#[cfg(test)]
mod tests {
    use super::*;

    struct TestOrderBuilder {
        id: u64,
        symbol: String,
        size: usize,
        price: f64,
    }

    impl TestOrderBuilder {
        fn new() -> Self {
            TestOrderBuilder {
                id: 1,
                symbol: "AAPL".to_string(),
                size: 100,
                price: 150.50,
            }
        }

        fn with_symbol(mut self, symbol: &str) -> Self {
            self.symbol = symbol.to_string();
            self
        }

        fn build(self) -> Order {
            Order::new(self.id, &self.symbol, self.size, self.price)
        }
    }

    #[test]
    fn test_with_custom_order() {
        let order = TestOrderBuilder::new()
            .with_symbol("GOOGL")
            .build();
        // Test code
    }
}
```

**Fixture Location:**
- Define in `#[cfg(test)]` module in same file
- For shared fixtures across multiple test files, create `tests/fixtures.rs` or `tests/common/mod.rs`
- Keep test data close to where it's used for readability

## Coverage

**Requirements:**
- Not enforced at present
- Recommend: Minimum 80% coverage for critical paths (order execution, validation)
- Higher coverage (95%+) for safety-critical functionality

**View Coverage:**
```bash
# Using cargo-tarpaulin
cargo tarpaulin --out Html

# Using cargo-llvm-cov
cargo llvm-cov --html

# Simple coverage report
cargo tarpaulin
```

## Test Types

**Unit Tests:**
- Scope: Single function or small component
- Approach: Test in isolation, mock dependencies
- Location: `#[cfg(test)]` module in source file
- Example: Testing `validate_order()` function with various inputs

**Integration Tests:**
- Scope: Multiple components working together
- Approach: Test realistic workflows, minimal mocking
- Location: `tests/` directory
- Example: Testing complete order execution flow from entry to settlement

**Property-Based Tests:**
- Framework: `proptest` crate (not yet integrated)
- Approach: Generate random inputs and verify properties
- Example: Test that order size validation works for all numeric ranges

**End-to-End Tests:**
- Scope: Full system including external integrations
- Approach: Minimal mocking, test against real or staging systems
- Location: `tests/e2e/` directory
- Example: Test order execution against real exchange API (in staging environment)

## Async Testing

**Pattern for Tokio async code:**
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use tokio::test;

    #[tokio::test]
    async fn test_async_order_execution() {
        let order = Order::new(1, "AAPL", 100, 150.50);
        let result = execute_order_async(&order).await;
        assert!(result.is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_concurrent_executions() {
        // Test code for multi-threaded scenario
    }
}
```

**Timeout Handling:**
```rust
#[tokio::test]
async fn test_with_timeout() {
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        execute_order_async(&order)
    ).await;
    assert!(result.is_ok());
}
```

## Error Testing

**Pattern:**
```rust
#[test]
fn test_error_handling() {
    let order = invalid_order();
    let result = execute_order(&order);

    // Test that it returns an error
    assert!(result.is_err());

    // Test the specific error type
    match result.unwrap_err() {
        ExecutionError::InvalidOrderSize { requested, max } => {
            assert_eq!(requested, 0);
            assert_eq!(max, 1_000_000);
        }
        other => panic!("Unexpected error: {:?}", other),
    }
}
```

## Test Performance

**Considerations for HFT:**
- Keep unit tests fast (< 1ms each)
- Separate slow integration tests from fast unit tests
- Use `#[ignore]` for slow tests in CI
- Profile tests to identify bottlenecks

**Example:**
```rust
#[test]
#[ignore]  // Run with: cargo test -- --ignored
fn test_slow_integration() {
    // Slow test code
}
```

## Test Organization Best Practices

**Grouping:**
- Group related tests in `mod tests`
- Use descriptive test names that indicate what is being tested
- One assertion per test when possible (make failure reason clear)
- Multiple assertions only when testing related properties

**Test Independence:**
- Each test must be runnable independently
- No shared mutable state between tests
- No test should depend on the order of execution
- Use fixtures/builders for consistent test setup

---

*Testing analysis: 2026-02-15*
