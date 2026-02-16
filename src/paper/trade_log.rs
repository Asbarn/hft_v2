//! Trade logging for paper trading audit trail.
//!
//! Records every order, fill, and cancel event as JSON Lines for analysis.
//! The caller generates the filename with a date stamp, e.g., `paper_trades_20260216.jsonl`.

use serde::Serialize;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::Path;

/// A single trade log entry with signal snapshots at the time of the event.
///
/// Serialized as a single JSON line in the trade log file.
#[derive(Debug, Serialize)]
pub struct TradeLogEntry {
    /// Event timestamp in milliseconds since epoch
    pub timestamp_ms: u64,
    /// Event type: "ORDER", "FILL", or "CANCEL"
    pub event_type: String,
    /// Order identifier
    pub order_id: String,
    /// Order side: "Buy" or "Sell"
    pub side: String,
    /// Price in ticks
    pub price_ticks: i64,
    /// Quantity in lots
    pub qty_lots: u64,
    /// Net position after this event (lots, signed)
    pub position_after: i64,
    /// Cumulative realized P&L in ticks after this event
    pub realized_pnl_ticks: i64,
    /// Unrealized P&L in ticks at the time of this event
    pub unrealized_pnl_ticks: i64,
    /// Microprice signal snapshot (tick-space)
    pub microprice: f64,
    /// Raw OFI signal snapshot
    pub raw_ofi: f64,
    /// Fast EWMA volatility signal snapshot
    pub vol_fast: f64,
    /// Slow EWMA volatility signal snapshot
    pub vol_slow: f64,
}

/// Appends JSON Lines entries to a file for paper trading audit trail (SIM-06).
///
/// Uses a 16KB BufWriter for batched writes. Flushes every 100 entries
/// or on explicit `flush()` call.
pub struct TradeLogger {
    writer: BufWriter<File>,
    entry_count: u64,
}

impl TradeLogger {
    /// Create a new TradeLogger writing to the given path.
    ///
    /// Opens the file in append mode (creates if it does not exist).
    /// Uses a 16KB BufWriter for write batching.
    pub fn new(path: &Path) -> std::io::Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        let writer = BufWriter::with_capacity(16 * 1024, file);
        Ok(Self {
            writer,
            entry_count: 0,
        })
    }

    /// Log a single entry as a JSON line.
    ///
    /// Serializes the entry to JSON, writes it as a single line with a newline terminator.
    /// Flushes the buffer every 100 entries for batched writes.
    pub fn log(&mut self, entry: &TradeLogEntry) -> std::io::Result<()> {
        let json = serde_json::to_string(entry)
            .map_err(std::io::Error::other)?;
        self.writer.write_all(json.as_bytes())?;
        self.writer.write_all(b"\n")?;
        self.entry_count += 1;

        // Flush every 100 entries for batched writes
        if self.entry_count.is_multiple_of(100) {
            self.writer.flush()?;
        }

        Ok(())
    }

    /// Explicit flush of the write buffer.
    pub fn flush(&mut self) -> std::io::Result<()> {
        self.writer.flush()
    }

    /// Total number of entries logged.
    pub fn entry_count(&self) -> u64 {
        self.entry_count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn test_log_roundtrip() {
        // Create a temp file
        let dir = std::env::temp_dir();
        let path = dir.join("test_paper_trade_log.jsonl");

        // Clean up from previous runs
        let _ = std::fs::remove_file(&path);

        {
            let mut logger = TradeLogger::new(&path).expect("failed to create logger");

            let entry = TradeLogEntry {
                timestamp_ms: 1672304484978,
                event_type: "FILL".to_string(),
                order_id: "paper_0".to_string(),
                side: "Buy".to_string(),
                price_ticks: 165785,
                qty_lots: 1,
                position_after: 1,
                realized_pnl_ticks: 0,
                unrealized_pnl_ticks: 0,
                microprice: 165785.5,
                raw_ofi: 0.123,
                vol_fast: 0.0045,
                vol_slow: 0.0032,
            };

            logger.log(&entry).expect("failed to log entry");
            logger.flush().expect("failed to flush");
            assert_eq!(logger.entry_count(), 1);
        }

        // Read back and verify
        let mut contents = String::new();
        File::open(&path)
            .expect("failed to open log file")
            .read_to_string(&mut contents)
            .expect("failed to read log file");

        // Should be valid JSON
        let parsed: serde_json::Value =
            serde_json::from_str(contents.trim()).expect("failed to parse JSON");

        assert_eq!(parsed["event_type"], "FILL");
        assert_eq!(parsed["order_id"], "paper_0");
        assert_eq!(parsed["side"], "Buy");
        assert_eq!(parsed["price_ticks"], 165785);
        assert_eq!(parsed["qty_lots"], 1);
        assert_eq!(parsed["position_after"], 1);
        assert_eq!(parsed["realized_pnl_ticks"], 0);
        assert_eq!(parsed["timestamp_ms"], 1672304484978u64);

        // Clean up
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_multiple_entries_appended() {
        let dir = std::env::temp_dir();
        let path = dir.join("test_paper_trade_log_multi.jsonl");
        let _ = std::fs::remove_file(&path);

        {
            let mut logger = TradeLogger::new(&path).expect("failed to create logger");

            for i in 0..3 {
                let entry = TradeLogEntry {
                    timestamp_ms: 1000 + i,
                    event_type: "ORDER".to_string(),
                    order_id: format!("paper_{}", i),
                    side: "Buy".to_string(),
                    price_ticks: 100 + i as i64,
                    qty_lots: 1,
                    position_after: 0,
                    realized_pnl_ticks: 0,
                    unrealized_pnl_ticks: 0,
                    microprice: 100.5,
                    raw_ofi: 0.0,
                    vol_fast: 0.0,
                    vol_slow: 0.0,
                };
                logger.log(&entry).expect("failed to log");
            }
            logger.flush().expect("failed to flush");
            assert_eq!(logger.entry_count(), 3);
        }

        // Read back and verify 3 lines
        let contents = std::fs::read_to_string(&path).expect("failed to read");
        let lines: Vec<&str> = contents.trim().lines().collect();
        assert_eq!(lines.len(), 3);

        // Each line should be valid JSON
        for line in &lines {
            let _: serde_json::Value = serde_json::from_str(line).expect("invalid JSON line");
        }

        let _ = std::fs::remove_file(&path);
    }
}
