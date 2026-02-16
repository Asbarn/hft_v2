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
const STATE_VERSION: u8 = 1;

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
}

impl PersistedState {
    /// Create a new PersistedState with default values for the given symbol.
    pub fn new(symbol: &str) -> Self {
        let mut sym = [0u8; 16];
        let bytes = symbol.as_bytes();
        let len = bytes.len().min(16);
        sym[..len].copy_from_slice(&bytes[..len]);

        Self {
            version: STATE_VERSION,
            position_lots: 0,
            realized_pnl_ticks: 0,
            daily_loss_ticks: 0,
            symbol: sym,
            timestamp_ms: 0,
            fill_count: 0,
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

    /// Update state after a fill event.
    ///
    /// For Buy fills, position increases. For Sell fills, position decreases.
    /// `pnl_delta_ticks` is the realized P&L from this fill (can be 0 for opening trades).
    pub fn update_on_fill(
        &mut self,
        side: crate::core::types::Side,
        qty_lots: u64,
        pnl_delta_ticks: i64,
    ) {
        let signed_qty = match side {
            crate::core::types::Side::Buy => qty_lots as i64,
            crate::core::types::Side::Sell => -(qty_lots as i64),
        };
        self.position_lots += signed_qty;
        self.realized_pnl_ticks += pnl_delta_ticks;
        if pnl_delta_ticks < 0 {
            self.daily_loss_ticks += pnl_delta_ticks.abs();
        }
        self.fill_count += 1;
        self.timestamp_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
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

        state.save(dir_str).unwrap();

        let loaded = PersistedState::load(dir_str).unwrap();
        assert_eq!(loaded.version, state.version);
        assert_eq!(loaded.position_lots, 5);
        assert_eq!(loaded.realized_pnl_ticks, -120);
        assert_eq!(loaded.daily_loss_ticks, 120);
        assert_eq!(loaded.fill_count, 3);
        assert_eq!(loaded.timestamp_ms, 1700000000000);
        assert_eq!(loaded.symbol_str(), "BTCUSDT");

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
        state.update_on_fill(Side::Buy, 10, 0);
        assert_eq!(state.position_lots, 10);
        assert_eq!(state.realized_pnl_ticks, 0);
        assert_eq!(state.fill_count, 1);
    }

    #[test]
    fn test_update_on_fill_sell() {
        let mut state = PersistedState::new("BTCUSDT");
        state.update_on_fill(Side::Sell, 5, 0);
        assert_eq!(state.position_lots, -5);
        assert_eq!(state.fill_count, 1);
    }

    #[test]
    fn test_update_on_fill_with_pnl() {
        let mut state = PersistedState::new("BTCUSDT");
        // Open long
        state.update_on_fill(Side::Buy, 10, 0);
        // Close long with profit
        state.update_on_fill(Side::Sell, 10, 50);
        assert_eq!(state.position_lots, 0);
        assert_eq!(state.realized_pnl_ticks, 50);
        assert_eq!(state.daily_loss_ticks, 0);
        assert_eq!(state.fill_count, 2);
    }

    #[test]
    fn test_update_on_fill_with_loss() {
        let mut state = PersistedState::new("BTCUSDT");
        state.update_on_fill(Side::Buy, 10, 0);
        state.update_on_fill(Side::Sell, 10, -30);
        assert_eq!(state.position_lots, 0);
        assert_eq!(state.realized_pnl_ticks, -30);
        assert_eq!(state.daily_loss_ticks, 30);
        assert_eq!(state.fill_count, 2);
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
