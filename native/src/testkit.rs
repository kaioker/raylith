//! For tests that talk to a real raylithd (`cargo test -- --ignored`, after
//! `cargo xtask daemon`). By default it starts one on this computer in a fresh
//! git repository; with RAYLITH_WIRE_HOST set (an ssh host), it connects
//! there the way the app does, project folder RAYLITH_WIRE_ROOT (default ~).

use crate::rpc::Rpc;
use raylith_connect::Session;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

/// A live connection; closing the session stops a local daemon.
pub struct Daemon {
    pub rpc: Rpc,
    pub remote: bool,
    pub target: raylith_connect::Target,
    pub session: Arc<Session>,
    /// the local test repository, removed when done
    repo: Option<PathBuf>,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.session.close();
        if let Some(r) = &self.repo {
            let _ = std::fs::remove_dir_all(r); // best effort: it's in the temp folder anyway
        }
    }
}

/// Connects to the host under test; `name` keeps local test repos apart.
pub fn daemon(name: &str) -> Daemon {
    let host = std::env::var("RAYLITH_WIRE_HOST").unwrap_or_default();
    start(host.is_empty().then(|| repo(name)), host)
}

/// A daemon on this computer always: for the UI tests, which check the files it writes.
pub fn local_daemon(name: &str) -> Daemon {
    start(Some(repo(name)), String::new())
}

/// The same, on a folder that only holds repositories: each of `dirs` is one.
pub fn local_daemon_over(name: &str, dirs: &[&str]) -> Daemon {
    let top = fresh_dir(name);
    for d in dirs {
        fill(&top.join(d));
    }
    start(Some(top), String::new())
}

fn start(local: Option<PathBuf>, host: String) -> Daemon {
    let session = Arc::new(Session::default());
    let target = if let Some(root) = &local {
        raylith_connect::connect_local(&session, &crate::connect::local_daemon(), &root.to_string_lossy())
    } else {
        let root = std::env::var("RAYLITH_WIRE_ROOT").unwrap_or_else(|_| "~".into());
        raylith_connect::connect_ssh(&session, &crate::connect::remote_dir(), &|m| eprintln!("{m}"), &host, &root)
    };
    let target = match target {
        Ok(t) => t,
        Err(e) => panic!("could not start raylithd (run cargo xtask daemon first?): {e}"),
    };
    let rpc = match smol::block_on(Rpc::connect(&target.url, &target.token)) {
        Ok(r) => r,
        Err(e) => panic!("could not connect: {e}"),
    };
    Daemon { rpc, remote: local.is_none(), target, session, repo: local }
}

impl Daemon {
    /// The local test repository (None over ssh).
    pub fn repo(&self) -> Option<&std::path::Path> {
        self.repo.as_deref()
    }

    /// What the connect screen hands the workspace.
    pub fn connected(&self) -> crate::connect::Connected {
        crate::connect::Connected { rpc: self.rpc.clone(), target: self.target.clone(), link: std::rc::Rc::new(crate::connect::Link(self.session.clone())), server: String::new(), open_file: None, tab: None, back: None, ssh_only: false }
    }
}

/// A fresh repository: two commits on main, a tag, one modified and one untracked file.
fn repo(name: &str) -> PathBuf {
    let dir = fresh_dir(name);
    fill(&dir);
    dir
}

fn fresh_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("raylith-wire-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir); // left from an earlier run, or not there
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn fill(dir: &std::path::Path) {
    std::fs::create_dir_all(dir).expect("a folder");
    let git = |args: &[&str]| {
        let ok = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).current_dir(dir).status().is_ok_and(|s| s.success());
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("README.md"), "# hi\n").expect("write");
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "First"]);
    std::fs::write(dir.join("a.txt"), "a\n").expect("write");
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "Second"]);
    git(&["tag", "v1"]);
    std::fs::write(dir.join("README.md"), "# hi\nmore\n").expect("write");
    std::fs::write(dir.join("new.txt"), "new\n").expect("write");
}

/// A headless app (GPUI's test platform) with Raylith's theme, keys and components set up.
pub fn ui_app() -> gpui::TestAppContext {
    let cx = gpui::TestAppContext::single();
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::apply(cx);
        crate::servers::init(cx);
        crate::workspace::init(cx);
        crate::files::init(cx);
        crate::terminal::init(cx);
        crate::agent::init(cx);
        crate::connect::init(cx);
        crate::menus::init(cx);
    });
    cx
}

/// A connection to a stand-in for raylithd, whose every answer is `answer`'s: it may
/// take its time (each call has a thread).
pub fn stand_in(answer: impl Fn(&str, &serde_json::Value) -> Result<serde_json::Value, String> + Send + Sync + 'static) -> Rpc {
    use async_tungstenite::tungstenite::Message;
    use futures::StreamExt as _;
    let answer = Arc::new(answer);
    let listener = smol::block_on(smol::net::TcpListener::bind("127.0.0.1:0")).expect("a port");
    let url = format!("ws://{}/ws", listener.local_addr().expect("bound"));
    smol::spawn(async move {
        let (stream, _) = listener.accept().await.expect("a client");
        let (mut out, mut calls) = async_tungstenite::accept_async(stream).await.expect("a handshake").split();
        let (tx, rx) = smol::channel::unbounded::<String>();
        let writer = smol::spawn(async move {
            while let Ok(m) = rx.recv().await {
                if out.send(Message::Text(m.into())).await.is_err() {
                    return; // the test is over
                }
            }
        });
        while let Some(Ok(Message::Text(call))) = calls.next().await {
            let call: serde_json::Value = serde_json::from_str(&call).expect("a call");
            let (tx, answer) = (tx.clone(), answer.clone());
            std::thread::spawn(move || {
                let said = match answer(call["method"].as_str().unwrap_or_default(), &call["params"]) {
                    Ok(v) => serde_json::json!({ "id": call["id"], "result": v }),
                    Err(e) => serde_json::json!({ "id": call["id"], "error": e }),
                };
                let _ = tx.try_send(said.to_string()); // the test may be over
            });
        }
        drop(writer);
    })
    .detach();
    smol::block_on(Rpc::connect(&url, "t")).expect("connected")
}

/// Runs the app until `done` holds, letting the daemon (real time, other threads) answer; at most ~10 s.
pub fn settle(cx: &mut gpui::VisualTestContext, mut done: impl FnMut(&mut gpui::VisualTestContext) -> bool) -> bool {
    for _ in 0..500 {
        cx.run_until_parked();
        if done(cx) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// Pictures of windows that are never shown: real text and a real (Metal)
/// renderer, nothing on screen. `cargo test shots -- --ignored` writes them to
/// target/shots (or $RAYLITH_SHOTS), for checking how something looks without
/// taking the screen from whoever is working.
#[cfg(target_os = "macos")]
pub mod shots {
    use gpui::{AnyWindowHandle, HeadlessAppContext};
    use std::path::PathBuf;
    use std::time::Duration;

    pub fn app() -> HeadlessAppContext {
        let mut cx = HeadlessAppContext::with_platform(
            std::sync::Arc::new(gpui_platform_apple::AppleTextSystem::new()),
            std::sync::Arc::new(crate::icons::AppAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        cx.allow_parking();
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply(cx);
            crate::servers::init(cx);
            crate::settings::init(cx);
            crate::workspace::init(cx);
            crate::files::init(cx);
            crate::terminal::init(cx);
            crate::agent::init(cx);
            crate::connect::init(cx);
        crate::menus::init(cx);
            cx.set_global(crate::Prompts::default());
        });
        cx
    }

    /// Lets the app and the daemon (other threads, real time) get on for `ms`.
    pub fn run(cx: &mut HeadlessAppContext, ms: u64) {
        // the test platform's clock only moves when told to: timers (animations, debounces) need it
        for _ in 0..ms / 20 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
            cx.advance_clock(Duration::from_millis(20));
        }
        cx.run_until_parked();
    }

    /// Draws `window` and saves it as `name`.png; returns the path.
    pub fn save(cx: &mut HeadlessAppContext, window: AnyWindowHandle, name: &str) -> PathBuf {
        // animations start on the first frame drawn: draw a few, apart
        for _ in 0..4 {
            run(cx, 100);
            cx.update_window(window, |_, window, cx| drop(window.draw(cx))).expect("draw");
        }
        let dir = std::env::var_os("RAYLITH_SHOTS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/shots"));
        std::fs::create_dir_all(&dir).expect("shots folder");
        let path = dir.join(format!("{name}.png"));
        cx.capture_screenshot(window).expect("a picture").save(&path).expect("saved");
        eprintln!("shot: {}", path.display());
        path
    }
}
