//! Engine state persistence for crash recovery.
//!
//! `PersistedState` captures the engine's position, P&L, and fill count, serialized
//! with bincode for efficient binary storage. The save path uses an atomic
//! temp-file-and-rename pattern to prevent corruption on crash during write.
//!
//! Data flow:
//! - Strategy thread calls `state.save()` on every fill and periodic heartbeat
//! - On startup, `PersistedState::load()` restores the last saved state
//! - `StateGuard` Drop impl ensures state is persisted even on panic

use bincode::{Decode, Encode};

/// Current schema version. Increment on breaking changes to PersistedState layout.
const STATE_VERSION: u8 = 3;

/// Engine state persisted to disk for crash recovery.
///
/// All fields use fixed-size types (no String/Vec) to ensure deterministic
/// serialization size and zero-allocation on the save path after initial setup.
#[derive(Encode, Decode, Debug, Clone)]
pub struct PersistedState {
    /// Schema version for forward compatibility. Increment on breaking changes.
    pub version: u8,
    /// Current position in lots (signed: positive=long, negative=short).
    pub position_lots: i64,
    /// Cumulative realized P&L in ticks.
    pub realized_pnl_ticks: i64,
    /// Daily loss tracking in ticks.
    pub daily_loss_ticks: i64,
    /// Symbol name as fixed-size byte array (null-terminated).
    pub symbol: [u8; 16],
    /// Timestamp when state was saved (millis since epoch).
    pub timestamp_ms: u64,
    /// Number of fills processed in this session.
    pub fill_count: u64,
    /// UTC day number when daily_loss_ticks was last reset (days since Unix epoch).
    pub last_reset_day: u64,
    /// Weighted average entry price in ticks (0 when flat).
    pub avg_entry_price_ticks: i64,
}

impl PersistedState {
    /// Create a new PersistedState with default values for the given symbol.
    pub fn new(symbol: &str) -> Self {
        let mut sym = [0u8; 16];
        let bytes = symbol.as_bytes();
        let len = bytes.len().min(16);
        sym[..len].copy_from_slice(&bytes[..len]);

        let current_day = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            / 86400;

        Self {
            version: STATE_VERSION,
            position_lots: 0,
            realized_pnl_ticks: 0,
            daily_loss_ticks: 0,
            symbol: sym,
            timestamp_ms: 0,
            fill_count: 0,
            last_reset_day: current_day,
            avg_entry_price_ticks: 0,
        }
    }

    /// Save state to disk using atomic temp-file-and-rename pattern.
    ///
    /// This allocates (bincode::encode_to_vec + fs::write) but only runs on fills
    /// and periodic heartbeat -- NOT on the per-tick hot path.
    pub fn save(&self, dir: &str) -> anyhow::Result<()> {
        let path = format!("{}/engine.bin", dir);
        let tmp_path = format!("{}/engine.bin.tmp", dir);
        let bytes = bincode::encode_to_vec(self, bincode::config::standard())?;
        std::fs::write(&tmp_path, &bytes)?;
        std::fs::rename(&tmp_path, &path)?;
        Ok(())
    }

    /// Load state from disk, validating the schema version.
    pub fn load(dir: &str) -> anyhow::Result<Self> {
        let path = format!("{}/engine.bin", dir);
        let bytes = std::fs::read(&path)?;
        let (state, _): (Self, usize) =
            bincode::decode_from_slice(&bytes, bincode::config::standard())?;
        anyhow::ensure!(
            state.version == STATE_VERSION,
            "Unsupported state version: {} (expected {})",
            state.version,
            STATE_VERSION
        );
        Ok(state)
    }

    /// Extract symbol name from fixed byte array (up to first null byte).
    pub fn symbol_str(&self) -> &str {
        let end = self.symbol.iter().position(|&b| b == 0).unwrap_or(16);
        std::str::from_utf8(&self.symbol[..end]).unwrap_or("???")
    }

    /// Update state after a fill event. Computes realized P&L internally.
    ///
    /// For Buy fills, position increases. For Sell fills, position decreases.
    /// `fill_price_ticks` is the fill execution price in ticks (0 if unknown).
    /// Returns the computed `pnl_delta_ticks` for this fill.
    pub fn update_on_fill(
        &mut self,
        side: crate::core::types::Side,
        qty_lots: u64,
        fill_price_ticks: i64,
    ) -> i64 {
        // Check for UTC midnight daily reset
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let current_day = now.as_secs() / 86400;
        if current_day != self.last_reset_day {
            self.daily_loss_ticks = 0;
            self.last_reset_day = current_day;
        }

        let old_pos = self.position_lots;
        let signed_qty = match side {
            crate::core::types::Side::Buy => qty_lots as i64,
            crate::core::types::Side::Sell => -(qty_lots as i64),
        };
        let new_pos = old_pos + signed_qty;

        // Compute realized P&L for the closing portion of the fill
        let pnl_delta = if fill_price_ticks > 0 && self.avg_entry_price_ticks > 0 {
            // Determine if this fill reduces the position
            let is_reducing = (old_pos > 0 && signed_qty < 0)
                || (old_pos < 0 && signed_qty > 0);
            if is_reducing {
                let close_qty = qty_lots.min(old_pos.unsigned_abs());
                if old_pos > 0 {
                    // Closing long: profit = (fill_price - avg_entry) * close_qty
                    (fill_price_ticks - self.avg_entry_price_ticks) * close_qty as i64
                } else {
                    // Closing short: profit = (avg_entry - fill_price) * close_qty
                    (self.avg_entry_price_ticks - fill_price_ticks) * close_qty as i64
                }
            } else {
                0
            }
        } else {
            0
        };

        // Update avg entry price
        if new_pos == 0 {
            // Flat after fill
            self.avg_entry_price_ticks = 0;
        } else if old_pos == 0 {
            // Opening fresh position
            if fill_price_ticks > 0 {
                self.avg_entry_price_ticks = fill_price_ticks;
            }
        } else if (old_pos > 0 && signed_qty > 0) || (old_pos < 0 && signed_qty < 0) {
            // Increasing same direction: weighted average
            if fill_price_ticks > 0 {
                let old_abs = old_pos.unsigned_abs();
                let new_abs = new_pos.unsigned_abs();
                self.avg_entry_price_ticks = (self.avg_entry_price_ticks * old_abs as i64
                    + fill_price_ticks * qty_lots as i64)
                    / new_abs as i64;
            }
        } else if (old_pos > 0 && new_pos < 0) || (old_pos < 0 && new_pos > 0) {
            // Crossed zero: new position opened at fill price
            if fill_price_ticks > 0 {
                self.avg_entry_price_ticks = fill_price_ticks;
            } else {
                self.avg_entry_price_ticks = 0;
            }
        }
        // else: reducing without crossing zero -- keep existing avg_entry

        self.position_lots = new_pos;
        self.realized_pnl_ticks += pnl_delta;
        if pnl_delta < 0 {
            self.daily_loss_ticks += pnl_delta.abs();
        }
        self.fill_count += 1;
        self.timestamp_ms = now.as_millis() as u64;

        pnl_delta
    }
}

/// Drop guard that persists state even if the strategy thread panics.
///
/// Created at the start of `strategy_hot_loop`. On normal exit the explicit
/// `state.save()` runs first, then Drop runs again (idempotent since it
/// overwrites the same file). On panic, Drop ensures state is saved during
/// stack unwinding.
pub struct StateGuard {
    pub state: PersistedState,
    pub dir: String,
}

impl Drop for StateGuard {
    fn drop(&mut self) {
        if let Err(e) = self.state.save(&self.dir) {
            eprintln!("CRITICAL: Failed to save state on drop: {}", e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::types::Side;

    #[test]
    fn test_persisted_state_new() {
        let state = PersistedState::new("BTCUSDT");
        assert_eq!(state.version, STATE_VERSION);
        assert_eq!(state.position_lots, 0);
        assert_eq!(state.realized_pnl_ticks, 0);
        assert_eq!(state.daily_loss_ticks, 0);
        assert_eq!(state.fill_count, 0);
        assert_eq!(state.symbol_str(), "BTCUSDT");
    }

    #[test]
    fn test_symbol_encoding_decoding() {
        let state = PersistedState::new("BTCUSDT");
        assert_eq!(state.symbol_str(), "BTCUSDT");

        let state2 = PersistedState::new("ETHUSDT");
        assert_eq!(state2.symbol_str(), "ETHUSDT");

        // Max length symbol (16 chars)
        let state3 = PersistedState::new("1234567890123456");
        assert_eq!(state3.symbol_str(), "1234567890123456");

        // Longer than 16 chars -- truncated
        let state4 = PersistedState::new("12345678901234567890");
        assert_eq!(state4.symbol_str(), "1234567890123456");
    }

    #[test]
    fn test_save_load_roundtrip() {
        let dir = std::env::temp_dir().join("hft_state_test_roundtrip");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir_str = dir.to_str().unwrap();

        let mut state = PersistedState::new("BTCUSDT");
        state.position_lots = 5;
        state.realized_pnl_ticks = -120;
        state.daily_loss_ticks = 120;
        state.fill_count = 3;
        state.timestamp_ms = 1700000000000;
        state.avg_entry_price_ticks = 690000;

        state.save(dir_str).unwrap();

        let loaded = PersistedState::load(dir_str).unwrap();
        assert_eq!(loaded.version, state.version);
        assert_eq!(loaded.position_lots, 5);
        assert_eq!(loaded.realized_pnl_ticks, -120);
        assert_eq!(loaded.daily_loss_ticks, 120);
        assert_eq!(loaded.fill_count, 3);
        assert_eq!(loaded.timestamp_ms, 1700000000000);
        assert_eq!(loaded.symbol_str(), "BTCUSDT");
        assert_eq!(loaded.avg_entry_price_ticks, 690000);

        // Cleanup
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_no_file() {
        let dir = std::env::temp_dir().join("hft_state_test_no_file");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir_str = dir.to_str().unwrap();

        let result = PersistedState::load(dir_str);
        assert!(result.is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_update_on_fill_buy() {
        let mut state = PersistedState::new("BTCUSDT");
        let pnl = state.update_on_fill(Side::Buy, 10, 100000);
        assert_eq!(state.position_lots, 10);
        assert_eq!(state.realized_pnl_ticks, 0);
        assert_eq!(state.avg_entry_price_ticks, 100000);
        assert_eq!(pnl, 0); // opening trade, no P&L
        assert_eq!(state.fill_count, 1);
    }

    #[test]
    fn test_update_on_fill_sell() {
        let mut state = PersistedState::new("BTCUSDT");
        let pnl = state.update_on_fill(Side::Sell, 5, 100000);
        assert_eq!(state.position_lots, -5);
        assert_eq!(state.avg_entry_price_ticks, 100000);
        assert_eq!(pnl, 0); // opening trade
        assert_eq!(state.fill_count, 1);
    }

    #[test]
    fn test_long_open_close_profit() {
        let mut state = PersistedState::new("BTCUSDT");
        // Open long at 100000
        let pnl = state.update_on_fill(Side::Buy, 10, 100000);
        assert_eq!(pnl, 0);
        assert_eq!(state.avg_entry_price_ticks, 100000);
        // Close long at 100005 -> profit = 5 * 10 = 50
        let pnl = state.update_on_fill(Side::Sell, 10, 100005);
        assert_eq!(pnl, 50);
        assert_eq!(state.position_lots, 0);
        assert_eq!(state.realized_pnl_ticks, 50);
        assert_eq!(state.daily_loss_ticks, 0);
        assert_eq!(state.avg_entry_price_ticks, 0);
        assert_eq!(state.fill_count, 2);
    }

    #[test]
    fn test_long_open_close_loss() {
        let mut state = PersistedState::new("BTCUSDT");
        // Open long at 100000
        state.update_on_fill(Side::Buy, 10, 100000);
        // Close long at 99997 -> loss = (99997 - 100000) * 10 = -30
        let pnl = state.update_on_fill(Side::Sell, 10, 99997);
        assert_eq!(pnl, -30);
        assert_eq!(state.position_lots, 0);
        assert_eq!(state.realized_pnl_ticks, -30);
        assert_eq!(state.daily_loss_ticks, 30);
        assert_eq!(state.fill_count, 2);
    }

    #[test]
    fn test_short_open_close_profit() {
        let mut state = PersistedState::new("BTCUSDT");
        // Open short at 100000
        let pnl = state.update_on_fill(Side::Sell, 10, 100000);
        assert_eq!(pnl, 0);
        assert_eq!(state.avg_entry_price_ticks, 100000);
        // Close short at 99990 -> profit = (100000 - 99990) * 10 = 100
        let pnl = state.update_on_fill(Side::Buy, 10, 99990);
        assert_eq!(pnl, 100);
        assert_eq!(state.position_lots, 0);
        assert_eq!(state.realized_pnl_ticks, 100);
        assert_eq!(state.daily_loss_ticks, 0);
        assert_eq!(state.avg_entry_price_ticks, 0);
    }

    #[test]
    fn test_increase_position_avg_entry() {
        let mut state = PersistedState::new("BTCUSDT");
        // Buy 10 at 100000
        state.update_on_fill(Side::Buy, 10, 100000);
        assert_eq!(state.avg_entry_price_ticks, 100000);
        // Buy 10 more at 100010 -> avg = (100000*10 + 100010*10) / 20 = 100005
        let pnl = state.update_on_fill(Side::Buy, 10, 100010);
        assert_eq!(pnl, 0); // increasing, no P&L
        assert_eq!(state.position_lots, 20);
        assert_eq!(state.avg_entry_price_ticks, 100005);
    }

    #[test]
    fn test_cross_zero() {
        let mut state = PersistedState::new("BTCUSDT");
        // Open long 5 at 100000
        state.update_on_fill(Side::Buy, 5, 100000);
        // Sell 10 -> close 5 long, open 5 short. P&L from close = (100010-100000)*5 = 50
        let pnl = state.update_on_fill(Side::Sell, 10, 100010);
        assert_eq!(pnl, 50);
        assert_eq!(state.position_lots, -5);
        // After crossing zero, avg entry = fill price of new position
        assert_eq!(state.avg_entry_price_ticks, 100010);
        assert_eq!(state.realized_pnl_ticks, 50);
    }

    #[test]
    fn test_fill_unknown_price_backward_compat() {
        let mut state = PersistedState::new("BTCUSDT");
        // fill_price_ticks = 0 means unknown price (backward compatible)
        let pnl = state.update_on_fill(Side::Buy, 10, 0);
        assert_eq!(pnl, 0);
        assert_eq!(state.position_lots, 10);
        assert_eq!(state.avg_entry_price_ticks, 0); // stays 0 when price unknown
        let pnl = state.update_on_fill(Side::Sell, 10, 0);
        assert_eq!(pnl, 0); // can't compute P&L without prices
        assert_eq!(state.position_lots, 0);
    }

    #[test]
    fn test_partial_close_keeps_avg_entry() {
        let mut state = PersistedState::new("BTCUSDT");
        // Open long 10 at 100000
        state.update_on_fill(Side::Buy, 10, 100000);
        // Close 5 at 100020 -> pnl = 20 * 5 = 100
        let pnl = state.update_on_fill(Side::Sell, 5, 100020);
        assert_eq!(pnl, 100);
        assert_eq!(state.position_lots, 5);
        // Avg entry preserved for remaining position
        assert_eq!(state.avg_entry_price_ticks, 100000);
    }

    #[test]
    fn test_state_guard_saves_on_drop() {
        let dir = std::env::temp_dir().join("hft_state_test_guard");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir_str = dir.to_str().unwrap().to_string();

        {
            let mut state = PersistedState::new("BTCUSDT");
            state.position_lots = 42;
            let _guard = StateGuard {
                state,
                dir: dir_str.clone(),
            };
            // guard drops here
        }

        let loaded = PersistedState::load(&dir_str).unwrap();
        assert_eq!(loaded.position_lots, 42);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
