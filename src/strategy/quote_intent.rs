use crate::core::types::{Price, Quantity};

/// A strategy's desired quotes: optional bid and ask with quantities.
///
/// Either side can be `None` to suppress quoting on that side (e.g., when
/// at a hard position limit). Both sides `None` means cancel all quotes.
#[derive(Debug, Clone)]
pub struct QuoteIntent {
    /// Desired bid price, or None to suppress the bid.
    pub bid_price: Option<Price>,
    /// Desired bid quantity in lots.
    pub bid_qty: Quantity,
    /// Desired ask price, or None to suppress the ask.
    pub ask_price: Option<Price>,
    /// Desired ask quantity in lots.
    pub ask_qty: Quantity,
}

impl QuoteIntent {
    /// Cancel-all convenience constructor: both sides suppressed, zero quantities.
    /// Used for kill switch scenarios where all quotes must be withdrawn.
    pub fn cancel_all() -> Self {
        QuoteIntent {
            bid_price: None,
            bid_qty: Quantity::ZERO,
            ask_price: None,
            ask_qty: Quantity::ZERO,
        }
    }
}
