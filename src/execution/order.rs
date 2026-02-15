use crate::core::types::{Price, Quantity, Side, Timestamp};

/// Urgency level for order placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    /// Join BBO (PostOnly)
    Passive,
    /// At BBO (GTC Limit)
    Normal,
    /// Cross 1-2 ticks (IOC)
    Aggressive,
    /// Market order (IOC)
    Critical,
}

impl Urgency {
    /// Returns the Bybit `timeInForce` value for this urgency level.
    pub fn time_in_force(&self) -> &'static str {
        match self {
            Urgency::Passive => "PostOnly",
            Urgency::Normal => "GTC",
            Urgency::Aggressive => "IOC",
            Urgency::Critical => "IOC",
        }
    }

    /// Returns the Bybit `orderType` value for this urgency level.
    pub fn order_type(&self) -> &'static str {
        match self {
            Urgency::Critical => "Market",
            _ => "Limit",
        }
    }
}

/// Order lifecycle state machine.
///
/// Transitions enforced by methods that consume the current state and produce
/// the next valid state or return an error for invalid transitions.
///
/// Valid transitions:
/// ```text
/// Created --> Sent --> Acked --> PartialFill --> Filled
///                           \-> Cancelled       \-> Cancelled
///                  \-> Rejected                   \-> Filled
/// Sent --> Cancelled
/// Sent --> Rejected
/// ```
#[derive(Debug, Clone)]
pub enum OrderState {
    Created {
        created_at: Timestamp,
    },
    Sent {
        created_at: Timestamp,
        sent_at: Timestamp,
    },
    Acked {
        created_at: Timestamp,
        sent_at: Timestamp,
        acked_at: Timestamp,
        exchange_order_id: String,
    },
    PartialFill {
        created_at: Timestamp,
        sent_at: Timestamp,
        acked_at: Timestamp,
        exchange_order_id: String,
        filled_qty: Quantity,
        avg_fill_price: Price,
    },
    Filled {
        filled_at: Timestamp,
        exchange_order_id: String,
        filled_qty: Quantity,
        avg_fill_price: Price,
    },
    Cancelled {
        cancelled_at: Timestamp,
        exchange_order_id: Option<String>,
        filled_qty: Quantity,
    },
    Rejected {
        rejected_at: Timestamp,
        reason: String,
    },
}

impl OrderState {
    /// Returns true if the order is in a terminal state (Filled, Cancelled, Rejected).
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Filled { .. } | Self::Cancelled { .. } | Self::Rejected { .. }
        )
    }

    /// Returns true if the order is active on the exchange (Acked or PartialFill).
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Acked { .. } | Self::PartialFill { .. })
    }

    /// Transition from Created to Sent.
    pub fn mark_sent(self, sent_at: Timestamp) -> Result<OrderState, &'static str> {
        match self {
            OrderState::Created { created_at } => Ok(OrderState::Sent {
                created_at,
                sent_at,
            }),
            _ => Err("mark_sent only valid from Created state"),
        }
    }

    /// Transition from Sent to Acked.
    pub fn mark_acked(
        self,
        acked_at: Timestamp,
        exchange_order_id: String,
    ) -> Result<OrderState, &'static str> {
        match self {
            OrderState::Sent {
                created_at,
                sent_at,
            } => Ok(OrderState::Acked {
                created_at,
                sent_at,
                acked_at,
                exchange_order_id,
            }),
            _ => Err("mark_acked only valid from Sent state"),
        }
    }

    /// Transition from Acked or PartialFill to PartialFill.
    pub fn mark_partial_fill(
        self,
        filled_qty: Quantity,
        avg_fill_price: Price,
    ) -> Result<OrderState, &'static str> {
        match self {
            OrderState::Acked {
                created_at,
                sent_at,
                acked_at,
                exchange_order_id,
            } => Ok(OrderState::PartialFill {
                created_at,
                sent_at,
                acked_at,
                exchange_order_id,
                filled_qty,
                avg_fill_price,
            }),
            OrderState::PartialFill {
                created_at,
                sent_at,
                acked_at,
                exchange_order_id,
                ..
            } => Ok(OrderState::PartialFill {
                created_at,
                sent_at,
                acked_at,
                exchange_order_id,
                filled_qty,
                avg_fill_price,
            }),
            _ => Err("mark_partial_fill only valid from Acked or PartialFill state"),
        }
    }

    /// Transition from Acked or PartialFill to Filled.
    pub fn mark_filled(
        self,
        filled_at: Timestamp,
        filled_qty: Quantity,
        avg_fill_price: Price,
    ) -> Result<OrderState, &'static str> {
        match self {
            OrderState::Acked {
                exchange_order_id, ..
            }
            | OrderState::PartialFill {
                exchange_order_id, ..
            } => Ok(OrderState::Filled {
                filled_at,
                exchange_order_id,
                filled_qty,
                avg_fill_price,
            }),
            _ => Err("mark_filled only valid from Acked or PartialFill state"),
        }
    }

    /// Transition from Sent, Acked, or PartialFill to Cancelled.
    pub fn mark_cancelled(self, cancelled_at: Timestamp) -> Result<OrderState, &'static str> {
        match self {
            OrderState::Sent { .. } => Ok(OrderState::Cancelled {
                cancelled_at,
                exchange_order_id: None,
                filled_qty: Quantity::ZERO,
            }),
            OrderState::Acked {
                exchange_order_id, ..
            } => Ok(OrderState::Cancelled {
                cancelled_at,
                exchange_order_id: Some(exchange_order_id),
                filled_qty: Quantity::ZERO,
            }),
            OrderState::PartialFill {
                exchange_order_id,
                filled_qty,
                ..
            } => Ok(OrderState::Cancelled {
                cancelled_at,
                exchange_order_id: Some(exchange_order_id),
                filled_qty,
            }),
            _ => Err("mark_cancelled only valid from Sent, Acked, or PartialFill state"),
        }
    }

    /// Transition from Sent to Rejected.
    pub fn mark_rejected(
        self,
        rejected_at: Timestamp,
        reason: String,
    ) -> Result<OrderState, &'static str> {
        match self {
            OrderState::Sent { .. } => Ok(OrderState::Rejected {
                rejected_at,
                reason,
            }),
            _ => Err("mark_rejected only valid from Sent state"),
        }
    }

    /// Returns the exchange order ID if available.
    pub fn exchange_order_id(&self) -> Option<&str> {
        match self {
            OrderState::Acked {
                exchange_order_id, ..
            }
            | OrderState::PartialFill {
                exchange_order_id, ..
            }
            | OrderState::Filled {
                exchange_order_id, ..
            } => Some(exchange_order_id),
            OrderState::Cancelled {
                exchange_order_id, ..
            } => exchange_order_id.as_deref(),
            _ => None,
        }
    }
}

/// An order managed by the execution engine.
pub struct Order {
    /// Our internal ID (from OrderIdGenerator), used as orderLinkId with Bybit.
    pub order_link_id: String,
    /// Trading symbol (e.g., "BTCUSDT").
    pub symbol: String,
    /// Buy or Sell.
    pub side: Side,
    /// Limit price in ticks. None for market orders.
    pub price: Option<Price>,
    /// Order quantity in lots.
    pub qty: Quantity,
    /// Urgency level determining order type and time-in-force.
    pub urgency: Urgency,
    /// Current lifecycle state.
    pub state: OrderState,
    /// If true, order can only reduce an existing position.
    pub reduce_only: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(ms: u64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn test_valid_transition_created_to_filled() {
        // Created -> Sent -> Acked -> Filled
        let state = OrderState::Created {
            created_at: ts(1000),
        };
        assert!(!state.is_terminal());
        assert!(!state.is_active());

        let state = state.mark_sent(ts(1001)).unwrap();
        assert!(matches!(state, OrderState::Sent { .. }));

        let state = state
            .mark_acked(ts(1002), "EX123".to_string())
            .unwrap();
        assert!(matches!(state, OrderState::Acked { .. }));
        assert!(state.is_active());

        let state = state
            .mark_filled(ts(1003), Quantity::from_raw(100), Price::from_ticks(50000))
            .unwrap();
        assert!(matches!(state, OrderState::Filled { .. }));
        assert!(state.is_terminal());
        assert!(!state.is_active());
    }

    #[test]
    fn test_valid_transition_through_partial_fill() {
        // Created -> Sent -> Acked -> PartialFill -> Filled
        let state = OrderState::Created {
            created_at: ts(1000),
        };
        let state = state.mark_sent(ts(1001)).unwrap();
        let state = state
            .mark_acked(ts(1002), "EX456".to_string())
            .unwrap();
        let state = state
            .mark_partial_fill(Quantity::from_raw(50), Price::from_ticks(49000))
            .unwrap();
        assert!(matches!(state, OrderState::PartialFill { .. }));
        assert!(state.is_active());

        // Update partial fill with more quantity
        let state = state
            .mark_partial_fill(Quantity::from_raw(80), Price::from_ticks(49100))
            .unwrap();
        assert!(matches!(state, OrderState::PartialFill { .. }));

        let state = state
            .mark_filled(ts(1005), Quantity::from_raw(100), Price::from_ticks(49050))
            .unwrap();
        assert!(state.is_terminal());
    }

    #[test]
    fn test_valid_transition_acked_to_cancelled() {
        let state = OrderState::Created {
            created_at: ts(1000),
        };
        let state = state.mark_sent(ts(1001)).unwrap();
        let state = state
            .mark_acked(ts(1002), "EX789".to_string())
            .unwrap();
        let state = state.mark_cancelled(ts(1003)).unwrap();
        assert!(matches!(state, OrderState::Cancelled { .. }));
        assert!(state.is_terminal());
    }

    #[test]
    fn test_valid_transition_partial_fill_to_cancelled() {
        let state = OrderState::Created {
            created_at: ts(1000),
        };
        let state = state.mark_sent(ts(1001)).unwrap();
        let state = state
            .mark_acked(ts(1002), "EX999".to_string())
            .unwrap();
        let state = state
            .mark_partial_fill(Quantity::from_raw(30), Price::from_ticks(48000))
            .unwrap();
        let state = state.mark_cancelled(ts(1004)).unwrap();
        assert!(state.is_terminal());
        if let OrderState::Cancelled { filled_qty, .. } = &state {
            assert_eq!(filled_qty.as_raw(), 30);
        } else {
            panic!("Expected Cancelled state");
        }
    }

    #[test]
    fn test_valid_transition_sent_to_rejected() {
        let state = OrderState::Created {
            created_at: ts(1000),
        };
        let state = state.mark_sent(ts(1001)).unwrap();
        let state = state
            .mark_rejected(ts(1002), "Insufficient margin".to_string())
            .unwrap();
        assert!(state.is_terminal());
        if let OrderState::Rejected { reason, .. } = &state {
            assert_eq!(reason, "Insufficient margin");
        } else {
            panic!("Expected Rejected state");
        }
    }

    #[test]
    fn test_valid_transition_sent_to_cancelled() {
        let state = OrderState::Created {
            created_at: ts(1000),
        };
        let state = state.mark_sent(ts(1001)).unwrap();
        let state = state.mark_cancelled(ts(1002)).unwrap();
        assert!(state.is_terminal());
        if let OrderState::Cancelled {
            exchange_order_id, ..
        } = &state
        {
            assert!(exchange_order_id.is_none());
        } else {
            panic!("Expected Cancelled state");
        }
    }

    #[test]
    fn test_invalid_transition_created_to_filled() {
        let state = OrderState::Created {
            created_at: ts(1000),
        };
        let result = state.mark_filled(ts(1001), Quantity::from_raw(100), Price::from_ticks(50000));
        assert!(result.is_err());
        assert_eq!(
            result.unwrap_err(),
            "mark_filled only valid from Acked or PartialFill state"
        );
    }

    #[test]
    fn test_invalid_transition_filled_to_cancelled() {
        let state = OrderState::Created {
            created_at: ts(1000),
        };
        let state = state.mark_sent(ts(1001)).unwrap();
        let state = state
            .mark_acked(ts(1002), "EX_TERM".to_string())
            .unwrap();
        let state = state
            .mark_filled(ts(1003), Quantity::from_raw(100), Price::from_ticks(50000))
            .unwrap();
        let result = state.mark_cancelled(ts(1004));
        assert!(result.is_err());
        assert_eq!(
            result.unwrap_err(),
            "mark_cancelled only valid from Sent, Acked, or PartialFill state"
        );
    }

    #[test]
    fn test_invalid_transition_created_to_acked() {
        let state = OrderState::Created {
            created_at: ts(1000),
        };
        let result = state.mark_acked(ts(1001), "EX_SKIP".to_string());
        assert!(result.is_err());
    }

    #[test]
    fn test_invalid_transition_rejected_to_sent() {
        let state = OrderState::Created {
            created_at: ts(1000),
        };
        let state = state.mark_sent(ts(1001)).unwrap();
        let state = state
            .mark_rejected(ts(1002), "bad".to_string())
            .unwrap();
        // Terminal state: cannot transition further
        let result = state.mark_sent(ts(1003));
        assert!(result.is_err());
    }

    #[test]
    fn test_exchange_order_id_available_in_acked() {
        let state = OrderState::Created {
            created_at: ts(1000),
        };
        assert!(state.exchange_order_id().is_none());

        let state = state.mark_sent(ts(1001)).unwrap();
        assert!(state.exchange_order_id().is_none());

        let state = state
            .mark_acked(ts(1002), "ORDER_123".to_string())
            .unwrap();
        assert_eq!(state.exchange_order_id(), Some("ORDER_123"));
    }

    #[test]
    fn test_urgency_order_type() {
        assert_eq!(Urgency::Passive.order_type(), "Limit");
        assert_eq!(Urgency::Normal.order_type(), "Limit");
        assert_eq!(Urgency::Aggressive.order_type(), "Limit");
        assert_eq!(Urgency::Critical.order_type(), "Market");
    }

    #[test]
    fn test_urgency_time_in_force() {
        assert_eq!(Urgency::Passive.time_in_force(), "PostOnly");
        assert_eq!(Urgency::Normal.time_in_force(), "GTC");
        assert_eq!(Urgency::Aggressive.time_in_force(), "IOC");
        assert_eq!(Urgency::Critical.time_in_force(), "IOC");
    }
}
