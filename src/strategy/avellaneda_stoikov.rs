use crate::book::metrics::BookMetrics;
use crate::config::settings::StrategyConfig;
use crate::core::types::{Price, Quantity};
use crate::signals::BookSignals;

use super::quote_intent::QuoteIntent;

/// Compute the fee-aware minimum spread floor in ticks.
///
/// Returns `ceil(2 * maker_fee_bps / 10_000 * mid_price_ticks)`, representing
/// the round-trip fee cost (both sides) expressed in ticks. If `maker_fee_bps`
/// is zero or negative, returns 0 (no fee floor).
#[inline]
pub fn fee_floor_ticks(maker_fee_bps: f64, mid_price_ticks: i64) -> i64 {
    if maker_fee_bps <= 0.0 {
        return 0;
    }
    let fee_ticks = 2.0 * maker_fee_bps / 10_000.0 * mid_price_ticks as f64;
    fee_ticks.ceil() as i64
}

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

    /// Compute reservation price in tick-space.
    ///
    /// r = microprice - q * gamma * sigma^2 * tau
    ///
    /// From Avellaneda & Stoikov (2008), Eq. (10): the market maker's indifference
    /// price adjusted for inventory risk. Positive q (long) pushes r below microprice,
    /// incentivizing selling. Negative q (short) pushes r above, incentivizing buying.
    ///
    /// - `microprice`: quantity-weighted mid-price (f64, tick-space)
    /// - `q`: signed inventory in lots (positive = long)
    /// - `gamma`: risk aversion parameter
    /// - `sigma`: volatility (ticks/sqrt-interval, from EWMA)
    /// - `tau`: time remaining fraction [0.001, 1.0]
    #[inline]
    pub fn reservation_price(microprice: f64, q: f64, gamma: f64, sigma: f64, tau: f64) -> f64 {
        microprice - q * gamma * sigma * sigma * tau
    }

    /// Compute optimal spread in ticks.
    ///
    /// delta = gamma * sigma^2 * tau + (2/gamma) * ln(1 + gamma/kappa)
    ///
    /// From Avellaneda & Stoikov (2008), Eq. (13): the total spread (bid-to-ask)
    /// that maximizes expected utility. The first term captures volatility/time risk,
    /// the second captures adverse selection via order book density (kappa).
    ///
    /// - `gamma`: risk aversion (after dynamic adjustment and flattening)
    /// - `sigma`: volatility in tick-space
    /// - `tau`: time remaining fraction
    /// - `kappa`: order book density parameter (derived from spread bounds)
    #[inline]
    pub fn optimal_spread(gamma: f64, sigma: f64, tau: f64, kappa: f64) -> f64 {
        gamma * sigma * sigma * tau + (2.0 / gamma) * (1.0 + gamma / kappa).ln()
    }

    /// Derive kappa from configured max spread and current volatility.
    ///
    /// From the A-S spread formula at tau=1 (session start), solving for kappa:
    ///   kappa = gamma / (exp((max_spread * gamma - sigma^2 * gamma^2) / 2) - 1)
    ///
    /// Returns None if parameters yield non-positive kappa (spread too tight for vol).
    /// This indicates the configured max_spread is narrower than what the A-S model
    /// would produce at tau=1, so the model cannot be satisfied.
    pub fn derive_kappa(gamma: f64, sigma: f64, max_spread_ticks: f64) -> Option<f64> {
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

    /// Compute dynamic gamma that increases risk aversion near inventory limits.
    ///
    /// gamma_dyn = gamma_base * (1 + (position / max_position)^2)
    ///
    /// Quadratic scaling: gentle increase near zero inventory, sharp increase
    /// near position limits. At max inventory, gamma doubles (2x risk aversion).
    /// Symmetric for long and short positions.
    #[inline]
    pub fn dynamic_gamma(gamma_base: f64, position: i64, max_position: i64) -> f64 {
        if max_position == 0 {
            return gamma_base;
        }
        let ratio = position as f64 / max_position as f64;
        gamma_base * (1.0 + ratio * ratio)
    }

    /// Compute tau: fraction of trading session remaining.
    ///
    /// tau = remaining / duration, clamped to [0.001, 1.0].
    /// For 24/7 crypto markets, session is a configurable rolling window
    /// (e.g., 8 hours aligned with funding periods).
    ///
    /// - `session_start_ms`: session start time (ms since epoch)
    /// - `session_duration_ms`: total session duration (ms); 0 = infinite horizon (tau=1.0)
    /// - `now_ms`: current time (ms since epoch)
    #[inline]
    pub fn compute_tau(session_start_ms: u64, session_duration_ms: u64, now_ms: u64) -> f64 {
        if session_duration_ms == 0 {
            return 1.0; // Infinite horizon
        }
        let elapsed = now_ms.saturating_sub(session_start_ms);
        let remaining = session_duration_ms.saturating_sub(elapsed);
        let tau = remaining as f64 / session_duration_ms as f64;
        tau.clamp(0.001, 1.0)
    }

    /// Compute flattening gamma multiplier when tau is below threshold.
    ///
    /// When tau >= threshold: multiplier = 1.0 (no flattening effect)
    /// When tau < threshold: multiplier = 1 + flatten_factor * (1 - tau/threshold)^2
    ///
    /// This progressively increases gamma as session end approaches,
    /// making the reservation price more aggressive about reducing inventory.
    /// Quadratic urgency avoids sudden jumps at the threshold boundary.
    #[inline]
    pub fn flatten_gamma_multiplier(tau: f64, threshold: f64, flatten_factor: f64) -> f64 {
        if tau >= threshold {
            return 1.0;
        }
        let urgency = 1.0 - tau / threshold;
        1.0 + flatten_factor * urgency * urgency
    }

    /// Check if kappa should be recomputed based on sigma change or time elapsed.
    ///
    /// Kappa is recomputed when:
    /// - Never computed before (cached_kappa <= 0)
    /// - Sigma changed by >10% from the value at last kappa computation
    /// - kappa_update_interval has elapsed since last recomputation
    #[inline]
    fn should_recompute_kappa(&self, sigma: f64, now_ms: u64, interval_ms: u64) -> bool {
        if self.cached_kappa <= 0.0 {
            return true; // Never computed
        }
        // Sigma changed by >10%
        if self.cached_sigma > 0.0 {
            let sigma_change = ((sigma - self.cached_sigma) / self.cached_sigma).abs();
            if sigma_change > 0.10 {
                return true;
            }
        }
        // Interval elapsed
        if now_ms.saturating_sub(self.last_kappa_update_ms) >= interval_ms {
            return true;
        }
        false
    }

    /// Orchestrate the full A-S computation.
    ///
    /// Pipeline: dynamic_gamma -> flatten_multiplier -> reservation_price + OFI skew
    /// -> derive_kappa (or use cached) -> optimal_spread -> bid/ask -> min_spread floor
    /// -> hard position limits -> QuoteIntent
    ///
    /// Requires `signals.all_warm == true` (caller gates this).
    pub fn compute(
        &mut self,
        metrics: &BookMetrics,
        signals: &BookSignals,
        position: i64,
        config: &StrategyConfig,
    ) -> QuoteIntent {
        let as_cfg = config.avellaneda_stoikov.as_ref().unwrap();

        // Get current time
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;

        // Initialize session start on first call
        if self.session_start_ms == 0 {
            self.session_start_ms = now_ms;
        }

        // 1. Compute session tau
        let session_duration_ms = (as_cfg.session_duration_hours * 3_600_000.0) as u64;
        let tau = Self::compute_tau(self.session_start_ms, session_duration_ms, now_ms);

        // Reset session if tau hit the floor (new session)
        if tau <= 0.001 && session_duration_ms > 0 {
            self.session_start_ms = now_ms;
        }

        // 2. Dynamic gamma: increase risk aversion near inventory limits
        let gamma = Self::dynamic_gamma(as_cfg.gamma_base, position, config.max_position_lots);

        // 3. Flattening multiplier: increase gamma further near end of session
        let flatten_mult = Self::flatten_gamma_multiplier(
            tau,
            as_cfg.flatten_threshold,
            as_cfg.flatten_factor,
        );
        let gamma = gamma * flatten_mult;

        // 4. Volatility from signals (fast EWMA, already in tick-space)
        let sigma = signals.vol_fast;

        // 5. Kappa: derive or use cached
        let kappa_interval_ms = as_cfg.kappa_update_interval_secs * 1000;
        if self.should_recompute_kappa(sigma, now_ms, kappa_interval_ms) {
            match Self::derive_kappa(gamma, sigma, as_cfg.max_spread_ticks) {
                Some(k) => {
                    self.cached_kappa = k;
                    self.cached_sigma = sigma;
                    self.last_kappa_update_ms = now_ms;
                }
                None => {
                    // Fallback to kappa_min if derivation fails
                    tracing::warn!(
                        gamma = gamma,
                        sigma = sigma,
                        max_spread = as_cfg.max_spread_ticks,
                        "derive_kappa returned None, using kappa_min={}",
                        as_cfg.kappa_min
                    );
                    self.cached_kappa = as_cfg.kappa_min;
                    self.cached_sigma = sigma;
                    self.last_kappa_update_ms = now_ms;
                }
            }
        }
        let kappa = self.cached_kappa;

        // 6. Reservation price: r = microprice - q * gamma * sigma^2 * tau
        let q = position as f64;
        let reservation = Self::reservation_price(signals.microprice, q, gamma, sigma, tau);

        // 7. OFI skew: shift reservation price by OFI signal
        let reservation = reservation + as_cfg.ofi_skew_factor * signals.log_ofi;

        // 8. Optimal spread (clamped to max_spread_ticks to prevent absurdly wide quotes)
        let spread = Self::optimal_spread(gamma, sigma, tau, kappa)
            .min(as_cfg.max_spread_ticks);

        // 8b. Widen spread when adverse selection is detected
        let spread = if as_cfg.toxicity_spread_factor > 0.0 && signals.toxicity > 0.0 {
            spread * (1.0 + signals.toxicity * as_cfg.toxicity_spread_factor)
        } else {
            spread
        };

        // 9. Compute bid/ask from reservation price and half-spread
        let half_spread = spread / 2.0;
        let mut bid_ticks = (reservation - half_spread).round() as i64;
        let mut ask_ticks = (reservation + half_spread).round() as i64;

        // 10. Enforce minimum spread floor (MM-07), including fee-aware floor
        let fee_floor = fee_floor_ticks(config.maker_fee_bps, metrics.mid_price.as_ticks());
        let spread_floor = config.min_spread_ticks.max(fee_floor);
        let effective_spread = ask_ticks - bid_ticks;
        if effective_spread < spread_floor {
            let deficit = spread_floor - effective_spread;
            bid_ticks -= (deficit + 1) / 2;
            ask_ticks += deficit / 2;
        }

        // 11. Apply hard position limits (MM-05)
        let bid_price = if position >= config.max_position_lots {
            None // At max long, suppress buying
        } else {
            Some(Price::from_ticks(bid_ticks))
        };

        let ask_price = if position <= -config.max_position_lots {
            None // At max short, suppress selling
        } else {
            Some(Price::from_ticks(ask_ticks))
        };

        // Update last_mid_price for refresh detection
        self.last_mid_price = Some(metrics.mid_price);

        let order_qty = Quantity::from_raw(config.order_qty_lots);

        QuoteIntent {
            bid_price,
            bid_qty: order_qty,
            ask_price,
            ask_qty: order_qty,
        }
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
            toxicity_spread_factor: 0.0,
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
            maker_fee_bps: 0.0,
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
            toxicity: 0.0,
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
        let mut config = test_strategy_config();
        // Use a large OFI skew factor so the shift is visible after rounding
        config.avellaneda_stoikov.as_mut().unwrap().ofi_skew_factor = 5.0;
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
