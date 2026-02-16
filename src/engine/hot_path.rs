//! Hot-path data types and strategy thread entry point.
//!
//! Defines the SPSC ring buffer event types that flow between the I/O thread
//! (tokio runtime) and the dedicated strategy `std::thread`. All types are
//! `Copy` to enable zero-allocation transfer through the rtrb ring buffer.
//!
//! Data flow:
//! - Feed (I/O) -> SPSC -> strategy_hot_loop: `HotPathEvent` (BookUpdate, TickerUpdate, Shutdown)
//! - Execution consumer -> feedback SPSC -> strategy_hot_loop: `HotPathEvent` (FillUpdate, WalletUpdate)
//! - strategy_hot_loop -> SPSC -> execution consumer: `QuoteCommand`

/// Compact event struct carrying pre-extracted data from the I/O thread.
///
/// Uses a flat layout where all fields are always present; `event_type` determines
/// which fields are meaningful. This avoids enum overhead and keeps the struct `Copy`.
/// The struct is sized to fit within 4 cache lines (256 bytes max).
#[derive(Clone, Copy, Debug)]
pub struct HotPathEvent {
    pub event_type: HotPathEventType,
    /// Nanoseconds since process-start epoch (for latency tracking).
    pub timestamp_ns: u64,

    // === Book data (meaningful when event_type == BookUpdate) ===
    pub mid_ticks: i64,
    pub bid_price_ticks: i64,
    pub bid_qty: u64,
    pub ask_price_ticks: i64,
    pub ask_qty: u64,
    pub spread_ticks: i64,
    pub microprice: f64,
    pub imbalance_5: f64,
    pub imbalance_10: f64,
    pub book_initialized: bool,

    // === Trade volume (meaningful when event_type == BookUpdate) ===
    /// Cumulative trade volume delta since the last BookUpdate event.
    /// I/O thread tracks running total from TradeBuffer and computes delta per push.
    /// Paper fill simulation uses this as a proxy for fill probability.
    pub trade_volume_since_last: u64,

    // === Ticker data (meaningful when event_type == TickerUpdate) ===
    pub funding_rate: f64,      // f64::NAN if not available
    pub next_funding_time: u64, // 0 if not available

    // === Wallet data (meaningful when event_type == WalletUpdate) ===
    pub im_rate: f64, // account IM rate (0.0 when not a WalletUpdate)
    pub mm_rate: f64, // account MM rate (0.0 when not a WalletUpdate)

    // === Fill data (meaningful when event_type == FillUpdate) ===
    pub fill_side: u8,      // 0 = Buy, 1 = Sell (only when FillUpdate)
    pub fill_qty_lots: u64, // filled quantity in lots (only when FillUpdate)
}

/// Event type discriminant for HotPathEvent.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u8)]
pub enum HotPathEventType {
    BookUpdate = 0,
    TickerUpdate = 1,
    WalletUpdate = 2,
    FillUpdate = 3,
    Shutdown = 255,
}

impl Default for HotPathEvent {
    fn default() -> Self {
        Self {
            event_type: HotPathEventType::BookUpdate,
            timestamp_ns: 0,
            mid_ticks: 0,
            bid_price_ticks: 0,
            bid_qty: 0,
            ask_price_ticks: 0,
            ask_qty: 0,
            spread_ticks: 0,
            microprice: 0.0,
            imbalance_5: 0.0,
            imbalance_10: 0.0,
            book_initialized: false,
            trade_volume_since_last: 0,
            funding_rate: f64::NAN,
            next_funding_time: 0,
            im_rate: 0.0,
            mm_rate: 0.0,
            fill_side: 0,
            fill_qty_lots: 0,
        }
    }
}

/// Command from strategy thread back to I/O/execution thread.
#[derive(Clone, Copy, Debug)]
pub struct QuoteCommand {
    pub command_type: QuoteCommandType,
    pub bid_price_ticks: i64, // 0 = no bid
    pub bid_qty_lots: u64,
    pub ask_price_ticks: i64, // 0 = no ask
    pub ask_qty_lots: u64,
    pub timestamp_ns: u64, // for latency tracking
}

/// Command type discriminant for QuoteCommand.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u8)]
pub enum QuoteCommandType {
    UpdateQuotes = 0,
    CancelAll = 1,
}

impl Default for QuoteCommand {
    fn default() -> Self {
        Self {
            command_type: QuoteCommandType::CancelAll,
            bid_price_ticks: 0,
            bid_qty_lots: 0,
            ask_price_ticks: 0,
            ask_qty_lots: 0,
            timestamp_ns: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hot_path_event_is_copy() {
        let event = HotPathEvent {
            event_type: HotPathEventType::BookUpdate,
            mid_ticks: 100_000,
            bid_price_ticks: 99_995,
            ask_price_ticks: 100_005,
            ..Default::default()
        };
        let copy = event; // Copy, not move
        assert_eq!(copy.mid_ticks, 100_000);
        assert_eq!(event.mid_ticks, 100_000); // original still valid
    }

    #[test]
    fn test_quote_command_is_copy() {
        let cmd = QuoteCommand {
            command_type: QuoteCommandType::UpdateQuotes,
            bid_price_ticks: 99_995,
            bid_qty_lots: 10,
            ask_price_ticks: 100_005,
            ask_qty_lots: 10,
            timestamp_ns: 12345,
        };
        let copy = cmd; // Copy, not move
        assert_eq!(copy.bid_price_ticks, 99_995);
        assert_eq!(cmd.bid_price_ticks, 99_995); // original still valid
    }

    #[test]
    fn test_hot_path_event_default() {
        let event = HotPathEvent::default();
        assert_eq!(event.event_type, HotPathEventType::BookUpdate);
        assert_eq!(event.timestamp_ns, 0);
        assert_eq!(event.mid_ticks, 0);
        assert_eq!(event.bid_price_ticks, 0);
        assert_eq!(event.ask_price_ticks, 0);
        assert_eq!(event.bid_qty, 0);
        assert_eq!(event.ask_qty, 0);
        assert_eq!(event.spread_ticks, 0);
        assert_eq!(event.microprice, 0.0);
        assert_eq!(event.imbalance_5, 0.0);
        assert_eq!(event.imbalance_10, 0.0);
        assert!(!event.book_initialized);
        assert_eq!(event.trade_volume_since_last, 0);
        assert!(event.funding_rate.is_nan());
        assert_eq!(event.next_funding_time, 0);
        assert_eq!(event.im_rate, 0.0);
        assert_eq!(event.mm_rate, 0.0);
        assert_eq!(event.fill_side, 0);
        assert_eq!(event.fill_qty_lots, 0);
    }

    #[test]
    fn test_hot_path_event_size() {
        assert!(
            std::mem::size_of::<HotPathEvent>() <= 256,
            "HotPathEvent is {} bytes, exceeds 256-byte cache line budget",
            std::mem::size_of::<HotPathEvent>()
        );
    }

    #[test]
    fn test_shutdown_event_construction() {
        let event = HotPathEvent {
            event_type: HotPathEventType::Shutdown,
            ..Default::default()
        };
        assert_eq!(event.event_type, HotPathEventType::Shutdown);
    }

    #[test]
    fn test_all_event_types() {
        assert_eq!(HotPathEventType::BookUpdate as u8, 0);
        assert_eq!(HotPathEventType::TickerUpdate as u8, 1);
        assert_eq!(HotPathEventType::WalletUpdate as u8, 2);
        assert_eq!(HotPathEventType::FillUpdate as u8, 3);
        assert_eq!(HotPathEventType::Shutdown as u8, 255);
    }
}
