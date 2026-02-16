use crate::core::types::Side;

/// Tracks realized and unrealized P&L in ticks with VWAP entry pricing.
///
/// All P&L is computed in ticks (integer arithmetic) to avoid floating-point drift,
/// matching the existing `daily_pnl_ticks` pattern from the risk module.
/// The only f64 is `avg_entry_ticks` which uses weighted averaging across fills.
pub struct PnlTracker {
    /// Net position in lots (positive = long, negative = short)
    position: i64,
    /// Volume-weighted average entry price in ticks (f64 for precision across fills)
    avg_entry_ticks: f64,
    /// Cumulative realized P&L in ticks (integer to avoid drift)
    realized_pnl_ticks: i64,
    /// Total number of fills processed
    trade_count: u64,
}

impl PnlTracker {
    /// Create a new flat P&L tracker.
    pub fn new() -> Self {
        Self {
            position: 0,
            avg_entry_ticks: 0.0,
            realized_pnl_ticks: 0,
            trade_count: 0,
        }
    }

    /// Process a fill event, updating position, average entry, and realized P&L.
    ///
    /// When a fill reduces position (opposite side), realized P&L is computed
    /// as `direction * (fill_price - avg_entry) * closed_qty` for the closed portion.
    ///
    /// Position flips are handled: the reducing portion realizes P&L, and the
    /// excess opens a new position at the fill price.
    pub fn on_fill(&mut self, side: Side, price_ticks: i64, qty_lots: u64) {
        let signed_qty: i64 = match side {
            Side::Buy => qty_lots as i64,
            Side::Sell => -(qty_lots as i64),
        };

        let old_position = self.position;
        let new_position = old_position + signed_qty;

        // Determine if this fill reduces the position (partially or fully)
        let is_reducing = (old_position > 0 && signed_qty < 0)
            || (old_position < 0 && signed_qty > 0);

        if is_reducing && old_position != 0 {
            // How many lots are closed (min of fill qty and existing position magnitude)
            let closed_qty = qty_lots.min(old_position.unsigned_abs());
            let direction = if old_position > 0 { 1i64 } else { -1i64 };

            // Realized P&L: direction * (fill_price - avg_entry) * closed_qty
            let pnl = direction
                * (price_ticks - self.avg_entry_ticks.round() as i64)
                * closed_qty as i64;
            self.realized_pnl_ticks += pnl;
        }

        self.position = new_position;

        // Update average entry price
        if new_position == 0 {
            // Flat -- reset entry price
            self.avg_entry_ticks = 0.0;
        } else if (old_position > 0 && new_position < 0)
            || (old_position < 0 && new_position > 0)
        {
            // Position flipped -- new entry is the fill price
            self.avg_entry_ticks = price_ticks as f64;
        } else if (old_position >= 0 && signed_qty > 0)
            || (old_position <= 0 && signed_qty < 0)
        {
            // Position increased (or first fill from flat) -- weighted average
            if old_position == 0 {
                self.avg_entry_ticks = price_ticks as f64;
            } else {
                let old_abs = old_position.unsigned_abs() as f64;
                let new_abs = new_position.unsigned_abs() as f64;
                let add_qty = qty_lots as f64;
                self.avg_entry_ticks =
                    (self.avg_entry_ticks * old_abs + price_ticks as f64 * add_qty) / new_abs;
            }
        }
        // If partially reduced but not flipped, avg_entry stays the same
        // (we only closed some of the position at the same avg entry)

        self.trade_count += 1;
    }

    /// Compute unrealized P&L in ticks from the current mid-price.
    ///
    /// Returns 0 if position is flat.
    pub fn unrealized_pnl_ticks(&self, current_mid_ticks: i64) -> i64 {
        if self.position == 0 {
            return 0;
        }
        let direction = if self.position > 0 { 1i64 } else { -1i64 };
        direction
            * (current_mid_ticks - self.avg_entry_ticks.round() as i64)
            * self.position.unsigned_abs() as i64
    }

    /// Current net position in lots (positive = long, negative = short).
    pub fn position(&self) -> i64 {
        self.position
    }

    /// Cumulative realized P&L in ticks.
    pub fn realized_pnl_ticks(&self) -> i64 {
        self.realized_pnl_ticks
    }

    /// Total number of fills processed.
    pub fn trade_count(&self) -> u64 {
        self.trade_count
    }

    /// Current volume-weighted average entry price in ticks.
    pub fn avg_entry_ticks(&self) -> f64 {
        self.avg_entry_ticks
    }
}

impl Default for PnlTracker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_single_buy_fill() {
        let mut pnl = PnlTracker::new();
        pnl.on_fill(Side::Buy, 1000, 10);

        assert_eq!(pnl.position(), 10);
        assert!((pnl.avg_entry_ticks() - 1000.0).abs() < f64::EPSILON);
        assert_eq!(pnl.realized_pnl_ticks(), 0);
        assert_eq!(pnl.trade_count(), 1);
    }

    #[test]
    fn test_buy_then_sell_realizes_pnl() {
        let mut pnl = PnlTracker::new();
        pnl.on_fill(Side::Buy, 100, 10);  // buy 10 @ 100
        pnl.on_fill(Side::Sell, 105, 10); // sell 10 @ 105

        assert_eq!(pnl.position(), 0);
        // P&L = +1 * (105 - 100) * 10 = +50
        assert_eq!(pnl.realized_pnl_ticks(), 50);
        assert_eq!(pnl.trade_count(), 2);
    }

    #[test]
    fn test_weighted_avg_entry() {
        let mut pnl = PnlTracker::new();
        pnl.on_fill(Side::Buy, 100, 10); // buy 10 @ 100
        pnl.on_fill(Side::Buy, 110, 10); // buy 10 @ 110

        assert_eq!(pnl.position(), 20);
        // VWAP = (100*10 + 110*10) / 20 = 2100/20 = 105
        assert!((pnl.avg_entry_ticks() - 105.0).abs() < f64::EPSILON);
        assert_eq!(pnl.realized_pnl_ticks(), 0);
    }

    #[test]
    fn test_position_flip() {
        let mut pnl = PnlTracker::new();
        pnl.on_fill(Side::Buy, 100, 10);  // long 10 @ 100
        pnl.on_fill(Side::Sell, 110, 20); // sell 20 -> close 10, open short 10

        assert_eq!(pnl.position(), -10);
        // Realized on the 10 closed: +1 * (110 - 100) * 10 = +100
        assert_eq!(pnl.realized_pnl_ticks(), 100);
        // New avg entry should be 110 (the flip price)
        assert!((pnl.avg_entry_ticks() - 110.0).abs() < f64::EPSILON);
        assert_eq!(pnl.trade_count(), 2);
    }

    #[test]
    fn test_unrealized_pnl() {
        let mut pnl = PnlTracker::new();
        pnl.on_fill(Side::Buy, 100, 10);

        // Mid at 105: unrealized = +1 * (105 - 100) * 10 = +50
        assert_eq!(pnl.unrealized_pnl_ticks(105), 50);
        // Mid at 95: unrealized = +1 * (95 - 100) * 10 = -50
        assert_eq!(pnl.unrealized_pnl_ticks(95), -50);
    }

    #[test]
    fn test_flat_position_zero_unrealized() {
        let pnl = PnlTracker::new();
        assert_eq!(pnl.unrealized_pnl_ticks(12345), 0);
    }

    #[test]
    fn test_short_position_unrealized() {
        let mut pnl = PnlTracker::new();
        pnl.on_fill(Side::Sell, 100, 10); // short 10 @ 100

        // Mid at 95: unrealized = -1 * (95 - 100) * 10 = +50 (price fell, short profits)
        assert_eq!(pnl.unrealized_pnl_ticks(95), 50);
        // Mid at 105: unrealized = -1 * (105 - 100) * 10 = -50 (price rose, short loses)
        assert_eq!(pnl.unrealized_pnl_ticks(105), -50);
    }

    #[test]
    fn test_partial_close() {
        let mut pnl = PnlTracker::new();
        pnl.on_fill(Side::Buy, 100, 20);  // long 20 @ 100
        pnl.on_fill(Side::Sell, 110, 5);  // close 5 lots

        assert_eq!(pnl.position(), 15);
        // Realized = +1 * (110 - 100) * 5 = +50
        assert_eq!(pnl.realized_pnl_ticks(), 50);
        // Avg entry should stay at 100 (partial close doesn't change entry)
        assert!((pnl.avg_entry_ticks() - 100.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_sell_then_buy_realizes_pnl() {
        let mut pnl = PnlTracker::new();
        pnl.on_fill(Side::Sell, 200, 5);  // short 5 @ 200
        pnl.on_fill(Side::Buy, 190, 5);   // cover 5 @ 190

        assert_eq!(pnl.position(), 0);
        // Short P&L = -1 * (190 - 200) * 5 = -1 * -10 * 5 = +50
        assert_eq!(pnl.realized_pnl_ticks(), 50);
    }
}
