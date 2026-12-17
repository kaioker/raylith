//! Native shell for Raylith Editor. Its only job is to start `raylithd`, either on
//! a remote host through the system `ssh` (with a port forward) or locally as a
//! bundled sidecar, and hand the WebSocket URL + token to the web UI.

mod install;
mod ssh_config;

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, RunEvent, State};

#[derive(Default)]
struct Session(Mutex<Option<Child>>);

#[derive(Serialize)]
struct Target {
    url: String,
    token: String,
    root: String,
}

/// The single JSON line raylithd prints on stdout once it is listening.
#[derive(Deserialize)]
pub(crate) struct Ready {
    pub addr: String,
    pub token: String,
    pub root: String,
}

pub(crate) fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

fn free_port() -> Result<u16, String> {
    let l = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    Ok(l.local_addr().map_err(|e| e.to_string())?.port())
}

/// Spawn the child, wait (up to 30s) for raylithd's ready line, return it.
fn spawn_and_wait(mut cmd: Command, session: &Session) -> Result<Ready, String> {
    cmd.stdin(Stdio::piped()) // kept open: raylithd exits when it closes
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("could not start: {e}"))?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();

    let (tx, rx) = mpsc::channel::<Result<Ready, String>>();
    std::thread::spawn(move || {
        let mut sent = false;
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if !sent {
                if let Ok(r) = serde_json::from_str::<Ready>(&line) {
                    let _ = tx.send(Ok(r));
                    sent = true;
                }
            }
        }
        if !sent {
            let _ = tx.send(Err("raylithd exited before it was ready".into()));
        }
    });
    let err_tail = std::sync::Arc::new(Mutex::new(String::new()));
    let tail = err_tail.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            eprintln!("[raylithd] {line}");
            let mut t = tail.lock().unwrap();
            t.push_str(&line);
            t.push('\n');
            if t.len() > 4000 {
                let cut = t.len() - 4000;
                t.drain(..cut);
            }
        }
    });

    let result = match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(r) => r,
        Err(_) => Err("timed out waiting for raylithd".into()),
    };
    match result {
        Ok(ready) => {
            if let Some(mut old) = session.0.lock().unwrap().replace(child) {
                let _ = old.kill();
            }
            Ok(ready)
        }
        Err(e) => {
            let _ = child.kill();
            std::thread::sleep(Duration::from_millis(200));
            let tail = err_tail.lock().unwrap().trim().to_string();
            Err(if tail.is_empty() { e } else { format!("{e}\n\n{tail}") })
        }
    }
}

/// Quote for the remote shell. Single quotes work in sh/bash/zsh; a home-relative
/// path keeps a bare ~/ prefix so the remote shell expands it.
pub(crate) fn remote_quote(s: &str) -> String {
    if let Some(rest) = s.strip_prefix("~/") {
        return format!("~/'{}'", rest.replace('\'', r"'\''"));
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Starts raylithd on `host` through one ssh process that also forwards its port.
/// With no daemon path, first installs it into <root>/.raylith (see install.rs).
/// Runs off the main thread so the window stays responsive during an upload.
#[tauri::command]
async fn connect_ssh(app: AppHandle, host: String, root: String, daemon_path: String) -> Result<Target, String> {
    tauri::async_runtime::spawn_blocking(move || connect_ssh_blocking(&app, host.trim(), root.trim(), daemon_path.trim()))
        .await
        .map_err(|e| e.to_string())?
}

fn connect_ssh_blocking(app: &AppHandle, host: &str, root: &str, daemon_path: &str) -> Result<Target, String> {
    if host.is_empty() {
        return Err("enter a host".into());
    }
    let session = app.state::<Session>();
    let root = if root.is_empty() { "~" } else { root };
    if daemon_path.is_empty() {
        // The normal path: raylithd lives in <root>/.raylith and runs detached,
        // so this ssh only forwards a port. Closing the window or losing the
        // network drops the tunnel, not the daemon or a running Claude turn.
        let i = install::ensure(app, host, root)?;
        let d = install::start_or_reuse(app, host, &i)?;
        let local = forward(host, &d.addr, &session)?;
        return Ok(Target { url: format!("ws://127.0.0.1:{local}/ws"), token: d.token, root: d.root });
    }
    // A custom daemon path: run it inside this ssh session (it stops on disconnect).
    let (root, daemon) = (root.to_string(), daemon_path.to_string());
    let mut last_err = String::new();
    // The remote port is picked here so a single ssh process can both forward
    // it and run the daemon; retry if it happens to be taken on the host.
    for attempt in 0..3 {
        let local = free_port()?;
        let remote = 20000 + ((std::process::id() as u32 * 7919 + local as u32 * 31 + attempt * 104729) % 40000) as u16;
        let mut cmd = Command::new("ssh");
        cmd.args([
            "-T",
            "-o", "BatchMode=yes",
            "-o", "ExitOnForwardFailure=yes",
            "-o", "ServerAliveInterval=15",
            "-o", "ServerAliveCountMax=3",
            "-L", &format!("127.0.0.1:{local}:127.0.0.1:{remote}"),
            host,
            &format!(
                "{} -root {} -listen 127.0.0.1:{} -exit-on-stdin-close",
                remote_quote(&daemon),
                remote_quote(&root),
                remote
            ),
        ]);
        match spawn_and_wait(cmd, &session) {
            Ok(r) => {
                return Ok(Target { url: format!("ws://127.0.0.1:{local}/ws"), token: r.token, root: r.root });
            }
            Err(e) => {
                last_err = e;
                if !last_err.contains("address already in use") {
                    break;
                }
            }
        }
    }
    Err(last_err)
}

/// Opens `ssh -N -L` from a free local port to `remote_addr` (127.0.0.1:port on
/// the host) and waits until the tunnel accepts connections. The ssh process is
/// the session: it is killed on the next connect or when the app quits.
fn forward(host: &str, remote_addr: &str, session: &Session) -> Result<u16, String> {
    let local = free_port()?;
    let mut cmd = Command::new("ssh");
    cmd.args([
        "-T", "-N",
        "-o", "BatchMode=yes",
        "-o", "ExitOnForwardFailure=yes",
        "-o", "ServerAliveInterval=15",
        "-o", "ServerAliveCountMax=3",
        // its own connection, never a shared one (forwards on a shared master outlive us)
        "-o", "ControlMaster=no",
        "-o", "ControlPath=none",
        "-L", &format!("127.0.0.1:{local}:{remote_addr}"),
        host,
    ]);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("could not run ssh: {e}"))?;
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                use std::io::Read;
                let _ = e.read_to_string(&mut err);
            }
            return Err(format!("ssh tunnel to {host} closed: {}", err.trim()));
        }
        if std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], local).into(), Duration::from_millis(200)).is_ok() {
            break;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            return Err(format!("timed out opening the ssh tunnel to {host}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Some(err) = child.stderr.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                eprintln!("[ssh {local}] {line}");
            }
        });
    }
    if let Some(mut old) = session.0.lock().unwrap().replace(child) {
        let _ = old.kill();
    }
    Ok(local)
}

/// raylithd ships next to the app binary (Tauri externalBin), or is found on PATH.
fn local_daemon() -> PathBuf {
    let name = if cfg!(windows) { "raylithd.exe" } else { "raylithd" };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join(name);
            if p.exists() {
                return p;
            }
        }
    }
    PathBuf::from(name)
}

#[tauri::command]
fn connect_local(root: String, session: State<Session>) -> Result<Target, String> {
    let mut root = if root.is_empty() { "~".to_string() } else { root };
    if let Some(rest) = root.strip_prefix('~') {
        let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default();
        root = format!("{home}{rest}");
    }
    let mut cmd = Command::new(local_daemon());
    cmd.args(["-root", &root, "-listen", "127.0.0.1:0", "-exit-on-stdin-close"]);
    let r = spawn_and_wait(cmd, &session)?;
    Ok(Target { url: format!("ws://{}/ws", r.addr), token: r.token, root: r.root })
}

/// Folder names inside `dir`, for the Project folder autocomplete. With a host
/// they come from that machine over ssh (empty `dir` = the home folder);
/// without one, from this computer.
#[tauri::command]
async fn list_dirs(host: Option<String>, dir: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || match host.filter(|h| !h.trim().is_empty()) {
        Some(h) => list_dirs_ssh(h.trim(), &dir),
        None => list_dirs_local(&dir),
    })
    .await
    .map_err(|e| e.to_string())?
}

fn list_dirs_ssh(host: &str, dir: &str) -> Result<Vec<String>, String> {
    let dir = if dir.is_empty() { "~/" } else { dir };
    // Shared connection: every keystroke may list a folder, and only the first
    // lookup should pay for the ssh handshake.
    let mut cmd = install::ssh_shared(host);
    // -p marks folders with a trailing /, -L counts links to folders as folders
    cmd.arg(format!("cd {} 2>/dev/null && ls -1ApL 2>/dev/null", remote_quote(dir)));
    cmd.stdin(Stdio::null());
    let out = cmd.output().map_err(|e| format!("could not run ssh: {e}"))?;
    if out.status.code() == Some(255) {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ssh failed").trim().to_string());
    }
    // Lines not ending in / are files, or noise a login script printed.
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.strip_suffix('/'))
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .map(str::to_string)
        .collect())
}

fn list_dirs_local(dir: &str) -> Result<Vec<String>, String> {
    let path = if dir.is_empty() || dir == "~" {
        ssh_config::home()
    } else if let Some(rest) = dir.strip_prefix("~/").or_else(|| dir.strip_prefix("~\\")) {
        ssh_config::home().join(rest)
    } else {
        let p = PathBuf::from(dir);
        if p.is_absolute() { p } else { ssh_config::home().join(p) }
    };
    let rd = std::fs::read_dir(&path).map_err(|e| e.to_string())?;
    Ok(rd
        .filter_map(|e| e.ok())
        .filter(|e| std::fs::metadata(e.path()).map(|m| m.is_dir()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect())
}

/// Hosts from ~/.ssh/config, one group per Include'd file (see ssh_config.rs).
#[tauri::command]
fn ssh_hosts() -> Vec<ssh_config::SshGroup> {
    ssh_config::load()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(Session::default())
        .invoke_handler(tauri::generate_handler![connect_ssh, connect_local, ssh_hosts, list_dirs])
        .build(tauri::generate_context!())
        .expect("error while building Raylith Editor")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                if let Some(mut c) = app.state::<Session>().0.lock().unwrap().take() {
                    let _ = c.kill();
                }
            }
        });
}
