//! WebSocket client for raylithd, the same protocol as the web client's rpc.ts:
//!   client -> daemon  {"id": 1, "method": "fs.read", "params": {...}}
//!   daemon -> client  {"id": 1, "result": ...} or {"id": 1, "error": "..."}
//!   daemon -> client  {"event": "fs.changed", "data": ...}   (pushed)
//! The socket runs on smol's executor; the UI awaits calls and reads event
//! channels from its own tasks.

use async_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};
use futures::channel::oneshot;
use futures::StreamExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The biggest message taken. A long conversation comes as one, and an older
/// raylithd sends it in one frame (the library stops at 16 MB unless told).
const MESSAGE_MAX: usize = 1 << 30;

type Socket = async_tungstenite::WebSocketStream<smol::net::TcpStream>;
type Reply = Result<Value, String>;
/// A prefix and where events starting with it go, with their names.
type Stream = (String, smol::channel::Sender<(String, Value)>);

#[derive(Clone)]
pub struct Rpc(Arc<Inner>);

struct Inner {
    /// host:port, and the URL with its token: for [`Rpc::another`]
    addr: String,
    request: String,
    next: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Reply>>>,
    out: smol::channel::Sender<String>,
    listeners: Mutex<Vec<(String, smol::channel::Sender<Value>)>>,
    /// (prefix, sender): every event whose name starts with prefix, in arrival order
    streams: Mutex<Vec<Stream>>,
    closed: AtomicBool,
    /// what broke it, when it wasn't simply closed
    why: Mutex<String>,
    /// `why` came from the daemon
    said: AtomicBool,
}

impl Rpc {
    /// `url` is ws://127.0.0.1:PORT/ws, as raylith_connect hands it out.
    pub async fn connect(url: &str, token: &str) -> Result<Rpc, String> {
        let addr = url.strip_prefix("ws://").and_then(|r| r.split('/').next()).ok_or_else(|| format!("not a ws:// url: {url}"))?;
        let (rpc, out) = Self::unconnected(addr.to_string(), format!("{url}?token={}", encode(token)));
        let ws = rpc.handshake().await?;
        rpc.0.clone().run(ws, out);
        Ok(rpc)
    }

    /// One more connection to the same raylithd, with its own events: a Claude
    /// tab's (the daemon streams one conversation per connection), or another
    /// window's. Calls made before it's up wait for it.
    pub fn another(&self) -> Rpc {
        let (rpc, out) = Self::unconnected(self.0.addr.clone(), self.0.request.clone());
        let new = rpc.clone();
        smol::spawn(async move {
            match new.handshake().await {
                Ok(ws) => new.0.run(ws, out),
                Err(e) => new.0.hung_up(e),
            }
        })
        .detach();
        rpc
    }

    /// Sends what's waiting, then hangs up. For the owner of the connection.
    pub fn close(&self) {
        self.0.out.close();
    }

    async fn handshake(&self) -> Result<Socket, String> {
        let failed = |e: &dyn std::fmt::Display| format!("could not connect to {}: {e}", self.0.addr);
        let stream = smol::net::TcpStream::connect(&self.0.addr).await.map_err(|e| failed(&e))?;
        let config = WebSocketConfig::default().max_message_size(Some(MESSAGE_MAX)).max_frame_size(Some(MESSAGE_MAX));
        let (ws, _) = async_tungstenite::client_async_with_config(&self.0.request, stream, Some(config)).await.map_err(|e| failed(&e))?;
        Ok(ws)
    }

    fn unconnected(addr: String, request: String) -> (Rpc, smol::channel::Receiver<String>) {
        let (out, out_rx) = smol::channel::unbounded::<String>();
        let inner = Arc::new(Inner {
            addr,
            request,
            next: AtomicU64::new(1),
            pending: Mutex::default(),
            out,
            listeners: Mutex::default(),
            streams: Mutex::default(),
            closed: AtomicBool::new(false),
            why: Mutex::default(),
            said: AtomicBool::new(false),
        });
        (Rpc(inner), out_rx)
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        if self.0.closed.load(Ordering::SeqCst) {
            return Err(self.0.disconnected());
        }
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.0.pending.lock().unwrap().insert(id, tx);
        let msg = json!({ "id": id, "method": method, "params": params }).to_string();
        if self.0.out.send(msg).await.is_err() {
            self.0.pending.lock().unwrap().remove(&id);
            return Err(self.0.disconnected());
        }
        rx.await.unwrap_or_else(|_| Err(self.0.disconnected()))
    }

    /// The daemon's own words as it stopped, if it said why.
    pub fn stopped_by(&self) -> Option<String> {
        self.0.said.load(Ordering::SeqCst).then(|| self.0.why.lock().unwrap().clone())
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
        self.0.listeners.lock().unwrap().push((event.to_string(), tx.clone()));
        if event == "_closed" && self.is_closed() {
            let _ = tx.try_send(Value::Null); // it closed before anyone asked
        }
        rx
    }
}

impl Inner {
    /// Writes and reads the socket until it closes, or everything sent after [`Rpc::close`].
    fn run(self: Arc<Self>, ws: Socket, out: smol::channel::Receiver<String>) {
        let (mut sink, mut source) = ws.split();
        smol::spawn(async move {
            while let Ok(text) = out.recv().await {
                if sink.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
            let _ = sink.close(None).await; // already closed from the other side: fine
        })
        .detach();
        smol::spawn(async move {
            let why = loop {
                match source.next().await {
                    Some(Ok(Message::Text(t))) => {
                        if let Ok(v) = serde_json::from_str::<Value>(&t) {
                            self.dispatch(v);
                        }
                    }
                    Some(Ok(Message::Close(Some(f)))) if !f.reason.is_empty() => {
                        self.said.store(true, Ordering::SeqCst);
                        break f.reason.to_string();
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) => break e.to_string(),
                    None => break String::new(),
                }
            };
            self.hung_up(why);
        })
        .detach();
    }

    fn disconnected(&self) -> String {
        let why = self.why.lock().unwrap();
        if why.is_empty() { "disconnected".into() } else { format!("disconnected ({why})") }
    }

    /// Nothing more will arrive: every waiting call fails and the event streams end.
    fn hung_up(&self, why: String) {
        *self.why.lock().unwrap() = why;
        self.closed.store(true, Ordering::SeqCst);
        self.out.close();
        for (_, tx) in self.pending.lock().unwrap().drain() {
            let _ = tx.send(Err(self.disconnected()));
        }
        self.streams.lock().unwrap().clear();
        self.listeners.lock().unwrap().retain(|(name, tx)| {
            if name == "_closed" {
                let _ = tx.try_send(Value::Null);
            }
            false
        });
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    /// A long conversation arrives as one big message, from an older raylithd in one frame.
    #[test]
    fn a_big_answer_does_not_hang_up() {
        smol::block_on(async {
            let listener = smol::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
            let url = format!("ws://{}/ws", listener.local_addr().expect("bound"));
            let server = smol::spawn(async move {
                let (stream, _) = listener.accept().await.expect("a client");
                let mut ws = async_tungstenite::accept_async(stream).await.expect("a handshake");
                let _call = ws.next().await;
                let answer = json!({ "id": 1, "result": "x".repeat(20 << 20) }).to_string();
                let _ = ws.send(Message::Text(answer.into())).await; // fails when the client hangs up
                ws
            });
            let rpc = Rpc::connect(&url, "t").await.expect("connected");
            let got = rpc.call("agent.open", json!({})).await.map(|v| v.as_str().map_or(0, str::len));
            assert_eq!(got, Ok(20 << 20));
            drop(server.await);
        });
    }

    /// raylithd says why it stops as it hangs up; one that's just gone has no reason.
    #[test]
    fn a_daemon_that_stops_says_why() {
        for (said, want) in [(Some("its folder was removed"), Some("its folder was removed")), (None, None)] {
            smol::block_on(async {
                let listener = smol::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
                let url = format!("ws://{}/ws", listener.local_addr().expect("bound"));
                let server = smol::spawn(async move {
                    let (stream, _) = listener.accept().await.expect("a client");
                    let mut ws = async_tungstenite::accept_async(stream).await.expect("a handshake");
                    let frame = said.map(|why| async_tungstenite::tungstenite::protocol::CloseFrame { code: 1001.into(), reason: why.into() });
                    let _ = ws.close(frame).await;
                });
                let rpc = Rpc::connect(&url, "t").await.expect("connected");
                let _ = rpc.subscribe("_closed").recv().await;
                assert_eq!(rpc.stopped_by().as_deref(), want);
                server.await;
            });
        }
    }
}
