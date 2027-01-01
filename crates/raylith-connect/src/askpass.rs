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
//! means to end the helper with SIGTERM once the key was touched, then waits
//! for it with no limit. On macOS that wait was seen to hang after the touch,
//! ssh waiting and the helper (alive, never signalled) waiting for ssh, until
//! something gave. So on Unix the helper doesn't stay: it hands the notice to
//! the app with the asking ssh's pid and exits at once, and the app keeps the
//! notice up until that ssh is done (or TOUCH_LIMIT passes); Cancel stops that
//! ssh itself. Elsewhere, and for a helper that sends no pid, the app closes
//! the notice when the helper goes, or after TOUCH_LIMIT.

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

/// Prompts the window hasn't answered: where the answer goes, and the host.
static PENDING: OnceLock<Mutex<HashMap<u64, (Sender<Reply>, String)>>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

fn pending() -> &'static Mutex<HashMap<u64, (Sender<Reply>, String)>> {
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

/// How long a touch notice stays up. Security keys give up waiting for a
/// touch well before this.
#[cfg(not(test))]
const TOUCH_LIMIT: Duration = Duration::from_secs(60);
#[cfg(test)]
const TOUCH_LIMIT: Duration = Duration::from_millis(600);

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
    // ssh always says what it wants. Without that, we were only started by an app that
    // has this set: Raylith restarting itself, or a terminal in it.
    let (Ok(env), Some(prompt)) = (std::env::var(ENV), std::env::args().nth(1)) else { return false };
    let kind = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    let host = std::env::var(HOST_ENV).unwrap_or_default();
    let code = (|| -> Option<i32> {
        let (addr, token) = env.split_once(' ')?;
        let mut s = TcpStream::connect(addr).ok()?;
        // a touch notice: the app watches the ssh that asked; nothing to wait for here
        #[cfg(unix)]
        if kind == "none" {
            let ssh = std::os::unix::process::parent_id();
            let msg = serde_json::json!({ "token": token, "prompt": prompt, "kind": kind, "host": host, "ssh": ssh });
            writeln!(s, "{msg}").ok()?;
            let _ = s.flush();
            return Some(0);
        }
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

/// Whether process `pid` is still there (a zombie counts until it's reaped).
fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: signal 0 only checks that the process exists
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// Ends process `pid` (the ssh a touch notice came from).
fn stop(pid: u32) {
    #[cfg(unix)]
    // SAFETY: SIGTERM to the ssh that asked, which this app started
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGTERM);
    }
    #[cfg(not(unix))]
    let _ = pid;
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
    let p = Prompt {
        id,
        prompt: msg["prompt"].as_str().unwrap_or("").to_string(),
        kind: msg["kind"].as_str().unwrap_or("").to_string(),
        host: msg["host"].as_str().unwrap_or("").to_string(),
    };
    let touch = p.kind == "none";
    // the ssh that asked, when the helper has gone and left it to us
    let ssh = msg["ssh"].as_u64().filter(|&pid| touch && pid > 1).map(|pid| pid as u32);
    pending().lock().unwrap().insert(id, (tx, p.host.clone()));
    sink.show(p);
    if let Some(pid) = ssh {
        let started = std::time::Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(200)) {
                // Cancel (or Close): that ssh stops, as the helper would have stopped it
                Ok(Reply::Cancel) => {
                    CANCELS.fetch_add(1, Ordering::Relaxed);
                    stop(pid);
                    break;
                }
                Ok(Reply::Answer(_)) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) if !alive(pid) || started.elapsed() > TOUCH_LIMIT => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        pending().lock().unwrap().remove(&id);
        sink.done(id);
        return;
    }
    // Wait for the answer, or for ssh to kill the helper (touch done, timeout).
    let mut conn = conn;
    let _ = conn.set_read_timeout(Some(Duration::from_millis(50)));
    let started = std::time::Instant::now();
    let answer = loop {
        if touch && started.elapsed() > TOUCH_LIMIT {
            break None; // dropping conn ends the helper, and ssh's wait for it
        }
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
    if let Some((tx, _)) = pending().lock().unwrap().remove(&id) {
        let _ = tx.send(match answer {
            Some(a) => Reply::Answer(a),
            None => Reply::Cancel,
        });
    }
}

/// Cancels every prompt `host`'s ssh is showing (Close on a connect): each
/// helper stops its ssh, if that's still running, and exits.
pub fn cancel_host(host: &str) {
    let mut pending = pending().lock().unwrap();
    let ids: Vec<u64> = pending.iter().filter(|(_, (_, h))| h == host).map(|(id, _)| *id).collect();
    for id in ids {
        if let Some((tx, _)) = pending.remove(&id) {
            let _ = tx.send(Reply::Cancel);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Sink(Mutex<Vec<String>>);
    impl PromptSink for Sink {
        fn show(&self, p: Prompt) {
            self.0.lock().unwrap().push(format!("show {}", p.kind));
        }
        fn done(&self, _: u64) {
            self.0.lock().unwrap().push("done".into());
        }
    }

    /// A touch notice whose helper ssh never ends is closed after
    /// TOUCH_LIMIT: the helper's socket closes (so it exits) and the prompt
    /// stops counting as waiting (so the connect's clock runs again).
    #[test]
    fn a_touch_notice_does_not_outlive_its_limit() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let sink = Arc::new(Sink::default());
        serve_on(sink.clone(), listener, "tok".into());
        let mut helper = TcpStream::connect(addr).unwrap();
        writeln!(helper, r#"{{"token":"tok","prompt":"Confirm user presence for key","kind":"none","host":"h"}}"#).unwrap();
        let t = std::time::Instant::now();
        while !waiting_on("h") && t.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(waiting_on("h"), "the notice never showed");
        // what the helper sees: its socket closing, no answer
        let mut line = String::new();
        helper.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert_eq!(BufReader::new(&helper).read_line(&mut line).unwrap(), 0, "got {line:?}");
        let gone = t.elapsed();
        assert!(gone >= TOUCH_LIMIT && gone < TOUCH_LIMIT + Duration::from_secs(2), "closed after {gone:?}");
        assert!(!waiting_on("h"), "still counted as waiting");
        assert_eq!(*sink.0.lock().unwrap(), vec!["show none".to_string(), "done".into()]);
    }

    fn waiting_on(host: &str) -> bool {
        pending().lock().unwrap().values().any(|(_, h)| h == host)
    }

    /// A notice from a helper that left at once (as it does on Unix), naming
    /// `pid` as the ssh that asked.
    fn notice_for(pid: u32, host: &str) -> Arc<Sink> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let sink = Arc::new(Sink::default());
        serve_on(sink.clone(), listener, "tok".into());
        let mut helper = TcpStream::connect(addr).unwrap();
        writeln!(helper, r#"{{"token":"tok","prompt":"Confirm user presence","kind":"none","host":"{host}","ssh":{pid}}}"#).unwrap();
        drop(helper); // gone, as the helper is
        let t = std::time::Instant::now();
        while !waiting_on(host) && t.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(waiting_on(host), "the notice never showed");
        sink
    }

    /// The notice stays while the ssh that asked runs, and closes when it's done.
    #[cfg(unix)]
    #[test]
    fn a_touch_notice_lasts_as_long_as_its_ssh() {
        let mut ssh = std::process::Command::new("sleep").arg("0.4").spawn().unwrap();
        let sink = notice_for(ssh.id(), "h2");
        std::thread::sleep(Duration::from_millis(150));
        assert!(waiting_on("h2"), "closed while ssh was still at it");
        ssh.wait().unwrap(); // reaped, as the connect does
        let t = std::time::Instant::now();
        while waiting_on("h2") && t.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!waiting_on("h2"), "still up after ssh finished");
        assert_eq!(*sink.0.lock().unwrap(), vec!["show none".to_string(), "done".into()]);
    }

    /// Close on a touch notice stops the ssh that asked.
    #[cfg(unix)]
    #[test]
    fn closing_a_touch_notice_stops_its_ssh() {
        let mut ssh = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        notice_for(ssh.id(), "h3");
        cancel_host("h3");
        let t = std::time::Instant::now();
        let status = loop {
            if let Some(st) = ssh.try_wait().unwrap() {
                break Some(st);
            }
            if t.elapsed() > Duration::from_secs(3) {
                let _ = ssh.kill();
                break None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(status.is_some_and(|s| !s.success()), "ssh kept running");
    }
}
