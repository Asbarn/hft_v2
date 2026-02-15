use anyhow::Result;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Stores the computed offset between local time and Bybit server time.
/// offset_ms = server_time_ms - local_time_ms
/// To get "server-aligned" timestamp: local_now_ms + offset_ms
static CLOCK_OFFSET_MS: AtomicI64 = AtomicI64::new(0);

/// Get current timestamp adjusted for Bybit server clock.
pub fn server_time_ms() -> u64 {
    let local = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock before unix epoch")
        .as_millis() as i64;
    let offset = CLOCK_OFFSET_MS.load(Ordering::Relaxed);
    (local + offset) as u64
}

/// Synchronize local clock with Bybit server time.
///
/// Calls `GET /v5/market/time` and computes the offset.
/// Should be called at startup and periodically (every ~5-10 minutes).
pub async fn sync_clock(rest_url: &str) -> Result<i64> {
    let client = reqwest::Client::new();
    let url = format!("{}/v5/market/time", rest_url);

    let before_ms = now_ms();
    let resp: serde_json::Value = client.get(&url).send().await?.json().await?;
    let after_ms = now_ms();

    let time_nano = resp["result"]["timeNano"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing timeNano in /v5/market/time response"))?;
    let server_time_ms = time_nano.parse::<i64>()? / 1_000_000;

    // Estimate one-way latency as half round-trip
    let rtt_ms = after_ms - before_ms;
    let local_at_server = before_ms + rtt_ms / 2;
    let offset_ms = server_time_ms - local_at_server;

    CLOCK_OFFSET_MS.store(offset_ms, Ordering::Relaxed);

    tracing::info!(
        server_time_ms,
        local_time_ms = local_at_server,
        offset_ms,
        rtt_ms,
        "Clock synchronized with Bybit"
    );

    Ok(offset_ms)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock before unix epoch")
        .as_millis() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_server_time_with_zero_offset() {
        // With default offset (0), server_time_ms() should be approximately
        // equal to SystemTime::now() in milliseconds.
        CLOCK_OFFSET_MS.store(0, Ordering::Relaxed);

        let local = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before unix epoch")
            .as_millis() as u64;
        let server = server_time_ms();

        // Should be within 1ms of each other
        let diff = if server > local {
            server - local
        } else {
            local - server
        };
        assert!(
            diff < 10,
            "server_time_ms() with zero offset should be close to local time, diff={}ms",
            diff
        );
    }

    #[test]
    fn test_server_time_with_positive_offset() {
        CLOCK_OFFSET_MS.store(500, Ordering::Relaxed);

        let local = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before unix epoch")
            .as_millis() as u64;
        let server = server_time_ms();

        // Should be approximately local + 500ms
        let diff = server.wrapping_sub(local);
        assert!(
            (490..510).contains(&diff),
            "server_time_ms() with +500ms offset should be ~500ms ahead, diff={}ms",
            diff
        );

        // Reset offset
        CLOCK_OFFSET_MS.store(0, Ordering::Relaxed);
    }
}
