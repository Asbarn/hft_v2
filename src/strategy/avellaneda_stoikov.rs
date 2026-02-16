use crate::book::metrics::BookMetrics;
use crate::config::settings::{AsConfig, StrategyConfig};
use crate::core::types::{Price, Quantity};
use crate::signals::BookSignals;

use super::quote_intent::QuoteIntent;

/// State for the Avellaneda-Stoikov market making strategy.
///
/// Implements the A-S reservation price and optimal spread model
/// (Avellaneda & Stoikov 2008) with extensions:
/// - Dynamic gamma scaling with inventory
/// - OFI-based quote skewing
/// - Session tau with end-of-session flattening
/// - Kappa derivation from spread bounds (not online MLE)
pub struct AvellanedaStoikovState {
    /// Last mid-price seen, for quote refresh detection.
    last_mid_price: Option<Price>,
    /// Cached kappa value (recomputed when sigma changes >10% or interval elapses).
    cached_kappa: f64,
    /// Sigma value at last kappa computation (for change detection).
    cached_sigma: f64,
    /// Timestamp of last kappa recomputation (ms since epoch).
    last_kappa_update_ms: u64,
    /// Session start time (ms since epoch). Initialized on first compute() call.
    session_start_ms: u64,
}

impl Default for AvellanedaStoikovState {
    fn default() -> Self {
        Self::new()
    }
}

impl AvellanedaStoikovState {
    /// Create a new AvellanedaStoikovState with no prior state.
    pub fn new() -> Self {
        AvellanedaStoikovState {
            last_mid_price: None,
            cached_kappa: 0.0,
            cached_sigma: 0.0,
            last_kappa_update_ms: 0,
            session_start_ms: 0,
        }
    }

    /// Compute reservation price in tick-space (stub).
    #[inline]
    pub fn reservation_price(microprice: f64, q: f64, gamma: f64, sigma: f64, tau: f64) -> f64 {
        0.0
    }

    /// Compute optimal spread in ticks (stub).
    #[inline]
    pub fn optimal_spread(gamma: f64, sigma: f64, tau: f64, kappa: f64) -> f64 {
        0.0
    }

    /// Derive kappa from configured max spread and current volatility (stub).
    pub fn derive_kappa(gamma: f64, sigma: f64, max_spread_ticks: f64) -> Option<f64> {
        None
    }

    /// Compute dynamic gamma that increases risk aversion near inventory limits (stub).
    #[inline]
    pub fn dynamic_gamma(gamma_base: f64, position: i64, max_position: i64) -> f64 {
        0.0
    }

    /// Compute tau: fraction of trading session remaining (stub).
    #[inline]
    pub fn compute_tau(session_start_ms: u64, session_duration_ms: u64, now_ms: u64) -> f64 {
        0.0
    }

    /// Compute flattening gamma multiplier when tau is below threshold (stub).
    #[inline]
    pub fn flatten_gamma_multiplier(tau: f64, threshold: f64, flatten_factor: f64) -> f64 {
        0.0
    }

    /// Orchestrate the full A-S computation: dynamic gamma, reservation price,
    /// optimal spread, OFI skew, min-spread floor, hard limits (stub).
    pub fn compute(
        &mut self,
        metrics: &BookMetrics,
        signals: &BookSignals,
        position: i64,
        config: &StrategyConfig,
    ) -> QuoteIntent {
        QuoteIntent::cancel_all()
    }

    /// Returns true if quotes should be refreshed based on mid-price change.
    /// Refresh when mid-price changed by >= 1 tick from last computation.
    pub fn should_refresh(&self, new_mid: Price) -> bool {
        match self.last_mid_price {
            None => true,
            Some(last) => {
                let diff = (new_mid.as_ticks() - last.as_ticks()).abs();
                diff >= 1
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::settings::AsConfig;

    // --- Helper functions ---

    fn test_as_config() -> AsConfig {
        AsConfig {
            gamma_base: 0.1,
            max_spread_ticks: 20.0,
            ofi_skew_factor: 0.1,
            session_duration_hours: 8.0,
            flatten_threshold: 0.05,
            flatten_factor: 5.0,
            kappa_update_interval_secs: 30,
            kappa_min: 0.5,
        }
    }

    fn test_strategy_config() -> StrategyConfig {
        StrategyConfig {
            strategy_type: "avellaneda_stoikov".to_string(),
            half_spread_ticks: 0,
            min_spread_ticks: 2,
            order_qty_lots: 1,
            max_position_lots: 100,
            skew_factor: 0.0,
            tick_interval_ms: 100,
            avellaneda_stoikov: Some(test_as_config()),
        }
    }

    fn test_signals(microprice: f64, vol_fast: f64, log_ofi: f64) -> BookSignals {
        BookSignals {
            microprice,
            raw_ofi: 0.0,
            log_ofi,
            vol_fast,
            vol_slow: vol_fast,
            imbalance_5: 0.0,
            imbalance_10: 0.0,
            funding_rate: None,
            next_funding_time: None,
            all_warm: true,
        }
    }

    fn test_metrics(mid_ticks: i64) -> BookMetrics {
        BookMetrics {
            mid_price: Price::from_ticks(mid_ticks),
            microprice: mid_ticks as f64,
            spread_ticks: 1,
            imbalance: 0.0,
        }
    }

    // ===== 1. reservation_price tests =====

    #[test]
    fn test_reservation_price_zero_inventory() {
        // r = 1000.0 - 0 * 0.1 * 25 * 1.0 = 1000.0
        let r = AvellanedaStoikovState::reservation_price(1000.0, 0.0, 0.1, 5.0, 1.0);
        assert!(
            (r - 1000.0).abs() < 1e-10,
            "Expected 1000.0, got {r}"
        );
    }

    #[test]
    fn test_reservation_price_long_position() {
        // r = 1000.0 - 10 * 0.1 * 25 * 1.0 = 1000.0 - 25.0 = 975.0
        let r = AvellanedaStoikovState::reservation_price(1000.0, 10.0, 0.1, 5.0, 1.0);
        assert!(
            (r - 975.0).abs() < 1e-10,
            "Expected 975.0, got {r}"
        );
    }

    #[test]
    fn test_reservation_price_short_position() {
        // r = 1000.0 - (-5) * 0.1 * 25 * 0.5 = 1000.0 + 6.25 = 1006.25
        let r = AvellanedaStoikovState::reservation_price(1000.0, -5.0, 0.1, 5.0, 0.5);
        assert!(
            (r - 1006.25).abs() < 1e-10,
            "Expected 1006.25, got {r}"
        );
    }

    // ===== 2. optimal_spread tests =====

    #[test]
    fn test_optimal_spread_basic() {
        // delta = 0.1 * 25 * 1.0 + (2/0.1) * ln(1 + 0.1/1.5)
        //       = 2.5 + 20 * ln(1.0667)
        //       = 2.5 + 20 * 0.06454 ~= 2.5 + 1.2908 ~= 3.7908
        let s = AvellanedaStoikovState::optimal_spread(0.1, 5.0, 1.0, 1.5);
        let expected = 0.1 * 25.0 * 1.0 + (2.0 / 0.1) * (1.0 + 0.1 / 1.5_f64).ln();
        assert!(
            (s - expected).abs() < 1e-6,
            "Expected ~{expected}, got {s}"
        );
    }

    #[test]
    fn test_optimal_spread_high_gamma() {
        // Higher gamma should produce wider spread
        let s_low = AvellanedaStoikovState::optimal_spread(0.05, 5.0, 1.0, 1.5);
        let s_high = AvellanedaStoikovState::optimal_spread(0.2, 5.0, 1.0, 1.5);
        assert!(
            s_high > s_low,
            "Higher gamma should produce wider spread: high={s_high}, low={s_low}"
        );
    }

    // ===== 3. derive_kappa tests =====

    #[test]
    fn test_derive_kappa_valid() {
        // (0.1, 5.0, 20.0) should produce a positive kappa
        let kappa = AvellanedaStoikovState::derive_kappa(0.1, 5.0, 20.0);
        assert!(kappa.is_some(), "Expected Some(kappa), got None");
        let kappa = kappa.unwrap();
        assert!(kappa > 0.0, "kappa should be positive, got {kappa}");
    }

    #[test]
    fn test_derive_kappa_roundtrip() {
        // Derive kappa from max_spread, then verify optimal_spread at tau=1 recovers max_spread
        let gamma = 0.1;
        let sigma = 5.0;
        let max_spread = 20.0;
        let kappa = AvellanedaStoikovState::derive_kappa(gamma, sigma, max_spread);
        assert!(kappa.is_some(), "Expected Some(kappa) for roundtrip");
        let spread = AvellanedaStoikovState::optimal_spread(gamma, sigma, 1.0, kappa.unwrap());
        assert!(
            (spread - max_spread).abs() < 1e-6,
            "Roundtrip: optimal_spread({}) should equal max_spread({})",
            spread,
            max_spread
        );
    }

    #[test]
    fn test_derive_kappa_too_tight_returns_none() {
        // If max_spread is too small for given gamma and sigma, kappa can't be derived
        // Use small max_spread with large sigma: exponent becomes negative
        let kappa = AvellanedaStoikovState::derive_kappa(0.1, 50.0, 1.0);
        assert!(
            kappa.is_none(),
            "Expected None for parameters yielding negative exponent, got {:?}",
            kappa
        );
    }

    // ===== 4. dynamic_gamma tests =====

    #[test]
    fn test_dynamic_gamma_zero_position() {
        let g = AvellanedaStoikovState::dynamic_gamma(0.1, 0, 100);
        assert!(
            (g - 0.1).abs() < 1e-10,
            "Expected 0.1 at zero position, got {g}"
        );
    }

    #[test]
    fn test_dynamic_gamma_max_position() {
        // gamma_dyn = 0.1 * (1 + (100/100)^2) = 0.1 * 2 = 0.2
        let g = AvellanedaStoikovState::dynamic_gamma(0.1, 100, 100);
        assert!(
            (g - 0.2).abs() < 1e-10,
            "Expected 0.2 at max position, got {g}"
        );
    }

    #[test]
    fn test_dynamic_gamma_half_position() {
        // gamma_dyn = 0.1 * (1 + (50/100)^2) = 0.1 * 1.25 = 0.125
        let g = AvellanedaStoikovState::dynamic_gamma(0.1, 50, 100);
        assert!(
            (g - 0.125).abs() < 1e-10,
            "Expected 0.125 at half position, got {g}"
        );
    }

    #[test]
    fn test_dynamic_gamma_negative_position_symmetric() {
        // gamma_dyn = 0.1 * (1 + (-50/100)^2) = 0.1 * 1.25 = 0.125
        let g = AvellanedaStoikovState::dynamic_gamma(0.1, -50, 100);
        assert!(
            (g - 0.125).abs() < 1e-10,
            "Expected 0.125 at negative half position (symmetric), got {g}"
        );
    }

    #[test]
    fn test_dynamic_gamma_zero_max_position() {
        // Guard: max_position=0 should return gamma_base
        let g = AvellanedaStoikovState::dynamic_gamma(0.1, 0, 0);
        assert!(
            (g - 0.1).abs() < 1e-10,
            "Expected 0.1 when max_position=0, got {g}"
        );
    }

    // ===== 5. compute_tau tests =====

    #[test]
    fn test_compute_tau_session_start() {
        // At session start, tau should be 1.0
        let session_start = 1_000_000;
        let session_duration = 100_000;
        let now = session_start; // exactly at start
        let tau = AvellanedaStoikovState::compute_tau(session_start, session_duration, now);
        assert!(
            (tau - 1.0).abs() < 1e-10,
            "Expected 1.0 at session start, got {tau}"
        );
    }

    #[test]
    fn test_compute_tau_session_end() {
        // At session end, tau should be clamped to 0.001
        let session_start = 1_000_000;
        let session_duration = 100_000;
        let now = session_start + session_duration; // exactly at end
        let tau = AvellanedaStoikovState::compute_tau(session_start, session_duration, now);
        assert!(
            (tau - 0.001).abs() < 1e-10,
            "Expected 0.001 at session end (clamped floor), got {tau}"
        );
    }

    #[test]
    fn test_compute_tau_midway() {
        // At midpoint, tau should be 0.5
        let session_start = 1_000_000;
        let session_duration = 100_000;
        let now = session_start + 50_000; // halfway
        let tau = AvellanedaStoikovState::compute_tau(session_start, session_duration, now);
        assert!(
            (tau - 0.5).abs() < 1e-10,
            "Expected 0.5 at session midpoint, got {tau}"
        );
    }

    #[test]
    fn test_compute_tau_infinite_horizon() {
        // session_duration_ms=0 -> tau=1.0 (infinite horizon)
        let tau = AvellanedaStoikovState::compute_tau(1_000_000, 0, 2_000_000);
        assert!(
            (tau - 1.0).abs() < 1e-10,
            "Expected 1.0 for infinite horizon (duration=0), got {tau}"
        );
    }

    #[test]
    fn test_compute_tau_past_session_end() {
        // Past session end, tau should be clamped to 0.001
        let session_start = 1_000_000;
        let session_duration = 100_000;
        let now = session_start + session_duration + 50_000; // past end
        let tau = AvellanedaStoikovState::compute_tau(session_start, session_duration, now);
        assert!(
            (tau - 0.001).abs() < 1e-10,
            "Expected 0.001 past session end, got {tau}"
        );
    }

    // ===== 6. flatten_gamma_multiplier tests =====

    #[test]
    fn test_flatten_above_threshold() {
        // tau=0.5 >= threshold=0.05 -> multiplier=1.0
        let m = AvellanedaStoikovState::flatten_gamma_multiplier(0.5, 0.05, 5.0);
        assert!(
            (m - 1.0).abs() < 1e-10,
            "Expected 1.0 above threshold, got {m}"
        );
    }

    #[test]
    fn test_flatten_below_threshold_half() {
        // tau=0.025, threshold=0.05, factor=5.0
        // urgency = 1 - 0.025/0.05 = 1 - 0.5 = 0.5
        // multiplier = 1 + 5.0 * 0.25 = 2.25
        let m = AvellanedaStoikovState::flatten_gamma_multiplier(0.025, 0.05, 5.0);
        assert!(
            (m - 2.25).abs() < 1e-10,
            "Expected 2.25 at tau=0.025, got {m}"
        );
    }

    #[test]
    fn test_flatten_near_zero() {
        // tau=0.001, threshold=0.05, factor=5.0
        // urgency = 1 - 0.001/0.05 = 1 - 0.02 = 0.98
        // multiplier = 1 + 5.0 * 0.9604 = 5.802
        let m = AvellanedaStoikovState::flatten_gamma_multiplier(0.001, 0.05, 5.0);
        let expected = 1.0 + 5.0 * (1.0 - 0.001 / 0.05_f64).powi(2);
        assert!(
            (m - expected).abs() < 1e-10,
            "Expected {expected} near zero tau, got {m}"
        );
    }

    // ===== 7. compute() integration tests =====

    #[test]
    fn test_compute_produces_valid_quotes() {
        let mut state = AvellanedaStoikovState::new();
        let config = test_strategy_config();
        let signals = test_signals(1000.0, 5.0, 0.0);
        let metrics = test_metrics(1000);

        let intent = state.compute(&metrics, &signals, 0, &config);

        // At zero position with zero OFI, should produce bid < microprice < ask
        assert!(
            intent.bid_price.is_some(),
            "bid_price should be present at zero position"
        );
        assert!(
            intent.ask_price.is_some(),
            "ask_price should be present at zero position"
        );
        let bid = intent.bid_price.unwrap().as_ticks();
        let ask = intent.ask_price.unwrap().as_ticks();
        assert!(bid < 1000, "bid {bid} should be below microprice 1000");
        assert!(ask > 1000, "ask {ask} should be above microprice 1000");
    }

    #[test]
    fn test_compute_suppresses_bid_at_max_long() {
        let mut state = AvellanedaStoikovState::new();
        let config = test_strategy_config();
        let signals = test_signals(1000.0, 5.0, 0.0);
        let metrics = test_metrics(1000);

        let intent = state.compute(&metrics, &signals, 100, &config);
        assert!(
            intent.bid_price.is_none(),
            "At max long position (100), bid should be suppressed"
        );
        assert!(
            intent.ask_price.is_some(),
            "At max long position, ask should still be present"
        );
    }

    #[test]
    fn test_compute_suppresses_ask_at_max_short() {
        let mut state = AvellanedaStoikovState::new();
        let config = test_strategy_config();
        let signals = test_signals(1000.0, 5.0, 0.0);
        let metrics = test_metrics(1000);

        let intent = state.compute(&metrics, &signals, -100, &config);
        assert!(
            intent.bid_price.is_some(),
            "At max short position, bid should still be present"
        );
        assert!(
            intent.ask_price.is_none(),
            "At max short position (-100), ask should be suppressed"
        );
    }

    #[test]
    fn test_compute_ofi_skew_shifts_reservation() {
        let mut state1 = AvellanedaStoikovState::new();
        let mut state2 = AvellanedaStoikovState::new();
        let config = test_strategy_config();
        let metrics = test_metrics(1000);

        // Positive OFI (buying pressure) should shift reservation price up
        let signals_positive_ofi = test_signals(1000.0, 5.0, 2.0);
        let signals_zero_ofi = test_signals(1000.0, 5.0, 0.0);

        let intent_ofi = state1.compute(&metrics, &signals_positive_ofi, 0, &config);
        let intent_zero = state2.compute(&metrics, &signals_zero_ofi, 0, &config);

        // With positive OFI, ask should be tighter (closer to mid) favoring selling
        // The midpoint of bid+ask should be higher with positive OFI
        if let (Some(bid_ofi), Some(ask_ofi), Some(bid_zero), Some(ask_zero)) = (
            intent_ofi.bid_price,
            intent_ofi.ask_price,
            intent_zero.bid_price,
            intent_zero.ask_price,
        ) {
            let mid_ofi = (bid_ofi.as_ticks() + ask_ofi.as_ticks()) as f64 / 2.0;
            let mid_zero = (bid_zero.as_ticks() + ask_zero.as_ticks()) as f64 / 2.0;
            assert!(
                mid_ofi > mid_zero,
                "Positive OFI should shift quote midpoint up: ofi={mid_ofi}, zero={mid_zero}"
            );
        } else {
            panic!("Expected both bid and ask to be present");
        }
    }

    #[test]
    fn test_compute_min_spread_floor() {
        let mut state = AvellanedaStoikovState::new();
        let mut config = test_strategy_config();
        config.min_spread_ticks = 10; // Large floor
        let signals = test_signals(1000.0, 0.1, 0.0); // Low vol -> narrow spread
        let metrics = test_metrics(1000);

        let intent = state.compute(&metrics, &signals, 0, &config);

        if let (Some(bid), Some(ask)) = (intent.bid_price, intent.ask_price) {
            let spread = ask.as_ticks() - bid.as_ticks();
            assert!(
                spread >= 10,
                "Spread {} should be >= min_spread_ticks 10",
                spread
            );
        }
    }

    // ===== should_refresh tests =====

    #[test]
    fn test_should_refresh_first_tick() {
        let state = AvellanedaStoikovState::new();
        assert!(
            state.should_refresh(Price::from_ticks(1000)),
            "Should refresh on first tick"
        );
    }
}
