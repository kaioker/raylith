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
    start(name, std::env::var("RAYLITH_WIRE_HOST").unwrap_or_default())
}

/// A daemon on this computer always: for the UI tests, which check the files it writes.
pub fn local_daemon(name: &str) -> Daemon {
    start(name, String::new())
}

fn start(name: &str, host: String) -> Daemon {
    let session = Arc::new(Session::default());
    let local = host.is_empty().then(|| repo(name));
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
        crate::connect::Connected { rpc: self.rpc.clone(), target: self.target.clone(), link: std::rc::Rc::new(crate::connect::Link(self.session.clone())), server: String::new(), open_file: None, tab: None }
    }
}

/// A fresh repository: two commits on main, a tag, one modified and one untracked file.
fn repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("raylith-wire-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir); // left from an earlier run, or not there
    std::fs::create_dir_all(&dir).expect("temp dir");
    let git = |args: &[&str]| {
        let ok = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).current_dir(&dir).status().is_ok_and(|s| s.success());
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
    dir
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
    });
    cx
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
