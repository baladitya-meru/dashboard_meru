//! Kite WebSocket client.
//!
//! Connects to `wss://ws.kite.trade`, subscribes the tracked token set on every
//! (re)connect, decodes binary frames via [`crate::parser`], and forwards ticks
//! over an `mpsc` channel. Reconnects with exponential backoff (1s → 30s).
//!
//! Milestone 2 adds **live dynamic subscription**: [`KiteWebSocket::add_subscription`]
//! both records the tokens (so they survive reconnects) and pushes a command that
//! the running read loop applies immediately on the open socket.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio_tungstenite::tungstenite::Message;
use tracing::{error, info, warn};

use crate::auth::KiteAuth;
use crate::parser::parse_packet;
use kite_types::{Tick, TickMode};

const WS_URL: &str = "wss://ws.kite.trade";
const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// A live subscription command: subscribe `tokens` at `mode`.
type SubCmd = (Vec<u64>, TickMode);

pub struct KiteWebSocket {
    auth: Arc<KiteAuth>,
    tick_tx: mpsc::Sender<Tick>,
    /// instrument_token -> desired mode; applied on each (re)connect.
    subscriptions: Arc<RwLock<HashMap<u64, TickMode>>>,
    /// Sender for live subscription commands (applied on the open socket).
    cmd_tx: mpsc::UnboundedSender<SubCmd>,
    /// Receiver, taken once by `run`.
    cmd_rx: Mutex<Option<mpsc::UnboundedReceiver<SubCmd>>>,
}

impl KiteWebSocket {
    pub fn new(auth: Arc<KiteAuth>, tick_tx: mpsc::Sender<Tick>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        Self {
            auth,
            tick_tx,
            subscriptions: Arc::new(RwLock::new(HashMap::new())),
            cmd_tx,
            cmd_rx: Mutex::new(Some(cmd_rx)),
        }
    }

    /// Register tokens to subscribe at the given mode. Records them for reconnects
    /// and, if the socket is open, applies the subscription immediately.
    pub async fn add_subscription(&self, tokens: &[u64], mode: TickMode) {
        if tokens.is_empty() {
            return;
        }
        {
            let mut subs = self.subscriptions.write().await;
            for &t in tokens {
                subs.insert(t, mode);
            }
        }
        // Best-effort live apply; if `run` hasn't started / has ended, the next
        // (re)connect will pick these up from `subscriptions`.
        let _ = self.cmd_tx.send((tokens.to_vec(), mode));
    }

    /// Connect/read loop. Runs until the tick receiver is dropped; reconnects
    /// with exponential backoff on any connection error. Call at most once.
    pub async fn run(&self) -> Result<()> {
        let mut cmd_rx = self
            .cmd_rx
            .lock()
            .await
            .take()
            .context("KiteWebSocket::run called more than once")?;

        let mut backoff = INITIAL_BACKOFF;
        loop {
            match self.connect_and_stream(&mut cmd_rx).await {
                Ok(()) => {
                    backoff = INITIAL_BACKOFF;
                    warn!("ws stream ended; reconnecting");
                }
                Err(e) => {
                    error!("ws error: {e:#}; reconnecting in {backoff:?}");
                }
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(MAX_BACKOFF);
        }
    }

    async fn connect_and_stream(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<SubCmd>,
    ) -> Result<()> {
        let token = self
            .auth
            .current_token()
            .await
            .context("no access token; run refresh-token first")?;
        // Note the path slash before the query: `wss://ws.kite.trade/?...`. Without
        // it the HTTP upgrade request-target is `?api_key=...` (no leading `/`),
        // which Kite rejects with 400 Bad Request.
        let url = format!("{WS_URL}/?api_key={}&access_token={}", self.auth.api_key(), token);

        let (ws_stream, _resp) = tokio_tungstenite::connect_async(url.as_str())
            .await
            .context("ws connect failed")?;
        info!("ws connected to {WS_URL}");
        let (mut write, mut read) = ws_stream.split();

        // (Re)subscribe the full tracked set, then set per-mode.
        {
            let subs = self.subscriptions.read().await;
            if !subs.is_empty() {
                let all: Vec<u64> = subs.keys().copied().collect();
                send_subscribe(&mut write, &all).await?;

                let mut by_mode: HashMap<&'static str, Vec<u64>> = HashMap::new();
                for (&token, &mode) in subs.iter() {
                    by_mode.entry(mode_str(mode)).or_default().push(token);
                }
                for (mode, tokens) in by_mode {
                    send_mode(&mut write, mode, &tokens).await?;
                }
                info!(count = all.len(), "subscribed instruments");
            }
        }

        // Read messages and apply live subscription commands concurrently.
        loop {
            tokio::select! {
                maybe_msg = read.next() => {
                    let Some(msg) = maybe_msg else { break };
                    match msg.context("ws read error")? {
                        Message::Binary(bytes) => match parse_packet(&bytes) {
                            Ok(ticks) => {
                                for tick in ticks {
                                    if self.tick_tx.send(tick).await.is_err() {
                                        warn!("tick receiver dropped; stopping ws");
                                        return Ok(());
                                    }
                                }
                            }
                            Err(e) => warn!("skipping unparseable tick frame: {e:#}"),
                        },
                        Message::Text(txt) => info!("ws message: {txt}"),
                        Message::Ping(payload) => {
                            let _ = write.send(Message::Pong(payload)).await;
                        }
                        Message::Close(frame) => {
                            warn!("ws closed by server: {frame:?}");
                            break;
                        }
                        _ => {}
                    }
                }
                Some((tokens, mode)) = cmd_rx.recv() => {
                    if !tokens.is_empty() {
                        send_subscribe(&mut write, &tokens).await?;
                        send_mode(&mut write, mode_str(mode), &tokens).await?;
                        info!(count = tokens.len(), "live-subscribed instruments");
                    }
                }
            }
        }
        Ok(())
    }
}

/// Send a `subscribe` frame for `tokens`.
async fn send_subscribe<S>(write: &mut S, tokens: &[u64]) -> Result<()>
where
    S: SinkExt<Message> + Unpin,
    <S as futures_util::Sink<Message>>::Error: std::error::Error + Send + Sync + 'static,
{
    write
        .send(Message::Text(
            serde_json::json!({ "a": "subscribe", "v": tokens }).to_string(),
        ))
        .await
        .context("subscribe send failed")
}

/// Send a `mode` frame setting `tokens` to `mode`.
async fn send_mode<S>(write: &mut S, mode: &str, tokens: &[u64]) -> Result<()>
where
    S: SinkExt<Message> + Unpin,
    <S as futures_util::Sink<Message>>::Error: std::error::Error + Send + Sync + 'static,
{
    write
        .send(Message::Text(
            serde_json::json!({ "a": "mode", "v": [mode, tokens] }).to_string(),
        ))
        .await
        .context("mode send failed")
}

fn mode_str(mode: TickMode) -> &'static str {
    match mode {
        TickMode::Ltp => "ltp",
        TickMode::Quote => "quote",
        TickMode::Full => "full",
    }
}
