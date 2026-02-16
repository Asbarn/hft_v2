pub mod quote_intent;
pub mod fixed_spread;
pub mod avellaneda_stoikov;

pub use quote_intent::QuoteIntent;
pub use fixed_spread::FixedSpreadState;

use crate::book::metrics::BookMetrics;
use crate::config::settings::StrategyConfig;
use crate::core::types::Price;

/// Strategy enum supporting variant dispatch (INFRA-04).
///
/// Currently has a single variant (FixedSpread); more strategies
/// (e.g., Avellaneda-Stoikov) will be added in later phases.
pub enum Strategy {
    FixedSpread(FixedSpreadState),
}

impl Strategy {
    /// Process a strategy tick: given current book metrics, position, and config,
    /// produce a QuoteIntent describing desired bid/ask quotes.
    pub fn on_tick(
        &mut self,
        metrics: &BookMetrics,
        position: i64,
        config: &StrategyConfig,
    ) -> QuoteIntent {
        match self {
            Strategy::FixedSpread(state) => state.compute(metrics, position, config),
        }
    }

    /// Check whether quotes should be refreshed based on a new mid-price.
    /// Delegates to the inner state's refresh logic.
    pub fn should_refresh(&self, new_mid: Price) -> bool {
        match self {
            Strategy::FixedSpread(state) => state.should_refresh(new_mid),
        }
    }
}
