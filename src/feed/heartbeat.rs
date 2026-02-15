use futures_util::SinkExt;
use tokio::time::{interval, Duration};
use tokio_tungstenite::tungstenite::protocol::Message;

/// Send heartbeat pings every 20 seconds on the given WebSocket sink.
///
/// Returns when the sink errors (connection dropped).
/// The ping format follows Bybit V5 protocol: `{"req_id":"hb_{seq}","op":"ping"}`
pub async fn heartbeat_loop<S>(mut sink: S)
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let mut ticker = interval(Duration::from_secs(20));
    let mut seq: u64 = 0;
    loop {
        ticker.tick().await;
        seq += 1;
        let ping = format!(r#"{{"req_id":"hb_{}","op":"ping"}}"#, seq);
        tracing::debug!(seq, "Sending heartbeat ping");
        if sink.send(Message::text(ping)).await.is_err() {
            tracing::warn!("Heartbeat send failed, connection likely dropped");
            break;
        }
    }
}
