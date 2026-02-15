use crate::core::types::{Price, Quantity};

/// Size of each side's price level array.
/// With tick_size=0.10, 10,000 levels covers $1,000 of price range per side.
pub const BOOK_DEPTH: usize = 10_000;

/// Array-indexed L2 order book with O(1) price-to-index mapping.
///
/// Bids: index 0 = ref_price, index N = ref_price - N ticks (decreasing price).
/// Asks: index 0 = ref_price, index N = ref_price + N ticks (increasing price).
/// Quantity(0) means empty level (no separate active flag needed).
pub struct ArrayOrderBook {
    bids: [Quantity; BOOK_DEPTH],
    asks: [Quantity; BOOK_DEPTH],
    ref_price: Price,
    best_bid_offset: usize,
    best_ask_offset: usize,
    last_update_id: u64,
    last_seq: u64,
    last_update_ts: u64,
    is_initialized: bool,
    tick_size_recip: f64,
    lot_size_recip: f64,
    tick_size: f64,
    lot_size: f64,
}

impl ArrayOrderBook {
    /// Create a new empty order book.
    pub fn new(tick_size: f64, lot_size: f64) -> Self {
        todo!("implement new")
    }

    /// Apply a full snapshot, replacing all existing state.
    /// `bids` and `asks` are arrays of [price_string, qty_string].
    pub fn apply_snapshot(
        &mut self,
        bids: &[[String; 2]],
        asks: &[[String; 2]],
        update_id: u64,
        seq: u64,
        ts: u64,
    ) {
        todo!("implement apply_snapshot")
    }

    /// Apply an incremental delta update.
    /// `bids` and `asks` are arrays of [price_string, qty_string].
    /// A qty of "0" means remove the level.
    pub fn apply_delta(
        &mut self,
        bids: &[[String; 2]],
        asks: &[[String; 2]],
        update_id: u64,
        seq: u64,
        ts: u64,
    ) {
        todo!("implement apply_delta")
    }

    /// Get the best bid price, or None if no bids exist.
    pub fn best_bid(&self) -> Option<Price> {
        todo!("implement best_bid")
    }

    /// Get the best ask price, or None if no asks exist.
    pub fn best_ask(&self) -> Option<Price> {
        todo!("implement best_ask")
    }

    /// Get the quantity at the best bid level.
    pub fn best_bid_qty(&self) -> Quantity {
        todo!("implement best_bid_qty")
    }

    /// Get the quantity at the best ask level.
    pub fn best_ask_qty(&self) -> Quantity {
        todo!("implement best_ask_qty")
    }

    /// Get the quantity at a specific bid price level.
    pub fn qty_at_bid(&self, price: Price) -> Quantity {
        todo!("implement qty_at_bid")
    }

    /// Get the quantity at a specific ask price level.
    pub fn qty_at_ask(&self, price: Price) -> Quantity {
        todo!("implement qty_at_ask")
    }

    /// Whether the book has been initialized with at least one snapshot.
    pub fn is_initialized(&self) -> bool {
        todo!("implement is_initialized")
    }

    /// Last update ID (Bybit `u` field).
    pub fn last_update_id(&self) -> u64 {
        todo!("implement last_update_id")
    }

    /// Last sequence number (Bybit `seq` field).
    pub fn last_seq(&self) -> u64 {
        todo!("implement last_seq")
    }

    /// Last update timestamp.
    pub fn last_update_ts(&self) -> u64 {
        todo!("implement last_update_ts")
    }

    /// Clear the book, resetting to uninitialized state.
    pub fn clear(&mut self) {
        todo!("implement clear")
    }

    // -- Internal helpers --

    /// Convert a price to bid array index.
    /// bid_index = ref_price_ticks - price_ticks
    #[inline(always)]
    fn price_to_bid_idx(&self, price: Price) -> Option<usize> {
        todo!("implement price_to_bid_idx")
    }

    /// Convert a price to ask array index.
    /// ask_index = price_ticks - ref_price_ticks
    #[inline(always)]
    fn price_to_ask_idx(&self, price: Price) -> Option<usize> {
        todo!("implement price_to_ask_idx")
    }

    /// Convert a bid array index back to a price.
    #[inline(always)]
    fn bid_idx_to_price(&self, idx: usize) -> Price {
        todo!("implement bid_idx_to_price")
    }

    /// Convert an ask array index back to a price.
    #[inline(always)]
    fn ask_idx_to_price(&self, idx: usize) -> Price {
        todo!("implement ask_idx_to_price")
    }

    /// Scan forward from current best_bid_offset to find the next non-zero bid.
    fn scan_best_bid(&mut self) {
        todo!("implement scan_best_bid")
    }

    /// Scan forward from current best_ask_offset to find the next non-zero ask.
    fn scan_best_ask(&mut self) {
        todo!("implement scan_best_ask")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Helper: tick_size=0.10, lot_size=0.001
    const TICK_SIZE: f64 = 0.10;
    const LOT_SIZE: f64 = 0.001;
    const TICK_SIZE_RECIP: f64 = 10.0;
    const LOT_SIZE_RECIP: f64 = 1000.0;

    fn make_book() -> ArrayOrderBook {
        ArrayOrderBook::new(TICK_SIZE, LOT_SIZE)
    }

    /// Helper to create a snapshot level as [price_string, qty_string].
    fn level(price: &str, qty: &str) -> [String; 2] {
        [price.to_string(), qty.to_string()]
    }

    /// Build a synthetic 5-level snapshot for testing.
    /// Bids: 100.00, 99.90, 99.80, 99.70, 99.60
    /// Asks: 100.10, 100.20, 100.30, 100.40, 100.50
    fn five_level_snapshot() -> (Vec<[String; 2]>, Vec<[String; 2]>) {
        let bids = vec![
            level("100.00", "1.000"),
            level("99.90", "2.000"),
            level("99.80", "3.000"),
            level("99.70", "4.000"),
            level("99.60", "5.000"),
        ];
        let asks = vec![
            level("100.10", "1.500"),
            level("100.20", "2.500"),
            level("100.30", "3.500"),
            level("100.40", "4.500"),
            level("100.50", "5.500"),
        ];
        (bids, asks)
    }

    #[test]
    fn test_new_book_is_empty() {
        let book = make_book();
        assert!(!book.is_initialized());
        assert!(book.best_bid().is_none());
        assert!(book.best_ask().is_none());
    }

    #[test]
    fn test_apply_snapshot() {
        let mut book = make_book();
        let (bids, asks) = five_level_snapshot();
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);

        // Book should now be initialized
        assert!(book.is_initialized());

        // Best bid = 100.00 = 1000 ticks (100.00 / 0.10)
        let best_bid = book.best_bid().expect("should have best bid");
        assert_eq!(best_bid, Price::from_f64(100.00, TICK_SIZE));

        // Best ask = 100.10 = 1001 ticks
        let best_ask = book.best_ask().expect("should have best ask");
        assert_eq!(best_ask, Price::from_f64(100.10, TICK_SIZE));

        // Check quantities at each bid level
        assert_eq!(
            book.qty_at_bid(Price::from_f64(100.00, TICK_SIZE)),
            Quantity::from_f64(1.000, LOT_SIZE_RECIP)
        );
        assert_eq!(
            book.qty_at_bid(Price::from_f64(99.90, TICK_SIZE)),
            Quantity::from_f64(2.000, LOT_SIZE_RECIP)
        );
        assert_eq!(
            book.qty_at_bid(Price::from_f64(99.80, TICK_SIZE)),
            Quantity::from_f64(3.000, LOT_SIZE_RECIP)
        );
        assert_eq!(
            book.qty_at_bid(Price::from_f64(99.70, TICK_SIZE)),
            Quantity::from_f64(4.000, LOT_SIZE_RECIP)
        );
        assert_eq!(
            book.qty_at_bid(Price::from_f64(99.60, TICK_SIZE)),
            Quantity::from_f64(5.000, LOT_SIZE_RECIP)
        );

        // Check quantities at each ask level
        assert_eq!(
            book.qty_at_ask(Price::from_f64(100.10, TICK_SIZE)),
            Quantity::from_f64(1.500, LOT_SIZE_RECIP)
        );
        assert_eq!(
            book.qty_at_ask(Price::from_f64(100.20, TICK_SIZE)),
            Quantity::from_f64(2.500, LOT_SIZE_RECIP)
        );
        assert_eq!(
            book.qty_at_ask(Price::from_f64(100.30, TICK_SIZE)),
            Quantity::from_f64(3.500, LOT_SIZE_RECIP)
        );
        assert_eq!(
            book.qty_at_ask(Price::from_f64(100.40, TICK_SIZE)),
            Quantity::from_f64(4.500, LOT_SIZE_RECIP)
        );
        assert_eq!(
            book.qty_at_ask(Price::from_f64(100.50, TICK_SIZE)),
            Quantity::from_f64(5.500, LOT_SIZE_RECIP)
        );

        // Metadata
        assert_eq!(book.last_update_id(), 1);
        assert_eq!(book.last_seq(), 100);
        assert_eq!(book.last_update_ts(), 1000);
    }

    #[test]
    fn test_apply_delta_update_existing_level() {
        let mut book = make_book();
        let (bids, asks) = five_level_snapshot();
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);

        // Delta: update bid at 99.90 from qty 2.000 to qty 7.777
        let delta_bids = vec![level("99.90", "7.777")];
        let delta_asks: Vec<[String; 2]> = vec![];
        book.apply_delta(&delta_bids, &delta_asks, 2, 101, 1001);

        assert_eq!(
            book.qty_at_bid(Price::from_f64(99.90, TICK_SIZE)),
            Quantity::from_f64(7.777, LOT_SIZE_RECIP)
        );

        // Best bid should still be 100.00
        assert_eq!(
            book.best_bid().unwrap(),
            Price::from_f64(100.00, TICK_SIZE)
        );
    }

    #[test]
    fn test_apply_delta_add_new_level() {
        let mut book = make_book();
        let (bids, asks) = five_level_snapshot();
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);

        // Delta: add a new better bid at 100.10 (higher than previous best 100.00)
        // Note: in a real market this would cross the spread, but for testing purposes it's valid.
        // Actually, let's use a more realistic scenario: add a bid at 100.00 is already
        // best bid. But the test name says "add new better bid". The bid side goes UP
        // towards the ask side. We need the ref_price to support it.
        // With ref_price near 1000 ticks, bid at 100.00 is idx=0 from ref.
        // A bid at 100.10 would be idx=-1 which is out of range for the bid array.
        // But with ref_price = 1000 (i.e. 100.00), a bid at 100.10 would be
        // ref - price = 1000 - 1001 = -1, which is invalid for the bid array.
        //
        // So ref_price is set from the midpoint of best_bid and best_ask of the first snapshot.
        // best_bid=1000 ticks, best_ask=1001 ticks, mid=(1000+1001)/2=1000 ticks (truncated).
        // ref_price_ticks = 1000.
        //
        // A new better bid cannot exceed the ref_price on the bid side. But we could get a
        // bid right at ref_price (idx=0). Actually 100.00 is already at ref_price idx=0.
        //
        // Let me reconsider: if ref_price is set to the midpoint rounded down: 1000 ticks.
        // Bid at 100.00 = 1000 ticks -> bid_idx = 1000 - 1000 = 0. That's the best bid.
        //
        // For a "new better bid", we could have a snapshot without 100.00 initially,
        // then add 100.00 via delta. Let me restructure the test:

        // Actually, simpler: remove the best bid first, then add a new one at a higher price.
        // Or: start with a snapshot where best bid is 99.90, then add 100.00 via delta.

        // Let's use a different snapshot for this test: best bid starts at 99.90.
        let bids2 = vec![
            level("99.90", "2.000"),
            level("99.80", "3.000"),
            level("99.70", "4.000"),
        ];
        let asks2 = vec![
            level("100.10", "1.500"),
            level("100.20", "2.500"),
        ];
        let mut book2 = make_book();
        book2.apply_snapshot(&bids2, &asks2, 1, 100, 1000);
        assert_eq!(
            book2.best_bid().unwrap(),
            Price::from_f64(99.90, TICK_SIZE)
        );

        // Delta: add a new better bid at 100.00
        let delta_bids = vec![level("100.00", "5.000")];
        let delta_asks: Vec<[String; 2]> = vec![];
        book2.apply_delta(&delta_bids, &delta_asks, 2, 101, 1001);

        // Best bid should now be 100.00
        assert_eq!(
            book2.best_bid().unwrap(),
            Price::from_f64(100.00, TICK_SIZE)
        );
        assert_eq!(
            book2.best_bid_qty(),
            Quantity::from_f64(5.000, LOT_SIZE_RECIP)
        );
    }

    #[test]
    fn test_apply_delta_remove_level() {
        let mut book = make_book();
        let (bids, asks) = five_level_snapshot();
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);

        // Verify best bid is 100.00
        assert_eq!(
            book.best_bid().unwrap(),
            Price::from_f64(100.00, TICK_SIZE)
        );

        // Delta: remove the best bid by setting qty to "0"
        let delta_bids = vec![level("100.00", "0")];
        let delta_asks: Vec<[String; 2]> = vec![];
        book.apply_delta(&delta_bids, &delta_asks, 2, 101, 1001);

        // Best bid should now scan to next level: 99.90
        assert_eq!(
            book.best_bid().unwrap(),
            Price::from_f64(99.90, TICK_SIZE)
        );

        // The removed level should have zero quantity
        assert_eq!(
            book.qty_at_bid(Price::from_f64(100.00, TICK_SIZE)),
            Quantity::ZERO
        );
    }

    #[test]
    fn test_snapshot_overwrites_previous() {
        let mut book = make_book();
        let (bids, asks) = five_level_snapshot();
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);

        // Apply a second, different snapshot
        let bids2 = vec![
            level("200.00", "10.000"),
            level("199.90", "20.000"),
        ];
        let asks2 = vec![
            level("200.10", "15.000"),
            level("200.20", "25.000"),
        ];
        book.apply_snapshot(&bids2, &asks2, 2, 200, 2000);

        // Best bid/ask should reflect the NEW snapshot
        assert_eq!(
            book.best_bid().unwrap(),
            Price::from_f64(200.00, TICK_SIZE)
        );
        assert_eq!(
            book.best_ask().unwrap(),
            Price::from_f64(200.10, TICK_SIZE)
        );

        // Old levels should not exist (quantity = 0)
        assert_eq!(
            book.qty_at_bid(Price::from_f64(100.00, TICK_SIZE)),
            Quantity::ZERO
        );
        assert_eq!(
            book.qty_at_ask(Price::from_f64(100.10, TICK_SIZE)),
            Quantity::ZERO
        );

        // New levels should have correct quantities
        assert_eq!(
            book.qty_at_bid(Price::from_f64(200.00, TICK_SIZE)),
            Quantity::from_f64(10.000, LOT_SIZE_RECIP)
        );
    }

    #[test]
    fn test_server_restart_clears_book() {
        let mut book = make_book();
        let (bids, asks) = five_level_snapshot();
        book.apply_snapshot(&bids, &asks, 5, 500, 5000);

        // Server restart: u=1 snapshot replaces everything
        let bids2 = vec![
            level("100.50", "8.000"),
            level("100.40", "9.000"),
        ];
        let asks2 = vec![
            level("100.60", "7.000"),
            level("100.70", "6.000"),
        ];
        // u=1 indicates server restart
        book.apply_snapshot(&bids2, &asks2, 1, 600, 6000);

        assert!(book.is_initialized());
        assert_eq!(
            book.best_bid().unwrap(),
            Price::from_f64(100.50, TICK_SIZE)
        );
        assert_eq!(
            book.best_ask().unwrap(),
            Price::from_f64(100.60, TICK_SIZE)
        );

        // Old levels are gone
        assert_eq!(
            book.qty_at_bid(Price::from_f64(100.00, TICK_SIZE)),
            Quantity::ZERO
        );
        assert_eq!(
            book.qty_at_ask(Price::from_f64(100.10, TICK_SIZE)),
            Quantity::ZERO
        );

        // Metadata reflects the new snapshot
        assert_eq!(book.last_update_id(), 1);
        assert_eq!(book.last_seq(), 600);
    }
}
