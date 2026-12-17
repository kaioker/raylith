//! Tauri shell for Raylith Editor: starts raylithd (on an SSH host or here, see
//! the raylith-connect crate) and hands its WebSocket URL and token to the web UI.

use raylith_connect::{askpass, login_path, ssh_config, ConfigFile, Sessions, Target};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};

/// Installs raylithd on `host` and tunnels it (raylith_connect::connect_ssh),
/// off the main thread so the window stays responsive during an upload.
#[tauri::command]
async fn connect_ssh(app: AppHandle, window: tauri::Window, host: String, root: String) -> Result<Target, String> {
    let label = window.label().to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let remote = app.path().resource_dir().map_err(|e| e.to_string())?.join("binaries/remote");
        let session = app.state::<Sessions>().get(&label);
        // progress goes only to the window that is connecting
        let progress = |msg: String| {
            let _ = app.emit_to(label.as_str(), "connect-progress", msg);
        };
        raylith_connect::connect_ssh(&session, &remote, &progress, &host, &root)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// raylithd on this computer (it ships next to the app binary).
#[tauri::command]
fn connect_local(root: String, window: tauri::Window, sessions: State<Sessions>) -> Result<Target, String> {
    raylith_connect::connect_local(&sessions.get(window.label()), &raylith_connect::local_daemon(), &root)
}

/// Folder names for the Project folder autocomplete, here or on `host`.
#[tauri::command]
async fn list_dirs(host: Option<String>, dir: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || raylith_connect::list_dirs(host.as_deref(), &dir))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn ssh_config_file(file: Option<String>) -> Result<ConfigFile, String> {
    raylith_connect::ssh_config_file(file.as_deref())
}

#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    raylith_connect::open_url(&url)
}

#[tauri::command]
fn local_identity() -> String {
    raylith_connect::local_identity()
}

#[tauri::command]
fn ssh_prompt_reply(id: u64, answer: Option<String>) {
    askpass::reply(id, answer)
}

/// ssh prompts go to every window as events; the one connecting shows them.
struct WindowPrompts(AppHandle);

impl askpass::PromptSink for WindowPrompts {
    fn show(&self, p: askpass::Prompt) {
        let _ = self.0.emit("ssh-prompt", p);
    }
    fn done(&self, id: u64) {
        let _ = self.0.emit("ssh-prompt-done", id);
    }
}

/// What a new window should do first (a folder to open), by window label.
#[derive(Default)]
struct PendingOpen(Mutex<HashMap<String, String>>);

/// Hosts from ~/.ssh/config, one group per Include'd file (see ssh_config.rs).
#[tauri::command]
fn ssh_hosts() -> Vec<ssh_config::SshGroup> {
    ssh_config::load()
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
                askpass::serve_on(Arc::new(WindowPrompts(app.handle().clone())), listener, token);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![connect_ssh, connect_local, ssh_hosts, list_dirs, ssh_config_file, new_window, take_open, app_version, local_identity, open_url, disconnect, ssh_prompt_reply])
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
