use std::collections::HashMap;

use anyhow::{anyhow, Result};

use crate::core::tick::OrderIdGenerator;
use crate::core::types::{Price, Quantity, Side, Timestamp};
use crate::risk::rate_limiter::RateLimiter;
use crate::risk::self_match::check_self_match;

use super::order::{Order, OrderState, Urgency};
use super::rest_client::{
    AmendOrderRequest, BybitRestClient, CancelOrderRequest, PlaceOrderRequest,
};

/// Maximum number of completed orders to retain in memory.
const MAX_COMPLETED_ORDERS: usize = 10_000;

/// Execution engine managing order lifecycle, rate limiting, and self-match prevention.
///
/// Translates order intents into concrete exchange orders via the REST client.
/// Tracks active and completed orders. Coordinates with rate limiters and
/// self-match prevention before submitting to the exchange.
pub struct ExecutionEngine {
    rest_client: BybitRestClient,
    order_id_gen: OrderIdGenerator,
    active_orders: HashMap<String, Order>,
    completed_orders: Vec<Order>,
    create_limiter: RateLimiter,
    amend_limiter: RateLimiter,
    cancel_limiter: RateLimiter,
    symbol: String,
    tick_size: f64,
    lot_size: f64,
}

impl ExecutionEngine {
    /// Create a new execution engine.
    ///
    /// Rate limiters use the configured exchange limits with an 80% safety margin.
    pub fn new(
        rest_client: BybitRestClient,
        symbol: String,
        tick_size: f64,
        lot_size: f64,
        create_rate_limit: usize,
        amend_rate_limit: usize,
        cancel_rate_limit: usize,
    ) -> Self {
        Self {
            rest_client,
            order_id_gen: OrderIdGenerator::new(),
            active_orders: HashMap::new(),
            completed_orders: Vec::new(),
            create_limiter: RateLimiter::new(create_rate_limit),
            amend_limiter: RateLimiter::new(amend_rate_limit),
            cancel_limiter: RateLimiter::new(cancel_rate_limit),
            symbol,
            tick_size,
            lot_size,
        }
    }

    /// Submit a new order to the exchange.
    ///
    /// Performs self-match check (for limit orders), rate limiting, and then
    /// submits via the REST client. Returns the order_link_id on success.
    #[allow(clippy::too_many_arguments)]
    pub async fn submit_order(
        &mut self,
        side: Side,
        price: Option<Price>,
        qty: Quantity,
        urgency: Urgency,
        best_bid: Option<Price>,
        best_ask: Option<Price>,
        reduce_only: bool,
    ) -> Result<String> {
        // Self-match check for limit orders (not market orders)
        if let Some(p) = price
            && urgency != Urgency::Critical
        {
            check_self_match(side, p, best_bid, best_ask)
                .map_err(|e| anyhow!("Self-match prevention: {}", e))?;
        }

        // Rate limit check
        if !self.create_limiter.try_acquire() {
            return Err(anyhow!("Rate limited: order create"));
        }

        // Generate order ID
        let order_link_id = self.order_id_gen.next_id();

        // Create order in Created state
        let now = Timestamp::now();
        let order = Order {
            order_link_id: order_link_id.clone(),
            symbol: self.symbol.clone(),
            side,
            price,
            qty,
            urgency,
            state: OrderState::Created { created_at: now },
            reduce_only,
        };

        // Build REST request
        let price_str = price.map(|p| format_price(p, self.tick_size));
        let qty_str = format_qty(qty, self.lot_size);
        let side_str = match side {
            Side::Buy => "Buy".to_string(),
            Side::Sell => "Sell".to_string(),
        };

        let request = PlaceOrderRequest {
            category: "linear",
            symbol: self.symbol.clone(),
            side: side_str,
            order_type: urgency.order_type().to_string(),
            qty: qty_str,
            price: price_str,
            time_in_force: Some(urgency.time_in_force().to_string()),
            order_link_id: Some(order_link_id.clone()),
            reduce_only: if reduce_only { Some(true) } else { None },
            position_idx: 0,
        };

        // Transition to Sent
        let sent_at = Timestamp::now();
        let mut order = order;
        order.state = order
            .state
            .mark_sent(sent_at)
            .map_err(|e| anyhow!("State transition error: {}", e))?;

        // Submit to exchange
        match self.rest_client.place_order(&request).await {
            Ok(response) => {
                let acked_at = Timestamp::now();
                order.state = order
                    .state
                    .mark_acked(acked_at, response.order_id)
                    .map_err(|e| anyhow!("State transition error: {}", e))?;

                tracing::info!(
                    order_link_id = %order_link_id,
                    exchange_order_id = ?order.state.exchange_order_id(),
                    side = %side,
                    price = ?price,
                    qty = %qty,
                    "Order submitted and acknowledged"
                );

                self.active_orders
                    .insert(order_link_id.clone(), order);
                Ok(order_link_id)
            }
            Err(e) => {
                let rejected_at = Timestamp::now();
                order.state = order
                    .state
                    .mark_rejected(rejected_at, e.to_string())
                    .map_err(|e2| anyhow!("State transition error: {}", e2))?;

                tracing::warn!(
                    order_link_id = %order_link_id,
                    reason = %e,
                    "Order rejected"
                );

                self.push_completed(order);
                Err(anyhow!("Order rejected: {}", e))
            }
        }
    }

    /// Cancel an active order.
    pub async fn cancel_order(&mut self, order_link_id: &str) -> Result<()> {
        let order = self
            .active_orders
            .get(order_link_id)
            .ok_or_else(|| anyhow!("Order not found: {}", order_link_id))?;

        if !order.state.is_active() {
            return Err(anyhow!(
                "Order {} is not in active state",
                order_link_id
            ));
        }

        if !self.cancel_limiter.try_acquire() {
            return Err(anyhow!("Rate limited: order cancel"));
        }

        let request = CancelOrderRequest {
            category: "linear",
            symbol: self.symbol.clone(),
            order_id: order.state.exchange_order_id().map(|s| s.to_string()),
            order_link_id: Some(order_link_id.to_string()),
        };

        match self.rest_client.cancel_order(&request).await {
            Ok(_) => {
                let cancelled_at = Timestamp::now();
                let mut order = self.active_orders.remove(order_link_id).unwrap();
                order.state = order
                    .state
                    .mark_cancelled(cancelled_at)
                    .map_err(|e| anyhow!("State transition error: {}", e))?;

                tracing::info!(
                    order_link_id = %order_link_id,
                    "Order cancelled"
                );

                self.push_completed(order);
                Ok(())
            }
            Err(e) => {
                tracing::warn!(
                    order_link_id = %order_link_id,
                    reason = %e,
                    "Cancel request failed, order may still be active"
                );
                Err(anyhow!("Cancel failed: {}", e))
            }
        }
    }

    /// Amend an active order's price and/or quantity.
    pub async fn amend_order(
        &mut self,
        order_link_id: &str,
        new_price: Option<Price>,
        new_qty: Option<Quantity>,
    ) -> Result<()> {
        let order = self
            .active_orders
            .get(order_link_id)
            .ok_or_else(|| anyhow!("Order not found: {}", order_link_id))?;

        if !order.state.is_active() {
            return Err(anyhow!(
                "Order {} is not in active state",
                order_link_id
            ));
        }

        if !self.amend_limiter.try_acquire() {
            return Err(anyhow!("Rate limited: order amend"));
        }

        let price_str = new_price.map(|p| format_price(p, self.tick_size));
        let qty_str = new_qty.map(|q| format_qty(q, self.lot_size));

        let request = AmendOrderRequest {
            category: "linear",
            symbol: self.symbol.clone(),
            order_id: order.state.exchange_order_id().map(|s| s.to_string()),
            order_link_id: Some(order_link_id.to_string()),
            qty: qty_str,
            price: price_str,
        };

        match self.rest_client.amend_order(&request).await {
            Ok(_) => {
                // Update the order's price/qty in our tracking
                if let Some(order) = self.active_orders.get_mut(order_link_id) {
                    if let Some(p) = new_price {
                        order.price = Some(p);
                    }
                    if let Some(q) = new_qty {
                        order.qty = q;
                    }
                }

                tracing::info!(
                    order_link_id = %order_link_id,
                    new_price = ?new_price,
                    new_qty = ?new_qty,
                    "Order amended"
                );

                Ok(())
            }
            Err(e) => {
                tracing::warn!(
                    order_link_id = %order_link_id,
                    reason = %e,
                    "Amend request failed (consider cancel + re-create)"
                );
                Err(anyhow!("Amend failed: {}", e))
            }
        }
    }

    /// Number of currently active orders.
    pub fn active_order_count(&self) -> usize {
        self.active_orders.len()
    }

    /// Get a reference to an order by its order_link_id.
    pub fn get_order(&self, order_link_id: &str) -> Option<&Order> {
        self.active_orders
            .get(order_link_id)
            .or_else(|| {
                self.completed_orders
                    .iter()
                    .find(|o| o.order_link_id == order_link_id)
            })
    }

    /// Get all active orders.
    pub fn active_orders(&self) -> &HashMap<String, Order> {
        &self.active_orders
    }

    /// Number of completed orders in history.
    pub fn completed_order_count(&self) -> usize {
        self.completed_orders.len()
    }

    /// Push a completed order, pruning old entries if the buffer is full.
    fn push_completed(&mut self, order: Order) {
        if self.completed_orders.len() >= MAX_COMPLETED_ORDERS {
            // Drop the oldest half to amortize the cost of draining
            let drain_count = MAX_COMPLETED_ORDERS / 2;
            self.completed_orders.drain(..drain_count);
        }
        self.completed_orders.push(order);
    }
}

/// Format a Price to string for Bybit API (e.g., "69100.10").
fn format_price(price: Price, tick_size: f64) -> String {
    let f = price.to_f64(tick_size);
    // Determine decimal places from tick_size
    let decimals = decimal_places(tick_size);
    format!("{:.prec$}", f, prec = decimals)
}

/// Format a Quantity to string for Bybit API (e.g., "0.001").
fn format_qty(qty: Quantity, lot_size: f64) -> String {
    let f = qty.to_f64(lot_size);
    let decimals = decimal_places(lot_size);
    format!("{:.prec$}", f, prec = decimals)
}

/// Count decimal places in a floating-point step size.
fn decimal_places(step: f64) -> usize {
    let s = format!("{}", step);
    if let Some(pos) = s.find('.') {
        s.len() - pos - 1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_price_btcusdt() {
        // tick_size = 0.01, Price(6910010) = 69100.10
        let p = Price::from_ticks(6910010);
        assert_eq!(format_price(p, 0.01), "69100.10");
    }

    #[test]
    fn test_format_price_integer_tick() {
        // tick_size = 0.1, Price(691001) = 69100.1
        let p = Price::from_ticks(691001);
        assert_eq!(format_price(p, 0.1), "69100.1");
    }

    #[test]
    fn test_format_qty_btcusdt() {
        // lot_size = 0.001, Quantity(1) = 0.001
        let q = Quantity::from_raw(1);
        assert_eq!(format_qty(q, 0.001), "0.001");
    }

    #[test]
    fn test_format_qty_larger() {
        // lot_size = 0.001, Quantity(1234) = 1.234
        let q = Quantity::from_raw(1234);
        assert_eq!(format_qty(q, 0.001), "1.234");
    }

    #[test]
    fn test_decimal_places() {
        assert_eq!(decimal_places(0.01), 2);
        assert_eq!(decimal_places(0.001), 3);
        assert_eq!(decimal_places(0.1), 1);
        assert_eq!(decimal_places(1.0), 0);
    }

    #[test]
    fn test_engine_initial_state() {
        let client = BybitRestClient::new(
            "https://api-demo.bybit.com".to_string(),
            "key".to_string(),
            "secret".to_string(),
            5000,
        );
        let engine = ExecutionEngine::new(
            client,
            "BTCUSDT".to_string(),
            0.01,
            0.001,
            10,
            10,
            20,
        );
        assert_eq!(engine.active_order_count(), 0);
        assert_eq!(engine.completed_order_count(), 0);
        assert!(engine.get_order("nonexistent").is_none());
    }
}
