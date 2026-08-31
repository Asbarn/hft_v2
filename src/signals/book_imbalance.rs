/// Compute multi-level book imbalance at the top N levels.
///
/// Returns (sum_bid_qty - sum_ask_qty) / (sum_bid_qty + sum_ask_qty), range [-1, 1].
/// Returns 0.0 if total quantity is 0 (empty book).
use crate::book::book::ArrayOrderBook;

pub fn compute_imbalance_n(book: &ArrayOrderBook, n: usize) -> f64 {
    let bids = book.top_n_bids(n);
    let asks = book.top_n_asks(n);

    let sum_bid: u64 = bids.iter().map(|&(_, q)| q.as_raw()).sum();
    let sum_ask: u64 = asks.iter().map(|&(_, q)| q.as_raw()).sum();

    let total = sum_bid + sum_ask;
    if total == 0 {
        0.0
    } else {
        (sum_bid as f64 - sum_ask as f64) / total as f64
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

    #[test]
    fn test_balanced_book_zero_imbalance() {
        let mut book = ArrayOrderBook::new(TICK_SIZE, LOT_SIZE);
        let bids = vec![
            level("100.00", "1.000"),
            level("99.90", "1.000"),
            level("99.80", "1.000"),
            level("99.70", "1.000"),
            level("99.60", "1.000"),
        ];
        let asks = vec![
            level("100.10", "1.000"),
            level("100.20", "1.000"),
            level("100.30", "1.000"),
            level("100.40", "1.000"),
            level("100.50", "1.000"),
        ];
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);

        let imb = compute_imbalance_n(&book, 5);
        assert!(
            imb.abs() < 1e-10,
            "balanced book should have ~0 imbalance, got {imb}"
        );
    }

    #[test]
    fn test_bid_heavy_positive() {
        let mut book = ArrayOrderBook::new(TICK_SIZE, LOT_SIZE);
        let bids = vec![
            level("100.00", "10.000"),
            level("99.90", "10.000"),
            level("99.80", "10.000"),
            level("99.70", "10.000"),
            level("99.60", "10.000"),
        ];
        let asks = vec![
            level("100.10", "1.000"),
            level("100.20", "1.000"),
            level("100.30", "1.000"),
            level("100.40", "1.000"),
            level("100.50", "1.000"),
        ];
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);

        let imb = compute_imbalance_n(&book, 5);
        assert!(
            imb > 0.0,
            "bid-heavy book should have positive imbalance, got {imb}"
        );
        // sum_bid = 50_000 lots, sum_ask = 5_000 lots
        // imb = (50000-5000)/(50000+5000) = 45000/55000 = 0.8181...
        let expected = 45000.0 / 55000.0;
        assert!(
            (imb - expected).abs() < 1e-6,
            "expected {expected}, got {imb}"
        );
    }

    #[test]
    fn test_ask_heavy_negative() {
        let mut book = ArrayOrderBook::new(TICK_SIZE, LOT_SIZE);
        let bids = vec![
            level("100.00", "1.000"),
            level("99.90", "1.000"),
            level("99.80", "1.000"),
            level("99.70", "1.000"),
            level("99.60", "1.000"),
        ];
        let asks = vec![
            level("100.10", "10.000"),
            level("100.20", "10.000"),
            level("100.30", "10.000"),
            level("100.40", "10.000"),
            level("100.50", "10.000"),
        ];
        book.apply_snapshot(&bids, &asks, 1, 100, 1000);

        let imb = compute_imbalance_n(&book, 5);
        assert!(
            imb < 0.0,
            "ask-heavy book should have negative imbalance, got {imb}"
        );
    }

    #[test]
    fn test_empty_book_zero() {
        let book = ArrayOrderBook::new(TICK_SIZE, LOT_SIZE);
        let imb = compute_imbalance_n(&book, 5);
        assert!(
            imb.abs() < 1e-10,
            "empty book should have 0 imbalance, got {imb}"
        );
    }
}
