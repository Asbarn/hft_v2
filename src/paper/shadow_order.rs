use crate::core::types::{Price, Quantity, Side};

/// A simulated order that tracks its queue position for fill simulation.
///
/// Shadow orders mirror real order placement but exist only in-process.
/// They track cumulative traded volume at their price level to determine
/// when enough queue-ahead liquidity has been consumed for a fill.
#[derive(Debug, Clone)]
pub struct ShadowOrder {
    /// Unique order ID (e.g., "paper_0", "paper_1", ...)
    pub id: String,
    /// Buy or Sell
    pub side: Side,
    /// Limit price in ticks
    pub price: Price,
    /// Order quantity in lots
    pub qty: Quantity,
    /// Millisecond timestamp when the order was placed
    pub created_at: u64,
    /// Earliest time a fill can occur: created_at + latency_ms (SIM-04)
    pub eligible_at: u64,
    /// Total displayed qty at this price level when the order was placed (SIM-01)
    pub queue_ahead_lots: u64,
    /// Cumulative traded volume at this price level since order placement
    pub cum_traded_at_level: u64,
}

/// Manages a collection of shadow orders for paper trading.
///
/// Maintains active shadow orders and provides methods for placement,
/// cancellation, and introspection. The ShadowOrderBook is the paper
/// trading equivalent of exchange-side resting orders.
pub struct ShadowOrderBook {
    orders: Vec<ShadowOrder>,
}

impl ShadowOrderBook {
    /// Create a new empty shadow order book.
    pub fn new() -> Self {
        Self { orders: Vec::new() }
    }

    /// Place a new shadow order with queue position tracking.
    ///
    /// `queue_ahead_lots` should be the displayed quantity at the price level
    /// at the time of placement (back-of-queue assumption).
    /// `eligible_at` is computed as `now_ms + latency_ms`.
    #[allow(clippy::too_many_arguments)]
    pub fn place_order(
        &mut self,
        id: String,
        side: Side,
        price: Price,
        qty: Quantity,
        queue_ahead_lots: u64,
        now_ms: u64,
        latency_ms: u64,
    ) {
        self.orders.push(ShadowOrder {
            id,
            side,
            price,
            qty,
            created_at: now_ms,
            eligible_at: now_ms + latency_ms,
            queue_ahead_lots,
            cum_traded_at_level: 0,
        });
    }

    /// Cancel a specific order by ID. Returns the removed order if found.
    pub fn cancel_order(&mut self, id: &str) -> Option<ShadowOrder> {
        if let Some(pos) = self.orders.iter().position(|o| o.id == id) {
            Some(self.orders.swap_remove(pos))
        } else {
            None
        }
    }

    /// Cancel all orders and return them.
    pub fn cancel_all(&mut self) -> Vec<ShadowOrder> {
        std::mem::take(&mut self.orders)
    }

    /// Cancel all orders on the given side.
    pub fn cancel_side(&mut self, side: Side) -> Vec<ShadowOrder> {
        let mut cancelled = Vec::new();
        let mut i = 0;
        while i < self.orders.len() {
            if self.orders[i].side == side {
                cancelled.push(self.orders.swap_remove(i));
            } else {
                i += 1;
            }
        }
        cancelled
    }

    /// Read-only access to all active shadow orders.
    pub fn orders(&self) -> &[ShadowOrder] {
        &self.orders
    }

    /// Mutable access to order list (for updating cum_traded_at_level).
    pub fn orders_mut(&mut self) -> &mut Vec<ShadowOrder> {
        &mut self.orders
    }

    /// Whether there is at least one resting bid.
    pub fn has_bid(&self) -> bool {
        self.orders.iter().any(|o| o.side == Side::Buy)
    }

    /// Whether there is at least one resting ask.
    pub fn has_ask(&self) -> bool {
        self.orders.iter().any(|o| o.side == Side::Sell)
    }

    /// Price of the current resting bid, or None if no bids.
    pub fn bid_price(&self) -> Option<Price> {
        self.orders
            .iter()
            .filter(|o| o.side == Side::Buy)
            .map(|o| o.price)
            .max()
    }

    /// Price of the current resting ask, or None if no asks.
    pub fn ask_price(&self) -> Option<Price> {
        self.orders
            .iter()
            .filter(|o| o.side == Side::Sell)
            .map(|o| o.price)
            .min()
    }

    /// Remove orders by their IDs (used after fills).
    pub fn remove_by_ids(&mut self, ids: &[String]) {
        self.orders.retain(|o| !ids.contains(&o.id));
    }
}

impl Default for ShadowOrderBook {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_place_and_read_orders() {
        let mut book = ShadowOrderBook::new();
        book.place_order(
            "paper_0".into(),
            Side::Buy,
            Price::from_ticks(1000),
            Quantity::from_raw(10),
            50,   // queue_ahead
            1000, // now_ms
            100,  // latency_ms
        );
        assert_eq!(book.orders().len(), 1);
        assert_eq!(book.orders()[0].eligible_at, 1100);
        assert_eq!(book.orders()[0].queue_ahead_lots, 50);
    }

    #[test]
    fn test_cancel_order() {
        let mut book = ShadowOrderBook::new();
        book.place_order(
            "p0".into(),
            Side::Buy,
            Price::from_ticks(100),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );
        book.place_order(
            "p1".into(),
            Side::Sell,
            Price::from_ticks(110),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );

        let cancelled = book.cancel_order("p0");
        assert!(cancelled.is_some());
        assert_eq!(cancelled.unwrap().id, "p0");
        assert_eq!(book.orders().len(), 1);

        assert!(book.cancel_order("nonexistent").is_none());
    }

    #[test]
    fn test_cancel_all() {
        let mut book = ShadowOrderBook::new();
        book.place_order(
            "p0".into(),
            Side::Buy,
            Price::from_ticks(100),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );
        book.place_order(
            "p1".into(),
            Side::Sell,
            Price::from_ticks(110),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );

        let cancelled = book.cancel_all();
        assert_eq!(cancelled.len(), 2);
        assert!(book.orders().is_empty());
    }

    #[test]
    fn test_cancel_side() {
        let mut book = ShadowOrderBook::new();
        book.place_order(
            "b0".into(),
            Side::Buy,
            Price::from_ticks(100),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );
        book.place_order(
            "b1".into(),
            Side::Buy,
            Price::from_ticks(99),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );
        book.place_order(
            "s0".into(),
            Side::Sell,
            Price::from_ticks(110),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );

        let cancelled = book.cancel_side(Side::Buy);
        assert_eq!(cancelled.len(), 2);
        assert_eq!(book.orders().len(), 1);
        assert_eq!(book.orders()[0].side, Side::Sell);
    }

    #[test]
    fn test_has_bid_ask() {
        let mut book = ShadowOrderBook::new();
        assert!(!book.has_bid());
        assert!(!book.has_ask());

        book.place_order(
            "b0".into(),
            Side::Buy,
            Price::from_ticks(100),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );
        assert!(book.has_bid());
        assert!(!book.has_ask());

        book.place_order(
            "s0".into(),
            Side::Sell,
            Price::from_ticks(110),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );
        assert!(book.has_bid());
        assert!(book.has_ask());
    }

    #[test]
    fn test_bid_ask_prices() {
        let mut book = ShadowOrderBook::new();
        assert!(book.bid_price().is_none());
        assert!(book.ask_price().is_none());

        book.place_order(
            "b0".into(),
            Side::Buy,
            Price::from_ticks(100),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );
        book.place_order(
            "b1".into(),
            Side::Buy,
            Price::from_ticks(99),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );
        book.place_order(
            "s0".into(),
            Side::Sell,
            Price::from_ticks(110),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );
        book.place_order(
            "s1".into(),
            Side::Sell,
            Price::from_ticks(111),
            Quantity::from_raw(1),
            0,
            0,
            0,
        );

        assert_eq!(book.bid_price().unwrap(), Price::from_ticks(100));
        assert_eq!(book.ask_price().unwrap(), Price::from_ticks(110));
    }
}
