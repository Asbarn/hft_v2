/// EWMA (Exponentially Weighted Moving Average) volatility estimator.
///
/// Computes realized volatility from mid-price tick returns using:
/// - SMA initialization during warmup period
/// - EWMA weighting after warmup: variance = lambda * variance + (1-lambda) * r^2
///
/// The warmup count is ceil(1 / (1 - lambda)), ensuring enough samples for
/// the exponential weighting to be meaningful.
pub struct EwmaVolEstimator {
    lambda: f64,
    variance: f64,
    count: u64,
    warmup_count: u64,
    warmup_sum_sq: f64,
    prev_mid_ticks: Option<i64>,
}

impl EwmaVolEstimator {
    /// Create a new estimator with the given decay factor lambda.
    /// Warmup count = ceil(1 / (1 - lambda)).
    pub fn new(lambda: f64) -> Self {
        let warmup_count = (1.0 / (1.0 - lambda)).ceil() as u64;
        Self {
            lambda,
            variance: 0.0,
            count: 0,
            warmup_count,
            warmup_sum_sq: 0.0,
            prev_mid_ticks: None,
        }
    }

    /// Update with a new mid-price observation in ticks.
    pub fn update(&mut self, mid_ticks: i64) {
        if let Some(prev) = self.prev_mid_ticks {
            let r = (mid_ticks - prev) as f64;
            let r2 = r * r;
            self.count += 1;

            if self.count <= self.warmup_count {
                // SMA warmup: accumulate squared returns
                self.warmup_sum_sq += r2;
                self.variance = self.warmup_sum_sq / self.count as f64;
            } else {
                // EWMA after warmup
                self.variance = self.lambda * self.variance + (1.0 - self.lambda) * r2;
            }
        }
        self.prev_mid_ticks = Some(mid_ticks);
    }

    /// Whether the estimator has accumulated enough samples.
    pub fn is_warm(&self) -> bool {
        self.count >= self.warmup_count
    }

    /// Current volatility estimate (sqrt of variance).
    pub fn volatility(&self) -> f64 {
        self.variance.max(0.0).sqrt()
    }

    /// Current variance estimate.
    pub fn variance(&self) -> f64 {
        self.variance.max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_warmup_count_lambda_094() {
        let est = EwmaVolEstimator::new(0.94);
        // ceil(1 / (1 - 0.94)) = ceil(1 / 0.06) = ceil(16.67) = 17
        assert_eq!(est.warmup_count, 17);
    }

    #[test]
    fn test_warmup_count_lambda_086() {
        let est = EwmaVolEstimator::new(0.86);
        // ceil(1 / (1 - 0.86)) = ceil(1 / 0.14) = ceil(7.14) = 8
        assert_eq!(est.warmup_count, 8);
    }

    #[test]
    fn test_not_warm_before_enough_samples() {
        let mut est = EwmaVolEstimator::new(0.86);
        // Need 8 returns = 9 price observations
        for i in 0..8 {
            est.update(1000 + i);
        }
        // After 8 observations, we have 7 returns -- not warm yet (need 8)
        assert!(!est.is_warm());
    }

    #[test]
    fn test_warm_after_enough_samples() {
        let mut est = EwmaVolEstimator::new(0.86);
        // Need 8 returns = 9 price observations
        for i in 0..9 {
            est.update(1000 + i);
        }
        // After 9 observations, we have 8 returns -- warm now
        assert!(est.is_warm());
    }

    #[test]
    fn test_sma_initialization() {
        let mut est = EwmaVolEstimator::new(0.86);
        // Feed known prices to verify SMA computation
        // Prices: 1000, 1002, 1001 -> returns: 2, -1 -> r2: 4, 1
        est.update(1000);
        est.update(1002);
        est.update(1001);
        // After 2 returns, variance = (4 + 1) / 2 = 2.5
        assert!(
            (est.variance() - 2.5).abs() < 1e-10,
            "SMA variance should be 2.5, got {}",
            est.variance()
        );
    }

    #[test]
    fn test_ewma_after_warmup() {
        let mut est = EwmaVolEstimator::new(0.86);
        // Feed enough samples to warm up (9 observations = 8 returns for lambda=0.86)
        for i in 0..9 {
            est.update(1000 + i);
        }
        assert!(est.is_warm());
        let var_before = est.variance();

        // Now feed one more -- should use EWMA formula
        // Price goes from 1008 to 1010, return = 2, r2 = 4
        est.update(1010);
        let var_after = est.variance();
        let expected = 0.86 * var_before + 0.14 * 4.0;
        assert!(
            (var_after - expected).abs() < 1e-10,
            "EWMA variance should be {expected}, got {var_after}"
        );
    }

    #[test]
    fn test_zero_movement_yields_zero_vol() {
        let mut est = EwmaVolEstimator::new(0.86);
        // All same price -> all returns are 0
        for _ in 0..20 {
            est.update(1000);
        }
        assert!(est.is_warm());
        assert!(
            est.volatility().abs() < 1e-10,
            "zero movement should yield zero volatility, got {}",
            est.volatility()
        );
    }
}
