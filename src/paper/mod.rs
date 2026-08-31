//! Paper trading simulation engine.
//!
//! Provides shadow order management, queue-based fill simulation, P&L tracking,
//! and trade log audit trail. The fill model is conservative by design:
//! paper trading should underperform live trading.

pub mod fill_sim;
pub mod pnl;
pub mod shadow_order;
pub mod trade_log;

use crate::book::book::ArrayOrderBook;
use crate::core::types::Side;
use crate::feed::trade_buffer::Trade;
use crate::strategy::quote_intent::QuoteIntent;

use self::fill_sim::{FillSimulator, SimulatedFill};
use self::pnl::PnlTracker;
use self::shadow_order::ShadowOrderBook;

/// Coordinates shadow order placement, fill simulation, and P&L tracking.
///
/// The engine reconciles strategy QuoteIntents with shadow orders, simulates
/// fills against live trade flow, and tracks realized/unrealized P&L.
pub struct PaperExecutionEngine {
    /// Shadow order book tracking paper orders
    shadow_book: ShadowOrderBook,
    /// Fill simulator with queue-based model
    fill_sim: FillSimulator,
    /// P&L tracker (realized + unrealized)
    pnl: PnlTracker,
    /// Counter for generating unique paper order IDs
    id_counter: u64,
    /// Latency in milliseconds for new order placement
    latency_ms: u64,
}

impl PaperExecutionEngine {
    /// Create a new paper execution engine.
    ///
    /// `fill_probability`: Non-adverse fill probability (0.1-1.0). Lower values
    /// require more volume to fill (more conservative).
    /// `latency_ms`: Simulated round-trip latency. Orders cannot fill until
    /// this many milliseconds after placement.
    pub fn new(fill_probability: f64, latency_ms: u64) -> Self {
        Self {
            shadow_book: ShadowOrderBook::new(),
            fill_sim: FillSimulator::new(fill_probability, latency_ms),
            pnl: PnlTracker::new(),
            id_counter: 0,
            latency_ms,
        }
    }

    /// Reconcile a QuoteIntent with the current shadow orders.
    ///
    /// Compares the intent's bid/ask with current shadow orders:
    /// - If intent has a price that differs from current shadow, cancel old and place new
    /// - If intent has None for a side, cancel that side's shadow order
    /// - Queue-ahead quantity is read from the live order book at placement time
    pub fn reconcile_quotes(&mut self, intent: &QuoteIntent, book: &ArrayOrderBook, now_ms: u64) {
        // Reconcile bid side
        let current_bid = self.shadow_book.bid_price();
        match (intent.bid_price, current_bid) {
            (Some(want_price), Some(have_price)) if want_price == have_price => {
                // No change needed
            }
            (Some(want_price), _) => {
                // Cancel existing bid(s) and place new
                self.shadow_book.cancel_side(Side::Buy);
                let queue_ahead = book.qty_at_bid(want_price).as_raw();
                let id = format!("paper_{}", self.id_counter);
                self.id_counter += 1;
                self.shadow_book.place_order(
                    id,
                    Side::Buy,
                    want_price,
                    intent.bid_qty,
                    queue_ahead,
                    now_ms,
                    self.latency_ms,
                );
            }
            (None, Some(_)) => {
                // Cancel bid
                self.shadow_book.cancel_side(Side::Buy);
            }
            (None, None) => {
                // Nothing to do
            }
        }

        // Reconcile ask side
        let current_ask = self.shadow_book.ask_price();
        match (intent.ask_price, current_ask) {
            (Some(want_price), Some(have_price)) if want_price == have_price => {
                // No change needed
            }
            (Some(want_price), _) => {
                // Cancel existing ask(s) and place new
                self.shadow_book.cancel_side(Side::Sell);
                let queue_ahead = book.qty_at_ask(want_price).as_raw();
                let id = format!("paper_{}", self.id_counter);
                self.id_counter += 1;
                self.shadow_book.place_order(
                    id,
                    Side::Sell,
                    want_price,
                    intent.ask_qty,
                    queue_ahead,
                    now_ms,
                    self.latency_ms,
                );
            }
            (None, Some(_)) => {
                // Cancel ask
                self.shadow_book.cancel_side(Side::Sell);
            }
            (None, None) => {
                // Nothing to do
            }
        }
    }

    /// Simulate fills against recent trade flow and update P&L.
    ///
    /// Returns the list of simulated fills for logging/audit purposes.
    pub fn simulate_fills(&mut self, trades: &[Trade], now_ms: u64) -> Vec<SimulatedFill> {
        let fills = self
            .fill_sim
            .check_fills(&mut self.shadow_book, trades, now_ms);

        for fill in &fills {
            self.pnl
                .on_fill(fill.side, fill.price.as_ticks(), fill.qty.as_raw());
        }

        fills
    }

    /// Read-only access to the P&L tracker.
    pub fn pnl(&self) -> &PnlTracker {
        &self.pnl
    }

    /// Read-only access to the shadow order book.
    pub fn shadow_book(&self) -> &ShadowOrderBook {
        &self.shadow_book
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::types::{Price, Quantity};

    fn make_trade(price_ticks: i64, qty_lots: u64, side: Side, timestamp: u64) -> Trade {
        Trade {
            timestamp,
            price: Price::from_ticks(price_ticks),
            qty: Quantity::from_raw(qty_lots),
            side,
        }
    }

    #[test]
    fn test_reconcile_places_new_orders() {
        let mut engine = PaperExecutionEngine::new(0.5, 100);
        let book = ArrayOrderBook::new(0.10, 0.001);

        let intent = QuoteIntent {
            bid_price: Some(Price::from_ticks(1000)),
            bid_qty: Quantity::from_raw(10),
            ask_price: Some(Price::from_ticks(1010)),
            ask_qty: Quantity::from_raw(10),
        };

        engine.reconcile_quotes(&intent, &book, 5000);

        assert!(engine.shadow_book().has_bid());
        assert!(engine.shadow_book().has_ask());
        assert_eq!(
            engine.shadow_book().bid_price(),
            Some(Price::from_ticks(1000))
        );
        assert_eq!(
            engine.shadow_book().ask_price(),
            Some(Price::from_ticks(1010))
        );
    }

    #[test]
    fn test_reconcile_cancels_on_none() {
        let mut engine = PaperExecutionEngine::new(0.5, 100);
        let book = ArrayOrderBook::new(0.10, 0.001);

        // Place initial quotes
        let intent = QuoteIntent {
            bid_price: Some(Price::from_ticks(1000)),
            bid_qty: Quantity::from_raw(10),
            ask_price: Some(Price::from_ticks(1010)),
            ask_qty: Quantity::from_raw(10),
        };
        engine.reconcile_quotes(&intent, &book, 5000);

        // Cancel all
        engine.reconcile_quotes(&QuoteIntent::cancel_all(), &book, 5001);

        assert!(!engine.shadow_book().has_bid());
        assert!(!engine.shadow_book().has_ask());
    }

    #[test]
    fn test_simulate_fills_updates_pnl() {
        let mut engine = PaperExecutionEngine::new(1.0, 0);

        // Manually place a buy order with zero queue ahead
        engine.shadow_book = ShadowOrderBook::new();
        engine.shadow_book.place_order(
            "p0".into(),
            Side::Buy,
            Price::from_ticks(1000),
            Quantity::from_raw(10),
            0,
            0,
            0,
        );

        // Simulate fill with a sell trade at the same price
        let trades = vec![make_trade(1000, 1, Side::Sell, 1)];
        let fills = engine.simulate_fills(&trades, 1);

        assert_eq!(fills.len(), 1);
        assert_eq!(engine.pnl().position(), 10);
        assert_eq!(engine.pnl().trade_count(), 1);
    }

    #[test]
    fn test_end_to_end_roundtrip_pnl() {
        let mut engine = PaperExecutionEngine::new(1.0, 0);

        // Buy fill
        engine.shadow_book.place_order(
            "b0".into(),
            Side::Buy,
            Price::from_ticks(100),
            Quantity::from_raw(5),
            0,
            0,
            0,
        );
        let trades = vec![make_trade(100, 1, Side::Sell, 1)];
        engine.simulate_fills(&trades, 1);
        assert_eq!(engine.pnl().position(), 5);

        // Sell fill at higher price
        engine.shadow_book.place_order(
            "s0".into(),
            Side::Sell,
            Price::from_ticks(110),
            Quantity::from_raw(5),
            0,
            0,
            0,
        );
        let trades2 = vec![make_trade(110, 1, Side::Buy, 2)];
        engine.simulate_fills(&trades2, 2);
        assert_eq!(engine.pnl().position(), 0);
        // P&L = +1 * (110 - 100) * 5 = +50
        assert_eq!(engine.pnl().realized_pnl_ticks(), 50);
    }
}
