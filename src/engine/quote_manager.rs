use anyhow::Result;

use crate::core::types::{Price, Quantity, Side};
use crate::execution::engine::ExecutionEngine;
use crate::execution::order::Urgency;
use crate::strategy::QuoteIntent;

/// A resting order tracked by the QuoteManager.
#[derive(Debug, Clone)]
pub struct RestingOrder {
    /// Our client-assigned order ID.
    pub order_link_id: String,
    /// Current resting price.
    pub price: Price,
    /// Current resting quantity.
    pub qty: Quantity,
    /// Side of the order.
    pub side: Side,
}

/// Manages the translation from QuoteIntent to concrete order operations.
///
/// Tracks resting bid and ask orders, implements MM-08 tick-size tolerance
/// (avoids order churn when price hasn't changed meaningfully), and handles
/// amend-or-cancel-and-recreate fallback logic.
pub struct QuoteManager {
    /// Currently resting bid order, if any.
    resting_bid: Option<RestingOrder>,
    /// Currently resting ask order, if any.
    resting_ask: Option<RestingOrder>,
    /// Trading symbol.
    symbol: String,
    /// Tick size for this instrument (used for price formatting and notional calc).
    tick_size: f64,
    /// Lot size for this instrument (used for quantity formatting and notional calc).
    lot_size: f64,
    /// Minimum order notional in USD (e.g., 5.0 for Bybit). 0 = disabled.
    min_order_notional: f64,
}

impl QuoteManager {
    /// Create a new QuoteManager.
    pub fn new(symbol: String, tick_size: f64, lot_size: f64, min_order_notional: f64) -> Self {
        Self {
            resting_bid: None,
            resting_ask: None,
            symbol,
            tick_size,
            lot_size,
            min_order_notional,
        }
    }

    /// Reconcile the current resting orders with a new QuoteIntent.
    ///
    /// For each side (bid and ask):
    /// - If resting order exists AND intent has a price: amend if price changed by >= 1 tick,
    ///   otherwise skip (MM-08 avoids churn). On amend failure, cancel + create new.
    /// - If no resting order AND intent has a price: submit new order.
    /// - If resting order exists AND intent has None: cancel the resting order.
    /// - If no resting order AND intent has None: do nothing.
    pub async fn reconcile(
        &mut self,
        intent: &QuoteIntent,
        engine: &mut ExecutionEngine,
        best_bid: Option<Price>,
        best_ask: Option<Price>,
    ) -> Result<()> {
        // Reconcile bid side
        self.reconcile_side(
            Side::Buy,
            intent.bid_price,
            intent.bid_qty,
            engine,
            best_bid,
            best_ask,
        )
        .await?;

        // Reconcile ask side
        self.reconcile_side(
            Side::Sell,
            intent.ask_price,
            intent.ask_qty,
            engine,
            best_bid,
            best_ask,
        )
        .await?;

        Ok(())
    }

    /// Reconcile a single side (bid or ask).
    async fn reconcile_side(
        &mut self,
        side: Side,
        intent_price: Option<Price>,
        intent_qty: Quantity,
        engine: &mut ExecutionEngine,
        best_bid: Option<Price>,
        best_ask: Option<Price>,
    ) -> Result<()> {
        let resting = match side {
            Side::Buy => &self.resting_bid,
            Side::Sell => &self.resting_ask,
        };

        match (resting.is_some(), intent_price) {
            // Case 1: Resting order exists AND intent has a price
            (true, Some(new_price)) => {
                let resting = resting.as_ref().unwrap();
                let price_diff = (new_price.as_ticks() - resting.price.as_ticks()).abs();

                if price_diff >= 1 {
                    // Price changed by >= 1 tick: amend
                    let order_link_id = resting.order_link_id.clone();
                    tracing::debug!(
                        side = %side,
                        old_price = resting.price.as_ticks(),
                        new_price = new_price.as_ticks(),
                        "Amending resting order"
                    );

                    match engine
                        .amend_order(&order_link_id, Some(new_price), None)
                        .await
                    {
                        Ok(()) => {
                            // Update resting order tracking
                            let resting_mut = match side {
                                Side::Buy => self.resting_bid.as_mut().unwrap(),
                                Side::Sell => self.resting_ask.as_mut().unwrap(),
                            };
                            resting_mut.price = new_price;
                        }
                        Err(e) => {
                            // Amend failed (order may already be filled/cancelled).
                            // Fallback: cancel old + create new.
                            tracing::warn!(
                                order_link_id = %order_link_id,
                                error = %e,
                                "Amend failed, falling back to cancel + create"
                            );

                            // Attempt cancel (may also fail if already gone)
                            let _ = engine.cancel_order(&order_link_id).await;

                            // Clear resting state
                            match side {
                                Side::Buy => self.resting_bid = None,
                                Side::Sell => self.resting_ask = None,
                            }

                            // Create new order
                            self.submit_new_order(
                                side,
                                new_price,
                                intent_qty,
                                engine,
                                best_bid,
                                best_ask,
                            )
                            .await?;
                        }
                    }
                }
                // else: price unchanged, do nothing (MM-08 avoid churn)
            }

            // Case 2: No resting order AND intent has a price -> submit new
            (false, Some(new_price)) => {
                self.submit_new_order(
                    side,
                    new_price,
                    intent_qty,
                    engine,
                    best_bid,
                    best_ask,
                )
                .await?;
            }

            // Case 3: Resting order exists AND intent has None -> cancel
            (true, None) => {
                let order_link_id = match side {
                    Side::Buy => self.resting_bid.as_ref().unwrap().order_link_id.clone(),
                    Side::Sell => self.resting_ask.as_ref().unwrap().order_link_id.clone(),
                };

                tracing::debug!(
                    side = %side,
                    order_link_id = %order_link_id,
                    "Cancelling resting order (side suppressed by intent)"
                );

                match engine.cancel_order(&order_link_id).await {
                    Ok(()) => {}
                    Err(e) => {
                        tracing::warn!(
                            order_link_id = %order_link_id,
                            error = %e,
                            "Cancel resting order failed (may already be gone)"
                        );
                    }
                }

                match side {
                    Side::Buy => self.resting_bid = None,
                    Side::Sell => self.resting_ask = None,
                }
            }

            // Case 4: No resting order AND intent has None -> nothing to do
            (false, None) => {}
        }

        Ok(())
    }

    /// Submit a new order and track it as resting.
    ///
    /// Enforces minimum order notional: if the order value would be below the
    /// exchange minimum (e.g., 5 USDT on Bybit), qty is bumped up automatically.
    async fn submit_new_order(
        &mut self,
        side: Side,
        price: Price,
        qty: Quantity,
        engine: &mut ExecutionEngine,
        best_bid: Option<Price>,
        best_ask: Option<Price>,
    ) -> Result<()> {
        // Enforce minimum order notional
        let qty = if self.min_order_notional > 0.0 {
            let price_f64 = price.to_f64(self.tick_size);
            let notional = qty.to_f64(self.lot_size) * price_f64;
            if notional < self.min_order_notional && price_f64 > 0.0 {
                let min_lots = (self.min_order_notional / (price_f64 * self.lot_size)).ceil() as u64;
                let bumped = Quantity::from_raw(min_lots);
                tracing::debug!(
                    side = %side,
                    original_lots = qty.as_raw(),
                    bumped_lots = min_lots,
                    notional = notional,
                    min_notional = self.min_order_notional,
                    "Bumped order qty to meet minimum notional"
                );
                bumped
            } else {
                qty
            }
        } else {
            qty
        };

        match engine
            .submit_order(side, Some(price), qty, Urgency::Passive, best_bid, best_ask, false)
            .await
        {
            Ok(order_link_id) => {
                let resting = RestingOrder {
                    order_link_id,
                    price,
                    qty,
                    side,
                };

                match side {
                    Side::Buy => self.resting_bid = Some(resting),
                    Side::Sell => self.resting_ask = Some(resting),
                }
            }
            Err(e) => {
                // Log but don't crash -- rate limit rejections are transient
                tracing::warn!(
                    side = %side,
                    price = price.as_ticks(),
                    error = %e,
                    "Failed to submit new order"
                );
            }
        }
        Ok(())
    }

    /// Cancel both resting bid and ask orders (non-emergency cleanup).
    ///
    /// For emergency shutdown, use `rest_client.cancel_all_orders()` directly
    /// which is atomic and handles up to 500 orders in one API call.
    pub async fn cancel_all_resting(
        &mut self,
        engine: &mut ExecutionEngine,
    ) -> Result<()> {
        if let Some(bid) = self.resting_bid.take()
            && let Err(e) = engine.cancel_order(&bid.order_link_id).await {
                tracing::warn!(
                    order_link_id = %bid.order_link_id,
                    error = %e,
                    "Failed to cancel resting bid"
                );
            }

        if let Some(ask) = self.resting_ask.take()
            && let Err(e) = engine.cancel_order(&ask.order_link_id).await {
                tracing::warn!(
                    order_link_id = %ask.order_link_id,
                    error = %e,
                    "Failed to cancel resting ask"
                );
            }

        Ok(())
    }

    /// Handle an order status update from the private WebSocket.
    ///
    /// When an order is Filled or Cancelled, clear the corresponding resting order
    /// to prevent the QuoteManager from trying to amend orders that no longer exist.
    pub fn on_order_update(&mut self, order_link_id: &str, new_status: &str) {
        let is_terminal = matches!(
            new_status,
            "Filled" | "Cancelled" | "Rejected" | "Deactivated"
        );

        if !is_terminal {
            return;
        }

        if let Some(bid) = &self.resting_bid
            && bid.order_link_id == order_link_id {
                tracing::debug!(
                    order_link_id = %order_link_id,
                    status = new_status,
                    "Clearing resting bid"
                );
                self.resting_bid = None;
                return;
            }

        if let Some(ask) = &self.resting_ask
            && ask.order_link_id == order_link_id {
                tracing::debug!(
                    order_link_id = %order_link_id,
                    status = new_status,
                    "Clearing resting ask"
                );
                self.resting_ask = None;
            }
    }

    /// Get the current resting bid price, if any.
    pub fn resting_bid_price(&self) -> Option<Price> {
        self.resting_bid.as_ref().map(|o| o.price)
    }

    /// Get the current resting ask price, if any.
    pub fn resting_ask_price(&self) -> Option<Price> {
        self.resting_ask.as_ref().map(|o| o.price)
    }

    /// Get the symbol this manager is trading.
    pub fn symbol(&self) -> &str {
        &self.symbol
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_quote_manager() {
        let qm = QuoteManager::new("BTCUSDT".to_string(), 0.10, 0.001, 0.0);
        assert!(qm.resting_bid_price().is_none());
        assert!(qm.resting_ask_price().is_none());
        assert_eq!(qm.symbol(), "BTCUSDT");
    }

    #[test]
    fn test_on_order_update_clears_bid() {
        let mut qm = QuoteManager::new("BTCUSDT".to_string(), 0.10, 0.001, 0.0);

        // Manually set a resting bid
        qm.resting_bid = Some(RestingOrder {
            order_link_id: "test_bid_1".to_string(),
            price: Price::from_ticks(690000),
            qty: Quantity::from_raw(1),
            side: Side::Buy,
        });

        assert!(qm.resting_bid_price().is_some());

        // Simulate fill
        qm.on_order_update("test_bid_1", "Filled");
        assert!(qm.resting_bid_price().is_none());
    }

    #[test]
    fn test_on_order_update_clears_ask() {
        let mut qm = QuoteManager::new("BTCUSDT".to_string(), 0.10, 0.001, 0.0);

        qm.resting_ask = Some(RestingOrder {
            order_link_id: "test_ask_1".to_string(),
            price: Price::from_ticks(690010),
            qty: Quantity::from_raw(1),
            side: Side::Sell,
        });

        assert!(qm.resting_ask_price().is_some());

        qm.on_order_update("test_ask_1", "Cancelled");
        assert!(qm.resting_ask_price().is_none());
    }

    #[test]
    fn test_on_order_update_non_terminal_does_nothing() {
        let mut qm = QuoteManager::new("BTCUSDT".to_string(), 0.10, 0.001, 0.0);

        qm.resting_bid = Some(RestingOrder {
            order_link_id: "test_bid_2".to_string(),
            price: Price::from_ticks(690000),
            qty: Quantity::from_raw(1),
            side: Side::Buy,
        });

        // "New" status should not clear the resting order
        qm.on_order_update("test_bid_2", "New");
        assert!(qm.resting_bid_price().is_some());

        // "PartiallyFilled" should not clear either
        qm.on_order_update("test_bid_2", "PartiallyFilled");
        assert!(qm.resting_bid_price().is_some());
    }

    #[test]
    fn test_on_order_update_wrong_id_does_nothing() {
        let mut qm = QuoteManager::new("BTCUSDT".to_string(), 0.10, 0.001, 0.0);

        qm.resting_bid = Some(RestingOrder {
            order_link_id: "test_bid_3".to_string(),
            price: Price::from_ticks(690000),
            qty: Quantity::from_raw(1),
            side: Side::Buy,
        });

        // Different order_link_id
        qm.on_order_update("some_other_id", "Filled");
        assert!(qm.resting_bid_price().is_some());
    }

    #[test]
    fn test_on_order_update_rejected_clears() {
        let mut qm = QuoteManager::new("BTCUSDT".to_string(), 0.10, 0.001, 0.0);

        qm.resting_ask = Some(RestingOrder {
            order_link_id: "test_ask_rej".to_string(),
            price: Price::from_ticks(690010),
            qty: Quantity::from_raw(1),
            side: Side::Sell,
        });

        qm.on_order_update("test_ask_rej", "Rejected");
        assert!(qm.resting_ask_price().is_none());
    }
}
