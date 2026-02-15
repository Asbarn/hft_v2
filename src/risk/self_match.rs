use crate::core::types::{Price, Side};

/// Check if an order would self-match against existing resting orders.
///
/// Self-match occurs when:
/// - A Buy order is priced at or above the best ask (would cross the spread)
/// - A Sell order is priced at or below the best bid (would cross the spread)
///
/// Returns `Ok(())` if the order is safe to submit, `Err(reason)` if self-match
/// would occur. This is a client-side heuristic; the exchange SMP (CancelBySmp)
/// is the server-side safety net.
pub fn check_self_match(
    side: Side,
    order_price: Price,
    best_bid: Option<Price>,
    best_ask: Option<Price>,
) -> Result<(), &'static str> {
    match side {
        Side::Buy => {
            if let Some(ask) = best_ask
                && order_price.as_ticks() >= ask.as_ticks()
            {
                return Err("Buy order price >= best ask (self-match risk)");
            }
        }
        Side::Sell => {
            if let Some(bid) = best_bid
                && order_price.as_ticks() <= bid.as_ticks()
            {
                return Err("Sell order price <= best bid (self-match risk)");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_buy_below_ask_is_safe() {
        let result = check_self_match(
            Side::Buy,
            Price::from_ticks(9900),
            Some(Price::from_ticks(9800)),
            Some(Price::from_ticks(10000)),
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_buy_at_ask_is_rejected() {
        let result = check_self_match(
            Side::Buy,
            Price::from_ticks(10000),
            Some(Price::from_ticks(9800)),
            Some(Price::from_ticks(10000)),
        );
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Buy order price >= best ask"));
    }

    #[test]
    fn test_buy_above_ask_is_rejected() {
        let result = check_self_match(
            Side::Buy,
            Price::from_ticks(10100),
            Some(Price::from_ticks(9800)),
            Some(Price::from_ticks(10000)),
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_sell_above_bid_is_safe() {
        let result = check_self_match(
            Side::Sell,
            Price::from_ticks(10100),
            Some(Price::from_ticks(10000)),
            Some(Price::from_ticks(10200)),
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_sell_at_bid_is_rejected() {
        let result = check_self_match(
            Side::Sell,
            Price::from_ticks(10000),
            Some(Price::from_ticks(10000)),
            Some(Price::from_ticks(10200)),
        );
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Sell order price <= best bid"));
    }

    #[test]
    fn test_sell_below_bid_is_rejected() {
        let result = check_self_match(
            Side::Sell,
            Price::from_ticks(9900),
            Some(Price::from_ticks(10000)),
            Some(Price::from_ticks(10200)),
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_buy_with_no_ask_is_safe() {
        // No ask means no resting sell order to match against
        let result = check_self_match(
            Side::Buy,
            Price::from_ticks(99999),
            Some(Price::from_ticks(9800)),
            None,
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_sell_with_no_bid_is_safe() {
        // No bid means no resting buy order to match against
        let result = check_self_match(
            Side::Sell,
            Price::from_ticks(1),
            None,
            Some(Price::from_ticks(10200)),
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_both_sides_no_book_is_safe() {
        let result = check_self_match(
            Side::Buy,
            Price::from_ticks(50000),
            None,
            None,
        );
        assert!(result.is_ok());

        let result = check_self_match(
            Side::Sell,
            Price::from_ticks(50000),
            None,
            None,
        );
        assert!(result.is_ok());
    }
}
