use crate::core::types::{Price, Quantity};

/// Size of each side's price level array.
/// With tick_size=0.10, 10,000 levels covers $1,000 of price range per side.
pub const BOOK_DEPTH: usize = 10_000;

/// Sentinel value indicating no best bid or ask exists.
const NO_BEST: usize = BOOK_DEPTH;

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
        Self {
            bids: [Quantity::ZERO; BOOK_DEPTH],
            asks: [Quantity::ZERO; BOOK_DEPTH],
            ref_price: Price::ZERO,
            best_bid_offset: NO_BEST,
            best_ask_offset: NO_BEST,
            last_update_id: 0,
            last_seq: 0,
            last_update_ts: 0,
            is_initialized: false,
            tick_size_recip: 1.0 / tick_size,
            lot_size_recip: 1.0 / lot_size,
            tick_size,
            lot_size,
        }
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
        // Zero both arrays
        self.bids.fill(Quantity::ZERO);
        self.asks.fill(Quantity::ZERO);

        // Reset BBO sentinels
        self.best_bid_offset = NO_BEST;
        self.best_ask_offset = NO_BEST;

        // Compute ref_price from the midpoint of best bid and best ask
        // Best bid = first element of bids (highest), best ask = first element of asks (lowest)
        if !bids.is_empty() && !asks.is_empty() {
            let best_bid_ticks = self.parse_price(&bids[0][0]).as_ticks();
            let best_ask_ticks = self.parse_price(&asks[0][0]).as_ticks();
            // Use the best bid as ref_price (slightly below midpoint ensures bids
            // map to small non-negative offsets and asks map to small positive offsets)
            self.ref_price = Price::from_ticks((best_bid_ticks + best_ask_ticks) / 2);
        } else if !bids.is_empty() {
            self.ref_price = self.parse_price(&bids[0][0]);
        } else if !asks.is_empty() {
            self.ref_price = self.parse_price(&asks[0][0]);
        }

        // Populate bid levels
        for entry in bids {
            let price = self.parse_price(&entry[0]);
            let qty = self.parse_qty(&entry[1]);
            if let Some(idx) = self.price_to_bid_idx(price) {
                self.bids[idx] = qty;
                if qty.as_raw() > 0 && (self.best_bid_offset == NO_BEST || idx < self.best_bid_offset) {
                    self.best_bid_offset = idx;
                }
            }
        }

        // Populate ask levels
        for entry in asks {
            let price = self.parse_price(&entry[0]);
            let qty = self.parse_qty(&entry[1]);
            if let Some(idx) = self.price_to_ask_idx(price) {
                self.asks[idx] = qty;
                if qty.as_raw() > 0 && (self.best_ask_offset == NO_BEST || idx < self.best_ask_offset) {
                    self.best_ask_offset = idx;
                }
            }
        }

        self.last_update_id = update_id;
        self.last_seq = seq;
        self.last_update_ts = ts;
        self.is_initialized = true;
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
        // Process bid updates
        for entry in bids {
            let price = self.parse_price(&entry[0]);
            let qty = self.parse_qty(&entry[1]);
            if let Some(idx) = self.price_to_bid_idx(price) {
                self.bids[idx] = qty;
                if qty.as_raw() > 0 {
                    // New or updated bid -- check if it's a better price
                    if self.best_bid_offset == NO_BEST || idx < self.best_bid_offset {
                        self.best_bid_offset = idx;
                    }
                } else if idx == self.best_bid_offset {
                    // Cleared the best bid -- scan to find new best
                    self.scan_best_bid();
                }
            }
        }

        // Process ask updates
        for entry in asks {
            let price = self.parse_price(&entry[0]);
            let qty = self.parse_qty(&entry[1]);
            if let Some(idx) = self.price_to_ask_idx(price) {
                self.asks[idx] = qty;
                if qty.as_raw() > 0 {
                    // New or updated ask -- check if it's a better price
                    if self.best_ask_offset == NO_BEST || idx < self.best_ask_offset {
                        self.best_ask_offset = idx;
                    }
                } else if idx == self.best_ask_offset {
                    // Cleared the best ask -- scan to find new best
                    self.scan_best_ask();
                }
            }
        }

        self.last_update_id = update_id;
        self.last_seq = seq;
        self.last_update_ts = ts;
    }

    /// Get the best bid price, or None if no bids exist.
    #[inline]
    pub fn best_bid(&self) -> Option<Price> {
        if self.best_bid_offset < NO_BEST {
            Some(self.bid_idx_to_price(self.best_bid_offset))
        } else {
            None
        }
    }

    /// Get the best ask price, or None if no asks exist.
    #[inline]
    pub fn best_ask(&self) -> Option<Price> {
        if self.best_ask_offset < NO_BEST {
            Some(self.ask_idx_to_price(self.best_ask_offset))
        } else {
            None
        }
    }

    /// Get the quantity at the best bid level.
    #[inline]
    pub fn best_bid_qty(&self) -> Quantity {
        if self.best_bid_offset < NO_BEST {
            self.bids[self.best_bid_offset]
        } else {
            Quantity::ZERO
        }
    }

    /// Get the quantity at the best ask level.
    #[inline]
    pub fn best_ask_qty(&self) -> Quantity {
        if self.best_ask_offset < NO_BEST {
            self.asks[self.best_ask_offset]
        } else {
            Quantity::ZERO
        }
    }

    /// Get the quantity at a specific bid price level.
    #[inline]
    pub fn qty_at_bid(&self, price: Price) -> Quantity {
        match self.price_to_bid_idx(price) {
            Some(idx) => self.bids[idx],
            None => Quantity::ZERO,
        }
    }

    /// Get the quantity at a specific ask price level.
    #[inline]
    pub fn qty_at_ask(&self, price: Price) -> Quantity {
        match self.price_to_ask_idx(price) {
            Some(idx) => self.asks[idx],
            None => Quantity::ZERO,
        }
    }

    /// Whether the book has been initialized with at least one snapshot.
    #[inline]
    pub fn is_initialized(&self) -> bool {
        self.is_initialized
    }

    /// Last update ID (Bybit `u` field).
    #[inline]
    pub fn last_update_id(&self) -> u64 {
        self.last_update_id
    }

    /// Last sequence number (Bybit `seq` field).
    #[inline]
    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    /// Last update timestamp.
    #[inline]
    pub fn last_update_ts(&self) -> u64 {
        self.last_update_ts
    }

    /// Configured tick size.
    #[inline]
    pub fn tick_size(&self) -> f64 {
        self.tick_size
    }

    /// Configured lot size.
    #[inline]
    pub fn lot_size(&self) -> f64 {
        self.lot_size
    }

    /// Return the top N bid levels as (Price, Quantity) pairs, sorted by price descending (best first).
    /// Scans from `best_bid_offset` forward, collecting up to `n` non-zero levels.
    /// Returns empty vec if no bids exist.
    pub fn top_n_bids(&self, n: usize) -> Vec<(Price, Quantity)> {
        if self.best_bid_offset >= NO_BEST {
            return Vec::new();
        }
        let mut result = Vec::with_capacity(n);
        for idx in self.best_bid_offset..BOOK_DEPTH {
            if self.bids[idx].as_raw() > 0 {
                result.push((self.bid_idx_to_price(idx), self.bids[idx]));
                if result.len() >= n {
                    break;
                }
            }
        }
        result
    }

    /// Return the top N ask levels as (Price, Quantity) pairs, sorted by price ascending (best first).
    /// Scans from `best_ask_offset` forward, collecting up to `n` non-zero levels.
    /// Returns empty vec if no asks exist.
    pub fn top_n_asks(&self, n: usize) -> Vec<(Price, Quantity)> {
        if self.best_ask_offset >= NO_BEST {
            return Vec::new();
        }
        let mut result = Vec::with_capacity(n);
        for idx in self.best_ask_offset..BOOK_DEPTH {
            if self.asks[idx].as_raw() > 0 {
                result.push((self.ask_idx_to_price(idx), self.asks[idx]));
                if result.len() >= n {
                    break;
                }
            }
        }
        result
    }

    /// Clear the book, resetting to uninitialized state.
    pub fn clear(&mut self) {
        self.bids.fill(Quantity::ZERO);
        self.asks.fill(Quantity::ZERO);
        self.ref_price = Price::ZERO;
        self.best_bid_offset = NO_BEST;
        self.best_ask_offset = NO_BEST;
        self.last_update_id = 0;
        self.last_seq = 0;
        self.last_update_ts = 0;
        self.is_initialized = false;
    }

    // -- Internal helpers --

    /// Parse a price string to Price using the configured tick_size_recip.
    #[inline]
    fn parse_price(&self, s: &str) -> Price {
        Price::from_str(s, self.tick_size_recip)
    }

    /// Parse a quantity string to Quantity using the configured lot_size_recip.
    #[inline]
    fn parse_qty(&self, s: &str) -> Quantity {
        let qty: f64 = s.parse().expect("invalid quantity string");
        Quantity::from_f64(qty, self.lot_size_recip)
    }

    /// Convert a price to bid array index.
    /// bid_index = ref_price_ticks - price_ticks
    /// Valid when offset is in [0, BOOK_DEPTH).
    #[inline(always)]
    fn price_to_bid_idx(&self, price: Price) -> Option<usize> {
        let offset = self.ref_price.as_ticks() - price.as_ticks();
        if offset >= 0 && (offset as usize) < BOOK_DEPTH {
            Some(offset as usize)
        } else {
            None
        }
    }

    /// Convert a price to ask array index.
    /// ask_index = price_ticks - ref_price_ticks
    /// Valid when offset is in [0, BOOK_DEPTH).
    #[inline(always)]
    fn price_to_ask_idx(&self, price: Price) -> Option<usize> {
        let offset = price.as_ticks() - self.ref_price.as_ticks();
        if offset >= 0 && (offset as usize) < BOOK_DEPTH {
            Some(offset as usize)
        } else {
            None
        }
    }

    /// Convert a bid array index back to a price.
    #[inline(always)]
    fn bid_idx_to_price(&self, idx: usize) -> Price {
        Price::from_ticks(self.ref_price.as_ticks() - idx as i64)
    }

    /// Convert an ask array index back to a price.
    #[inline(always)]
    fn ask_idx_to_price(&self, idx: usize) -> Price {
        Price::from_ticks(self.ref_price.as_ticks() + idx as i64)
    }

    /// Scan forward from current best_bid_offset to find the next non-zero bid.
    /// Starts scanning from best_bid_offset + 1 (the cleared level is at best_bid_offset).
    fn scan_best_bid(&mut self) {
        let start = self.best_bid_offset + 1;
        for idx in start..BOOK_DEPTH {
            if self.bids[idx].as_raw() > 0 {
                self.best_bid_offset = idx;
                return;
            }
        }
        // No bids found
        self.best_bid_offset = NO_BEST;
    }

    /// Scan forward from current best_ask_offset to find the next non-zero ask.
    fn scan_best_ask(&mut self) {
        let start = self.best_ask_offset + 1;
        for idx in start..BOOK_DEPTH {
            if self.asks[idx].as_raw() > 0 {
                self.best_ask_offset = idx;
                return;
            }
        }
        // No asks found
        self.best_ask_offset = NO_BEST;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Helper: tick_size=0.10, lot_size=0.001
    const TICK_SIZE: f64 = 0.10;
    const LOT_SIZE: f64 = 0.001;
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
        // Start with a snapshot where best bid is 99.90 (not 100.00)
        let bids = vec![
            level("99.90", "2.000"),
            level("99.80", "3.000"),
            level("99.70", "4.000"),
        ];
        let asks = vec![
            level("100.10", "1.500"),
            level("100.20", "2.500"),
        ];
        let mut book = make_book();
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);
        assert_eq!(
            book.best_bid().unwrap(),
            Price::from_f64(99.90, TICK_SIZE)
        );

        // Delta: add a new better bid at 100.00
        let delta_bids = vec![level("100.00", "5.000")];
        let delta_asks: Vec<[String; 2]> = vec![];
        book.apply_delta(&delta_bids, &delta_asks, 2, 101, 1001);

        // Best bid should now be 100.00
        assert_eq!(
            book.best_bid().unwrap(),
            Price::from_f64(100.00, TICK_SIZE)
        );
        assert_eq!(
            book.best_bid_qty(),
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

    #[test]
    fn test_top_n_bids_5_levels() {
        let mut book = make_book();
        let (bids, asks) = five_level_snapshot();
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);

        let top_bids = book.top_n_bids(5);
        assert_eq!(top_bids.len(), 5);
        // Prices should be in descending order (best first)
        assert_eq!(top_bids[0].0, Price::from_f64(100.00, TICK_SIZE));
        assert_eq!(top_bids[1].0, Price::from_f64(99.90, TICK_SIZE));
        assert_eq!(top_bids[2].0, Price::from_f64(99.80, TICK_SIZE));
        assert_eq!(top_bids[3].0, Price::from_f64(99.70, TICK_SIZE));
        assert_eq!(top_bids[4].0, Price::from_f64(99.60, TICK_SIZE));
        // Check quantities
        assert_eq!(top_bids[0].1, Quantity::from_f64(1.000, LOT_SIZE_RECIP));
        assert_eq!(top_bids[1].1, Quantity::from_f64(2.000, LOT_SIZE_RECIP));
        assert_eq!(top_bids[2].1, Quantity::from_f64(3.000, LOT_SIZE_RECIP));
        assert_eq!(top_bids[3].1, Quantity::from_f64(4.000, LOT_SIZE_RECIP));
        assert_eq!(top_bids[4].1, Quantity::from_f64(5.000, LOT_SIZE_RECIP));
    }

    #[test]
    fn test_top_n_asks_5_levels() {
        let mut book = make_book();
        let (bids, asks) = five_level_snapshot();
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);

        let top_asks = book.top_n_asks(5);
        assert_eq!(top_asks.len(), 5);
        // Prices should be in ascending order (best first)
        assert_eq!(top_asks[0].0, Price::from_f64(100.10, TICK_SIZE));
        assert_eq!(top_asks[1].0, Price::from_f64(100.20, TICK_SIZE));
        assert_eq!(top_asks[2].0, Price::from_f64(100.30, TICK_SIZE));
        assert_eq!(top_asks[3].0, Price::from_f64(100.40, TICK_SIZE));
        assert_eq!(top_asks[4].0, Price::from_f64(100.50, TICK_SIZE));
        // Check quantities
        assert_eq!(top_asks[0].1, Quantity::from_f64(1.500, LOT_SIZE_RECIP));
        assert_eq!(top_asks[1].1, Quantity::from_f64(2.500, LOT_SIZE_RECIP));
        assert_eq!(top_asks[2].1, Quantity::from_f64(3.500, LOT_SIZE_RECIP));
        assert_eq!(top_asks[3].1, Quantity::from_f64(4.500, LOT_SIZE_RECIP));
        assert_eq!(top_asks[4].1, Quantity::from_f64(5.500, LOT_SIZE_RECIP));
    }

    #[test]
    fn test_top_n_empty_book() {
        let book = make_book();
        assert!(book.top_n_bids(5).is_empty());
        assert!(book.top_n_asks(5).is_empty());
    }

    #[test]
    fn test_top_n_fewer_than_requested() {
        let mut book = make_book();
        // Only 2 bid levels, 2 ask levels
        let bids = vec![level("100.00", "1.000"), level("99.90", "2.000")];
        let asks = vec![level("100.10", "1.500"), level("100.20", "2.500")];
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);

        let top_bids = book.top_n_bids(5);
        assert_eq!(top_bids.len(), 2, "should return only available levels");

        let top_asks = book.top_n_asks(5);
        assert_eq!(top_asks.len(), 2, "should return only available levels");
    }
}
