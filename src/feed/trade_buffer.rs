use crate::core::types::{Price, Quantity, Side};

/// A single parsed trade record for signal computation.
#[derive(Debug, Clone, Copy)]
pub struct Trade {
    /// Execution timestamp in milliseconds
    pub timestamp: u64,
    /// Trade price in ticks
    pub price: Price,
    /// Trade quantity in lots
    pub qty: Quantity,
    /// Taker side
    pub side: Side,
}

/// Fixed-size ring buffer of recent trades.
/// Phase 4 signal computation reads from this buffer to compute
/// trade-based signals (e.g., trade imbalance, VPIN, trade arrival rate).
pub struct TradeBuffer {
    buffer: Vec<Trade>,
    capacity: usize,
    head: usize,
    count: usize,
    /// Running cumulative volume in lots (never resets). Used by Phase 6 SPSC
    /// architecture to compute trade_volume_since_last delta per BookUpdate push.
    cumulative_volume: u64,
}

impl TradeBuffer {
    /// Create a new TradeBuffer with the given capacity.
    pub fn new(capacity: usize) -> Self {
        Self {
            buffer: Vec::with_capacity(capacity),
            capacity,
            head: 0,
            count: 0,
            cumulative_volume: 0,
        }
    }

    /// Push a new trade into the buffer. Overwrites oldest if full.
    pub fn push(&mut self, trade: Trade) {
        self.cumulative_volume += trade.qty.as_raw();
        if self.buffer.len() < self.capacity {
            self.buffer.push(trade);
        } else {
            self.buffer[self.head] = trade;
        }
        self.head = (self.head + 1) % self.capacity;
        self.count = self.count.saturating_add(1).min(self.capacity);
    }

    /// Push a batch of trades parsed from a single WebSocket message.
    /// Converts TradeData string fields into typed Price/Quantity/Side.
    pub fn push_from_trade_data(
        &mut self,
        trades: &[super::messages::TradeData],
        tick_size_recip: f64,
        lot_size_recip: f64,
    ) {
        for td in trades {
            let price = Price::from_str(&td.p, tick_size_recip);
            let qty_f64: f64 = td.v.parse().expect("invalid trade quantity string");
            let qty = Quantity::from_f64(qty_f64, lot_size_recip);
            let side = if td.side == "Buy" {
                Side::Buy
            } else {
                Side::Sell
            };
            self.push(Trade {
                timestamp: td.timestamp,
                price,
                qty,
                side,
            });
        }
    }

    /// Number of trades currently stored.
    pub fn len(&self) -> usize {
        self.count
    }

    /// Whether the buffer is empty.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Iterate over trades from oldest to newest.
    pub fn iter(&self) -> impl Iterator<Item = &Trade> {
        let start = if self.count < self.capacity {
            0
        } else {
            self.head
        };
        let len = self.count;
        let buf_len = self.buffer.len();
        (0..len).map(move |i| &self.buffer[(start + i) % buf_len])
    }

    /// Running cumulative trade volume in lots (never resets).
    /// Used by the SPSC feed to compute per-BookUpdate trade volume deltas.
    pub fn cumulative_volume(&self) -> u64 {
        self.cumulative_volume
    }

    /// Get the most recent trade (if any).
    pub fn last(&self) -> Option<&Trade> {
        if self.count == 0 {
            return None;
        }
        let idx = if self.head == 0 {
            self.buffer.len() - 1
        } else {
            self.head - 1
        };
        Some(&self.buffer[idx])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_trade(timestamp: u64, price_ticks: i64, qty_lots: u64, side: Side) -> Trade {
        Trade {
            timestamp,
            price: Price::from_ticks(price_ticks),
            qty: Quantity::from_raw(qty_lots),
            side,
        }
    }

    #[test]
    fn test_push_and_iterate() {
        let mut buf = TradeBuffer::new(10);

        for i in 0..5 {
            buf.push(make_trade(1000 + i, 100 + i as i64, 10 + i, Side::Buy));
        }

        assert_eq!(buf.len(), 5);
        assert!(!buf.is_empty());

        let trades: Vec<&Trade> = buf.iter().collect();
        assert_eq!(trades.len(), 5);
        // Verify order: oldest first
        assert_eq!(trades[0].timestamp, 1000);
        assert_eq!(trades[1].timestamp, 1001);
        assert_eq!(trades[4].timestamp, 1004);
    }

    #[test]
    fn test_ring_buffer_overflow() {
        let mut buf = TradeBuffer::new(3);

        // Push 5 trades into buffer of capacity 3
        for i in 0..5u64 {
            buf.push(make_trade(1000 + i, 100 + i as i64, 10, Side::Buy));
        }

        // Should only hold 3 trades (the newest)
        assert_eq!(buf.len(), 3);

        let trades: Vec<&Trade> = buf.iter().collect();
        assert_eq!(trades.len(), 3);
        // Oldest surviving is timestamp 1002
        assert_eq!(trades[0].timestamp, 1002);
        assert_eq!(trades[1].timestamp, 1003);
        assert_eq!(trades[2].timestamp, 1004);
    }

    #[test]
    fn test_last_returns_most_recent() {
        let mut buf = TradeBuffer::new(10);

        assert!(buf.last().is_none());

        buf.push(make_trade(1000, 100, 10, Side::Buy));
        assert_eq!(buf.last().unwrap().timestamp, 1000);

        buf.push(make_trade(1001, 101, 20, Side::Sell));
        assert_eq!(buf.last().unwrap().timestamp, 1001);
        assert_eq!(buf.last().unwrap().price.as_ticks(), 101);
    }

    #[test]
    fn test_push_from_trade_data() {
        use super::super::messages::TradeData;

        let mut buf = TradeBuffer::new(10);

        let trades = vec![
            TradeData {
                timestamp: 1672304484978,
                s: "BTCUSDT".to_string(),
                side: "Buy".to_string(),
                v: "0.001".to_string(),
                p: "16578.50".to_string(),
                i: "123".to_string(),
                is_block_trade: false,
                seq: 100,
                tick_direction: None,
            },
            TradeData {
                timestamp: 1672304484979,
                s: "BTCUSDT".to_string(),
                side: "Sell".to_string(),
                v: "0.010".to_string(),
                p: "16578.40".to_string(),
                i: "124".to_string(),
                is_block_trade: false,
                seq: 101,
                tick_direction: None,
            },
        ];

        // tick_size=0.10 -> recip=10.0; lot_size=0.001 -> recip=1000.0
        buf.push_from_trade_data(&trades, 10.0, 1000.0);

        assert_eq!(buf.len(), 2);

        let stored: Vec<&Trade> = buf.iter().collect();
        // 16578.50 * 10.0 = 165785.0 ticks
        assert_eq!(stored[0].price.as_ticks(), 165785);
        // 0.001 * 1000.0 = 1 lot
        assert_eq!(stored[0].qty.as_raw(), 1);
        assert_eq!(stored[0].side, Side::Buy);

        // 16578.40 * 10.0 = 165784.0 ticks
        assert_eq!(stored[1].price.as_ticks(), 165784);
        // 0.010 * 1000.0 = 10 lots
        assert_eq!(stored[1].qty.as_raw(), 10);
        assert_eq!(stored[1].side, Side::Sell);
    }
}
