// Core types: Price, Quantity, Side, Timestamp
// Implementation will follow after tests (TDD Red phase)

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_price_from_ticks_and_back() {
        let price = Price::from_ticks(6723450);
        assert_eq!(price.as_ticks(), 6723450);
    }

    #[test]
    fn test_price_from_f64() {
        let price = Price::from_f64(67234.50, 0.01);
        assert_eq!(price.as_ticks(), 6723450);
    }

    #[test]
    fn test_price_to_f64() {
        let price = Price::from_ticks(6723450);
        assert!((price.to_f64(0.01) - 67234.50).abs() < f64::EPSILON);
    }

    #[test]
    fn test_price_from_str() {
        let price = Price::from_str("67234.50", 100.0);
        assert_eq!(price.as_ticks(), 6723450);
    }

    #[test]
    fn test_price_subtraction_yields_ticks() {
        let a = Price::from_ticks(100);
        let b = Price::from_ticks(95);
        let diff: i64 = a - b;
        assert_eq!(diff, 5);
    }

    #[test]
    fn test_price_zero() {
        assert_eq!(Price::ZERO.as_ticks(), 0);
    }

    #[test]
    fn test_price_ordering() {
        assert!(Price::from_ticks(100) > Price::from_ticks(99));
    }

    #[test]
    fn test_price_negative_ticks() {
        assert_eq!(Price::from_ticks(-5).as_ticks(), -5);
    }

    #[test]
    fn test_quantity_from_raw_and_back() {
        let qty = Quantity::from_raw(1234);
        assert_eq!(qty.as_raw(), 1234);
    }

    #[test]
    fn test_quantity_zero() {
        assert_eq!(Quantity::ZERO.as_raw(), 0);
    }

    #[test]
    fn test_quantity_from_f64() {
        let qty = Quantity::from_f64(1.234, 1000.0);
        assert_eq!(qty.as_raw(), 1234);
    }

    #[test]
    fn test_side_display() {
        assert_eq!(Side::Buy.to_string(), "Buy");
        assert_eq!(Side::Sell.to_string(), "Sell");
    }

    #[test]
    fn test_side_opposite() {
        assert_eq!(Side::Buy.opposite(), Side::Sell);
        assert_eq!(Side::Sell.opposite(), Side::Buy);
    }

    #[test]
    fn test_timestamp_now_nonzero() {
        assert!(Timestamp::now().as_millis() > 0);
    }
}
