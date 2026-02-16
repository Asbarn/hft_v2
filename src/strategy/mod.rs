pub mod quote_intent;
pub mod fixed_spread;
pub mod avellaneda_stoikov;

pub use quote_intent::QuoteIntent;
pub use fixed_spread::FixedSpreadState;
pub use avellaneda_stoikov::AvellanedaStoikovState;

use crate::book::metrics::BookMetrics;
use crate::config::settings::StrategyConfig;
use crate::core::types::Price;
use crate::signals::BookSignals;

/// Strategy enum supporting variant dispatch (INFRA-04).
///
/// Supports two strategy variants:
/// - FixedSpread: symmetric quoting with inventory skew
/// - AvellanedaStoikov: reservation price and optimal spread model (A-S 2008)
pub enum Strategy {
    FixedSpread(FixedSpreadState),
    AvellanedaStoikov(AvellanedaStoikovState),
}

impl Strategy {
    /// Process a strategy tick: given current book metrics, signals, position,
    /// and config, produce a QuoteIntent describing desired bid/ask quotes.
    ///
    /// FixedSpread ignores signals (uses only BookMetrics).
    /// AvellanedaStoikov uses signals for volatility, OFI, and microprice.
    pub fn on_tick(
        &mut self,
        metrics: &BookMetrics,
        signals: &BookSignals,
        position: i64,
        config: &StrategyConfig,
    ) -> QuoteIntent {
        match self {
            Strategy::FixedSpread(state) => state.compute(metrics, position, config),
            Strategy::AvellanedaStoikov(state) => state.compute(metrics, signals, position, config),
        }
    }

    /// Check whether quotes should be refreshed based on a new mid-price.
    /// Delegates to the inner state's refresh logic.
    pub fn should_refresh(&self, new_mid: Price) -> bool {
        match self {
            Strategy::FixedSpread(state) => state.should_refresh(new_mid),
            Strategy::AvellanedaStoikov(state) => state.should_refresh(new_mid),
        }
    }
}
