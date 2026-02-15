use std::fs::OpenOptions;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::SystemTime;

/// Append-only binary message logger.
///
/// Each message is written as:
///   [8 bytes: timestamp_nanos LE][4 bytes: msg_len LE][msg_len bytes: raw_message]
///
/// This format enables fast sequential replay: read the header (12 bytes),
/// then read exactly msg_len bytes for the payload. Nanosecond timestamps
/// allow precise inter-message timing reconstruction.
pub struct RawMessageLogger {
    writer: BufWriter<std::fs::File>,
}

impl RawMessageLogger {
    /// Open or create the log file at the given path.
    /// Creates parent directories if they do not exist.
    pub fn new(path: &Path) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        Ok(Self {
            writer: BufWriter::with_capacity(64 * 1024, file),
        })
    }

    /// Log a raw WebSocket message with nanosecond timestamp.
    /// Format: [8B timestamp_nanos LE][4B msg_len LE][msg_len B raw_message]
    pub fn log_message(&mut self, raw: &[u8]) -> std::io::Result<()> {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("time before epoch")
            .as_nanos() as u64;
        self.writer.write_all(&nanos.to_le_bytes())?;
        self.writer.write_all(&(raw.len() as u32).to_le_bytes())?;
        self.writer.write_all(raw)?;
        Ok(())
    }

    /// Flush the internal buffer to disk.
    pub fn flush(&mut self) -> std::io::Result<()> {
        self.writer.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn test_raw_log_write_read() {
        let dir = std::env::temp_dir().join("hft_v2_test_raw_log");
        let path = dir.join("test.bin");

        // Clean up from previous runs
        let _ = std::fs::remove_file(&path);

        {
            let mut logger = RawMessageLogger::new(&path).expect("failed to create logger");
            logger
                .log_message(b"hello world")
                .expect("failed to log message");
            logger.flush().expect("failed to flush");
        }

        // Read back and verify
        let mut file = std::fs::File::open(&path).expect("failed to open log file");
        let mut buf = Vec::new();
        file.read_to_end(&mut buf).expect("failed to read log file");

        // Expected: 8B timestamp + 4B length + 11B payload = 23 bytes
        assert_eq!(buf.len(), 23);

        // Verify timestamp is a reasonable nanosecond value (> year 2020)
        let ts_nanos = u64::from_le_bytes(buf[0..8].try_into().unwrap());
        assert!(ts_nanos > 1_577_836_800_000_000_000); // 2020-01-01 in nanos

        // Verify length field
        let msg_len = u32::from_le_bytes(buf[8..12].try_into().unwrap());
        assert_eq!(msg_len, 11);

        // Verify payload
        assert_eq!(&buf[12..23], b"hello world");

        // Clean up
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }
}
