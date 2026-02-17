use anyhow::{anyhow, Result};
use hmac::{Hmac, Mac};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// Authenticated REST client for Bybit V5 API.
///
/// Handles HMAC-SHA256 signing, timestamp injection, and recv_window for all
/// authenticated API calls. All order operations go through this client.
pub struct BybitRestClient {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
    api_secret: String,
    recv_window: u64,
}

/// Generic Bybit V5 API response wrapper.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiResponse<T> {
    pub ret_code: i32,
    pub ret_msg: String,
    pub result: T,
    pub time: u64,
}

// -- Request types --

/// Request body for POST /v5/order/create.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceOrderRequest {
    pub category: &'static str,
    pub symbol: String,
    pub side: String,
    pub order_type: String,
    pub qty: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_in_force: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_link_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reduce_only: Option<bool>,
    pub position_idx: u8,
}

/// Request body for POST /v5/order/amend.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AmendOrderRequest {
    pub category: &'static str,
    pub symbol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_link_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qty: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<String>,
}

/// Request body for POST /v5/order/cancel-all.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelAllRequest {
    pub category: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settle_coin: Option<String>,
}

/// Request body for POST /v5/order/cancel.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelOrderRequest {
    pub category: &'static str,
    pub symbol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_link_id: Option<String>,
}

// -- Response types --

/// Response result from POST /v5/order/create.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceOrderResponse {
    pub order_id: String,
    pub order_link_id: String,
}

/// Response result from POST /v5/order/amend.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AmendOrderResponse {
    pub order_id: String,
    pub order_link_id: String,
}

/// Response result from POST /v5/order/cancel.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelOrderResponse {
    pub order_id: String,
    pub order_link_id: String,
}

/// Position information from GET /v5/position/list.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionInfo {
    pub symbol: String,
    pub side: String,
    pub size: String,
    pub avg_price: String,
    pub position_value: String,
    pub unrealised_pnl: String,
    pub leverage: String,
}

/// Container for position list result.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionListResult {
    pub list: Vec<PositionInfo>,
}

/// Open order information from GET /v5/order/realtime.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenOrderInfo {
    pub order_id: String,
    pub order_link_id: String,
    pub symbol: String,
    pub side: String,
    pub order_type: String,
    pub price: String,
    pub qty: String,
    pub cum_exec_qty: String,
    pub order_status: String,
}

/// Container for open orders result.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenOrderListResult {
    pub list: Vec<OpenOrderInfo>,
}

/// Wallet balance information from GET /v5/account/wallet-balance.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalletBalanceInfo {
    /// Account initial margin rate (string, e.g., "0.016328").
    #[serde(rename = "accountIMRate", default)]
    pub account_im_rate: String,
    /// Account maintenance margin rate (string).
    #[serde(rename = "accountMMRate", default)]
    pub account_mm_rate: String,
    /// Total equity in account currency.
    #[serde(default)]
    pub total_equity: String,
}

/// Container for wallet balance result.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalletBalanceResult {
    pub list: Vec<WalletBalanceInfo>,
}

/// Parsed wallet balance for engine consumption.
#[derive(Debug)]
pub struct WalletBalance {
    pub im_rate: f64,
    pub mm_rate: f64,
    pub equity: f64,
}

/// Request body for POST /v5/order/disconnected-cancel-all (DCP).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DcpRequest {
    pub time_window: u64,
}

/// Response result from POST /v5/order/disconnected-cancel-all.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DcpResponse {}

/// Response result from POST /v5/order/cancel-all.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelAllResponse {
    pub list: Vec<CancelAllItem>,
}

/// Individual cancelled order in cancel-all response.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelAllItem {
    pub order_id: String,
    pub order_link_id: String,
}

impl BybitRestClient {
    /// Create a new authenticated REST client.
    pub fn new(
        base_url: String,
        api_key: String,
        api_secret: String,
        recv_window: u64,
    ) -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url,
            api_key,
            api_secret,
            recv_window,
        }
    }

    /// Two-phase API response parsing: checks retCode/retMsg first, then
    /// deserializes the typed result. Prevents deserialization failures when
    /// Bybit returns errors with empty result objects (`{}`).
    async fn parse_response<T: DeserializeOwned>(
        resp: reqwest::Response,
        method: &str,
    ) -> Result<T> {
        let text = resp
            .text()
            .await
            .map_err(|e| anyhow!("{}: failed to read response body: {}", method, e))?;

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ErrorCheck {
            ret_code: i32,
            ret_msg: String,
        }

        let check: ErrorCheck = serde_json::from_str(&text).map_err(|e| {
            anyhow!(
                "{}: malformed response: {} (body: {})",
                method,
                e,
                &text[..text.len().min(200)]
            )
        })?;

        if check.ret_code != 0 {
            return Err(anyhow!(
                "{} failed: retCode={}, retMsg={}",
                method,
                check.ret_code,
                check.ret_msg
            ));
        }

        let full: ApiResponse<T> = serde_json::from_str(&text).map_err(|e| {
            anyhow!(
                "{}: result parse error: {} (body: {})",
                method,
                e,
                &text[..text.len().min(200)]
            )
        })?;

        Ok(full.result)
    }

    /// Compute HMAC-SHA256 signature for a Bybit V5 API request.
    ///
    /// Signing string format: `{timestamp_ms}{api_key}{recv_window}{payload}`
    /// where payload is the JSON body (POST) or query string (GET).
    pub fn sign(&self, timestamp_ms: u64, payload: &str) -> String {
        let sign_str = format!(
            "{}{}{}{}",
            timestamp_ms, self.api_key, self.recv_window, payload
        );
        let mut mac = HmacSha256::new_from_slice(self.api_secret.as_bytes())
            .expect("HMAC can take key of any size");
        mac.update(sign_str.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    /// Place a new order via POST /v5/order/create.
    pub async fn place_order(
        &self,
        request: &PlaceOrderRequest,
    ) -> Result<PlaceOrderResponse> {
        let timestamp = crate::feed::clock::server_time_ms();
        let body = serde_json::to_string(request)?;
        let signature = self.sign(timestamp, &body);

        let resp = self
            .client
            .post(format!("{}/v5/order/create", self.base_url))
            .header("X-BAPI-API-KEY", &self.api_key)
            .header("X-BAPI-TIMESTAMP", timestamp.to_string())
            .header("X-BAPI-SIGN", &signature)
            .header("X-BAPI-RECV-WINDOW", self.recv_window.to_string())
            .header("Content-Type", "application/json")
            .body(body)
            .send()
            .await?;

        Self::parse_response(resp, "place_order").await
    }

    /// Amend an existing order via POST /v5/order/amend.
    pub async fn amend_order(
        &self,
        request: &AmendOrderRequest,
    ) -> Result<AmendOrderResponse> {
        let timestamp = crate::feed::clock::server_time_ms();
        let body = serde_json::to_string(request)?;
        let signature = self.sign(timestamp, &body);

        let resp = self
            .client
            .post(format!("{}/v5/order/amend", self.base_url))
            .header("X-BAPI-API-KEY", &self.api_key)
            .header("X-BAPI-TIMESTAMP", timestamp.to_string())
            .header("X-BAPI-SIGN", &signature)
            .header("X-BAPI-RECV-WINDOW", self.recv_window.to_string())
            .header("Content-Type", "application/json")
            .body(body)
            .send()
            .await?;

        Self::parse_response(resp, "amend_order").await
    }

    /// Cancel an order via POST /v5/order/cancel.
    pub async fn cancel_order(
        &self,
        request: &CancelOrderRequest,
    ) -> Result<CancelOrderResponse> {
        let timestamp = crate::feed::clock::server_time_ms();
        let body = serde_json::to_string(request)?;
        let signature = self.sign(timestamp, &body);

        let resp = self
            .client
            .post(format!("{}/v5/order/cancel", self.base_url))
            .header("X-BAPI-API-KEY", &self.api_key)
            .header("X-BAPI-TIMESTAMP", timestamp.to_string())
            .header("X-BAPI-SIGN", &signature)
            .header("X-BAPI-RECV-WINDOW", self.recv_window.to_string())
            .header("Content-Type", "application/json")
            .body(body)
            .send()
            .await?;

        Self::parse_response(resp, "cancel_order").await
    }

    /// Get positions for a symbol via GET /v5/position/list.
    pub async fn get_positions(&self, symbol: &str) -> Result<Vec<PositionInfo>> {
        let query = format!("category=linear&symbol={}", symbol);
        let timestamp = crate::feed::clock::server_time_ms();
        let signature = self.sign(timestamp, &query);

        let resp = self
            .client
            .get(format!("{}/v5/position/list?{}", self.base_url, query))
            .header("X-BAPI-API-KEY", &self.api_key)
            .header("X-BAPI-TIMESTAMP", timestamp.to_string())
            .header("X-BAPI-SIGN", &signature)
            .header("X-BAPI-RECV-WINDOW", self.recv_window.to_string())
            .send()
            .await?;

        let result: PositionListResult =
            Self::parse_response(resp, "get_positions").await?;
        Ok(result.list)
    }

    /// Get open orders for a symbol via GET /v5/order/realtime.
    pub async fn get_open_orders(&self, symbol: &str) -> Result<Vec<OpenOrderInfo>> {
        let query = format!("category=linear&symbol={}", symbol);
        let timestamp = crate::feed::clock::server_time_ms();
        let signature = self.sign(timestamp, &query);

        let resp = self
            .client
            .get(format!("{}/v5/order/realtime?{}", self.base_url, query))
            .header("X-BAPI-API-KEY", &self.api_key)
            .header("X-BAPI-TIMESTAMP", timestamp.to_string())
            .header("X-BAPI-SIGN", &signature)
            .header("X-BAPI-RECV-WINDOW", self.recv_window.to_string())
            .send()
            .await?;

        let result: OpenOrderListResult =
            Self::parse_response(resp, "get_open_orders").await?;
        Ok(result.list)
    }

    /// Cancel all open orders for a symbol via POST /v5/order/cancel-all.
    ///
    /// Cancels up to 500 orders atomically in a single API call.
    /// Critical for kill switch: ensures all resting orders are pulled immediately.
    /// Retries up to 3 times with exponential backoff on transient failures.
    pub async fn cancel_all_orders(&self, symbol: &str) -> Result<()> {
        let mut last_err = None;

        for attempt in 0..3u32 {
            if attempt > 0 {
                let delay_ms = 100 * (1 << (attempt - 1)); // 100ms, 200ms
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms as u64)).await;
                tracing::warn!(
                    attempt = attempt + 1,
                    delay_ms = delay_ms,
                    "Retrying cancel_all_orders"
                );
            }

            let request = CancelAllRequest {
                category: "linear",
                symbol: Some(symbol.to_string()),
                settle_coin: None,
            };

            let timestamp = crate::feed::clock::server_time_ms();
            let body = match serde_json::to_string(&request) {
                Ok(b) => b,
                Err(e) => return Err(e.into()),
            };
            let signature = self.sign(timestamp, &body);

            let resp = match self
                .client
                .post(format!("{}/v5/order/cancel-all", self.base_url))
                .header("X-BAPI-API-KEY", &self.api_key)
                .header("X-BAPI-TIMESTAMP", timestamp.to_string())
                .header("X-BAPI-SIGN", &signature)
                .header("X-BAPI-RECV-WINDOW", self.recv_window.to_string())
                .header("Content-Type", "application/json")
                .body(body)
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    last_err = Some(anyhow!("cancel_all_orders network error: {}", e));
                    continue;
                }
            };

            let text = match resp.text().await {
                Ok(t) => t,
                Err(e) => {
                    last_err = Some(anyhow!("cancel_all_orders read error: {}", e));
                    continue;
                }
            };

            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct ErrorCheck {
                ret_code: i32,
                ret_msg: String,
            }

            let check: ErrorCheck = match serde_json::from_str(&text) {
                Ok(c) => c,
                Err(e) => {
                    last_err = Some(anyhow!(
                        "cancel_all_orders parse error: {} (body: {})",
                        e,
                        &text[..text.len().min(200)]
                    ));
                    continue;
                }
            };

            if check.ret_code != 0 {
                // "Order does not exist" -- nothing to cancel, treat as success
                if check.ret_code == 110001 {
                    return Ok(());
                }
                last_err = Some(anyhow!(
                    "cancel_all_orders failed: retCode={}, retMsg={}",
                    check.ret_code,
                    check.ret_msg
                ));
                continue;
            }

            let cancelled_count =
                serde_json::from_str::<ApiResponse<CancelAllResponse>>(&text)
                    .map(|r| r.result.list.len())
                    .unwrap_or(0);

            tracing::info!(
                symbol = symbol,
                cancelled_count = cancelled_count,
                "All orders cancelled for {}", symbol
            );

            return Ok(());
        }

        Err(last_err.unwrap_or_else(|| anyhow!("cancel_all_orders failed after 3 attempts")))
    }

    /// Configure Bybit Disconnect Cancel All (DCP).
    ///
    /// POST /v5/order/disconnected-cancel-all
    /// When the private WebSocket disconnects for longer than `time_window` seconds,
    /// all resting orders are automatically cancelled by the exchange server.
    /// This is a server-side safety net for connectivity failures.
    pub async fn set_dcp(&self, time_window: u64) -> Result<()> {
        let request = DcpRequest { time_window };
        let timestamp = crate::feed::clock::server_time_ms();
        let body = serde_json::to_string(&request)?;
        let signature = self.sign(timestamp, &body);

        let resp = self
            .client
            .post(format!(
                "{}/v5/order/disconnected-cancel-all",
                self.base_url
            ))
            .header("X-BAPI-API-KEY", &self.api_key)
            .header("X-BAPI-TIMESTAMP", timestamp.to_string())
            .header("X-BAPI-SIGN", &signature)
            .header("X-BAPI-RECV-WINDOW", self.recv_window.to_string())
            .header("Content-Type", "application/json")
            .body(body)
            .send()
            .await?;

        Self::parse_response::<DcpResponse>(resp, "set_dcp").await?;

        tracing::info!(
            time_window = time_window,
            "Bybit DCP configured (disconnect-cancel-all)"
        );

        Ok(())
    }

    /// Get wallet balance for margin monitoring via GET /v5/account/wallet-balance.
    ///
    /// Returns parsed IM rate, MM rate, and equity from the first account in the list.
    /// Used to seed MarginMonitor on startup (wallet WS has no snapshot on subscribe).
    /// Best-effort: returns error on failure, caller should continue with defaults.
    pub async fn get_wallet_balance(&self) -> Result<WalletBalance> {
        let query = "accountType=UNIFIED";
        let timestamp = crate::feed::clock::server_time_ms();
        let signature = self.sign(timestamp, query);

        let resp = self
            .client
            .get(format!("{}/v5/account/wallet-balance?{}", self.base_url, query))
            .header("X-BAPI-API-KEY", &self.api_key)
            .header("X-BAPI-TIMESTAMP", timestamp.to_string())
            .header("X-BAPI-SIGN", &signature)
            .header("X-BAPI-RECV-WINDOW", self.recv_window.to_string())
            .send()
            .await?;

        let result: WalletBalanceResult =
            Self::parse_response(resp, "get_wallet_balance").await?;

        let account = result
            .list
            .first()
            .ok_or_else(|| anyhow!("get_wallet_balance: empty account list"))?;

        Ok(WalletBalance {
            im_rate: account.account_im_rate.parse::<f64>().unwrap_or(0.0),
            mm_rate: account.account_mm_rate.parse::<f64>().unwrap_or(0.0),
            equity: account.total_equity.parse::<f64>().unwrap_or(0.0),
        })
    }

    /// Accessor for the base URL (used by strategy loop for position queries).
    pub fn base_url(&self) -> &str {
        &self.base_url
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hmac_signing() {
        // Deterministic test: given known inputs, verify the HMAC-SHA256 output.
        let client = BybitRestClient::new(
            "https://api-demo.bybit.com".to_string(),
            "test_api_key".to_string(),
            "test_api_secret".to_string(),
            5000,
        );

        // Sign string: "1234567890test_api_key5000{\"symbol\":\"BTCUSDT\"}"
        let signature = client.sign(1234567890, r#"{"symbol":"BTCUSDT"}"#);

        // Independently compute expected value:
        // sign_str = "1234567890test_api_key5000{\"symbol\":\"BTCUSDT\"}"
        // HMAC-SHA256(key="test_api_secret", msg=sign_str) -> hex
        let expected = {
            let sign_str = "1234567890test_api_key5000{\"symbol\":\"BTCUSDT\"}";
            let mut mac = HmacSha256::new_from_slice(b"test_api_secret")
                .expect("HMAC key");
            mac.update(sign_str.as_bytes());
            hex::encode(mac.finalize().into_bytes())
        };

        assert_eq!(signature, expected);
        // Verify it's a valid 64-char lowercase hex string
        assert_eq!(signature.len(), 64);
        assert!(signature.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(signature, signature.to_lowercase());
    }

    #[test]
    fn test_hmac_signing_empty_payload() {
        let client = BybitRestClient::new(
            "https://api-demo.bybit.com".to_string(),
            "my_key".to_string(),
            "my_secret".to_string(),
            5000,
        );

        let sig = client.sign(9999999999, "");
        assert_eq!(sig.len(), 64);
        assert!(sig.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn test_hmac_signing_get_query() {
        // GET signing uses query string as payload
        let client = BybitRestClient::new(
            "https://api-demo.bybit.com".to_string(),
            "key123".to_string(),
            "secret456".to_string(),
            5000,
        );

        let sig = client.sign(1700000000000, "category=linear&symbol=BTCUSDT");
        assert_eq!(sig.len(), 64);

        // Same inputs must produce same output (deterministic)
        let sig2 = client.sign(1700000000000, "category=linear&symbol=BTCUSDT");
        assert_eq!(sig, sig2);

        // Different timestamp must produce different signature
        let sig3 = client.sign(1700000000001, "category=linear&symbol=BTCUSDT");
        assert_ne!(sig, sig3);
    }

    #[test]
    fn test_place_order_request_serialization() {
        let request = PlaceOrderRequest {
            category: "linear",
            symbol: "BTCUSDT".to_string(),
            side: "Buy".to_string(),
            order_type: "Limit".to_string(),
            qty: "0.001".to_string(),
            price: Some("69100.00".to_string()),
            time_in_force: Some("GTC".to_string()),
            order_link_id: Some("my_order_1".to_string()),
            reduce_only: None,
            position_idx: 0,
        };

        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"category\":\"linear\""));
        assert!(json.contains("\"symbol\":\"BTCUSDT\""));
        assert!(json.contains("\"side\":\"Buy\""));
        assert!(json.contains("\"orderType\":\"Limit\""));
        assert!(json.contains("\"qty\":\"0.001\""));
        assert!(json.contains("\"price\":\"69100.00\""));
        assert!(json.contains("\"timeInForce\":\"GTC\""));
        assert!(json.contains("\"orderLinkId\":\"my_order_1\""));
        // reduce_only is None, should be skipped
        assert!(!json.contains("reduceOnly"));
    }

    #[test]
    fn test_place_order_request_market_order_no_price() {
        let request = PlaceOrderRequest {
            category: "linear",
            symbol: "BTCUSDT".to_string(),
            side: "Sell".to_string(),
            order_type: "Market".to_string(),
            qty: "0.01".to_string(),
            price: None,
            time_in_force: Some("IOC".to_string()),
            order_link_id: None,
            reduce_only: Some(true),
            position_idx: 0,
        };

        let json = serde_json::to_string(&request).unwrap();
        assert!(!json.contains("\"price\""));
        assert!(!json.contains("\"orderLinkId\""));
        assert!(json.contains("\"reduceOnly\":true"));
    }

    #[test]
    fn test_amend_order_request_serialization() {
        let request = AmendOrderRequest {
            category: "linear",
            symbol: "BTCUSDT".to_string(),
            order_id: None,
            order_link_id: Some("my_order_1".to_string()),
            qty: None,
            price: Some("69200.00".to_string()),
        };

        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"orderLinkId\":\"my_order_1\""));
        assert!(json.contains("\"price\":\"69200.00\""));
        assert!(!json.contains("\"orderId\""));
        assert!(!json.contains("\"qty\""));
    }

    #[test]
    fn test_cancel_order_request_serialization() {
        let request = CancelOrderRequest {
            category: "linear",
            symbol: "BTCUSDT".to_string(),
            order_id: Some("EX_ORDER_123".to_string()),
            order_link_id: None,
        };

        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"orderId\":\"EX_ORDER_123\""));
        assert!(!json.contains("\"orderLinkId\""));
    }

    #[test]
    fn test_cancel_all_request_serialization() {
        let request = CancelAllRequest {
            category: "linear",
            symbol: Some("BTCUSDT".to_string()),
            settle_coin: None,
        };

        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"category\":\"linear\""));
        assert!(json.contains("\"symbol\":\"BTCUSDT\""));
        // settle_coin is None, should be skipped
        assert!(!json.contains("settleCoin"));
    }

    #[test]
    fn test_cancel_all_request_with_settle_coin() {
        let request = CancelAllRequest {
            category: "linear",
            symbol: None,
            settle_coin: Some("USDT".to_string()),
        };

        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"settleCoin\":\"USDT\""));
        assert!(!json.contains("\"symbol\""));
    }

    #[test]
    fn test_api_response_deserialization() {
        let json = r#"{
            "retCode": 0,
            "retMsg": "OK",
            "result": {
                "orderId": "1234567890",
                "orderLinkId": "my_link_id"
            },
            "time": 1700000000000
        }"#;

        let resp: ApiResponse<PlaceOrderResponse> = serde_json::from_str(json).unwrap();
        assert_eq!(resp.ret_code, 0);
        assert_eq!(resp.ret_msg, "OK");
        assert_eq!(resp.result.order_id, "1234567890");
        assert_eq!(resp.result.order_link_id, "my_link_id");
    }

    #[test]
    fn test_wallet_balance_deserialization() {
        let json = r#"{
            "retCode": 0,
            "retMsg": "OK",
            "result": {
                "list": [{
                    "accountIMRate": "0.016328",
                    "accountMMRate": "0.003000",
                    "totalEquity": "10013.00234",
                    "totalWalletBalance": "10000.00000",
                    "totalMarginBalance": "10013.00234",
                    "totalAvailableBalance": "9849.55555",
                    "totalPerpUPL": "13.00234",
                    "totalInitialMargin": "163.44679",
                    "totalMaintenanceMargin": "30.03901",
                    "coin": [],
                    "accountLTV": "",
                    "accountType": "UNIFIED"
                }]
            },
            "time": 1700000000000
        }"#;

        let resp: ApiResponse<WalletBalanceResult> = serde_json::from_str(json).unwrap();
        assert_eq!(resp.ret_code, 0);
        assert_eq!(resp.result.list.len(), 1);
        assert_eq!(resp.result.list[0].account_im_rate, "0.016328");
        assert_eq!(resp.result.list[0].account_mm_rate, "0.003000");
        assert_eq!(resp.result.list[0].total_equity, "10013.00234");
    }

    #[test]
    fn test_position_info_deserialization() {
        let json = r#"{
            "retCode": 0,
            "retMsg": "OK",
            "result": {
                "list": [{
                    "symbol": "BTCUSDT",
                    "side": "Buy",
                    "size": "0.001",
                    "avgPrice": "69000.00",
                    "positionValue": "69.00",
                    "unrealisedPnl": "0.50",
                    "leverage": "10"
                }]
            },
            "time": 1700000000000
        }"#;

        let resp: ApiResponse<PositionListResult> = serde_json::from_str(json).unwrap();
        assert_eq!(resp.ret_code, 0);
        assert_eq!(resp.result.list.len(), 1);
        assert_eq!(resp.result.list[0].symbol, "BTCUSDT");
        assert_eq!(resp.result.list[0].side, "Buy");
        assert_eq!(resp.result.list[0].size, "0.001");
    }

    #[test]
    fn test_dcp_request_serialization() {
        let request = DcpRequest { time_window: 10 };
        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"timeWindow\":10"));
        assert!(!json.contains("\"time_window\""));
    }

    #[test]
    fn test_dcp_response_deserialization() {
        let json = r#"{
            "retCode": 0,
            "retMsg": "OK",
            "result": {},
            "time": 1700000000000
        }"#;

        let resp: ApiResponse<DcpResponse> = serde_json::from_str(json).unwrap();
        assert_eq!(resp.ret_code, 0);
        assert_eq!(resp.ret_msg, "OK");
    }

    #[test]
    fn test_open_order_info_deserialization() {
        let json = r#"{
            "retCode": 0,
            "retMsg": "OK",
            "result": {
                "list": [{
                    "orderId": "abc123",
                    "orderLinkId": "link_1",
                    "symbol": "BTCUSDT",
                    "side": "Buy",
                    "orderType": "Limit",
                    "price": "69000.00",
                    "qty": "0.001",
                    "cumExecQty": "0",
                    "orderStatus": "New"
                }]
            },
            "time": 1700000000000
        }"#;

        let resp: ApiResponse<OpenOrderListResult> = serde_json::from_str(json).unwrap();
        assert_eq!(resp.ret_code, 0);
        assert_eq!(resp.result.list.len(), 1);
        assert_eq!(resp.result.list[0].order_id, "abc123");
        assert_eq!(resp.result.list[0].order_status, "New");
        assert_eq!(resp.result.list[0].price, "69000.00");
    }
}
