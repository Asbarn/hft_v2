use serde::Deserialize;

/// Top-level Bybit V5 WebSocket message (generic).
///
/// This is a "catch-all" struct -- not every field is present in every message type.
/// Subscription responses have `op` and `success`. Data messages have `topic`, `type`, and `data`.
/// The `data` field is a generic JSON value; callers use typed accessors to extract
/// the appropriate struct based on the topic.
#[derive(Debug, Deserialize)]
pub struct WsMessage {
    /// Topic string, e.g., "orderbook.50.BTCUSDT", "publicTrade.BTCUSDT", "tickers.BTCUSDT"
    pub topic: Option<String>,
    /// Message type: "snapshot" or "delta" (present on data messages)
    #[serde(rename = "type")]
    pub msg_type: Option<String>,
    /// System timestamp in milliseconds (present on data messages)
    pub ts: Option<u64>,
    /// Matching engine timestamp in milliseconds (present on data messages)
    pub cts: Option<u64>,
    /// Generic data payload (orderbook, trade, or ticker depending on topic)
    pub data: Option<serde_json::Value>,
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

/// Trade data from Bybit V5 public trade stream.
/// Each WebSocket message contains an array of trades in the `data` field.
#[derive(Debug, Deserialize)]
pub struct TradeData {
    /// Execution timestamp in milliseconds
    #[serde(rename = "T")]
    pub timestamp: u64,
    /// Symbol name
    pub s: String,
    /// Taker side: "Buy" or "Sell"
    #[serde(rename = "S")]
    pub side: String,
    /// Trade volume (quantity)
    pub v: String,
    /// Trade price
    pub p: String,
    /// Trade ID
    pub i: String,
    /// Whether this is a block trade
    #[serde(rename = "BT")]
    pub is_block_trade: bool,
    /// Sequence number
    pub seq: u64,
    /// Tick direction (e.g., "PlusTick", "MinusTick")
    #[serde(rename = "L")]
    pub tick_direction: Option<String>,
}

/// Ticker data from Bybit V5 ticker stream.
/// Snapshot contains all fields; delta contains only changed fields (rest are None).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TickerData {
    pub symbol: Option<String>,
    pub last_price: Option<String>,
    pub mark_price: Option<String>,
    pub index_price: Option<String>,
    pub bid1_price: Option<String>,
    pub bid1_size: Option<String>,
    pub ask1_price: Option<String>,
    pub ask1_size: Option<String>,
    pub funding_rate: Option<String>,
    pub next_funding_time: Option<String>,
    pub open_interest: Option<String>,
    pub volume24h: Option<String>,
    pub turnover24h: Option<String>,
    pub high_price24h: Option<String>,
    pub low_price24h: Option<String>,
    pub prev_price24h: Option<String>,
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

    /// Returns true if this is a trade message (publicTrade.* topic).
    pub fn is_trade(&self) -> bool {
        self.topic
            .as_ref()
            .is_some_and(|t| t.starts_with("publicTrade."))
    }

    /// Returns true if this is a ticker message (tickers.* topic).
    pub fn is_ticker(&self) -> bool {
        self.topic
            .as_ref()
            .is_some_and(|t| t.starts_with("tickers."))
    }

    /// Returns true if this is an orderbook message (orderbook.* topic).
    pub fn is_orderbook(&self) -> bool {
        self.topic
            .as_ref()
            .is_some_and(|t| t.starts_with("orderbook."))
    }

    /// Try to parse the data field as OrderbookData.
    pub fn as_orderbook_data(&self) -> Option<OrderbookData> {
        self.data
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
    }

    /// Try to parse the data field as Vec<TradeData>.
    pub fn as_trade_data(&self) -> Option<Vec<TradeData>> {
        self.data
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
    }

    /// Try to parse the data field as TickerData.
    pub fn as_ticker_data(&self) -> Option<TickerData> {
        self.data
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
    }

    /// Returns true if this is a server-restart snapshot (u=1).
    /// On server restart, the entire book must be re-initialized.
    pub fn is_server_restart(&self) -> bool {
        self.is_snapshot() && self.as_orderbook_data().is_some_and(|d| d.u == 1)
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
        assert!(msg.is_orderbook());
        assert!(!msg.is_trade());
        assert!(!msg.is_ticker());

        let data = msg.as_orderbook_data().expect("missing orderbook data");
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
        assert!(msg.is_orderbook());

        let data = msg.as_orderbook_data().expect("missing orderbook data");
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

    #[test]
    fn test_parse_trade_message() {
        let json = r#"{
            "topic": "publicTrade.BTCUSDT",
            "type": "snapshot",
            "ts": 1672304484978,
            "data": [
                {
                    "T": 1672304484978,
                    "s": "BTCUSDT",
                    "S": "Buy",
                    "v": "0.001",
                    "p": "16578.50",
                    "L": "PlusTick",
                    "i": "2100000000004963273",
                    "BT": false,
                    "seq": 7961638724
                }
            ]
        }"#;

        let msg: WsMessage = serde_json::from_str(json).expect("failed to parse trade message");
        assert!(msg.is_trade());
        assert!(!msg.is_orderbook());
        assert!(!msg.is_ticker());

        let trades = msg.as_trade_data().expect("failed to parse trade data");
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].timestamp, 1672304484978);
        assert_eq!(trades[0].s, "BTCUSDT");
        assert_eq!(trades[0].side, "Buy");
        assert_eq!(trades[0].v, "0.001");
        assert_eq!(trades[0].p, "16578.50");
        assert_eq!(trades[0].i, "2100000000004963273");
        assert!(!trades[0].is_block_trade);
        assert_eq!(trades[0].seq, 7961638724);
        assert_eq!(trades[0].tick_direction.as_deref(), Some("PlusTick"));
    }

    #[test]
    fn test_parse_ticker_snapshot() {
        let json = r#"{
            "topic": "tickers.BTCUSDT",
            "type": "snapshot",
            "ts": 1672304484978,
            "cs": 400061487,
            "data": {
                "symbol": "BTCUSDT",
                "lastPrice": "16578.50",
                "markPrice": "16578.32",
                "indexPrice": "16578.00",
                "bid1Price": "16578.00",
                "bid1Size": "0.012",
                "ask1Price": "16578.50",
                "ask1Size": "0.008",
                "fundingRate": "0.0001",
                "nextFundingTime": "1672329600000",
                "openInterest": "49053.262",
                "volume24h": "2908.373",
                "turnover24h": "48169232.22",
                "highPrice24h": "16700.00",
                "lowPrice24h": "16400.00",
                "prevPrice24h": "16500.00"
            }
        }"#;

        let msg: WsMessage = serde_json::from_str(json).expect("failed to parse ticker snapshot");
        assert!(msg.is_ticker());
        assert!(!msg.is_orderbook());
        assert!(!msg.is_trade());

        let ticker = msg.as_ticker_data().expect("failed to parse ticker data");
        assert_eq!(ticker.symbol.as_deref(), Some("BTCUSDT"));
        assert_eq!(ticker.last_price.as_deref(), Some("16578.50"));
        assert_eq!(ticker.mark_price.as_deref(), Some("16578.32"));
        assert_eq!(ticker.index_price.as_deref(), Some("16578.00"));
        assert_eq!(ticker.bid1_price.as_deref(), Some("16578.00"));
        assert_eq!(ticker.bid1_size.as_deref(), Some("0.012"));
        assert_eq!(ticker.ask1_price.as_deref(), Some("16578.50"));
        assert_eq!(ticker.ask1_size.as_deref(), Some("0.008"));
        assert_eq!(ticker.funding_rate.as_deref(), Some("0.0001"));
        assert_eq!(ticker.next_funding_time.as_deref(), Some("1672329600000"));
        assert_eq!(ticker.open_interest.as_deref(), Some("49053.262"));
        assert_eq!(ticker.volume24h.as_deref(), Some("2908.373"));
    }

    #[test]
    fn test_parse_ticker_delta() {
        let json = r#"{
            "topic": "tickers.BTCUSDT",
            "type": "delta",
            "ts": 1672304484980,
            "cs": 400061488,
            "data": {
                "symbol": "BTCUSDT",
                "lastPrice": "16579.00",
                "bid1Price": "16578.50",
                "bid1Size": "0.015"
            }
        }"#;

        let msg: WsMessage = serde_json::from_str(json).expect("failed to parse ticker delta");
        assert!(msg.is_ticker());
        assert!(msg.is_delta());

        let ticker = msg
            .as_ticker_data()
            .expect("failed to parse ticker delta data");
        assert_eq!(ticker.symbol.as_deref(), Some("BTCUSDT"));
        assert_eq!(ticker.last_price.as_deref(), Some("16579.00"));
        assert_eq!(ticker.bid1_price.as_deref(), Some("16578.50"));
        assert_eq!(ticker.bid1_size.as_deref(), Some("0.015"));
        // Delta: most fields are None
        assert!(ticker.mark_price.is_none());
        assert!(ticker.funding_rate.is_none());
        assert!(ticker.open_interest.is_none());
    }
}
