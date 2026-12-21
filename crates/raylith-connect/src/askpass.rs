//! ssh prompts shown in the app window, so hardware security keys (touch and
//! PIN), passphrase-protected keys, passwords and new host keys all work.
//!
//! Every ssh this app runs gets SSH_ASKPASS pointing at this same executable.
//! When ssh needs something it runs us with the prompt as argv[1]; we see
//! RAYLITH_ASKPASS in the environment, act as a tiny helper (`helper` below),
//! and ask the running app over a localhost socket. The app shows the prompt in
//! its window (a `PromptSink`) and answers through `reply`.
//!
//! Touch requests ("Confirm user presence for key ...") come with
//! SSH_ASKPASS_PROMPT=none: ssh only wants a notice up while it waits, and
//! kills the helper once the key was touched, which closes the notice.

use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::sync::Arc;
use std::time::Duration;

const ENV: &str = "RAYLITH_ASKPASS"; // "127.0.0.1:port token"

static PENDING: OnceLock<Mutex<HashMap<u64, Sender<Reply>>>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

fn pending() -> &'static Mutex<HashMap<u64, Sender<Reply>>> {
    PENDING.get_or_init(Default::default)
}

#[derive(Serialize, Clone, Debug)]
pub struct Prompt {
    pub id: u64,
    pub prompt: String,
    /// "none": a notice (touch your key), no answer; "confirm": yes/no; "": text
    pub kind: String,
    /// the ssh host that is asking (RAYLITH_HOST on its ssh), "" if not known
    pub host: String,
}

/// The env var that tells the helper which host its ssh is for.
pub const HOST_ENV: &str = "RAYLITH_HOST";

/// Whether a prompt is waiting for you: ssh is not stuck, you are being asked.
pub fn waiting() -> bool {
    !pending().lock().unwrap().is_empty()
}

/// Where prompts are shown: the app's window. `done` closes one (answered, or
/// ssh moved on, e.g. the key was touched).
pub trait PromptSink: Send + Sync + 'static {
    fn show(&self, prompt: Prompt);
    fn done(&self, id: u64);
}

/// Run as the askpass helper if ssh started us as one. Returns false otherwise.
pub fn helper() -> bool {
    let Ok(env) = std::env::var(ENV) else { return false };
    let prompt = std::env::args().nth(1).unwrap_or_default();
    let kind = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    let host = std::env::var(HOST_ENV).unwrap_or_default();
    let code = (|| -> Option<i32> {
        let (addr, token) = env.split_once(' ')?;
        let mut s = TcpStream::connect(addr).ok()?;
        let msg = serde_json::json!({ "token": token, "prompt": prompt, "kind": kind, "host": host });
        writeln!(s, "{msg}").ok()?;
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).ok()?;
        // "-" = the user pressed Cancel: stop the ssh that asked, or it would
        // ask again (three tries by default) and spend PIN or password attempts
        if line.starts_with('-') {
            stop_parent();
            return None;
        }
        // "+answer" = OK, anything else (or a closed socket) = no answer
        let answer = line.strip_suffix('\n').unwrap_or(&line).strip_prefix('+')?;
        println!("{answer}");
        Some(0)
    })()
    .unwrap_or(1);
    std::process::exit(code);
}

/// Ends the ssh that ran this helper (our parent process).
fn stop_parent() {
    #[cfg(unix)]
    {
        let ppid = std::os::unix::process::parent_id();
        if ppid > 1 {
            let _ = std::process::Command::new("kill").args(["-TERM", &ppid.to_string()]).status();
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let me = std::process::id();
        let ps = format!(
            "Stop-Process -Force -Id (Get-CimInstance Win32_Process -Filter 'ProcessId={me}').ParentProcessId"
        );
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .status();
    }
}

/// Times the user pressed Cancel; a connect that fails after one says "Cancelled".
pub static CANCELS: AtomicU64 = AtomicU64::new(0);

/// Opens the prompt listener and points every later ssh at the helper. Call
/// first thing in `run`, before any other thread exists (it sets env vars).
pub fn prepare() -> Option<(TcpListener, String)> {
    let listener = TcpListener::bind("127.0.0.1:0").ok()?;
    let addr = listener.local_addr().ok()?;
    let exe = std::env::current_exe().ok()?;
    let token = token();
    // SSH_ASKPASS_REQUIRE=force: use the helper even without DISPLAY (OpenSSH 8.4+).
    std::env::set_var("SSH_ASKPASS", exe);
    std::env::set_var("SSH_ASKPASS_REQUIRE", "force");
    std::env::set_var(ENV, format!("{addr} {token}"));
    Some((listener, token))
}

/// Answers helpers on the listener from `prepare`, through the window.
pub fn serve_on(sink: Arc<dyn PromptSink>, listener: TcpListener, token: String) {
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (sink, token) = (sink.clone(), token.clone());
            std::thread::spawn(move || serve(&*sink, conn, &token));
        }
    });
}

fn serve(sink: &dyn PromptSink, conn: TcpStream, token: &str) {
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let Ok(msg) = serde_json::from_str::<serde_json::Value>(&line) else { return };
    if msg["token"].as_str() != Some(token) {
        return;
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    pending().lock().unwrap().insert(id, tx);
    let p = Prompt {
        id,
        prompt: msg["prompt"].as_str().unwrap_or("").to_string(),
        kind: msg["kind"].as_str().unwrap_or("").to_string(),
        host: msg["host"].as_str().unwrap_or("").to_string(),
    };
    sink.show(p);
    // Wait for the answer, or for ssh to kill the helper (touch done, timeout).
    let mut conn = conn;
    let _ = conn.set_read_timeout(Some(Duration::from_millis(50)));
    let answer = loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(a) => break Some(a),
            Err(RecvTimeoutError::Disconnected) => break None,
            Err(RecvTimeoutError::Timeout) => {
                let mut b = [0u8; 1];
                match conn.read(&mut b) {
                    Ok(0) => break None, // helper gone
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                    _ => break None,
                }
            }
        }
    };
    pending().lock().unwrap().remove(&id);
    sink.done(id);
    match answer {
        Some(Reply::Answer(a)) => {
            let _ = writeln!(conn, "+{}", a.replace(['\r', '\n'], ""));
        }
        Some(Reply::Cancel) => {
            CANCELS.fetch_add(1, Ordering::Relaxed);
            let _ = writeln!(conn, "-");
        }
        None => {} // ssh already moved on (key touched, helper killed)
    }
}

enum Reply {
    Answer(String),
    Cancel,
}

/// The window's answer to a prompt: Some(text) for OK, None for Cancel.
pub fn reply(id: u64, answer: Option<String>) {
    if let Some(tx) = pending().lock().unwrap().remove(&id) {
        let _ = tx.send(match answer {
            Some(a) => Reply::Answer(a),
            None => Reply::Cancel,
        });
    }
}

/// 128 random bits from the OS hash seed sources (no extra crate needed).
fn token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for i in 0..2u64 {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(i ^ std::process::id() as u64);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}
