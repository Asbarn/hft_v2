pub mod adverse_selection;
pub mod book_imbalance;
pub mod funding;
pub mod ofi;
pub mod volatility;

use crate::book::book::ArrayOrderBook;
use crate::book::metrics::BookMetrics;
use crate::config::settings::SignalsConfig;
use crate::feed::ticker_state::TickerState;

use book_imbalance::compute_imbalance_n;
use funding::FundingRateMonitor;
use ofi::OfiEstimator;
use volatility::EwmaVolEstimator;

/// All signals computed for a single tick. Immutable once created.
pub struct BookSignals {
    /// Microprice in tick-space (f64 for sub-tick precision)
    pub microprice: f64,
    /// Raw Order Flow Imbalance (Cont et al. 2014)
    pub raw_ofi: f64,
    /// Stationarized OFI using log-transform (Wang et al. 2021)
    pub log_ofi: f64,
    /// EWMA realized volatility - fast (lambda ~0.86)
    pub vol_fast: f64,
    /// EWMA realized volatility - slow (lambda ~0.94)
    pub vol_slow: f64,
    /// Book imbalance at top-5 levels: (sum_bid_qty - sum_ask_qty) / (sum_bid_qty + sum_ask_qty)
    pub imbalance_5: f64,
    /// Book imbalance at top-10 levels
    pub imbalance_10: f64,
    /// Current funding rate (from ticker stream)
    pub funding_rate: Option<f64>,
    /// Next funding settlement time (ms since epoch)
    pub next_funding_time: Option<u64>,
    /// Whether all signal estimators are warm (safe to trade on)
    pub all_warm: bool,
    /// Adverse selection toxicity score in [0.0, 1.0].
    /// 0.0 = no adverse fills detected (or warmup), 1.0 = all fills adversely selected.
    /// Set by the hot-path after signal computation (not by SignalEngine).
    pub toxicity: f64,
}

/// Coordinates all signal estimators and produces BookSignals per tick.
pub struct SignalEngine {
    ofi: OfiEstimator,
    vol_fast: EwmaVolEstimator,
    vol_slow: EwmaVolEstimator,
    funding: FundingRateMonitor,
}

impl SignalEngine {
    /// Create a new SignalEngine from config.
    pub fn new(config: &SignalsConfig) -> Self {
        Self {
            ofi: OfiEstimator::new(),
            vol_fast: EwmaVolEstimator::new(config.ewma_fast_lambda),
            vol_slow: EwmaVolEstimator::new(config.ewma_slow_lambda),
            funding: FundingRateMonitor::new(),
        }
    }

    /// Whether the fast EWMA volatility estimator has warmed up.
    pub fn is_vol_fast_warm(&self) -> bool {
        self.vol_fast.is_warm()
    }

    /// Whether the slow EWMA volatility estimator has warmed up.
    pub fn is_vol_slow_warm(&self) -> bool {
        self.vol_slow.is_warm()
    }

    /// Update all estimators and produce a BookSignals snapshot.
    ///
    /// Returns None if the book is not initialized or has no BBO.
    pub fn update(
        &mut self,
        book: &ArrayOrderBook,
        ticker_state: &TickerState,
    ) -> Option<BookSignals> {
        let metrics = BookMetrics::compute(book)?;

        let best_bid = book.best_bid()?;
        let best_ask = book.best_ask()?;
        let bid_qty = book.best_bid_qty().as_raw();
        let ask_qty = book.best_ask_qty().as_raw();

        // Update OFI estimator
        let (raw_ofi, log_ofi) = self
            .ofi
            .update(best_bid.as_ticks(), bid_qty, best_ask.as_ticks(), ask_qty)
            .unwrap_or((0.0, 0.0));

        // Update EWMA volatility estimators with mid-price in ticks
        let mid_ticks = (best_bid.as_ticks() + best_ask.as_ticks()) / 2;
        self.vol_fast.update(mid_ticks);
        self.vol_slow.update(mid_ticks);

        // Compute multi-level book imbalance
        let imbalance_5 = compute_imbalance_n(book, 5);
        let imbalance_10 = compute_imbalance_n(book, 10);

        // Update funding rate monitor
        self.funding.update(ticker_state);

        let all_warm = self.vol_fast.is_warm() && self.vol_slow.is_warm();

        Some(BookSignals {
            microprice: metrics.microprice,
            raw_ofi,
            log_ofi,
            vol_fast: self.vol_fast.volatility(),
            vol_slow: self.vol_slow.volatility(),
            imbalance_5,
            imbalance_10,
            funding_rate: self.funding.funding_rate(),
            next_funding_time: self.funding.next_funding_time(),
            all_warm,
            toxicity: 0.0,
        })
    }

    /// Update all estimators from pre-extracted data, avoiding the need to hold locks
    /// on shared book/ticker_state during signal computation.
    ///
    /// This is the preferred entry point for the strategy loop where the book and
    /// ticker_state are behind Arc<Mutex<>>. The caller extracts the needed data
    /// under minimal lock scopes and passes the values here.
    #[allow(clippy::too_many_arguments)]
    pub fn update_from_data(
        &mut self,
        microprice: f64,
        mid_ticks: i64,
        bid_price_ticks: i64,
        bid_qty: u64,
        ask_price_ticks: i64,
        ask_qty: u64,
        imbalance_5: f64,
        imbalance_10: f64,
        funding_rate: Option<f64>,
        next_funding_time: Option<u64>,
    ) -> BookSignals {
        // Update OFI estimator
        let (raw_ofi, log_ofi) = self
            .ofi
            .update(bid_price_ticks, bid_qty, ask_price_ticks, ask_qty)
            .unwrap_or((0.0, 0.0));

        // Update EWMA volatility estimators with mid-price in ticks
        self.vol_fast.update(mid_ticks);
        self.vol_slow.update(mid_ticks);

        // Update funding rate monitor directly
        self.funding.set(funding_rate, next_funding_time);

        let all_warm = self.vol_fast.is_warm() && self.vol_slow.is_warm();

        BookSignals {
            microprice,
            raw_ofi,
            log_ofi,
            vol_fast: self.vol_fast.volatility(),
            vol_slow: self.vol_slow.volatility(),
            imbalance_5,
            imbalance_10,
            funding_rate: self.funding.funding_rate(),
            next_funding_time: self.funding.next_funding_time(),
            all_warm,
            toxicity: 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::messages::TickerData;

    const TICK_SIZE: f64 = 0.10;
    const LOT_SIZE: f64 = 0.001;

    fn level(price: &str, qty: &str) -> [String; 2] {
        [price.to_string(), qty.to_string()]
    }

    fn five_level_snapshot() -> (Vec<[String; 2]>, Vec<[String; 2]>) {
        let bids = vec![
            level("100.00", "1.000"),
            level("99.90", "2.000"),
            level("99.80", "3.000"),
            level("99.70", "4.000"),
            level("99.60", "5.000"),
        ];
        let asks = vec![
            level("100.10", "1.500"),
            level("100.20", "2.500"),
            level("100.30", "3.500"),
            level("100.40", "4.500"),
            level("100.50", "5.500"),
        ];
        (bids, asks)
    }

    fn make_ticker_data() -> TickerData {
        TickerData {
            symbol: Some("BTCUSDT".to_string()),
            last_price: Some("100.05".to_string()),
            mark_price: Some("100.04".to_string()),
            index_price: Some("100.03".to_string()),
            bid1_price: Some("100.00".to_string()),
            bid1_size: Some("1.000".to_string()),
            ask1_price: Some("100.10".to_string()),
            ask1_size: Some("1.500".to_string()),
            funding_rate: Some("0.0001".to_string()),
            next_funding_time: Some("1672329600000".to_string()),
            open_interest: None,
            volume24h: None,
            turnover24h: None,
            high_price24h: None,
            low_price24h: None,
            prev_price24h: None,
        }
    }

    fn make_config() -> SignalsConfig {
        SignalsConfig {
            ewma_fast_lambda: 0.86,
            ewma_slow_lambda: 0.94,
        }
    }

    #[test]
    fn test_signal_engine_warmup_gate() {
        let config = make_config();
        let mut engine = SignalEngine::new(&config);
        let mut book = ArrayOrderBook::new(TICK_SIZE, LOT_SIZE);
        let (bids, asks) = five_level_snapshot();
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);

        let mut ticker_state = TickerState::new("BTCUSDT");
        ticker_state.update(&make_ticker_data());

        // First few updates should not be warm
        // Fast lambda=0.86: warmup=8, slow lambda=0.94: warmup=17
        // So need 17 returns = 18 observations for both to be warm
        for i in 0..10 {
            // Slightly modify book to get different mid-prices
            let bid_p = format!("{:.2}", 100.0 + i as f64 * 0.1);
            let ask_p = format!("{:.2}", 100.1 + i as f64 * 0.1);
            let bids = vec![level(&bid_p, "1.000")];
            let asks = vec![level(&ask_p, "1.500")];
            book.apply_snapshot(&bids, &asks, i + 2, 100 + i, 1000 + i);

            let signals = engine.update(&book, &ticker_state);
            assert!(signals.is_some());
            let signals = signals.unwrap();
            // Before 17 returns, all_warm should be false
            // (we have at most 10 observations here)
            assert!(
                !signals.all_warm,
                "should not be warm after {} ticks",
                i + 1
            );
        }
    }

    #[test]
    fn test_signal_engine_computes_all_fields() {
        let config = make_config();
        let mut engine = SignalEngine::new(&config);
        let mut book = ArrayOrderBook::new(TICK_SIZE, LOT_SIZE);

        let mut ticker_state = TickerState::new("BTCUSDT");
        ticker_state.update(&make_ticker_data());

        // Feed enough observations to warm up both estimators
        // slow lambda=0.94 needs 17 returns = 18 observations
        for i in 0..20 {
            let bid_p = format!("{:.2}", 100.0 + i as f64 * 0.1);
            let ask_p = format!("{:.2}", 100.1 + i as f64 * 0.1);
            let mid = (100.0 + i as f64 * 0.1 + 100.1 + i as f64 * 0.1) / 2.0;
            let bids = vec![
                level(&bid_p, "1.000"),
                level(&format!("{:.2}", mid - 0.1), "2.000"),
                level(&format!("{:.2}", mid - 0.2), "3.000"),
                level(&format!("{:.2}", mid - 0.3), "4.000"),
                level(&format!("{:.2}", mid - 0.4), "5.000"),
            ];
            let asks = vec![
                level(&ask_p, "1.500"),
                level(&format!("{:.2}", mid + 0.2), "2.500"),
                level(&format!("{:.2}", mid + 0.3), "3.500"),
                level(&format!("{:.2}", mid + 0.4), "4.500"),
                level(&format!("{:.2}", mid + 0.5), "5.500"),
            ];
            book.apply_snapshot(&bids, &asks, i + 1, 100 + i, 1000 + i);
            engine.update(&book, &ticker_state);
        }

        // After 20 observations, both estimators should be warm
        let (bids, asks) = five_level_snapshot();
        book.apply_snapshot(&bids, &asks, 100, 200, 2000);
        let signals = engine.update(&book, &ticker_state).unwrap();

        // Verify all fields are populated
        assert!(signals.microprice > 0.0, "microprice should be positive");
        // OFI can be any value -- just check it's not NaN
        assert!(!signals.raw_ofi.is_nan(), "raw_ofi should not be NaN");
        assert!(!signals.log_ofi.is_nan(), "log_ofi should not be NaN");
        assert!(signals.vol_fast >= 0.0, "vol_fast should be non-negative");
        assert!(signals.vol_slow >= 0.0, "vol_slow should be non-negative");
        // Imbalance should be in [-1, 1]
        assert!(
            signals.imbalance_5 >= -1.0 && signals.imbalance_5 <= 1.0,
            "imbalance_5 out of range: {}",
            signals.imbalance_5
        );
        assert!(
            signals.imbalance_10 >= -1.0 && signals.imbalance_10 <= 1.0,
            "imbalance_10 out of range: {}",
            signals.imbalance_10
        );
        // Funding rate from ticker state
        assert!(signals.funding_rate.is_some());
        assert!(signals.next_funding_time.is_some());
        // Should be warm after 20+ observations
        assert!(signals.all_warm, "should be warm after 20 ticks");
    }
}
