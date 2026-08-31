/// Funding rate monitor that reads from the TickerState.
///
/// Tracks the latest funding rate and next funding settlement time
/// from the exchange's ticker stream.
use crate::feed::ticker_state::TickerState;

pub struct FundingRateMonitor {
    last_funding_rate: Option<f64>,
    last_next_funding_time: Option<u64>,
}

impl Default for FundingRateMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl FundingRateMonitor {
    pub fn new() -> Self {
        Self {
            last_funding_rate: None,
            last_next_funding_time: None,
        }
    }

    /// Update from the latest ticker state.
    pub fn update(&mut self, ticker_state: &TickerState) {
        self.last_funding_rate = ticker_state.funding_rate_f64();
        self.last_next_funding_time = ticker_state
            .next_funding_time
            .as_ref()
            .and_then(|s| s.parse::<u64>().ok());
    }

    /// Set funding data directly from pre-extracted values.
    /// Used by `SignalEngine::update_from_data` to avoid holding locks during computation.
    pub fn set(&mut self, funding_rate: Option<f64>, next_funding_time: Option<u64>) {
        self.last_funding_rate = funding_rate;
        self.last_next_funding_time = next_funding_time;
    }

    /// Get the last observed funding rate.
    pub fn funding_rate(&self) -> Option<f64> {
        self.last_funding_rate
    }

    /// Get the next funding settlement time (ms since epoch).
    pub fn next_funding_time(&self) -> Option<u64> {
        self.last_next_funding_time
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::messages::TickerData;

    fn make_ticker_data() -> TickerData {
        TickerData {
            symbol: Some("BTCUSDT".to_string()),
            last_price: Some("16578.50".to_string()),
            mark_price: Some("16578.32".to_string()),
            index_price: Some("16578.00".to_string()),
            bid1_price: Some("16578.00".to_string()),
            bid1_size: Some("0.012".to_string()),
            ask1_price: Some("16578.50".to_string()),
            ask1_size: Some("0.008".to_string()),
            funding_rate: Some("0.0001".to_string()),
            next_funding_time: Some("1672329600000".to_string()),
            open_interest: Some("49053.262".to_string()),
            volume24h: Some("2908.373".to_string()),
            turnover24h: Some("48169232.22".to_string()),
            high_price24h: Some("16700.00".to_string()),
            low_price24h: Some("16400.00".to_string()),
            prev_price24h: Some("16500.00".to_string()),
        }
    }

    #[test]
    fn test_none_when_no_data() {
        let monitor = FundingRateMonitor::new();
        assert!(monitor.funding_rate().is_none());
        assert!(monitor.next_funding_time().is_none());
    }

    #[test]
    fn test_update_from_ticker_state() {
        let mut monitor = FundingRateMonitor::new();
        let mut state = TickerState::new("BTCUSDT");
        state.update(&make_ticker_data());

        monitor.update(&state);

        let rate = monitor.funding_rate().expect("should have funding rate");
        assert!((rate - 0.0001).abs() < f64::EPSILON);

        let time = monitor
            .next_funding_time()
            .expect("should have funding time");
        assert_eq!(time, 1672329600000);
    }
}
