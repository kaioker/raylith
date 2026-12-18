//! WebSocket client for raylithd, the same protocol as the web client's rpc.ts:
//!   client -> daemon  {"id": 1, "method": "fs.read", "params": {...}}
//!   daemon -> client  {"id": 1, "result": ...} or {"id": 1, "error": "..."}
//!   daemon -> client  {"event": "fs.changed", "data": ...}   (pushed)
//! The socket runs on smol's executor; the UI awaits calls and reads event
//! channels from its own tasks.

use async_tungstenite::tungstenite::Message;
use futures::channel::oneshot;
use futures::StreamExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

type Reply = Result<Value, String>;
/// A prefix and where events starting with it go, with their names.
type Stream = (String, smol::channel::Sender<(String, Value)>);

#[derive(Clone)]
pub struct Rpc(Arc<Inner>);

struct Inner {
    next: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Reply>>>,
    out: smol::channel::Sender<String>,
    listeners: Mutex<Vec<(String, smol::channel::Sender<Value>)>>,
    /// (prefix, sender): every event whose name starts with prefix, in arrival order
    streams: Mutex<Vec<Stream>>,
    closed: AtomicBool,
}

impl Rpc {
    /// `url` is ws://127.0.0.1:PORT/ws, as raylith_connect hands it out.
    pub async fn connect(url: &str, token: &str) -> Result<Rpc, String> {
        let addr = url.strip_prefix("ws://").and_then(|r| r.split('/').next()).ok_or_else(|| format!("not a ws:// url: {url}"))?;
        let stream = smol::net::TcpStream::connect(addr).await.map_err(|e| format!("could not connect to {url}: {e}"))?;
        let request = format!("{url}?token={}", encode(token));
        let (ws, _) = async_tungstenite::client_async(request, stream).await.map_err(|e| format!("could not connect to {url}: {e}"))?;
        let (mut sink, mut source) = ws.split();
        let (out, out_rx) = smol::channel::unbounded::<String>();
        let inner = Arc::new(Inner {
            next: AtomicU64::new(1),
            pending: Mutex::default(),
            out,
            listeners: Mutex::default(),
            streams: Mutex::default(),
            closed: AtomicBool::new(false),
        });
        smol::spawn(async move {
            while let Ok(text) = out_rx.recv().await {
                if sink.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
        })
        .detach();
        let reader = inner.clone();
        smol::spawn(async move {
            while let Some(Ok(msg)) = source.next().await {
                if let Message::Text(t) = msg
                    && let Ok(v) = serde_json::from_str::<Value>(&t) {
                        reader.dispatch(v);
                    }
            }
            reader.closed.store(true, Ordering::SeqCst);
            for (_, tx) in reader.pending.lock().unwrap().drain() {
                let _ = tx.send(Err("disconnected".into()));
            }
            reader.streams.lock().unwrap().clear();
            reader.listeners.lock().unwrap().retain(|(name, tx)| {
                if name == "_closed" {
                    let _ = tx.try_send(Value::Null);
                }
                false
            });
        })
        .detach();
        Ok(Rpc(inner))
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        if self.0.closed.load(Ordering::SeqCst) {
            return Err("disconnected".into());
        }
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.0.pending.lock().unwrap().insert(id, tx);
        let msg = json!({ "id": id, "method": method, "params": params }).to_string();
        if self.0.out.send(msg).await.is_err() {
            self.0.pending.lock().unwrap().remove(&id);
            return Err("disconnected".into());
        }
        rx.await.unwrap_or_else(|_| Err("disconnected".into()))
    }

    /// The socket has closed: every call from now on fails.
    pub fn is_closed(&self) -> bool {
        self.0.closed.load(Ordering::SeqCst)
    }

    /// Calls `method` and decodes its result.
    pub async fn get<T: serde::de::DeserializeOwned>(&self, method: &str, params: Value) -> Result<T, String> {
        let v = self.call(method, params).await?;
        serde_json::from_value(v).map_err(|e| format!("{method}: unexpected answer: {e}"))
    }

    /// Every pushed event whose name starts with `prefix`, with its name, in the
    /// order they arrive (several event kinds that must stay in step).
    pub fn stream(&self, prefix: &str) -> smol::channel::Receiver<(String, Value)> {
        let (tx, rx) = smol::channel::unbounded();
        self.0.streams.lock().unwrap().push((prefix.to_string(), tx));
        rx
    }

    /// Every pushed `event`, from now on; "_closed" fires once when the socket closes.
    pub fn subscribe(&self, event: &str) -> smol::channel::Receiver<Value> {
        let (tx, rx) = smol::channel::unbounded();
        self.0.listeners.lock().unwrap().push((event.to_string(), tx));
        rx
    }
}

impl Inner {
    fn dispatch(&self, v: Value) {
        if let Some(event) = v.get("event").and_then(Value::as_str) {
            let data = v.get("data").cloned().unwrap_or(Value::Null);
            self.streams.lock().unwrap().retain(|(prefix, tx)| !event.starts_with(prefix.as_str()) || tx.try_send((event.to_string(), data.clone())).is_ok());
            // drop listeners whose receiver is gone
            self.listeners.lock().unwrap().retain(|(name, tx)| name != event || tx.try_send(data.clone()).is_ok());
            return;
        }
        let Some(id) = v.get("id").and_then(Value::as_u64) else { return };
        let Some(tx) = self.pending.lock().unwrap().remove(&id) else { return };
        let reply = match v.get("error").and_then(Value::as_str) {
            Some(e) if !e.is_empty() => Err(e.to_string()),
            _ => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
        };
        let _ = tx.send(reply);
    }
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}
