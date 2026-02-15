use std::fmt;
use std::time::SystemTime;

/// Price in integer ticks. 1 tick = instrument's minimum price increment.
/// For BTCUSDT: tick_size=0.10, so Price(672345) = $67,234.50
/// All arithmetic on hot path uses ticks. Convert to/from f64 only at I/O boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Price(i64);

impl Price {
    /// Zero price constant.
    pub const ZERO: Price = Price(0);

    /// Create a price from raw tick count.
    #[inline(always)]
    pub const fn from_ticks(ticks: i64) -> Self {
        Price(ticks)
    }

    /// Get the raw tick count.
    #[inline(always)]
    pub const fn as_ticks(self) -> i64 {
        self.0
    }

    /// Convert from f64 price to integer ticks.
    /// `tick_size` is the instrument's minimum price increment (e.g., 0.10 for BTCUSDT).
    #[inline]
    pub fn from_f64(price: f64, tick_size: f64) -> Self {
        Price((price / tick_size).round() as i64)
    }

    /// Convert from string price to integer ticks.
    /// `tick_size_recip` is the precomputed reciprocal of tick_size (e.g., 10.0 for BTCUSDT tick_size=0.10).
    /// Uses multiplication instead of division for hot-path performance.
    #[inline]
    pub fn from_str(s: &str, tick_size_recip: f64) -> Self {
        let price: f64 = s.parse().expect("invalid price string");
        Price((price * tick_size_recip).round() as i64)
    }

    /// Convert from integer ticks back to f64 price.
    /// `tick_size` is the instrument's minimum price increment.
    #[inline]
    pub fn to_f64(self, tick_size: f64) -> f64 {
        self.0 as f64 * tick_size
    }
}

impl std::ops::Sub for Price {
    type Output = i64;

    /// Subtracting two prices yields a tick difference (i64), not a Price.
    #[inline(always)]
    fn sub(self, rhs: Self) -> i64 {
        self.0 - rhs.0
    }
}

impl fmt::Display for Price {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Price({})", self.0)
    }
}

/// Quantity in integer lots. 1 lot = instrument's minimum quantity increment.
/// For BTCUSDT: lot_size=0.001, so Quantity(1234) = 1.234 BTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Quantity(u64);

impl Quantity {
    /// Zero quantity constant.
    pub const ZERO: Quantity = Quantity(0);

    /// Create a quantity from raw lot count.
    #[inline(always)]
    pub const fn from_raw(raw: u64) -> Self {
        Quantity(raw)
    }

    /// Get the raw lot count.
    #[inline(always)]
    pub const fn as_raw(self) -> u64 {
        self.0
    }

    /// Convert from f64 quantity to integer lots.
    /// `lot_size_recip` is the precomputed reciprocal of lot_size (e.g., 1000.0 for lot_size=0.001).
    #[inline]
    pub fn from_f64(qty: f64, lot_size_recip: f64) -> Self {
        Quantity((qty * lot_size_recip).round() as u64)
    }

    /// Convert from integer lots back to f64 quantity.
    /// `lot_size` is the instrument's minimum quantity increment.
    #[inline]
    pub fn to_f64(self, lot_size: f64) -> f64 {
        self.0 as f64 * lot_size
    }
}

impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Qty({})", self.0)
    }
}

/// Trade side: Buy or Sell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    /// Return the opposite side.
    #[inline(always)]
    pub const fn opposite(self) -> Self {
        match self {
            Side::Buy => Side::Sell,
            Side::Sell => Side::Buy,
        }
    }
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Side::Buy => write!(f, "Buy"),
            Side::Sell => write!(f, "Sell"),
        }
    }
}

/// Timestamp wrapping milliseconds since Unix epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Timestamp(u64);

impl Timestamp {
    /// Get the current time as a Timestamp.
    #[inline]
    pub fn now() -> Self {
        let duration = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("system time before Unix epoch");
        Timestamp(duration.as_millis() as u64)
    }

    /// Create a timestamp from milliseconds since Unix epoch.
    #[inline(always)]
    pub const fn from_millis(ms: u64) -> Self {
        Timestamp(ms)
    }

    /// Get the milliseconds since Unix epoch.
    #[inline(always)]
    pub const fn as_millis(self) -> u64 {
        self.0
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}ms", self.0)
    }
}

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
