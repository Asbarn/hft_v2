use serde::Deserialize;

/// Top-level Bybit V5 WebSocket message.
///
/// This is a "catch-all" struct -- not every field is present in every message type.
/// Subscription responses have `op` and `success`. Orderbook data has `topic`, `type`, and `data`.
#[derive(Debug, Deserialize)]
pub struct WsMessage {
    /// Topic string, e.g., "orderbook.50.BTCUSDT" (present on data messages)
    pub topic: Option<String>,
    /// Message type: "snapshot" or "delta" (present on data messages)
    #[serde(rename = "type")]
    pub msg_type: Option<String>,
    /// System timestamp in milliseconds (present on data messages)
    pub ts: Option<u64>,
    /// Matching engine timestamp in milliseconds (present on data messages)
    pub cts: Option<u64>,
    /// Orderbook data payload (present on orderbook messages)
    pub data: Option<OrderbookData>,
    /// Operation type: "subscribe", "ping" (present on response messages)
    pub op: Option<String>,
    /// Whether the operation succeeded (present on response messages)
    pub success: Option<bool>,
    /// Return message, e.g., "pong" (present on response messages)
    pub ret_msg: Option<String>,
    /// Connection ID (present on response messages)
    pub conn_id: Option<String>,
    /// Request ID that was sent with the original request
    pub req_id: Option<String>,
}

/// Orderbook data payload from Bybit V5 WebSocket.
#[derive(Debug, Deserialize)]
pub struct OrderbookData {
    /// Symbol name, e.g., "BTCUSDT"
    pub s: String,
    /// Bid levels: [[price_string, size_string], ...]
    pub b: Vec<[String; 2]>,
    /// Ask levels: [[price_string, size_string], ...]
    pub a: Vec<[String; 2]>,
    /// Update ID. u=1 means server restart (re-snapshot).
    pub u: u64,
    /// Cross-sequence number for comparing across depth subscriptions
    pub seq: u64,
}

impl WsMessage {
    /// Returns true if this is a pong response to our heartbeat ping.
    pub fn is_pong(&self) -> bool {
        self.op.as_deref() == Some("ping") && self.success == Some(true)
    }

    /// Returns true if this is a subscription response.
    pub fn is_sub_response(&self) -> bool {
        self.op.as_deref() == Some("subscribe")
    }

    /// Returns true if this is a snapshot message (full orderbook).
    pub fn is_snapshot(&self) -> bool {
        self.msg_type.as_deref() == Some("snapshot")
    }

    /// Returns true if this is a delta message (incremental update).
    pub fn is_delta(&self) -> bool {
        self.msg_type.as_deref() == Some("delta")
    }

    /// Returns true if this is a server-restart snapshot (u=1).
    /// On server restart, the entire book must be re-initialized.
    pub fn is_server_restart(&self) -> bool {
        self.is_snapshot() && self.data.as_ref().is_some_and(|d| d.u == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_snapshot_message() {
        let json = r#"{
            "topic": "orderbook.50.BTCUSDT",
            "type": "snapshot",
            "ts": 1672304484978,
            "cts": 1672304484976,
            "data": {
                "s": "BTCUSDT",
                "b": [
                    ["16493.50", "0.006"],
                    ["16493.00", "0.100"]
                ],
                "a": [
                    ["16611.00", "0.029"],
                    ["16612.00", "0.213"]
                ],
                "u": 18521288,
                "seq": 7961638724
            }
        }"#;

        let msg: WsMessage = serde_json::from_str(json).expect("failed to parse snapshot");
        assert_eq!(msg.topic.as_deref(), Some("orderbook.50.BTCUSDT"));
        assert_eq!(msg.msg_type.as_deref(), Some("snapshot"));
        assert_eq!(msg.ts, Some(1672304484978));
        assert_eq!(msg.cts, Some(1672304484976));
        assert!(msg.is_snapshot());
        assert!(!msg.is_delta());
        assert!(!msg.is_pong());
        assert!(!msg.is_sub_response());
        assert!(!msg.is_server_restart());

        let data = msg.data.as_ref().expect("missing data");
        assert_eq!(data.s, "BTCUSDT");
        assert_eq!(data.b.len(), 2);
        assert_eq!(data.a.len(), 2);
        assert_eq!(data.b[0][0], "16493.50");
        assert_eq!(data.b[0][1], "0.006");
        assert_eq!(data.u, 18521288);
        assert_eq!(data.seq, 7961638724);
    }

    #[test]
    fn test_parse_delta_message() {
        let json = r#"{
            "topic": "orderbook.50.BTCUSDT",
            "type": "delta",
            "ts": 1672304484979,
            "cts": 1672304484977,
            "data": {
                "s": "BTCUSDT",
                "b": [
                    ["16493.00", "0.200"]
                ],
                "a": [],
                "u": 18521289,
                "seq": 7961638725
            }
        }"#;

        let msg: WsMessage = serde_json::from_str(json).expect("failed to parse delta");
        assert!(msg.is_delta());
        assert!(!msg.is_snapshot());
        assert!(!msg.is_pong());

        let data = msg.data.as_ref().expect("missing data");
        assert_eq!(data.b.len(), 1);
        assert_eq!(data.a.len(), 0);
        assert_eq!(data.u, 18521289);
    }

    #[test]
    fn test_parse_pong_response() {
        let json = r#"{
            "success": true,
            "ret_msg": "pong",
            "conn_id": "abc123",
            "req_id": "hb_1",
            "op": "ping"
        }"#;

        let msg: WsMessage = serde_json::from_str(json).expect("failed to parse pong");
        assert!(msg.is_pong());
        assert!(!msg.is_sub_response());
        assert!(!msg.is_snapshot());
        assert!(!msg.is_delta());
        assert_eq!(msg.ret_msg.as_deref(), Some("pong"));
        assert_eq!(msg.conn_id.as_deref(), Some("abc123"));
        assert_eq!(msg.req_id.as_deref(), Some("hb_1"));
    }

    #[test]
    fn test_parse_sub_response() {
        let json = r#"{
            "success": true,
            "ret_msg": "",
            "conn_id": "abc123",
            "req_id": "sub_ob",
            "op": "subscribe"
        }"#;

        let msg: WsMessage = serde_json::from_str(json).expect("failed to parse sub response");
        assert!(msg.is_sub_response());
        assert!(!msg.is_pong());
        assert!(msg.success == Some(true));
    }

    #[test]
    fn test_server_restart_detection() {
        let json = r#"{
            "topic": "orderbook.50.BTCUSDT",
            "type": "snapshot",
            "ts": 1672304484978,
            "cts": 1672304484976,
            "data": {
                "s": "BTCUSDT",
                "b": [["16493.50", "0.006"]],
                "a": [["16611.00", "0.029"]],
                "u": 1,
                "seq": 1
            }
        }"#;

        let msg: WsMessage = serde_json::from_str(json).expect("failed to parse restart snapshot");
        assert!(msg.is_snapshot());
        assert!(msg.is_server_restart());
    }
}
