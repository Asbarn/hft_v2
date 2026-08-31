/// Maintains the latest complete ticker state by merging snapshot + delta messages.
/// Bybit sends a full snapshot first, then deltas with only changed fields.
/// TickerState merges each delta into the running state so that consumers
/// always see a complete picture (e.g., funding_rate, mark_price, last_price).
pub struct TickerState {
    pub symbol: String,
    pub last_price: Option<String>,
    pub mark_price: Option<String>,
    pub index_price: Option<String>,
    pub bid1_price: Option<String>,
    pub bid1_size: Option<String>,
    pub ask1_price: Option<String>,
    pub ask1_size: Option<String>,
    pub funding_rate: Option<String>,
    pub next_funding_time: Option<String>,
    pub open_interest: Option<String>,
    pub volume24h: Option<String>,
    pub turnover24h: Option<String>,
    pub high_price24h: Option<String>,
    pub low_price24h: Option<String>,
    pub prev_price24h: Option<String>,
    initialized: bool,
}

impl TickerState {
    /// Create a new uninitialized TickerState for the given symbol.
    pub fn new(symbol: &str) -> Self {
        Self {
            symbol: symbol.to_string(),
            last_price: None,
            mark_price: None,
            index_price: None,
            bid1_price: None,
            bid1_size: None,
            ask1_price: None,
            ask1_size: None,
            funding_rate: None,
            next_funding_time: None,
            open_interest: None,
            volume24h: None,
            turnover24h: None,
            high_price24h: None,
            low_price24h: None,
            prev_price24h: None,
            initialized: false,
        }
    }

    /// Merge a TickerData message (snapshot or delta) into the running state.
    /// Only non-None fields in the incoming data overwrite the stored values.
    pub fn update(&mut self, data: &super::messages::TickerData) {
        macro_rules! merge {
            ($field:ident) => {
                if data.$field.is_some() {
                    self.$field = data.$field.clone();
                }
            };
        }
        merge!(last_price);
        merge!(mark_price);
        merge!(index_price);
        merge!(bid1_price);
        merge!(bid1_size);
        merge!(ask1_price);
        merge!(ask1_size);
        merge!(funding_rate);
        merge!(next_funding_time);
        merge!(open_interest);
        merge!(volume24h);
        merge!(turnover24h);
        merge!(high_price24h);
        merge!(low_price24h);
        merge!(prev_price24h);
        self.initialized = true;
    }

    /// Get the current funding rate as f64 (if available).
    pub fn funding_rate_f64(&self) -> Option<f64> {
        self.funding_rate
            .as_ref()
            .and_then(|s| s.parse::<f64>().ok())
    }

    /// Get the current mark price as string (if available).
    pub fn mark_price_str(&self) -> Option<&str> {
        self.mark_price.as_deref()
    }

    /// Whether the ticker has been initialized with at least one message.
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }
}

#[cfg(test)]
mod tests {
    use super::super::messages::TickerData;
    use super::*;

    fn make_snapshot() -> TickerData {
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
    fn test_snapshot_initializes() {
        let mut state = TickerState::new("BTCUSDT");
        assert!(!state.is_initialized());

        state.update(&make_snapshot());

        assert!(state.is_initialized());
        assert_eq!(state.last_price.as_deref(), Some("16578.50"));
        assert_eq!(state.mark_price.as_deref(), Some("16578.32"));
        assert_eq!(state.funding_rate.as_deref(), Some("0.0001"));
        assert_eq!(state.open_interest.as_deref(), Some("49053.262"));
        assert_eq!(state.high_price24h.as_deref(), Some("16700.00"));
    }

    #[test]
    fn test_delta_merges_partial() {
        let mut state = TickerState::new("BTCUSDT");
        state.update(&make_snapshot());

        // Delta with only last_price changed
        let delta = TickerData {
            symbol: Some("BTCUSDT".to_string()),
            last_price: Some("16579.00".to_string()),
            mark_price: None,
            index_price: None,
            bid1_price: None,
            bid1_size: None,
            ask1_price: None,
            ask1_size: None,
            funding_rate: None,
            next_funding_time: None,
            open_interest: None,
            volume24h: None,
            turnover24h: None,
            high_price24h: None,
            low_price24h: None,
            prev_price24h: None,
        };
        state.update(&delta);

        // last_price should be updated
        assert_eq!(state.last_price.as_deref(), Some("16579.00"));
        // Other fields should be preserved from snapshot
        assert_eq!(state.mark_price.as_deref(), Some("16578.32"));
        assert_eq!(state.funding_rate.as_deref(), Some("0.0001"));
        assert_eq!(state.open_interest.as_deref(), Some("49053.262"));
    }

    #[test]
    fn test_funding_rate_f64() {
        let mut state = TickerState::new("BTCUSDT");
        assert!(state.funding_rate_f64().is_none());

        state.update(&make_snapshot());

        let rate = state.funding_rate_f64().expect("should have funding rate");
        assert!((rate - 0.0001).abs() < f64::EPSILON);
    }

    #[test]
    fn test_mark_price_str() {
        let mut state = TickerState::new("BTCUSDT");
        assert!(state.mark_price_str().is_none());

        state.update(&make_snapshot());
        assert_eq!(state.mark_price_str(), Some("16578.32"));
    }
}
