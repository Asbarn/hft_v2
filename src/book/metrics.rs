use crate::core::types::Price;
use super::book::ArrayOrderBook;

/// Computed metrics from the current order book state.
pub struct BookMetrics {
    /// Mid-price: average of best bid and best ask in ticks (truncated integer division).
    pub mid_price: Price,
    /// Microprice: quantity-weighted mid-price in tick-space (f64 for sub-tick precision).
    /// Weighted by opposite-side quantities:
    /// microprice = (bid_price * ask_qty + ask_price * bid_qty) / (bid_qty + ask_qty)
    pub microprice: f64,
    /// Spread in ticks: best_ask - best_bid.
    pub spread_ticks: i64,
    /// BBO imbalance: (bid_qty - ask_qty) / (bid_qty + ask_qty), range [-1, 1].
    pub imbalance: f64,
}

impl BookMetrics {
    /// Compute metrics from the current book state.
    /// Returns None if the book is not initialized or has no BBO.
    pub fn compute(book: &ArrayOrderBook) -> Option<Self> {
        if !book.is_initialized() {
            return None;
        }

        let best_bid = book.best_bid()?;
        let best_ask = book.best_ask()?;
        let bid_qty = book.best_bid_qty().as_raw() as f64;
        let ask_qty = book.best_ask_qty().as_raw() as f64;

        // Mid-price: integer average of best bid and best ask ticks
        let mid_ticks = (best_bid.as_ticks() + best_ask.as_ticks()) / 2;
        let mid_price = Price::from_ticks(mid_ticks);

        // Microprice: weighted by opposite-side quantities (in tick-space)
        let total_qty = bid_qty + ask_qty;
        let microprice = if total_qty > 0.0 {
            (best_bid.as_ticks() as f64 * ask_qty
                + best_ask.as_ticks() as f64 * bid_qty)
                / total_qty
        } else {
            mid_ticks as f64
        };

        // Spread: best_ask - best_bid in ticks
        let spread_ticks = best_ask.as_ticks() - best_bid.as_ticks();

        // Imbalance: (bid_qty - ask_qty) / (bid_qty + ask_qty)
        let imbalance = if total_qty > 0.0 {
            (bid_qty - ask_qty) / total_qty
        } else {
            0.0
        };

        Some(BookMetrics {
            mid_price,
            microprice,
            spread_ticks,
            imbalance,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TICK_SIZE: f64 = 0.10;
    const LOT_SIZE: f64 = 0.001;

    fn level(price: &str, qty: &str) -> [String; 2] {
        [price.to_string(), qty.to_string()]
    }

    /// Helper: create a book with a specific BBO for metrics tests.
    fn book_with_bbo(
        bid_price: &str,
        bid_qty: &str,
        ask_price: &str,
        ask_qty: &str,
    ) -> ArrayOrderBook {
        let mut book = ArrayOrderBook::new(TICK_SIZE, LOT_SIZE);
        let bids = vec![level(bid_price, bid_qty)];
        let asks = vec![level(ask_price, ask_qty)];
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);
        book
    }

    #[test]
    fn test_mid_price() {
        // best_bid = 100.00 (1000 ticks), best_ask = 100.10 (1001 ticks)
        // mid_price = (1000 + 1001) / 2 = 1000 ticks (integer division)
        let book = book_with_bbo("100.00", "1.000", "100.10", "1.000");
        let metrics = BookMetrics::compute(&book).expect("should compute metrics");

        assert_eq!(metrics.mid_price, Price::from_ticks(1000));
    }

    #[test]
    fn test_microprice() {
        // best_bid = 100.00 (1000 ticks), qty = 10.000 (10000 lots)
        // best_ask = 100.10 (1001 ticks), qty = 5.000 (5000 lots)
        // microprice = (bid_ticks * ask_qty + ask_ticks * bid_qty) / (bid_qty + ask_qty)
        //            = (1000 * 5000 + 1001 * 10000) / (10000 + 5000)
        //            = 15_010_000 / 15_000
        //            = 1000.6667
        let book = book_with_bbo("100.00", "10.000", "100.10", "5.000");
        let metrics = BookMetrics::compute(&book).expect("should compute metrics");

        let expected_microprice = (1000.0 * 5000.0 + 1001.0 * 10000.0) / (10000.0 + 5000.0);
        assert!(
            (metrics.microprice - expected_microprice).abs() < 1e-6,
            "microprice should be ~{}, got {}",
            expected_microprice,
            metrics.microprice
        );
    }

    #[test]
    fn test_spread() {
        // best_bid = 100.00 (1000 ticks), best_ask = 100.10 (1001 ticks)
        // spread = 1001 - 1000 = 1 tick
        let book = book_with_bbo("100.00", "1.000", "100.10", "1.000");
        let metrics = BookMetrics::compute(&book).expect("should compute metrics");
        assert_eq!(metrics.spread_ticks, 1);
    }

    #[test]
    fn test_imbalance_balanced() {
        // Equal qty at BBO -> imbalance near 0.0
        let book = book_with_bbo("100.00", "5.000", "100.10", "5.000");
        let metrics = BookMetrics::compute(&book).expect("should compute metrics");
        assert!(
            metrics.imbalance.abs() < 1e-9,
            "imbalance should be ~0.0, got {}",
            metrics.imbalance
        );
    }

    #[test]
    fn test_imbalance_bid_heavy() {
        // Bid qty much larger -> positive imbalance
        // bid_qty = 10.000 (10000 lots), ask_qty = 2.000 (2000 lots)
        // imbalance = (10000 - 2000) / (10000 + 2000) = 8000 / 12000 = 0.6667
        let book = book_with_bbo("100.00", "10.000", "100.10", "2.000");
        let metrics = BookMetrics::compute(&book).expect("should compute metrics");

        let expected = (10000.0 - 2000.0) / (10000.0 + 2000.0);
        assert!(
            (metrics.imbalance - expected).abs() < 1e-6,
            "imbalance should be ~{}, got {}",
            expected,
            metrics.imbalance
        );
        assert!(metrics.imbalance > 0.0, "bid-heavy should be positive");
    }

    #[test]
    fn test_metrics_on_empty_book() {
        let book = ArrayOrderBook::new(TICK_SIZE, LOT_SIZE);
        assert!(
            BookMetrics::compute(&book).is_none(),
            "metrics should be None for empty book"
        );
    }
}
