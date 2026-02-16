use anyhow::{anyhow, Result};
use futures_util::{SinkExt, StreamExt};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use sha2::Sha256;
use tokio::sync::mpsc::UnboundedSender;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::protocol::Message;

use crate::risk::margin_monitor::WalletData;

type HmacSha256 = Hmac<Sha256>;

/// Order status update received from the private WebSocket.
///
/// Contains fields relevant for position tracking and QuoteManager reconciliation.
/// Deserialized from the `data` array items in the `order.linear` topic.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderUpdate {
    /// Exchange-assigned order ID.
    pub order_id: String,
    /// Our client-assigned order ID (from OrderIdGenerator).
    pub order_link_id: String,
    /// Trading symbol.
    pub symbol: String,
    /// "Buy" or "Sell".
    pub side: String,
    /// Order status: "New", "PartiallyFilled", "Filled", "Cancelled", "Rejected", etc.
    pub order_status: String,
    /// Cumulative executed quantity (as string, e.g., "0.001").
    #[serde(default)]
    pub cum_exec_qty: String,
    /// Average fill price (as string).
    #[serde(default)]
    pub avg_price: String,
    /// Order quantity.
    #[serde(default)]
    pub qty: String,
    /// Order price.
    #[serde(default)]
    pub price: String,
}

/// Raw private WebSocket message envelope.
#[derive(Debug, Deserialize)]
struct PrivateWsMessage {
    /// "order" for order updates, "auth" for auth response.
    #[serde(default)]
    topic: Option<String>,
    /// Operation type (for auth responses).
    #[serde(default)]
    op: Option<String>,
    /// Success flag (for auth and subscription responses).
    #[serde(default)]
    success: Option<bool>,
    /// Return message (for error context).
    #[serde(default)]
    ret_msg: Option<String>,
    /// Data array containing order updates.
    #[serde(default)]
    data: Option<Vec<serde_json::Value>>,
}

/// Build the authentication message for the Bybit private WebSocket.
///
/// The signing string format for private WS auth differs from REST:
/// `"GET/realtime{expires}"` signed with HMAC-SHA256.
fn build_auth_message(api_key: &str, api_secret: &str) -> String {
    let expires = crate::feed::clock::server_time_ms() + 60_000;

    let sign_str = format!("GET/realtime{}", expires);
    let mut mac = HmacSha256::new_from_slice(api_secret.as_bytes())
        .expect("HMAC can take key of any size");
    mac.update(sign_str.as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());

    serde_json::json!({
        "op": "auth",
        "args": [api_key, expires.to_string(), signature]
    })
    .to_string()
}

/// Connect to the Bybit private WebSocket, authenticate, subscribe to order and wallet updates,
/// and forward messages via the provided channels.
///
/// The `wallet_tx` parameter is optional for backward compatibility. When `Some`, the "wallet"
/// topic is subscribed alongside "order.linear" and WalletData messages are forwarded.
///
/// On disconnect or error, returns so the caller can reconnect (same pattern as public feed).
pub async fn connect_private_ws(
    ws_url: &str,
    api_key: &str,
    api_secret: &str,
    order_tx: UnboundedSender<OrderUpdate>,
    wallet_tx: Option<UnboundedSender<WalletData>>,
) -> Result<()> {
    // 1. Connect
    let (ws_stream, response) = connect_async(ws_url).await?;
    tracing::info!(
        status = %response.status(),
        "Private WebSocket connected"
    );

    let (mut sink, mut stream) = ws_stream.split();

    // 2. Send auth message
    let auth_msg = build_auth_message(api_key, api_secret);
    tracing::debug!("Sending private WS auth");
    sink.send(Message::text(auth_msg)).await?;

    // 3. Wait for auth response
    let auth_timeout = tokio::time::sleep(std::time::Duration::from_secs(10));
    tokio::pin!(auth_timeout);

    loop {
        tokio::select! {
            _ = &mut auth_timeout => {
                return Err(anyhow!("Private WS auth timed out after 10 seconds"));
            }
            msg = stream.next() => {
                match msg {
                    Some(Ok(Message::Text(ref text))) => {
                        if let Ok(parsed) = serde_json::from_str::<PrivateWsMessage>(text)
                            && parsed.op.as_deref() == Some("auth") {
                                if parsed.success == Some(true) {
                                    tracing::info!("Private WebSocket authenticated successfully");
                                    break;
                                } else {
                                    let reason = parsed.ret_msg.unwrap_or_default();
                                    return Err(anyhow!("Private WS auth failed: {}", reason));
                                }
                            }
                    }
                    Some(Ok(Message::Ping(data))) => {
                        let _ = sink.send(Message::Pong(data)).await;
                    }
                    Some(Ok(Message::Close(frame))) => {
                        tracing::warn!(?frame, "Private WS closed during auth");
                        return Err(anyhow!("Private WS closed during auth"));
                    }
                    Some(Err(e)) => {
                        return Err(anyhow!("Private WS error during auth: {}", e));
                    }
                    None => {
                        return Err(anyhow!("Private WS stream ended during auth"));
                    }
                    _ => {}
                }
            }
        }
    }

    // 4. Subscribe to order.linear, dcp (and wallet if wallet_tx provided)
    // DCP subscription is required for the DCP REST endpoint to work.
    // The server sends periodic DCP heartbeats confirming it's active.
    let sub_topics: Vec<&str> = if wallet_tx.is_some() {
        vec!["order.linear", "dcp", "wallet"]
    } else {
        vec!["order.linear", "dcp"]
    };
    let sub_msg = serde_json::json!({
        "op": "subscribe",
        "args": sub_topics
    })
    .to_string();
    tracing::info!(topics = ?sub_topics, "Subscribing to private WS topics");
    sink.send(Message::text(sub_msg)).await?;

    // 5. Message loop: parse incoming messages, extract OrderUpdate, forward via channel
    while let Some(msg_result) = stream.next().await {
        match msg_result {
            Ok(Message::Text(ref text)) => {
                if let Ok(parsed) = serde_json::from_str::<PrivateWsMessage>(text) {
                    // Subscription confirmation
                    if parsed.op.as_deref() == Some("subscribe") {
                        let success = parsed.success.unwrap_or(false);
                        tracing::info!(
                            success,
                            ret_msg = parsed.ret_msg.as_deref().unwrap_or(""),
                            "Private WS subscription response"
                        );
                        continue;
                    }

                    // Topic-based message routing
                    if let Some(topic) = &parsed.topic {
                        if topic == "wallet" {
                            // Wallet margin updates (RISK-11)
                            if let Some(data_array) = parsed.data {
                                for item in data_array {
                                    match serde_json::from_value::<WalletData>(item) {
                                        Ok(wallet_data) => {
                                            if let Some(ref tx) = wallet_tx {
                                                let _ = tx.send(wallet_data);
                                            }
                                        }
                                        Err(e) => {
                                            tracing::warn!(
                                                error = %e,
                                                "Failed to parse WalletData from private WS"
                                            );
                                        }
                                    }
                                }
                            }
                        } else if topic == "dcp" || topic == "dcp.heartbeat" {
                            // DCP heartbeat -- server confirming DCP is active
                            tracing::debug!("DCP heartbeat received");
                        } else if topic == "order.linear" {
                            // Order updates
                            if let Some(data_array) = parsed.data {
                                for item in data_array {
                                    match serde_json::from_value::<OrderUpdate>(item) {
                                        Ok(update) => {
                                            tracing::debug!(
                                                order_link_id = %update.order_link_id,
                                                status = %update.order_status,
                                                cum_exec_qty = %update.cum_exec_qty,
                                                "Private WS order update"
                                            );
                                            if order_tx.send(update).is_err() {
                                                tracing::warn!("Order update channel closed");
                                                return Ok(());
                                            }
                                        }
                                        Err(e) => {
                                            tracing::warn!(
                                                error = %e,
                                                "Failed to parse OrderUpdate from private WS"
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Ok(Message::Ping(data)) => {
                let _ = sink.send(Message::Pong(data)).await;
            }
            Ok(Message::Close(frame)) => {
                tracing::warn!(?frame, "Private WebSocket close frame received");
                break;
            }
            Ok(_) => {} // Pong, Binary, Frame
            Err(e) => {
                tracing::error!(error = %e, "Private WebSocket read error");
                break;
            }
        }
    }

    tracing::info!("Private WebSocket disconnected");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_order_update_deserialization() {
        let json = r#"{
            "orderId": "1234567890",
            "orderLinkId": "1700000000_0",
            "symbol": "BTCUSDT",
            "side": "Buy",
            "orderStatus": "New",
            "cumExecQty": "0",
            "avgPrice": "0",
            "qty": "0.001",
            "price": "69000.00"
        }"#;

        let update: OrderUpdate = serde_json::from_str(json).unwrap();
        assert_eq!(update.order_id, "1234567890");
        assert_eq!(update.order_link_id, "1700000000_0");
        assert_eq!(update.symbol, "BTCUSDT");
        assert_eq!(update.side, "Buy");
        assert_eq!(update.order_status, "New");
        assert_eq!(update.cum_exec_qty, "0");
        assert_eq!(update.qty, "0.001");
        assert_eq!(update.price, "69000.00");
    }

    #[test]
    fn test_order_update_filled() {
        let json = r#"{
            "orderId": "9876543210",
            "orderLinkId": "1700000000_1",
            "symbol": "BTCUSDT",
            "side": "Sell",
            "orderStatus": "Filled",
            "cumExecQty": "0.001",
            "avgPrice": "69100.50",
            "qty": "0.001",
            "price": "69100.00"
        }"#;

        let update: OrderUpdate = serde_json::from_str(json).unwrap();
        assert_eq!(update.order_status, "Filled");
        assert_eq!(update.cum_exec_qty, "0.001");
        assert_eq!(update.avg_price, "69100.50");
    }

    #[test]
    fn test_order_update_missing_optional_fields() {
        // Minimal fields that must be present
        let json = r#"{
            "orderId": "abc",
            "orderLinkId": "def",
            "symbol": "BTCUSDT",
            "side": "Buy",
            "orderStatus": "Cancelled"
        }"#;

        let update: OrderUpdate = serde_json::from_str(json).unwrap();
        assert_eq!(update.order_status, "Cancelled");
        assert_eq!(update.cum_exec_qty, ""); // default
        assert_eq!(update.avg_price, ""); // default
    }

    #[test]
    fn test_build_auth_message_format() {
        let msg = build_auth_message("test_key", "test_secret");
        let parsed: serde_json::Value = serde_json::from_str(&msg).unwrap();

        assert_eq!(parsed["op"], "auth");
        let args = parsed["args"].as_array().unwrap();
        assert_eq!(args.len(), 3);
        assert_eq!(args[0], "test_key");
        // args[1] is expires (string of epoch ms)
        let expires: u64 = args[1].as_str().unwrap().parse().unwrap();
        assert!(expires > 0);
        // args[2] is hex signature (64 chars)
        let sig = args[2].as_str().unwrap();
        assert_eq!(sig.len(), 64);
        assert!(sig.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
