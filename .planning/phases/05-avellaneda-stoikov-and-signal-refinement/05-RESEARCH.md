# Phase 5: Avellaneda-Stoikov and Signal Refinement - Research

**Researched:** 2026-02-16
**Domain:** Avellaneda-Stoikov market making model, OFI-based quote skewing, dynamic gamma, session flattening, margin monitoring
**Confidence:** HIGH

## Summary

Phase 5 replaces the fixed-spread quoting strategy with the Avellaneda-Stoikov (A-S) model, an academically-grounded optimal market making framework from the 2008 paper "High-frequency trading in a limit order book" by Marco Avellaneda and Sasha Stoikov. The model computes a reservation price (the market maker's risk-adjusted fair value) and an optimal spread, both of which vary dynamically with inventory, volatility, and time remaining in the trading session. This is a drop-in replacement for the existing `FixedSpreadState` -- it consumes the same `BookMetrics` and `BookSignals` inputs and produces the same `QuoteIntent` output.

The existing codebase is extremely well-positioned for this work. The `Strategy` enum already has a comment anticipating an `AvellanedaStoikov` variant. The `SignalEngine` already computes microprice, EWMA volatility (fast/slow), and stationarized OFI -- exactly the inputs the A-S model needs. The `QuoteIntent` output type is strategy-agnostic. The main integration work is: (1) adding a new `AvellanedaStoikov` variant to the `Strategy` enum, (2) passing `BookSignals` into the strategy `on_tick()` method (currently only takes `BookMetrics`), (3) extending `StrategyConfig` to support A-S parameters alongside the existing fixed-spread ones, and (4) adding a `MarginMonitor` that subscribes to Bybit's private `wallet` WebSocket topic.

The phase has three distinct subdomains: (a) the A-S pricing model itself (MM-02, MM-03), (b) signal-driven enhancements (OFI skew MM-04, dynamic gamma MM-06, session flattening MM-09), and (c) margin monitoring (RISK-11). These can be built in three plans with clear dependencies: the A-S core first, then the signal refinements that layer onto it, then the margin monitor which is largely independent.

**Primary recommendation:** Implement A-S as a pure function `(microprice, position, volatility, gamma, kappa, tau) -> (reservation_price, optimal_spread)` with no side effects. Layer OFI skew as an additive offset to the reservation price. Layer dynamic gamma as a multiplier on the base gamma. Wire session flattening through tau decay. Keep the margin monitor as a separate component that feeds into the risk layer, not the strategy.

## Standard Stack

### Core (already in Cargo.toml -- no new dependencies needed)
| Library | Version | Purpose | Why Standard |
|---------|---------|---------|--------------|
| tokio | 1.x | Async runtime, timers | Already used; wallet WS subscription uses existing private WS infrastructure |
| serde / serde_json | 1.x | JSON deserialization for wallet WS messages | Already used throughout |
| tracing | 0.1 | Structured logging for A-S diagnostics | Already used throughout |
| tokio-tungstenite | 0.28 | Private WebSocket for wallet stream | Already used for private WS |

### No New Dependencies Needed
| Instead of | Why Not Needed |
|------------|----------------|
| nalgebra / ndarray | All A-S math is scalar arithmetic (f64), no matrix ops |
| statrs | Only need ln(), exp(), sqrt() which are in std |
| chrono | Session time can be computed from config start/end hours + system clock (already have date computation in engine/mod.rs) |

**Installation:** No changes to Cargo.toml required.

## Architecture Patterns

### Recommended Project Structure (New/Modified Files)
```
src/
+-- strategy/
|   +-- mod.rs                  # Add AvellanedaStoikov variant to Strategy enum
|   +-- fixed_spread.rs         # UNCHANGED
|   +-- quote_intent.rs         # UNCHANGED
|   +-- avellaneda_stoikov.rs   # NEW: A-S state and compute logic (MM-02, MM-03, MM-04, MM-06, MM-09)
|
+-- risk/
|   +-- margin_monitor.rs       # NEW: Bybit wallet WS margin tracking (RISK-11)
|   +-- mod.rs                  # Export margin_monitor
|   +-- pre_trade.rs            # Add margin-based position limit adjustment
|
+-- config/
|   +-- settings.rs             # Extend StrategyConfig for A-S params, add MarginConfig
|   +-- validation.rs           # Extend validation for new fields
|
+-- signals/
|   +-- mod.rs                  # UNCHANGED (BookSignals already has everything)
|
+-- engine/
|   +-- mod.rs                  # Pass BookSignals to strategy.on_tick(), wire margin monitor
```

### Pattern 1: A-S Strategy as a New Enum Variant
**What:** Add `Strategy::AvellanedaStoikov(AvellanedaStoikovState)` to the existing `Strategy` enum with dispatch in `on_tick()` and `should_refresh()`.
**When to use:** This is the only way -- the existing enum dispatch pattern (INFRA-04) mandates it.
**Why:** Zero-cost abstraction. No vtable, no dyn Trait. The match arms compile to direct calls. The existing fixed-spread strategy continues to work unchanged.

```rust
pub enum Strategy {
    FixedSpread(FixedSpreadState),
    AvellanedaStoikov(AvellanedaStoikovState),
}

impl Strategy {
    pub fn on_tick(
        &mut self,
        metrics: &BookMetrics,
        signals: &BookSignals,  // NEW parameter
        position: i64,
        config: &StrategyConfig,
    ) -> QuoteIntent {
        match self {
            Strategy::FixedSpread(state) => state.compute(metrics, position, config),
            Strategy::AvellanedaStoikov(state) => state.compute(metrics, signals, position, config),
        }
    }
}
```

### Pattern 2: Layered Computation (Core -> Skew -> Gamma -> Tau)
**What:** The A-S compute method layers four transformations in sequence:
1. **Core A-S**: reservation_price + optimal_spread from microprice, position, vol, gamma, kappa, tau
2. **OFI skew**: additive shift to reservation_price based on stationarized OFI
3. **Dynamic gamma**: multiply base gamma based on inventory proximity to limits
4. **Tau decay**: tau naturally approaches zero, narrowing spread and increasing urgency

**Why:** Each layer is independently testable. Unit tests can verify the core A-S formula with fixed gamma and tau=1, then test dynamic gamma in isolation, then test OFI skew in isolation.

```rust
pub struct AvellanedaStoikovState {
    last_mid_price: Option<Price>,
}

impl AvellanedaStoikovState {
    pub fn compute(
        &mut self,
        metrics: &BookMetrics,
        signals: &BookSignals,
        position: i64,
        config: &StrategyConfig,
    ) -> QuoteIntent {
        let as_config = config.avellaneda_stoikov.as_ref().unwrap();

        // 1. Dynamic gamma: increase risk aversion near inventory limits
        let gamma = Self::dynamic_gamma(
            as_config.gamma_base,
            position,
            config.max_position_lots,
        );

        // 2. Volatility in tick-space (use fast EWMA)
        let sigma = signals.vol_fast;

        // 3. Time remaining as fraction [0.0, 1.0]
        let tau = Self::compute_tau(as_config);

        // 4. Reservation price: r = microprice - q * gamma * sigma^2 * tau
        let q = position as f64;
        let reservation_price = signals.microprice - q * gamma * sigma * sigma * tau;

        // 5. OFI skew: shift reservation price by OFI-derived offset
        let ofi_shift = signals.log_ofi * as_config.ofi_skew_factor;
        let reservation_price = reservation_price + ofi_shift;

        // 6. Optimal spread: delta = gamma * sigma^2 * tau + (2/gamma) * ln(1 + gamma/kappa)
        let optimal_spread = gamma * sigma * sigma * tau
            + (2.0 / gamma) * (1.0 + gamma / as_config.kappa).ln();

        // 7. Compute bid/ask from reservation price and spread
        let half_spread = optimal_spread / 2.0;
        let bid_ticks = (reservation_price - half_spread).round() as i64;
        let ask_ticks = (reservation_price + half_spread).round() as i64;

        // 8. Enforce minimum spread floor
        // ... (same pattern as fixed_spread)

        // 9. Hard position limits (same pattern as fixed_spread)
        // ... suppress side that would increase exposure

        self.last_mid_price = Some(metrics.mid_price);
        QuoteIntent { ... }
    }
}
```

### Pattern 3: Kappa Derivation from Spread Bounds (No Online MLE)
**What:** Per the requirement (MM-03), kappa is derived from configured spread bounds rather than estimated online via MLE. Given the user's desired max spread at t=0 (when tau=1), we solve the A-S spread formula for kappa.
**Formula:**
```
At t=0 (tau=1):
  max_spread = gamma * sigma^2 + (2/gamma) * ln(1 + gamma/kappa)

Solving for kappa:
  kappa = gamma / (exp((max_spread * gamma - sigma^2 * gamma^2) / 2) - 1)
```
**When to use:** Called once per session (or when vol estimate changes significantly), not on every tick. Kappa is recomputed periodically (e.g., every stats interval) using the current EWMA volatility estimate.

```rust
/// Derive kappa from configured max spread and current volatility.
/// Returns None if the parameters would yield a non-positive kappa.
fn derive_kappa(gamma: f64, sigma: f64, max_spread_ticks: f64) -> Option<f64> {
    let exponent = (max_spread_ticks * gamma - sigma * sigma * gamma * gamma) / 2.0;
    let denominator = exponent.exp() - 1.0;
    if denominator <= 0.0 || denominator.is_nan() || denominator.is_infinite() {
        return None;
    }
    Some(gamma / denominator)
}
```

### Pattern 4: Dynamic Gamma (MM-06)
**What:** Base gamma increases as inventory approaches position limits. This makes the market maker more risk-averse (wider spreads, more aggressive skew) when it has accumulated significant inventory.
**Formula:** `gamma_dyn = gamma_base * (1 + (position / max_position)^2)`
**Why quadratic:** Linear scaling would be too aggressive at moderate inventory. Quadratic gives gentle increase near zero and sharp increase near limits.

```rust
fn dynamic_gamma(gamma_base: f64, position: i64, max_position: i64) -> f64 {
    if max_position == 0 {
        return gamma_base;
    }
    let ratio = position as f64 / max_position as f64;
    gamma_base * (1.0 + ratio * ratio)
}
```

### Pattern 5: Session Tau with End-of-Session Flattening (MM-09)
**What:** Tau represents normalized time remaining in the trading session [0.0, 1.0]. As tau approaches zero, the A-S model naturally narrows the optimal spread (since `gamma * sigma^2 * tau` term shrinks) and the reservation price skew strengthens (since the A-S reservation price offset `-q * gamma * sigma^2 * tau` also depends on tau, BUT this means it weakens too). To achieve aggressive flattening, we need an additional mechanism.
**Implementation:** When tau < a threshold (e.g., 0.05 = last 5% of session), apply a flattening multiplier that increases the effective gamma, widening the unfavorable side while tightening the favorable side.

```rust
/// Compute tau: fraction of trading session remaining.
/// For 24/7 crypto markets, session can be defined as a configurable
/// rolling window (e.g., 8 hours) rather than exchange hours.
fn compute_tau(config: &AsConfig) -> f64 {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;

    let session_start_ms = config.session_start_ms;
    let session_duration_ms = config.session_duration_ms;

    if session_duration_ms == 0 {
        return 1.0; // Infinite horizon fallback
    }

    let elapsed = now_ms.saturating_sub(session_start_ms);
    let remaining = session_duration_ms.saturating_sub(elapsed);
    let tau = remaining as f64 / session_duration_ms as f64;
    tau.clamp(0.001, 1.0)  // Floor at 0.001 to avoid division by zero in spread formula
}
```

### Pattern 6: OFI-Based Quote Skewing (MM-04)
**What:** Shift the reservation price based on the stationarized (log) OFI signal from the signal engine. Positive log_ofi (buying pressure) shifts the reservation price up (widen bid, tighten ask to favor selling into buying flow). Negative log_ofi does the reverse.
**Formula:** `r_adjusted = r + ofi_skew_factor * log_ofi`
**Why additive:** The OFI signal is already stationarized (via log-transform) and accumulated over a rolling window. An additive shift in tick-space is the correct dimensional coupling.

```rust
// In compute():
let ofi_shift = signals.log_ofi * as_config.ofi_skew_factor;
let reservation_price = reservation_price + ofi_shift;
```

### Pattern 7: Margin Monitor (RISK-11)
**What:** Subscribe to the Bybit private WebSocket `wallet` topic to receive `accountIMRate` and `accountMMRate`. Implement tiered response:
- 70% IM rate: reduce position limits (e.g., halve max_position_lots)
- 85% IM rate: cancel all quotes + begin unwinding
- 95% IM rate: emergency flatten (market orders if needed)

**Integration:** The margin monitor runs as a shared state component (like `TickerState`), updated from the private WS stream. The risk manager reads it on each tick.

```rust
pub struct MarginMonitor {
    account_im_rate: f64,
    account_mm_rate: f64,
    total_equity: f64,
    last_update_ms: u64,
}

pub enum MarginAction {
    Normal,
    ReduceLimits,        // IM rate >= 70%
    CancelAndUnwind,     // IM rate >= 85%
    EmergencyFlatten,    // IM rate >= 95%
}

impl MarginMonitor {
    pub fn action(&self, thresholds: &MarginThresholds) -> MarginAction {
        if self.account_im_rate >= thresholds.emergency_flatten {
            MarginAction::EmergencyFlatten
        } else if self.account_im_rate >= thresholds.cancel_and_unwind {
            MarginAction::CancelAndUnwind
        } else if self.account_im_rate >= thresholds.reduce_limits {
            MarginAction::ReduceLimits
        } else {
            MarginAction::Normal
        }
    }
}
```

### Anti-Patterns to Avoid
- **Using microprice in raw USD for A-S computation:** All computation should be in tick-space. The EWMA volatility is already in tick-space (returns from mid-price in ticks). The reservation price adjustment is in ticks. Mixing USD and ticks will cause dimensional errors.
- **Recomputing kappa on every tick:** Kappa depends on sigma which changes slowly. Recompute kappa only when sigma changes by more than a threshold (e.g., 10%), or on a timer (every stats interval).
- **Ignoring the tau floor:** When tau approaches zero, the spread formula degenerates (gamma * sigma^2 * 0 = 0, leaving only the ln term). This is actually fine -- the spread narrows naturally. But the reservation price skew ALSO weakens, which may not achieve aggressive flattening. The dynamic gamma increase at end-of-session handles this.
- **Making margin monitor synchronous:** The wallet WS may not send updates frequently (only on balance changes). The margin monitor should cache the last known state and the risk layer should check staleness.

## Don't Hand-Roll

| Problem | Don't Build | Use Instead | Why |
|---------|-------------|-------------|-----|
| EWMA volatility | Custom vol estimator | Existing `EwmaVolEstimator` from `signals/volatility.rs` | Already warm, already tested, already producing `vol_fast`/`vol_slow` |
| OFI computation | Custom OFI tracker | Existing `OfiEstimator` from `signals/ofi.rs` | Already computing `log_ofi` with rolling window accumulation |
| Microprice | Custom mid-price weighting | Existing `BookMetrics.microprice` | Already computed in tick-space with correct BBO weighting |
| Order management | Custom order tracking | Existing `QuoteManager` + `ExecutionEngine` | A-S strategy only changes the `QuoteIntent`, not how it reaches the exchange |
| Session time tracking | Full calendar library | `std::time::SystemTime` with configurable epoch/duration | Crypto markets are 24/7, just need configurable rolling windows |

**Key insight:** The entire Phase 5 A-S implementation is contained within the strategy layer. Everything downstream (risk gate, quote manager, execution engine, paper trading) is unchanged because it all operates on `QuoteIntent`. The only upstream change is passing `BookSignals` into `strategy.on_tick()`.

## Common Pitfalls

### Pitfall 1: Sigma Unit Mismatch
**What goes wrong:** The A-S formula produces wildly wrong spreads because sigma is in the wrong units.
**Why it happens:** The EWMA volatility estimator computes sigma from mid-price returns in ticks (e.g., a 1-tick return has r=1). If the user is thinking of sigma as annualized percentage volatility (e.g., 0.50 for 50% annual vol), the numbers will be off by orders of magnitude.
**How to avoid:** Use the EWMA sigma directly in tick-space. The formula `r = microprice - q * gamma * sigma^2 * tau` is consistent when microprice is in ticks and sigma is in ticks-per-sqrt-interval. The existing `EwmaVolEstimator.volatility()` returns `sqrt(variance)` where variance is computed from tick returns, so sigma is already in the right units.
**Warning signs:** Spreads that are either 0 ticks or thousands of ticks. Reservation price deviating from microprice by more than the entire spread.

### Pitfall 2: Gamma Too Large or Too Small
**What goes wrong:** With gamma too large, the reservation price offset `-q * gamma * sigma^2 * tau` dominates, pushing quotes far from the market. With gamma too small, inventory accumulates because there's no skew penalty.
**Why it happens:** Gamma is in units of 1/ticks^2 (since it multiplies sigma^2 which is ticks^2). Typical gamma values depend on the asset's tick-space volatility, making it non-intuitive to configure.
**How to avoid:** Derive gamma from spread bounds (Hummingbot approach) rather than configuring directly. Given `max_spread_ticks` and `min_spread_ticks`, compute gamma such that the A-S spread at tau=1 with zero inventory equals the desired max spread. Alternatively, start with a small gamma (0.01-0.1) and tune empirically in paper trading.
**Warning signs:** Position oscillating between max long and max short. Or position growing monotonically with no correction.

### Pitfall 3: Kappa Going Negative or NaN
**What goes wrong:** The kappa derivation formula `kappa = gamma / (exp(x) - 1)` produces negative or NaN kappa when the exponent is negative or zero, which happens when the configured max spread is too small relative to gamma and sigma.
**Why it happens:** If `max_spread * gamma < sigma^2 * gamma^2`, the exponent is negative, making `exp(x) - 1 < 0`, yielding negative kappa. This means the configured max spread is too narrow for the current volatility and risk aversion.
**How to avoid:** Validate kappa after derivation. If kappa is non-positive, fall back to a minimum kappa value (e.g., 1.0) and log a warning. Alternatively, widen the configured max spread.
**Warning signs:** `derive_kappa()` returning `None`. Spreads that are constant regardless of market conditions.

### Pitfall 4: Tau Approaching Zero Without Inventory Flattening
**What goes wrong:** As tau approaches zero, the A-S spread narrows (good) but the reservation price adjustment also weakens (bad for flattening). The market maker enters the end of session with inventory and no urgency to flatten.
**Why it happens:** The term `-q * gamma * sigma^2 * tau` goes to zero as tau goes to zero, removing the inventory penalty from the reservation price.
**How to avoid:** Implement explicit flattening logic: when tau < threshold, multiply gamma by a flattening multiplier that increases as tau decreases. E.g., `gamma_flatten = gamma * (1 + flatten_factor * (1 - tau/threshold)^2)` for tau < threshold.
**Warning signs:** Non-zero position at session end. Symmetric quotes when the market maker should be aggressively reducing.

### Pitfall 5: Wallet WS Not Sending Snapshots
**What goes wrong:** The margin monitor starts with zero/default values and never receives an initial state, leading to incorrect margin assessments.
**Why it happens:** Per Bybit docs: "No snapshot provided upon subscription" for the wallet topic. The first message only arrives when there's a balance change.
**How to avoid:** On startup (and on reconnect), query `GET /v5/account/wallet-balance` via REST to seed the margin monitor with initial state. Then subscribe to the wallet WS topic for real-time updates.
**Warning signs:** `accountIMRate` stuck at 0.0 even when positions are open. Margin actions never triggering.

### Pitfall 6: Strategy Config Backward Compatibility
**What goes wrong:** Existing `config.toml` files break because the new A-S fields are required.
**Why it happens:** Adding required fields to `StrategyConfig` means all config files must be updated.
**How to avoid:** Use `#[serde(default)]` for A-S fields and validate based on `strategy_type`. When `strategy_type = "fixed_spread"`, A-S fields are ignored. When `strategy_type = "avellaneda_stoikov"`, A-S fields are required. Use an `Option<AsConfig>` nested struct.
**Warning signs:** Deserialization panics on startup with existing config files.

### Pitfall 7: OFI Skew Amplifying Position
**What goes wrong:** The OFI skew pushes the reservation price in the direction of order flow, causing the market maker to accumulate more inventory instead of reducing it.
**Why it happens:** If the sign convention is wrong, positive OFI (buying pressure) shifts the reservation price down (making the bid more attractive), causing more buys when the market maker should be selling into the buying pressure.
**How to avoid:** Verify the sign: positive log_ofi (buying pressure) should shift reservation price UP, making the ask more attractive (tighter ask, wider bid) so the market maker sells into the buying flow. Test with known OFI inputs and verify the direction of the shift.
**Warning signs:** Position correlating with OFI direction instead of mean-reverting.

## Code Examples

### Complete A-S Reservation Price and Optimal Spread
```rust
// Source: Avellaneda & Stoikov (2008), "High-frequency trading in a limit order book"
// https://people.orie.cornell.edu/sfs33/LimitOrderBook.pdf

/// Compute reservation price in tick-space.
///
/// r = microprice - q * gamma * sigma^2 * tau
///
/// - microprice: quantity-weighted mid-price (f64, tick-space)
/// - q: signed inventory in lots (positive = long)
/// - gamma: risk aversion parameter (1/ticks^2 units)
/// - sigma: volatility (ticks/sqrt-interval, from EWMA)
/// - tau: time remaining fraction [0.001, 1.0]
#[inline]
fn reservation_price(microprice: f64, q: f64, gamma: f64, sigma: f64, tau: f64) -> f64 {
    microprice - q * gamma * sigma * sigma * tau
}

/// Compute optimal spread in ticks.
///
/// delta = gamma * sigma^2 * tau + (2/gamma) * ln(1 + gamma/kappa)
///
/// - gamma: risk aversion (after dynamic adjustment)
/// - sigma: volatility in tick-space
/// - tau: time remaining fraction
/// - kappa: order book density parameter (derived from spread bounds)
#[inline]
fn optimal_spread(gamma: f64, sigma: f64, tau: f64, kappa: f64) -> f64 {
    gamma * sigma * sigma * tau + (2.0 / gamma) * (1.0 + gamma / kappa).ln()
}
```

### Dynamic Gamma with Quadratic Scaling
```rust
// Source: Extension of A-S model, widely used in practical implementations
// https://www.quantbeckman.com/p/can-you-manage-inventoryor-is-it

/// Compute dynamic gamma that increases risk aversion near inventory limits.
///
/// gamma_dyn = gamma_base * (1 + (position / max_position)^2)
///
/// At zero inventory: gamma_dyn = gamma_base (no penalty)
/// At max inventory: gamma_dyn = 2 * gamma_base (doubled risk aversion)
#[inline]
fn dynamic_gamma(gamma_base: f64, position: i64, max_position: i64) -> f64 {
    if max_position == 0 {
        return gamma_base;
    }
    let ratio = position as f64 / max_position as f64;
    gamma_base * (1.0 + ratio * ratio)
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_dynamic_gamma_at_zero() {
        assert_eq!(dynamic_gamma(0.1, 0, 100), 0.1);
    }

    #[test]
    fn test_dynamic_gamma_at_max() {
        let g = dynamic_gamma(0.1, 100, 100);
        assert!((g - 0.2).abs() < 1e-10); // 0.1 * (1 + 1.0) = 0.2
    }

    #[test]
    fn test_dynamic_gamma_at_half() {
        let g = dynamic_gamma(0.1, 50, 100);
        assert!((g - 0.125).abs() < 1e-10); // 0.1 * (1 + 0.25) = 0.125
    }
}
```

### Kappa from Spread Bounds
```rust
// Source: Hummingbot A-S implementation, "Technical Deep Dive"
// https://hummingbot.org/blog/technical-deep-dive-into-the-avellaneda--stoikov-strategy/

/// Derive kappa from configured max spread, gamma, and current volatility.
///
/// From the A-S spread formula at tau=1 (session start):
///   max_spread = gamma * sigma^2 + (2/gamma) * ln(1 + gamma/kappa)
///
/// Solving for kappa:
///   kappa = gamma / (exp((max_spread * gamma - sigma^2 * gamma^2) / 2) - 1)
///
/// Returns None if parameters yield non-positive kappa (spread too tight for vol).
fn derive_kappa(gamma: f64, sigma: f64, max_spread_ticks: f64) -> Option<f64> {
    let exponent = (max_spread_ticks * gamma - sigma * sigma * gamma * gamma) / 2.0;
    let denom = exponent.exp() - 1.0;
    if denom <= 1e-12 || denom.is_nan() || denom.is_infinite() {
        return None;
    }
    let kappa = gamma / denom;
    if kappa <= 0.0 || kappa.is_nan() {
        return None;
    }
    Some(kappa)
}
```

### Bybit Wallet WS Message Deserialization
```rust
// Source: Bybit V5 WebSocket Wallet Topic
// https://bybit-exchange.github.io/docs/v5/websocket/private/wallet

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalletData {
    pub account_i_m_rate: String,    // "accountIMRate" in JSON
    pub account_m_m_rate: String,    // "accountMMRate" in JSON
    pub total_equity: String,
    pub total_wallet_balance: String,
    pub total_margin_balance: String,
    pub total_available_balance: String,
    pub total_initial_margin: String,
    pub total_maintenance_margin: String,
}

// Note: serde rename_all = camelCase will map:
//   account_i_m_rate -> accountIMRate (WRONG -- camelCase produces accountImRate)
// Must use explicit rename:
#[derive(Debug, Deserialize)]
pub struct WalletData {
    #[serde(rename = "accountIMRate")]
    pub account_im_rate: String,
    #[serde(rename = "accountMMRate")]
    pub account_mm_rate: String,
    #[serde(rename = "totalEquity")]
    pub total_equity: String,
    #[serde(rename = "totalWalletBalance")]
    pub total_wallet_balance: String,
    #[serde(rename = "totalMarginBalance")]
    pub total_margin_balance: String,
    #[serde(rename = "totalAvailableBalance")]
    pub total_available_balance: String,
    #[serde(rename = "totalInitialMargin")]
    pub total_initial_margin: String,
    #[serde(rename = "totalMaintenanceMargin")]
    pub total_maintenance_margin: String,
}
```

### End-of-Session Flattening
```rust
/// Compute flattening gamma multiplier when tau is below threshold.
///
/// When tau < flatten_threshold:
///   multiplier = 1 + flatten_factor * (1 - tau/threshold)^2
///
/// This progressively increases gamma as session end approaches,
/// making the reservation price more aggressive about reducing inventory.
fn flatten_gamma_multiplier(tau: f64, threshold: f64, flatten_factor: f64) -> f64 {
    if tau >= threshold {
        return 1.0;
    }
    let urgency = 1.0 - tau / threshold;
    1.0 + flatten_factor * urgency * urgency
}
```

## Configuration Design

### New A-S Config Section
```toml
[strategy]
# Strategy type: "fixed_spread" or "avellaneda_stoikov"
strategy_type = "avellaneda_stoikov"

# --- Shared fields (both strategies) ---
order_qty_lots = 1
max_position_lots = 100
min_spread_ticks = 2
tick_interval_ms = 100

# --- Fixed-spread fields (ignored if strategy_type = avellaneda_stoikov) ---
half_spread_ticks = 5
skew_factor = 0.5

# --- A-S fields (ignored if strategy_type = fixed_spread) ---
[strategy.avellaneda_stoikov]
# Base risk aversion parameter (will be dynamically adjusted)
gamma_base = 0.05
# Maximum spread at start of session (ticks) -- used to derive kappa
max_spread_ticks = 20
# OFI skew factor: how strongly log_ofi shifts reservation price (ticks per unit OFI)
ofi_skew_factor = 0.1
# Session duration in hours (for tau computation; 0 = infinite horizon)
session_duration_hours = 8
# Flattening threshold: start aggressive flattening when tau < this fraction
flatten_threshold = 0.05
# Flattening factor: multiplier on gamma at session end
flatten_factor = 5.0
# Kappa recomputation interval in seconds
kappa_update_interval_secs = 30
# Minimum kappa floor (fallback when derivation fails)
kappa_min = 0.5

[risk]
# ... existing fields ...

# --- Margin monitoring (RISK-11) ---
[risk.margin]
# IM rate threshold for reducing position limits (0.0-1.0)
reduce_limits_im_rate = 0.70
# IM rate threshold for cancelling + unwinding (0.0-1.0)
cancel_unwind_im_rate = 0.85
# IM rate threshold for emergency flatten (0.0-1.0)
emergency_flatten_im_rate = 0.95
# Position limit reduction factor when in reduce_limits tier
limit_reduction_factor = 0.5
```

### Config Struct Extension
```rust
#[derive(Debug, Clone, Deserialize)]
pub struct StrategyConfig {
    pub strategy_type: String,
    pub order_qty_lots: u64,
    pub max_position_lots: i64,
    pub min_spread_ticks: i64,
    pub tick_interval_ms: u64,

    // Fixed-spread fields (used when strategy_type = "fixed_spread")
    #[serde(default)]
    pub half_spread_ticks: i64,
    #[serde(default)]
    pub skew_factor: f64,

    // A-S fields (used when strategy_type = "avellaneda_stoikov")
    #[serde(default)]
    pub avellaneda_stoikov: Option<AsConfig>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AsConfig {
    pub gamma_base: f64,
    pub max_spread_ticks: f64,
    pub ofi_skew_factor: f64,
    pub session_duration_hours: f64,
    pub flatten_threshold: f64,
    pub flatten_factor: f64,
    pub kappa_update_interval_secs: u64,
    pub kappa_min: f64,
}
```

## State of the Art

| Old Approach | Current Approach | When Changed | Impact |
|--------------|------------------|--------------|--------|
| Fixed spread (Phase 3) | A-S reservation pricing | This phase | Adaptive spreads based on volatility, inventory, time |
| Linear inventory skew | A-S `-q*gamma*sigma^2*tau` | This phase | Theoretically optimal inventory penalty |
| Static risk aversion | Dynamic gamma `1 + (q/q_max)^2` | Common enhancement | More aggressive near limits, relaxed near zero |
| No session awareness | Tau-based time decay | This phase | Automatic spread narrowing + flattening at session end |
| No margin monitoring | Real-time wallet WS | This phase | Proactive risk reduction before liquidation |
| Fixed spread floor only | Spread = f(vol, gamma, kappa, tau) | This phase | Market-adaptive spreads |

**Deprecated/outdated:**
- Online MLE for kappa estimation: The requirements explicitly say "not online MLE." Use the spread-bounds derivation instead.
- Static gamma: Replaced by dynamic gamma that scales with inventory ratio.

## Integration Points with Existing Code

### Changes to `Strategy::on_tick()` Signature
The current signature only takes `BookMetrics`. Phase 5 needs `BookSignals` too (for microprice, vol, OFI). Two options:
1. **Add `signals: &BookSignals` parameter** -- clean but changes the interface for `FixedSpread` too.
2. **Create a `StrategyInput` struct** bundling both -- more extensible but more boilerplate.

**Recommendation:** Option 1 (add parameter). The `FixedSpread` variant simply ignores the signals parameter. This is the smallest change with the clearest semantics.

### Changes to `engine/mod.rs`
Currently, the strategy loop computes signals but only passes `BookMetrics` to the strategy:
```rust
// Current (line ~293):
let intent = strategy.on_tick(&metrics, position, &config.strategy);

// Phase 5:
let intent = strategy.on_tick(&metrics, &signals, position, &config.strategy);
```
The `signals` variable is already computed on line ~244. This is a one-line change.

### Changes to `config/validation.rs`
Currently validates `strategy_type == "fixed_spread"`. Must change to accept `"avellaneda_stoikov"` as well, and conditionally validate the appropriate fields.

### Wallet WS Integration
The existing private WS (`feed/private_ws.rs`) subscribes to `order.linear`. For RISK-11, we need to additionally subscribe to `wallet`. This can be done by:
1. Adding `"wallet"` to the subscription args alongside `"order.linear"`.
2. Adding a new message handler branch for wallet topic messages.
3. Forwarding parsed `WalletData` to a shared `Arc<Mutex<MarginMonitor>>`.

## Open Questions

1. **Session Duration for 24/7 Crypto Markets**
   - What we know: The A-S model assumes a finite session with terminal time T. Crypto markets trade 24/7.
   - What's unclear: What session duration produces the best behavior? Bybit has 8-hour funding periods.
   - Recommendation: Default to 8-hour sessions aligned with funding periods (00:00, 08:00, 16:00 UTC). Make configurable via `session_duration_hours`. An infinite-horizon mode (tau=1 always) should also be supported.

2. **Gamma Calibration Starting Point**
   - What we know: Gamma depends on tick-space volatility, making it hard to set intuitively.
   - What's unclear: What gamma_base value is appropriate for BTCUSDT with tick_size=0.10.
   - Recommendation: Start with `gamma_base = 0.01` to `0.1`, and paper-trade to observe spread behavior. The spread-bounds approach (configuring max_spread_ticks instead of gamma directly) may be more intuitive but the requirement specifies gamma as a config parameter.

3. **OFI Skew Factor Tuning**
   - What we know: The log_ofi signal is accumulated over a 50-tick rolling window. Its magnitude depends on the instrument's typical order sizes.
   - What's unclear: What `ofi_skew_factor` value produces meaningful (but not excessive) quote shifts.
   - Recommendation: Start with `ofi_skew_factor = 0.0` (disabled), observe log_ofi distribution in paper trading output, then calibrate.

4. **Demo Trading Wallet WS Support**
   - What we know: The private WS at `wss://stream-demo.bybit.com/v5/private` supports `order.linear`. The wallet topic documentation doesn't explicitly mention demo trading limitations.
   - What's unclear: Whether `wallet` topic works on demo trading and whether the margin rates are meaningful with demo balances.
   - Recommendation: Test by subscribing and verifying messages arrive. If wallet data is not available on demo, fall back to periodic REST polling of `/v5/account/wallet-balance`.

## Sources

### Primary (HIGH confidence)
- Avellaneda & Stoikov (2008) original paper: https://people.orie.cornell.edu/sfs33/LimitOrderBook.pdf -- reservation price and optimal spread formulas
- Bybit V5 Wallet WebSocket: https://bybit-exchange.github.io/docs/v5/websocket/private/wallet -- wallet topic subscription, response format, field definitions
- Bybit V5 Wallet Balance REST: https://bybit-exchange.github.io/docs/v5/account/wallet-balance -- accountIMRate, accountMMRate field definitions
- Existing codebase (all strategy, signal, risk, engine source files read directly) -- integration points verified

### Secondary (MEDIUM confidence)
- Hummingbot Technical Deep Dive: https://hummingbot.org/blog/technical-deep-dive-into-the-avellaneda--stoikov-strategy/ -- kappa derivation from spread bounds, time normalization
- DeepWiki A-S Model: https://deepwiki.com/fedecaccia/avellaneda-stoikov/2-avellaneda-stoikov-model -- formula verification, code implementation patterns
- Faustian Dreams Calibration: https://faustiandreams.github.io/2022-10-03/avellaneda-stoikov-calibration -- kappa calibration approaches
- Dynamic gamma quadratic scaling: https://www.quantbeckman.com/p/can-you-manage-inventoryor-is-it -- gamma_dyn = gamma_base * (1 + (q/q_max)^2)

### Tertiary (LOW confidence)
- DYSIM Python implementation: https://github.com/DYSIM/Avellaneda-Stoikov-Implementation -- implementation reference, not authoritative for formulas
- Hummingbot A-S guide: https://hummingbot.org/blog/guide-to-the-avellaneda--stoikov-strategy/ -- simplified overview, lacks formula details

## Metadata

**Confidence breakdown:**
- A-S formulas: HIGH - verified against original paper + 3 independent implementations
- Kappa derivation: HIGH - Hummingbot formula verified, matches algebraic inversion of spread formula
- Dynamic gamma: HIGH - widely used extension, formula is straightforward
- OFI skew: MEDIUM - direction convention verified against existing OFI code, but magnitude tuning is empirical
- Margin monitoring: HIGH - Bybit wallet WS docs are explicit about field names and format
- Session flattening: MEDIUM - standard practice but implementation details (threshold, factor) are empirical
- Config backward compatibility: HIGH - serde(default) and Option<> pattern is standard Rust

**Research date:** 2026-02-16
**Valid until:** 2026-03-16 (A-S model is stable; Bybit API may update margin fields)
