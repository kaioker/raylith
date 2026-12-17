//! Native shell for Raylith Editor. Its only job is to start `raylithd`, either on
//! a remote host through the system `ssh` (with a port forward) or locally as a
//! bundled sidecar, and hand the WebSocket URL + token to the web UI.

mod askpass;
mod login_path;
mod install;
mod ssh_config;

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager, RunEvent, State};

/// What keeps the current connection's tunnel open: a child (local raylithd,
/// or a dedicated ssh -L on Windows) or a forward on the shared ssh master.
#[derive(Default)]
struct Session(Mutex<Option<Child>>, Mutex<Option<MuxForward>>);

#[cfg_attr(not(unix), allow(dead_code))] // Windows has no shared master
struct MuxForward {
    host: String,
    spec: String,
}

/// One Session per window, so each window can be connected somewhere else.
#[derive(Default)]
struct Sessions(Mutex<HashMap<String, Arc<Session>>>);

impl Sessions {
    fn get(&self, window: &str) -> Arc<Session> {
        self.0.lock().unwrap().entry(window.to_string()).or_default().clone()
    }
    fn close(&self, window: &str) {
        if let Some(s) = self.0.lock().unwrap().remove(window) {
            s.close();
        }
    }
    fn close_all(&self) {
        for (_, s) in self.0.lock().unwrap().drain() {
            s.close();
        }
    }
}

/// What a new window should do first (a folder to open), by window label.
#[derive(Default)]
struct PendingOpen(Mutex<HashMap<String, String>>);

impl Session {
    /// Closes whatever the previous connection left open.
    fn close(&self) {
        if let Some(mut c) = self.0.lock().unwrap().take() {
            let _ = c.kill();
        }
        #[cfg(unix)]
        if let Some(f) = self.1.lock().unwrap().take() {
            let mut cmd = Command::new("ssh");
            cmd.args(["-o", install::CONTROL_PATH, "-O", "cancel", "-L", &f.spec, &f.host]);
            cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            let _ = cmd.status();
        }
    }
}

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
            let tail = short_tail(&err_tail.lock().unwrap());
            Err(if tail.is_empty() { e } else { format!("{e}\n\n{tail}") })
        }
    }
}

/// The last few lines of raylithd's log, each kept short, for an error message.
fn short_tail(log: &str) -> String {
    let lines: Vec<&str> = log.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let skipped = lines.len().saturating_sub(4);
    let mut out: Vec<String> = lines[skipped..]
        .iter()
        .map(|l| if l.chars().count() > 220 { format!("{}…", l.chars().take(220).collect::<String>()) } else { l.to_string() })
        .collect();
    if skipped > 0 {
        out.insert(0, format!("({skipped} earlier lines in the log)"));
    }
    out.join("\n")
}

/// Quote for the remote shell. Single quotes work in sh/bash/zsh; a home-relative
/// path keeps a bare ~/ prefix so the remote shell expands it.
pub(crate) fn remote_quote(s: &str) -> String {
    if let Some(rest) = s.strip_prefix("~/") {
        return format!("~/'{}'", rest.replace('\'', r"'\''"));
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Installs raylithd into <root>/.raylith on `host` (see install.rs), starts
/// it detached (or reuses the one running there) and forwards its port.
/// Runs off the main thread so the window stays responsive during an upload.
#[tauri::command]
async fn connect_ssh(app: AppHandle, window: tauri::Window, host: String, root: String) -> Result<Target, String> {
    let label = window.label().to_string();
    tauri::async_runtime::spawn_blocking(move || connect_ssh_blocking(&app, &label, host.trim(), root.trim()))
        .await
        .map_err(|e| e.to_string())?
}

fn connect_ssh_blocking(app: &AppHandle, window: &str, host: &str, root: &str) -> Result<Target, String> {
    if host.is_empty() {
        return Err("enter a host".into());
    }
    let session = app.state::<Sessions>().get(window);
    let root = if root.is_empty() { "~" } else { root };
    let cancels = askpass::CANCELS.load(std::sync::atomic::Ordering::Relaxed);
    let cancelled = |e: String| {
        if askpass::CANCELS.load(std::sync::atomic::Ordering::Relaxed) != cancels { "Cancelled".to_string() } else { e }
    };
    // raylithd runs detached, so the tunnel only forwards a port: closing the
    // window or losing the network drops the tunnel, not the daemon or a turn.
    let i = install::ensure(app, window, host, root).map_err(cancelled)?;
    let d = install::start_or_reuse(app, window, host, &i).map_err(cancelled)?;
    let local = forward(host, &d.addr, &session).map_err(cancelled)?;
    Ok(Target { url: format!("ws://127.0.0.1:{local}/ws"), token: d.token, root: d.root })
}

/// Forwards a free local port to `remote_addr` (127.0.0.1:port on the host)
/// and waits until it accepts connections.
///
/// On macOS/Linux the forward is added to the shared ssh master that install
/// and the folder listing already logged in with, so a hardware key is touched
/// once per connect, not twice. It is cancelled on the next connect or on
/// quit; the master then exits on its own after ControlPersist.
#[cfg(unix)]
fn forward(host: &str, remote_addr: &str, session: &Session) -> Result<u16, String> {
    session.close();
    // Make sure the master is up (normally it already is, from install).
    let out = install::ssh_shared(host).arg("true").stdin(Stdio::null()).output().map_err(|e| format!("could not run ssh: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ssh to {host} failed: {}", err.trim()));
    }
    let local = free_port()?;
    let spec = format!("127.0.0.1:{local}:{remote_addr}");
    let mut cmd = Command::new("ssh");
    cmd.args(["-o", install::CONTROL_PATH, "-O", "forward", "-L", &spec, host]);
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("could not run ssh: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("could not forward a port to {host}: {}", err.trim()));
    }
    *session.1.lock().unwrap() = Some(MuxForward { host: host.to_string(), spec });
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], local).into(), Duration::from_millis(200)).is_err() {
        if std::time::Instant::now() > deadline {
            session.close();
            return Err(format!("timed out opening the ssh tunnel to {host}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(local)
}

/// Windows' OpenSSH can't share connections: the tunnel is its own `ssh -N -L`
/// process (one more login), killed on the next connect or when the app quits.
#[cfg(not(unix))]
fn forward(host: &str, remote_addr: &str, session: &Session) -> Result<u16, String> {
    let local = free_port()?;
    let mut cmd = Command::new("ssh");
    cmd.args([
        "-T", "-N",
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
fn connect_local(root: String, window: tauri::Window, sessions: State<Sessions>) -> Result<Target, String> {
    let session = sessions.get(window.label());
    let mut root = if root.is_empty() { "~".to_string() } else { root };
    if let Some(rest) = root.strip_prefix('~') {
        let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default();
        root = format!("{home}{rest}");
    }
    let mut cmd = Command::new(local_daemon());
    // relative folders ("Desktop/") are relative to home, as the folder picker lists them
    // and as over ssh; an app opened from Finder or Explorer otherwise starts in /
    cmd.current_dir(ssh_config::home());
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

#[derive(Serialize)]
struct ConfigFile {
    root: String, // folder to open: ~/.ssh, or the file's own folder outside it
    file: String, // the file, relative to root
}

/// Where ~/.ssh/config (or one of its Include'd files, as `ssh_hosts` lists
/// them) is, for the hosts list's gear, which opens it in Raylith itself.
/// Creates ~/.ssh/config if it doesn't exist yet.
#[tauri::command]
fn ssh_config_file(file: Option<String>) -> Result<ConfigFile, String> {
    let home = ssh_config::home();
    let dir = home.join(".ssh");
    let main = dir.join("config");
    let path = match file {
        None => main.clone(),
        // only files the host list came from, not any path the page names
        Some(f) if ssh_config::load().iter().any(|g| g.file == f) => match f.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(f),
        },
        Some(f) => return Err(format!("{f} is not part of ~/.ssh/config")),
    };
    if path == main && !main.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(&main, "# Hosts for ssh and Raylith Editor. Example:\n#\n# Host devbox\n#   HostName devbox.example.com\n#   User me\n").map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            let _ = std::fs::set_permissions(&main, std::fs::Permissions::from_mode(0o600));
        }
    }
    let root = if path.starts_with(&dir) { dir } else { path.parent().map(PathBuf::from).unwrap_or(dir) };
    let rel = path.strip_prefix(&root).map_err(|e| e.to_string())?;
    Ok(ConfigFile {
        root: root.to_string_lossy().into_owned(),
        file: rel.to_string_lossy().replace('\\', "/"),
    })
}

static NEXT_WINDOW: AtomicU32 = AtomicU32::new(2);

/// Opens another window (a connect screen of its own), offset from the one
/// asking. `open` is handed to the new window (see `take_open`): JSON for a
/// host or folder to pick or connect to right away.
#[tauri::command]
async fn new_window(app: AppHandle, window: tauri::Window, open: Option<String>) -> Result<(), String> {
    let mut conf = app.config().app.windows.first().cloned().ok_or("no window config")?;
    conf.label = format!("w{}", NEXT_WINDOW.fetch_add(1, Ordering::Relaxed));
    if let Some(o) = open {
        app.state::<PendingOpen>().0.lock().unwrap().insert(conf.label.clone(), o);
    }
    let mut b = tauri::WebviewWindowBuilder::from_config(&app, &conf).map_err(|e| e.to_string())?;
    // see own_title_bar
    #[cfg(not(target_os = "macos"))]
    {
        b = b.decorations(false);
    }
    if let (Ok(pos), Ok(scale)) = (window.outer_position(), window.scale_factor()) {
        let p = pos.to_logical::<f64>(scale);
        b = b.position(p.x + 28.0, p.y + 28.0);
    }
    b.build().map_err(|e| e.to_string())?;
    Ok(())
}

/// Drops this window's connection (tunnel, or the local daemon), so the window
/// can go back to the connect screen. A remote raylithd and its Claude keep running.
#[tauri::command]
fn disconnect(window: tauri::Window, sessions: State<Sessions>) {
    sessions.close(window.label());
}

/// This build's version (vYY.WW.NN without the v), or "dev" for a build not
/// made by scripts/build.mjs.
/// Opens an https link in the system browser (the GitHub page of a project).
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    if !url.starts_with("https://") || url.chars().any(|c| c.is_whitespace() || c == '"') {
        return Err("not an https link".into());
    }
    #[cfg(target_os = "macos")]
    let r = Command::new("open").arg(&url).spawn();
    #[cfg(target_os = "windows")]
    let r = Command::new("rundll32").args(["url.dll,FileProtocolHandler", &url]).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = Command::new("xdg-open").arg(&url).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

/// Who and where "This computer" is, shown like an ssh host's user@hostname.
#[tauri::command]
fn local_identity() -> String {
    let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
    let host = std::process::Command::new("hostname")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().trim_end_matches(".local").to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .unwrap_or_else(|| "localhost".into());
    if user.is_empty() { host } else { format!("{user}@{host}") }
}

/// macOS gets an overlay title bar (tauri.conf.json): the traffic lights sit on
/// Raylith's own top bar. Linux and Windows have no such style, so the system
/// title bar goes and the top bar draws minimize, maximize and close itself
/// (Tauri still lets the edges resize an undecorated window there).
#[cfg(not(target_os = "macos"))]
fn own_title_bar(app: &tauri::App) {
    for w in app.webview_windows().values() {
        let _ = w.set_decorations(false);
        #[cfg(windows)]
        let _ = w.set_shadow(true);
    }
}

#[tauri::command]
fn app_version() -> &'static str {
    option_env!("RAYLITH_VERSION").unwrap_or("dev")
}

/// What `new_window` was asked to open in this window, once.
#[tauri::command]
fn take_open(window: tauri::Window, pending: State<PendingOpen>) -> Option<String> {
    pending.0.lock().unwrap().remove(window.label())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // ssh runs this same binary to ask for a PIN, passphrase or key touch.
    askpass::helper();
    login_path::adopt(); // ssh/git/claude as in your terminal (security keys need Homebrew's ssh on macOS)
    let mut prompts = askpass::prepare();
    tauri::Builder::default()
        .manage(Sessions::default())
        .manage(PendingOpen::default())
        .setup(move |app| {
            #[cfg(not(target_os = "macos"))]
            own_title_bar(app);
            if let Some((listener, token)) = prompts.take() {
                askpass::serve_on(app.handle(), listener, token);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![connect_ssh, connect_local, ssh_hosts, list_dirs, ssh_config_file, new_window, take_open, app_version, local_identity, open_url, disconnect, askpass::ssh_prompt_reply])
        .on_window_event(|window, event| {
            // a closed window drops its tunnel (the daemon and Claude keep running)
            if let tauri::WindowEvent::Destroyed = event {
                window.app_handle().state::<Sessions>().close(window.label());
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building Raylith Editor")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                app.state::<Sessions>().close_all();
            }
        });
}
