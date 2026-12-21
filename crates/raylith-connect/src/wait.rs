//! Waiting for ssh without waiting forever.
//!
//! A shared connection whose network went away (a laptop that slept, a new
//! Wi-Fi) can leave ssh waiting with nothing to say, and a connect that waits
//! on it looks hung. So every ssh here has a clock, which stops while ssh is
//! asking you something (a key touch, a PIN): that's you, not ssh.
//!
//! And one login per host at a time: browsing a host's folders and connecting
//! to it both log in, and two logins at once ask the same security key twice.
//! The second waits for the first, then rides on its connection.

use crate::askpass;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// What a connect that was told to stop (Close) fails with.
pub const STOPPED: &str = "Stopped";

thread_local! {
    static STOP: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

/// Runs `f` with `stop` watched by every ssh it runs on this thread: once
/// it's set, the ssh running is killed and the step fails with STOPPED.
pub fn stoppable<T>(stop: &Arc<AtomicBool>, f: impl FnOnce() -> T) -> T {
    let before = STOP.with(|s| s.replace(Some(stop.clone())));
    let out = f();
    STOP.with(|s| *s.borrow_mut() = before);
    out
}

/// Whether this thread's connect was told to stop.
pub fn stopped() -> bool {
    STOP.with(|s| s.borrow().as_ref().is_some_and(|f| f.load(Ordering::Relaxed)))
}

/// Runs `cmd` (stdout and stderr captured, `input` on stdin), giving up after
/// `limit` of ssh's own time. Err says what happened, with ssh's last words.
pub fn output(mut cmd: Command, input: Option<Vec<u8>>, limit: Duration) -> Result<Output, String> {
    if stopped() {
        return Err(STOPPED.into());
    }
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("could not run ssh: {e}"))?;
    if let (Some(bytes), Some(mut stdin)) = (input, child.stdin.take()) {
        std::thread::spawn(move || drop(stdin.write_all(&bytes))); // dropping stdin sends EOF
    }
    // Read both pipes on their own threads: a connection master that ssh leaves
    // running may hold them open long after the command itself is done.
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let b = buf.clone();
        if let Some(mut p) = pipe {
            std::thread::spawn(move || {
                let mut chunk = [0u8; 8192];
                while let Ok(n) = p.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    b.lock().unwrap().extend_from_slice(&chunk[..n]);
                }
            });
        }
        buf
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = read(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let mut used = Duration::ZERO;
    let mut last = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        std::thread::sleep(Duration::from_millis(25));
        let now = Instant::now();
        if !askpass::waiting() {
            used += now - last;
        }
        last = now;
        if stopped() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(STOPPED.into());
        }
        if used > limit {
            let _ = child.kill();
            let _ = child.wait();
            let said = last_line(&err.lock().unwrap());
            return Err(match said {
                Some(l) => format!("ssh stopped answering ({l})"),
                None => format!("ssh stopped answering for {} s", limit.as_secs()),
            });
        }
    };
    // what's left in the pipes arrives right after exit
    std::thread::sleep(Duration::from_millis(30));
    let take = |b: &Arc<Mutex<Vec<u8>>>| std::mem::take(&mut *b.lock().unwrap());
    Ok(Output { status, stdout: take(&out), stderr: take(&err) })
}

/// The last line with something on it.
pub fn last_line(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    text.lines().rev().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)
}

/// Held while something logs in to `host`, so nothing else does at the same time.
pub fn login(host: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(Default::default).lock().unwrap().entry(host.to_string()).or_default().clone()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn gives_up_on_a_command_that_says_nothing() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "echo connecting >&2; sleep 30"]);
        let start = Instant::now();
        let e = output(cmd, None, Duration::from_millis(400)).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        assert_eq!(e, "ssh stopped answering (connecting)");
    }

    #[test]
    fn stops_when_told() {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            s.store(true, Ordering::Relaxed);
        });
        let start = Instant::now();
        let e = stoppable(&stop, || {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", "sleep 30"]);
            output(cmd, None, Duration::from_secs(60)).unwrap_err()
        });
        assert_eq!(e, STOPPED);
        assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
        assert!(!stopped(), "the flag outlived the connect");
    }

    #[test]
    fn returns_what_a_command_said() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "cat; echo oops >&2; exit 3"]);
        let out = output(cmd, Some(b"hello".to_vec()), Duration::from_secs(10)).unwrap();
        assert_eq!(out.stdout, b"hello");
        assert_eq!(last_line(&out.stderr).as_deref(), Some("oops"));
        assert_eq!(out.status.code(), Some(3));
    }

    #[test]
    fn does_not_wait_for_a_child_that_keeps_the_pipes() {
        // like a ControlPersist master: the command is done, a process it left keeps stdout open
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "(sleep 20 &) ; echo done"]);
        let start = Instant::now();
        let out = output(cmd, None, Duration::from_secs(10)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "done");
    }
}
