//! The connect screen: hosts on the left (This computer, then ~/.ssh/config
//! grouped by file, each with the folders connected to before), host and
//! project folder on the right. Connecting installs or reuses raylithd through
//! raylith-connect, off the UI thread, showing its progress and any ssh prompt.

use crate::buttons;
use crate::motion;
use crate::rpc::Rpc;
use crate::seam;
use crate::store::{self, Mode, Recent, Store};
use crate::theme::{self, Corners as _, alpha, hex};
use crate::wheel::ScrollBox;
use crate::workspace::{Back, Carried};
use crate::Prompts;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use raylith_connect::{Session, Target, askpass, ssh_config};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;


/// A live connection, handed to the workspace.
pub struct Connected {
    pub rpc: Rpc,
    pub target: Target,
    pub link: Rc<Link>,
    /// The ssh host as picked, or "" for this computer: names the window.
    pub server: String,
    /// a file to open once connected, relative to the root (the gear's ssh config)
    pub open_file: Option<String>,
    /// a tab pulled out of another window: what this one starts with
    pub tab: Option<Carried>,
    /// this window had lost its connection: what it brings along
    pub back: Option<Box<Back>>,
    /// a host marked `# raylith-exempt`: ssh.rs, not a workspace
    pub ssh_only: bool,
}

/// The tunnel (or local raylithd) under a connection. Windows made by pulling a
/// tab out share it; it closes with the last of them.
pub struct Link(pub Arc<Session>);

impl Drop for Link {
    fn drop(&mut self) {
        let session = self.0.clone();
        std::thread::spawn(move || session.close()); // it talks to ssh: not on the window's thread
    }
}

/// A connection to make: where, and what to do once connected.
struct Attempt {
    mode: Mode,
    /// the ssh host, or "" for this computer
    host: String,
    folder: String,
    /// a file to open once connected (the gear's ssh config)
    open_file: Option<String>,
    /// list the folder under the host for next time
    remember: bool,
}

/// Where a new window starts: a host picked, and connected to the folder if one is given.
pub struct Start {
    pub mode: Mode,
    pub host: String,
    pub root: String,
}

/// What the form holds, as the list has it: a folder you've used, or else its host.
#[derive(Clone, PartialEq)]
struct Picked {
    mode: Mode,
    host: String,
    root: Option<String>,
}

impl Picked {
    fn is_host(&self, mode: &Mode, host: &str) -> bool {
        self.root.is_none() && self.mode == *mode && self.host == host
    }
    fn is_folder(&self, r: &Recent) -> bool {
        self.root.as_ref() == Some(&r.root) && self.mode == r.mode && self.host == r.host
    }
}

/// Brings the row picked into view, once, when that changes.
#[derive(Clone)]
struct Reveal {
    scroll: ScrollHandle,
    due: Rc<Cell<bool>>,
}

impl Reveal {
    /// A child of the row picked: if the row is out of sight, it goes to the middle of the list.
    fn here(&self) -> impl IntoElement + use<> {
        let this = self.clone();
        let look = move |row: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let list = this.scroll.bounds();
            if !this.due.get() || list.size.height <= px(0.) {
                return;
            }
            this.due.set(false);
            if row.top() < list.top() + seam::SHADE || row.bottom() > list.bottom() {
                let at = this.scroll.offset();
                this.scroll.set_offset(point(at.x, (at.y + list.center().y - row.center().y).min(px(0.))));
                window.defer(cx, |window, _| window.refresh());
            }
        };
        canvas(look, |_, (), _, _| {}).absolute().top_0().left_0().size_full()
    }
}

type OnConnected = Box<dyn Fn(Connected, &mut Window, &mut App)>;

pub struct ConnectView {
    store: Store,
    /// the menus in the top bar, where the system has no menu bar
    menus: Option<Entity<crate::menus::Strip>>,
    groups: Vec<ssh_config::SshGroup>,
    local_id: String,
    mode: Mode,
    host: Entity<InputState>,
    folder: Entity<InputState>,
    filter: Entity<InputState>,
    hosts_scroll: ScrollHandle,
    /// what the list last scrolled to, and whether it still has to
    revealed: Option<Picked>,
    reveal_due: Rc<Cell<bool>>,
    status: SharedString,
    error: SharedString,
    busy: bool,
    /// The connect in progress, for Close: its number, session and host.
    running: Option<(u64, Arc<Session>, String)>,
    attempts: u64,
    prompt: Option<(askpass::Prompt, Entity<InputState>)>,
    suggestions: Vec<String>,
    suggest_base: String,
    suggesting: bool,
    /// The row the arrow keys are on: 0 is the folder itself, then what's in it.
    suggest_at: Option<usize>,
    suggest_scroll: ScrollHandle,
    /// What's typed is still being looked up, and Tab was pressed meanwhile.
    listing: bool,
    tab_waits: bool,
    on_connected: Option<OnConnected>,
    /// only how the connect goes, in a window that lost its connection
    bare: bool,
    _subs: Vec<Subscription>,
    _tasks: Vec<Task<()>>,
    suggest_task: Option<Task<()>>,
}

/// What `cargo xtask daemon` built, for an app run from the repo. A release finds it from
/// where it's run: the path of the computer it was built on has no place in it.
fn repo_daemons() -> PathBuf {
    #[cfg(debug_assertions)]
    return PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../dist/daemon"));
    #[cfg(not(debug_assertions))]
    std::env::current_exe().unwrap_or_default().join("../../../../dist/daemon") // native/target/release/raylith
}

/// Where the bundled raylithd builds for remote hosts are (raylithd-<os>-<arch>.gz).
pub(crate) fn remote_dir() -> PathBuf {
    if let Ok(d) = std::env::var("RAYLITH_REMOTE_DIR") {
        return d.into();
    }
    // next to the app (packaged), else the repo's build output (development)
    let exe_dir = raylith_connect::app_exe().and_then(|e| e.parent());
    let bundled = exe_dir.map(|d| if cfg!(target_os = "macos") { d.join("../Resources/remote") } else { d.join("remote") });
    match bundled {
        Some(b) if b.exists() => b,
        _ => repo_daemons(),
    }
}

/// raylithd for this computer: next to the app, the repo's sidecar build, or PATH.
pub(crate) fn local_daemon() -> PathBuf {
    if let Ok(d) = std::env::var("RAYLITHD") {
        return d.into();
    }
    let next_to_app = raylith_connect::local_daemon();
    if next_to_app.is_absolute() {
        return next_to_app;
    }
    let dev = repo_daemons().join(if cfg!(windows) { "raylithd.exe" } else { "raylithd" });
    if dev.exists() { dev } else { next_to_app }
}

/// This computer's raylithd for a terminal with ssh in it, in a folder of Raylith's: it's
/// no project, so nothing of one is read or written there.
fn terminal_only(session: &Session) -> Result<raylith_connect::Target, String> {
    let dir = store::path().with_file_name("ssh");
    std::fs::create_dir_all(&dir).map_err(|e| format!("could not make {}: {e}", dir.display()))?;
    raylith_connect::connect_local(session, &local_daemon(), &dir.to_string_lossy())
}

impl ConnectView {
    /// The ssh config's hosts, for the website's pictures.
    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn site_groups(&mut self, groups: Vec<raylith_connect::ssh_config::SshGroup>, cx: &mut Context<Self>) {
        self.groups = groups;
        cx.notify();
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>, on_connected: OnConnected, start: Option<Start>) -> Self {
        let store = Store::load();
        let mode = store.last_mode.clone().unwrap_or(Mode::Ssh);
        let host_value = if mode == Mode::Ssh { store.last_host.clone() } else { String::new() };
        let host = cx.new(|cx| {
            InputState::new(window, cx).placeholder("user@devbox, or pick one").default_value(host_value)
        });
        let folder = cx.new(|cx| InputState::new(window, cx).placeholder("~/code/myproject").default_value(store.last_folder.clone()));
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter hosts and folders"));
        let subs = Self::watch_inputs(&host, &folder, &filter, window, cx);
        let mut this = Self {
            store,
            menus: crate::menus::Strip::new(cx),
            groups: Vec::new(),
            local_id: String::new(),
            mode,
            host,
            folder,
            filter,
            hosts_scroll: ScrollHandle::new(),
            revealed: None,
            reveal_due: Default::default(),
            status: "".into(),
            error: "".into(),
            busy: false,
            running: None,
            attempts: 0,
            prompt: None,
            suggestions: Vec::new(),
            suggest_base: String::new(),
            suggesting: false,
            suggest_at: None,
            suggest_scroll: ScrollHandle::new(),
            listing: false,
            tab_waits: false,
            on_connected: Some(on_connected),
            bare: false,
            _subs: subs,
            _tasks: Vec::new(),
            suggest_task: None,
        };
        this.load_hosts(window, cx);
        // back from editing ~/.ssh/config: pick up the changes
        this._subs.push(crate::servers::watch(cx));
        this._subs.push(cx.observe_global_in::<Prompts>(window, |this, window, cx| this.sync_prompt(window, cx)));
        this.sync_prompt(window, cx);
        this._subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() && !this.busy {
                this.load_hosts(window, cx);
            }
        }));
        // opened with Cmd-click on a host or folder: pick it, or connect right away
        if let Some(st) = start {
            cx.defer_in(window, move |this, window, cx| {
                if st.root.is_empty() {
                    this.pick(st.mode, &st.host, window, cx);
                } else {
                    this.connect_to(&Recent { mode: st.mode, host: st.host, root: st.root, at: 0 }, window, cx);
                }
            });
        }
        this
    }

    /// Connects a window again that lost its connection. It shows how that goes, and
    /// what ssh asks; the rest is the window's (workspace/again.rs).
    pub fn again(window: &mut Window, cx: &mut Context<Self>, on_connected: OnConnected, start: Start) -> Self {
        Self { bare: true, ..Self::new(window, cx, on_connected, Some(start)) }
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    #[cfg(test)]
    pub fn pretend_failed(&mut self, error: &str, cx: &mut Context<Self>) {
        self.error = error.to_string().into();
        cx.notify();
    }

    /// The window stops waiting for it.
    pub fn give_up(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.close(cx);
        }
    }

    /// Typing a host leaves This computer; the folder box suggests folders and
    /// connects on Enter; the filter narrows the host list.
    fn watch_inputs(host: &Entity<InputState>, folder: &Entity<InputState>, filter: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) -> Vec<Subscription> {
        vec![
            cx.subscribe_in(host, window, |this, _, ev: &InputEvent, _, cx| match ev {
                InputEvent::Change => {
                    if this.mode == Mode::Local && !this.host_text(cx).is_empty() {
                        this.mode = Mode::Ssh; // typing a host leaves This computer
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {}
                _ => {}
            }),
            cx.subscribe_in(folder, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change | InputEvent::Focus => this.suggest(window, cx),
                InputEvent::PressEnter { .. } => {
                    match this.suggest_at {
                        Some(at) if this.suggesting => this.take(at, window, cx),
                        _ if this.suggesting => this.close_suggestions(cx),
                        _ => this.connect(window, cx),
                    }
                }
                InputEvent::Blur => {}
            }),
            cx.subscribe_in(filter, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ]
    }

    /// The gear: opens ~/.ssh/config (or an Include'd file) in Raylith itself, on this computer.
    fn edit_config(&mut self, file: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        match raylith_connect::ssh_config_file(file.as_deref()) {
            Ok(c) => self.run_connect(Attempt { mode: Mode::Local, host: String::new(), folder: c.root, open_file: Some(c.file), remember: false }, window, cx),
            Err(e) => {
                self.error = e.into();
                cx.notify();
            }
        }
    }

    fn load_hosts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let task = cx.spawn_in(window, async move |this, cx| {
            let (groups, id) = cx.background_spawn(async { (ssh_config::load(), raylith_connect::local_identity()) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.groups.is_empty() {
                    this.revealed = None; // the rows are only now where they belong
                }
                this.see_hosts(&groups, window, cx);
                this.groups = groups;
                this.local_id = id;
                cx.notify();
            });
        });
        self._tasks.push(task);
    }

    /// Hosts that got another name in the ssh config keep what they had under the old one.
    fn see_hosts(&mut self, groups: &[ssh_config::SshGroup], window: &mut Window, cx: &mut Context<Self>) {
        let now = groups.iter().flat_map(|g| &g.hosts).map(|h| (h.alias.clone(), store::Address::of(h))).collect();
        self.store = Store::load(); // another window may have been at it
        let before = self.store.hosts.clone();
        let renamed = self.store.see_hosts(&now);
        for (old, new) in &renamed {
            self.renamed(old, new, window, cx);
        }
        if !renamed.is_empty() || self.store.hosts != before {
            self.store.save();
        }
    }

    /// The host was renamed: its color, its settings and what the form says go along.
    fn renamed(&mut self, old: &str, new: &str, window: &mut Window, cx: &mut Context<Self>) {
        crate::servers::renamed(old, new, cx);
        if let Some(own) = crate::settings::get(cx).connections.get(old).cloned() {
            crate::settings::update(cx, |s| {
                s.connections.entry(new.to_string()).or_insert(own);
            });
        }
        if self.mode == Mode::Ssh && self.host_text(cx) == old {
            self.host.update(cx, |s, cx| s.set_value(new.to_string(), window, cx));
        }
        crate::menus::show_recent(&self.store, cx);
        cx.notify();
    }

    /// You say host `old`, which the ssh config doesn't have, is `new` there.
    fn is_now(&mut self, old: &str, new: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.store.rename_host(old, new);
        self.store.save();
        self.renamed(old, new, window, cx);
    }

    /// The form's host can't have raylithd: it gets a terminal, and has no folder to pick.
    fn exempt(&self, cx: &App) -> bool {
        self.mode == Mode::Ssh && ssh_config::exempt(&self.groups, &self.host_text(cx))
    }

    fn host_text(&self, cx: &App) -> String {
        self.host.read(cx).value().trim().to_string()
    }
    fn folder_text(&self, cx: &App) -> String {
        self.folder.read(cx).value().trim().to_string()
    }

    /// What in the list the form stands for, whether you clicked it, typed it or it was filled in.
    fn picked(&self, cx: &App) -> Picked {
        let (mode, host, folder) = (self.mode.clone(), self.host_text(cx), self.folder_text(cx));
        let host = if mode == Mode::Local { String::new() } else { host };
        let root = self.store.folders_for(&mode, &host).into_iter().filter(|_| !self.exempt(cx)).find(|r| store::trim_slash(&r.root) == store::trim_slash(&folder)).map(|r| r.root.clone());
        Picked { mode, host, root }
    }

    /// Takes a folder off the list. The folder itself stays as it is.
    fn forget(&mut self, r: &Recent, cx: &mut Context<Self>) {
        self.store.forget(&r.mode, &r.host, &r.root);
        crate::menus::show_recent(&self.store, cx);
        self.store.save();
        cx.notify();
    }

    /// A host, itself: its home folder, where connecting with no folder goes. A
    /// folder of its own is picked from the folders under it (fill_in).
    fn pick(&mut self, mode: Mode, alias: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = mode;
        self.host.update(cx, |s, cx| s.set_value(alias.to_string(), window, cx));
        self.folder.update(cx, |s, cx| s.set_value(HOME, window, cx));
        self.close_suggestions(cx);
        self.error = "".into();
        cx.notify();
    }

    /// Folder suggestions: the folders inside what's typed so far, dot folders last.
    fn suggest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.exempt(cx) {
            return;
        }
        let host = match self.mode {
            Mode::Local => None,
            Mode::Ssh => match self.host_text(cx) {
                h if h.is_empty() => return,
                h => Some(h),
            },
        };
        let mut value = self.folder_text(cx);
        if value == HOME {
            value.push('/'); // what's in it, not names starting with ~
        }
        let cut = value.rfind(['/', '\\']).map(|i| i + 1).unwrap_or(0);
        let (dir, partial) = (value[..cut].to_string(), value[cut..].to_lowercase());
        (self.listing, self.tab_waits) = (true, false);
        self.suggest_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let listing = {
                let (host, dir) = (host.clone(), dir.clone());
                cx.background_spawn(async move { raylith_connect::list_dirs(host.as_deref(), &dir) }).await
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.listing = false;
                let tab = std::mem::take(&mut this.tab_waits);
                let Ok(mut names) = listing else { return };
                names.retain(|n| n.to_lowercase().starts_with(&partial));
                names.sort_by(|a, b| a.starts_with('.').cmp(&b.starts_with('.')).then_with(|| a.to_lowercase().cmp(&b.to_lowercase())));
                names.truncate(300);
                this.suggestions = names;
                this.suggest_base = dir;
                this.suggesting = true;
                this.suggest_at = None;
                this.suggest_scroll.scroll_to_item(0);
                if tab && !this.suggestions.is_empty() {
                    this.take(1, window, cx);
                    this.suggest(window, cx);
                }
                cx.notify();
            });
        }));
    }

    /// Fills in a suggestion and closes the list; Connect connects.
    fn choose(&mut self, name: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let base = if self.suggest_base.is_empty() { "~/".to_string() } else { self.suggest_base.clone() };
        let value = match name {
            None => base,
            Some(n) => format!("{}{n}/", self.suggest_base),
        };
        self.folder.update(cx, |s, cx| s.set_value(value, window, cx));
        self.close_suggestions(cx);
    }

    /// Fills in the row at `at` (see suggest_at).
    fn take(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let name = at.checked_sub(1).and_then(|i| self.suggestions.get(i)).cloned();
        self.choose(name.as_deref(), window, cx);
    }

    /// Closes the list, and forgets one that's on its way.
    fn close_suggestions(&mut self, cx: &mut Context<Self>) {
        self.suggest_task = None;
        (self.suggesting, self.listing, self.tab_waits, self.suggest_at) = (false, false, false, None);
        cx.notify();
    }

    /// The arrow keys: the first press lands on the first folder, or the last.
    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        if !self.suggesting {
            return;
        }
        let rows = self.suggestions.len() + 1;
        let at = match (self.suggest_at, down) {
            (None, true) => 1 % rows,
            (None, false) => rows - 1,
            (Some(at), true) => (at + 1) % rows,
            (Some(at), false) => (at + rows - 1) % rows,
        };
        self.suggest_at = Some(at);
        self.suggest_scroll.scroll_to_item(at);
        cx.notify();
    }

    /// Tab: into the folder the arrows are on, else the first one, and lists what's
    /// in there. With none to take it goes to the next field, as Tab does.
    fn tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.suggest_at {
            Some(at) => self.take(at, window, cx),
            // the list up there is for what was typed before: wait for this one
            None if self.listing && !self.tab_waits => {
                self.tab_waits = true;
                return;
            }
            None if self.listing || self.suggestions.is_empty() => {
                cx.propagate();
                return;
            }
            None => self.take(1, window, cx),
        }
        self.suggest(window, cx);
    }

    /// Puts a folder you've used into the form, ready to connect.
    fn fill_in(&mut self, r: &Recent, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = r.mode.clone();
        self.host.update(cx, |s, cx| s.set_value(r.host.clone(), window, cx));
        self.folder.update(cx, |s, cx| s.set_value(r.root.clone(), window, cx));
        self.close_suggestions(cx);
        self.error = "".into();
        cx.notify();
    }

    fn connect_to(&mut self, r: &Recent, window: &mut Window, cx: &mut Context<Self>) {
        self.fill_in(r, window, cx);
        self.connect(window, cx);
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let (mode, host, folder) = (self.mode.clone(), self.host_text(cx), self.folder_text(cx));
        if mode == Mode::Ssh && host.is_empty() {
            self.error = "Pick a host, or This computer.".into();
            cx.notify();
            return;
        }
        self.store.last_mode = Some(mode.clone());
        self.store.last_host = host.clone();
        self.store.last_folder = folder.clone();
        self.store.save();
        self.run_connect(Attempt { mode, host, folder, open_file: None, remember: true }, window, cx);
    }

    /// Connects to a folder on a host (or this computer).
    fn run_connect(&mut self, attempt: Attempt, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.close_suggestions(cx);
        self.error = "".into();
        self.status = if attempt.mode == Mode::Ssh { format!("Connecting to {}…", attempt.host).into() } else { "Starting raylithd…".into() };
        cx.notify();
        let (ptx, prx) = smol::channel::unbounded::<String>();
        self._tasks.push(self.show_progress(prx, cx));
        let session = Arc::new(Session::default());
        self.attempts += 1;
        let id = self.attempts;
        self.running = Some((id, session.clone(), attempt.host.clone()));
        let (mode, host, folder) = (attempt.mode.clone(), attempt.host.clone(), attempt.folder.clone());
        let marked = mode == Mode::Ssh && ssh_config::exempt(&self.groups, &host);
        let task = cx.spawn_in(window, async move |this, cx| {
            let s = session.clone();
            let (target, ssh_only) = cx
                .background_spawn(async move {
                    // a window that opens connecting hasn't read the ssh config yet
                    if marked || mode == Mode::Ssh && ssh_config::exempt(&ssh_config::load(), &host) {
                        return (terminal_only(&s), true);
                    }
                    // the progress window may be gone: then nobody is reading these lines
                    let progress = move |m: String| drop(ptx.try_send(m));
                    let target = match mode {
                        Mode::Ssh => raylith_connect::connect_ssh(&s, &remote_dir(), &progress, &host, &folder),
                        Mode::Local => raylith_connect::connect_local(&s, &local_daemon(), &folder),
                    };
                    (target, false)
                })
                .await;
            let result = match target {
                Ok(t) => Rpc::connect(&t.url, &t.token).await.map(|rpc| (t, rpc)),
                Err(e) => Err(e),
            };
            let failed = this.update_in(cx, |this, window, cx| this.finish_connect(id, result, Attempt { remember: attempt.remember && !ssh_only, ..attempt }, ssh_only, session.clone(), window, cx));
            if failed.is_err() {
                session.close(); // the window closed while connecting
            }
        });
        self._tasks.push(task);
    }

    /// Progress lines from the connecting thread, under the Connect button.
    fn show_progress(&self, prx: smol::channel::Receiver<String>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Ok(msg) = prx.recv().await {
                let shown = this.update(cx, |this, cx| {
                    this.status = msg.into();
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        })
    }

    /// Connected: remember the folder and hand over to the workspace. Or say why not.
    fn finish_connect(&mut self, id: u64, result: Result<(raylith_connect::Target, Rpc), String>, attempt: Attempt, ssh_only: bool, session: Arc<Session>, window: &mut Window, cx: &mut Context<Self>) {
        // closed: the form has moved on, whatever this attempt came back with
        if self.running.as_ref().is_none_or(|(r, ..)| *r != id) || session.stopping() {
            session.close();
            if self.running.as_ref().is_some_and(|(r, ..)| *r == id) {
                self.stopped(cx);
            }
            return;
        }
        self.running = None;
        self.busy = false;
        let (target, rpc) = match result {
            Ok(ok) => ok,
            Err(e) => {
                session.close();
                self.status = "".into();
                self.error = e.into();
                cx.notify();
                return;
            }
        };
        let Attempt { mode, host, open_file, remember, .. } = attempt;
        let server = if mode == Mode::Ssh { host } else { String::new() };
        if remember {
            self.store.remember(Recent { mode, host: server.clone(), root: target.root.clone(), at: store::now_ms() });
            crate::menus::show_recent(&self.store, cx);
            self.store.save();
        }
        if let Some(done) = self.on_connected.take() {
            done(Connected { rpc, target, link: Rc::new(Link(session)), server, open_file, tab: None, back: None, ssh_only }, window, cx);
        }
    }

    /// Shows the oldest prompt waiting (from any ssh this app runs), or none.
    fn sync_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first = cx.try_global::<Prompts>().and_then(|p| p.open.first().cloned());
        if first.as_ref().map(|p| p.id) == self.prompt.as_ref().map(|(p, _)| p.id) {
            return;
        }
        self.prompt = first.map(|p| {
            let input = cx.new(|cx| InputState::new(window, cx).masked(p.kind.is_empty()));
            if p.kind != "none" && window.is_window_active() {
                let focus = input.focus_handle(cx);
                window.defer(cx, move |window, cx| focus.focus(window, cx));
            }
            (p, input)
        });
        cx.notify();
    }

    /// Close, on the prompt or beside Connect: cancels the prompt (ssh stops
    /// itself) and stops the connect (its ssh is killed). If it still hasn't
    /// come back a moment later, the form lets it go and is ready again.
    fn close(&mut self, cx: &mut Context<Self>) {
        self.answer(false, cx);
        let Some((id, session, host)) = self.running.clone() else { return };
        session.stop();
        askpass::cancel_host(&host);
        self.status = "Stopping…".into();
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                if this.running.as_ref().is_some_and(|(r, ..)| *r == id) {
                    this.stopped(cx);
                }
            });
        });
        self._tasks.push(task);
    }

    /// The connect is over, by Close: the form is ready for another.
    fn stopped(&mut self, cx: &mut Context<Self>) {
        self.running = None;
        self.busy = false;
        self.error = "".into();
        self.status = "Stopped.".into();
        cx.notify();
    }

    fn answer(&mut self, ok: bool, cx: &mut Context<Self>) {
        if let Some((p, input)) = self.prompt.take() {
            let answer = if !ok {
                None
            } else if p.kind == "confirm" {
                Some("yes".to_string())
            } else {
                Some(input.read(cx).value().to_string())
            };
            askpass::reply(p.id, answer);
            cx.update_global::<Prompts, _>(|g, _| g.open.retain(|q| q.id != p.id)); // answered here: gone everywhere
        }
        cx.notify();
    }

    // ---- rendering ---------------------------------------------------------

    fn host_list(&mut self, fit: Fit, cx: &mut Context<Self>) -> AnyElement {
        let q = self.filter.read(cx).value().trim().to_lowercase();
        let picked = self.picked(cx);
        if self.revealed.as_ref() != Some(&picked) {
            self.reveal_due.set(true);
            self.revealed = Some(picked.clone());
        }
        let reveal = Reveal { scroll: self.hosts_scroll.clone(), due: self.reveal_due.clone() };
        let mut rows: Vec<AnyElement> = Vec::new();
        let known: Rc<Vec<String>> = Rc::new(self.groups.iter().flat_map(|g| &g.hosts).map(|h| h.alias.clone()).collect());
        let groups = std::mem::take(&mut self.groups);
        let section = |this: &mut Self, name: &str, file: Option<String>, hosts: Vec<(Mode, String, String, String)>, rows: &mut Vec<AnyElement>, cx: &mut Context<Self>| {
            let other = name == OTHERS && file.is_none();
            let mut shown = Vec::new();
            for (mode, alias, label, detail) in hosts {
                let exempt = mode == Mode::Ssh && ssh_config::exempt(&groups, &alias);
                let mounts: Vec<Recent> = this
                    .store
                    .folders_for(&mode, &alias)
                    .into_iter()
                    .filter(|_| !exempt) // it can't open them
                    .filter(|r| q.is_empty() || r.root.to_lowercase().contains(&q))
                    .cloned()
                    .collect();
                let hit = q.is_empty() || label.to_lowercase().contains(&q) || detail.to_lowercase().contains(&q) || !mounts.is_empty();
                if !hit {
                    continue;
                }
                shown.push((mode, alias, label, detail, exempt, mounts));
            }
            let last = shown.len().saturating_sub(1);
            let holds = shown.iter().any(|(mode, alias, ..)| picked.mode == *mode && picked.host == *alias);
            let mut inner: Vec<AnyElement> = Vec::new();
            for (k, (mode, alias, label, detail, exempt, mounts)) in shown.into_iter().enumerate() {
                // a host and its folders, with a line under them where another host follows
                let host = host_row(&mode, &alias, &label, &detail, exempt, picked.is_host(&mode, &alias).then_some(&reveal), cx);
                let host = if other { renamed_menu(host, alias.clone(), known.clone(), cx).into_any_element() } else { host.into_any_element() };
                let folders = (!mounts.is_empty()).then(|| {
                    let rows: Vec<_> = mounts.iter().zip(mount_names(&mounts)).map(|(r, name)| mount_row(r, name, fit.beside, picked.is_folder(r).then_some(&reveal), cx).into_any_element()).collect();
                    div().min_w_0().grid().grid_cols(fit.columns).children(rows)
                });
                let block = if fit.beside {
                    h_flex().items_start().child(div().flex_none().w(HOST_W).child(host)).children(folders.map(|f| f.flex_1()))
                } else {
                    v_flex().child(host).children(folders)
                };
                let block = block.w_full().py_0p5();
                inner.push(if k < last { seam::hairline(block) } else { block }.into_any_element());
            }
            if inner.is_empty() {
                return;
            }
            let id = file.clone().unwrap_or_else(|| name.to_string());
            let open = !q.is_empty() || !this.store.collapsed_groups.contains(&id);
            // folded over what's picked, the group stands in for it
            rows.push(group_row(name, &id, file.clone(), inner.len(), open, (holds && !open).then_some(&reveal), cx).into_any_element());
            if open {
                rows.extend(inner);
            }
        };
        section(self, "Local", None, vec![(Mode::Local, String::new(), "This computer".into(), self.local_id.clone())], &mut rows, cx);
        let mut listed = std::collections::HashSet::new();
        for g in &groups {
            let hosts = g
                .hosts
                .iter()
                .map(|h| {
                    listed.insert(h.alias.clone());
                    let detail = format!(
                        "{}{}{}",
                        h.user.as_ref().map(|u| format!("{u}@")).unwrap_or_default(),
                        h.hostname.clone().unwrap_or_else(|| if h.user.is_some() { h.alias.clone() } else { String::new() }),
                        h.port.as_ref().filter(|p| p.as_str() != "22").map(|p| format!(":{p}")).unwrap_or_default()
                    );
                    (Mode::Ssh, h.alias.clone(), h.alias.clone(), detail)
                })
                .collect();
            section(self, &g.name, Some(g.file.clone()), hosts, &mut rows, cx);
        }
        // hosts typed by hand (not in ~/.ssh/config) that have folders
        let mut others: Vec<String> = self.store.recent.iter().filter(|r| r.mode == Mode::Ssh && !listed.contains(&r.host)).map(|r| r.host.clone()).collect();
        others.dedup();
        others.sort();
        others.dedup();
        if !others.is_empty() {
            section(self, OTHERS, None, others.into_iter().map(|a| (Mode::Ssh, a.clone(), a, String::new())).collect(), &mut rows, cx);
        }
        self.groups = groups;
        if rows.is_empty() {
            rows.push(div().p_3().text_color(hex(theme::CHROME)).child("No matching hosts.").into_any_element());
        }
        let scroll = self.hosts_scroll.clone();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(div().id("hosts").size_full().pl_2().pr(px(14.)).pb_2().overflow_y_scroll().track_scroll(&self.hosts_scroll).children(rows))
            .child(seam::scrolled(move |_| -scroll.offset().y))
            .vertical_scrollbar(&self.hosts_scroll)
            .into_any_element()
    }

    fn suggestion_list(&self, height: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let base = if self.suggest_base.is_empty() { "~/".to_string() } else { self.suggest_base.clone() };
        let at = self.suggest_at;
        let glow = move |row: usize| {
            let on = at == Some(row);
            motion::fill(alpha(theme::TEAL, if on { 0.25 } else { 0. }), alpha(theme::TEAL, if on { 0.3 } else { 0.2 }), theme::RADIUS)
        };
        let menu = theme::menu(div().id("suggest"))
            .debug_selector(|| "suggest".into())
            // the window would take the keys, and the list goes when the box loses them:
            // before the click on it counts
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .mt_1()
            .bg(hex(theme::WHITE));
        let mut list = v_flex()
            .child(
                h_flex()
                    .id("use-dir")
                    .flex_none()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .round()
                    .cursor_pointer()
                    .child(glow(0))
                    .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::TEAL_STRONG)).child("USE THIS DIRECTORY"))
                    .child(div().flex_1().min_w_0().truncate().text_sm().font_family(cx.theme().mono_font_family.clone()).text_color(hex(theme::CHROME)).child(base))
                    .on_click(cx.listener(|this, _, window, cx| this.choose(None, window, cx))),
            );
        for (i, name) in self.suggestions.iter().enumerate() {
            let n = name.clone();
            list = list.child(
                div()
                    .id(("dir", i))
                    .debug_selector(move || format!("dir-{i}"))
                    .flex_none() // it scrolls: a long list doesn't squash its rows
                    .round()
                    .px_2()
                    .py_0p5()
                    .text_sm()
                    .truncate()
                    .font_family(cx.theme().mono_font_family.clone())
                    .cursor_pointer()
                    .child(glow(i + 1))
                    .child(format!("{name}/"))
                    .on_click(cx.listener(move |this, _, window, cx| this.choose(Some(&n), window, cx))),
            );
        }
        let rows = crate::scrollbars::menu_rows("suggest-rows", height - px(10.), &self.suggest_scroll, list); // the menu's own padding
        motion::fade(menu.child(rows), "suggest-in").into_any_element()
    }

    fn prompt_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (p, input) = self.prompt.as_ref()?;
        let touch = p.kind == "none";
        let confirm = p.kind == "confirm";
        Some(
            motion::fade(
                v_flex()
                .gap_2()
                .p_3()
                .round_lg()
                .border_1()
                .border_color(hex(theme::TEAL))
                .bg(hex(theme::WHITE))
                .child(
                    h_flex()
                        .gap_2()
                        .when(touch, |d| d.child(div().flex_none().size(px(10.)).rounded_full().bg(hex(theme::TEAL))))
                        .child(div().flex_1().min_w_0().text_sm().child(match (touch, p.host.is_empty()) {
                            (true, true) => "Touch your security key".to_string(),
                            (true, false) => format!("Touch your security key to log in to {}", p.host),
                            (false, true) => p.prompt.trim().to_string(),
                            (false, false) => format!("{}: {}", p.host, p.prompt.trim()),
                        })),
                )
                .when(touch, |d| d.child(div().text_xs().text_color(hex(theme::CHROME)).child(p.prompt.trim().to_string())))
                .when(!touch && !confirm, |d| d.child(theme::field(Input::new(input))))
                .child(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(buttons::other("prompt-close", cx).label("Close").on_click(cx.listener(|this, _, _, cx| this.close(cx))))
                        .when(!touch, |d| {
                            d.child(
                                buttons::main("prompt-ok")
                                    .label(if confirm { "Yes" } else { "OK" })
                                    .on_click(cx.listener(|this, _, _, cx| this.answer(true, cx))),
                            )
                        }),
                )
                , "prompt-in").into_any_element(),
        )
    }
}

/// The height of a host's row and a folder's, so they line up side by side.
/// The group of hosts the ssh config doesn't have.
const OTHERS: &str = "Other hosts";

const ROW_H: Pixels = px(26.);

/// A right-click on a host the ssh config doesn't have says which one of its hosts it is
/// now: a rename from before Raylith kept their addresses, or to another address too.
fn renamed_menu(row: Stateful<Div>, old: String, known: Rc<Vec<String>>, cx: &mut Context<ConnectView>) -> impl IntoElement {
    let view = cx.entity().downgrade();
    row.context_menu(move |menu, window, cx| {
        let (old, known, view) = (old.clone(), known.clone(), view.clone());
        menu.submenu("This Host Is Now", window, cx, move |menu, _, _| {
            known.iter().fold(menu.scrollable(true), |menu, new| {
                let (old, to, view) = (old.clone(), new.clone(), view.clone());
                menu.item(PopupMenuItem::new(new.clone()).on_click(move |_, window, cx| {
                    // a closed window has no list to change
                    let _ = view.update(cx, |this, cx| this.is_now(&old, &to, window, cx));
                }))
            })
        })
    })
}

/// A host: a dot in its color and its name, large, and "ssh only" where that's all it gets. `picked` when it's what the form holds.
fn host_row(mode: &Mode, alias: &str, label: &str, detail: &str, exempt: bool, picked: Option<&Reveal>, cx: &mut Context<ConnectView>) -> Stateful<Div> {
    let (m, a) = (mode.clone(), alias.to_string());
    let selector = format!("host-{alias}-{}", matches!(mode, Mode::Local));
    let place = if detail.is_empty() { label } else { detail }.to_string();
    // the color its windows have, once you've connected
    let color = crate::servers::known(if matches!(mode, Mode::Local) { "" } else { alias }, cx);
    let on = picked.is_some();
    // its place is kept, so the names line up
    let dot = div().flex_none().size(px(10.)).rounded_full();
    h_flex()
        .debug_selector(|| selector.clone())
        .id(SharedString::from(selector.clone()))
        .w_full()
        .h(ROW_H)
        .px_2()
        .gap_2()
        .round()
        .cursor_pointer()
        .when(on, |d| d.bg(hex(theme::TEAL)).text_color(hex(theme::WHITE)))
        .when(!on, |d| d.child(motion::glow(theme::alpha(theme::TEAL, 0.15), theme::RADIUS)))
        .children(picked.map(Reveal::here))
        .child(dot.when_some(color, |d, c| d.bg(hex(c)).border_1().border_color(hex(if on { theme::WHITE } else { c }))))
        .child(div().flex_1().min_w_0().truncate().text_base().font_weight(FontWeight::BOLD).child(label.to_string()))
        .when(exempt, |d| d.child(div().flex_none().text_xs().when(!on, |d| d.text_color(hex(theme::SIDEBAR))).child("ssh only")))
        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
            if ev.modifiers().secondary(cx) {
                crate::open_window_at(Some(Start { mode: m.clone(), host: a.clone(), root: String::new() }), cx);
                return;
            }
            this.pick(m.clone(), &a, window, cx);
            if ev.click_count() >= 2 {
                this.connect(window, cx);
            }
        }))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(format!("{place}\nClick to pick, double-click to connect\n{}-click: in a new window", if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" })).build(window, cx))
}

/// A host's default folder: its home.
const HOME: &str = "~";

actions!(raylith_connect, [DirUp, DirDown, DirInto, DirClose]);

/// The folder list's keys, over the text box's own while it's open. (Enter is the
/// box's: see watch_inputs.)
pub fn init(cx: &mut App) {
    let ctx = Some("FolderMenu > Input");
    cx.bind_keys([
        KeyBinding::new("up", DirUp, ctx),
        KeyBinding::new("down", DirDown, ctx),
        KeyBinding::new("tab", DirInto, ctx),
        KeyBinding::new("escape", DirClose, ctx),
    ]);
}

/// What a host's folders are called in the list: by their own name, with the folder
/// they're in where two would read the same.
fn mount_names(mounts: &[Recent]) -> Vec<String> {
    let parts: Vec<Vec<&str>> = mounts.iter().map(|r| r.root.split(['/', '\\']).filter(|s| !s.is_empty()).collect()).collect();
    let tail = |i: usize, n: usize| &parts[i][parts[i].len().saturating_sub(n)..];
    let name = |i: usize| {
        let alone = |n: &usize| (0..parts.len()).all(|j| j == i || tail(j, *n) != tail(i, *n));
        let n = (1..=parts[i].len()).find(alone).unwrap_or(1);
        if parts[i].is_empty() { mounts[i].root.clone() } else { tail(i, n).join("/") }
    };
    (0..mounts.len()).map(name).collect()
}

/// A folder of a host's, quieter than the host: `beside` its name, or under it.
fn mount_row(r: &Recent, name: String, beside: bool, picked: Option<&Reveal>, cx: &mut Context<ConnectView>) -> impl IntoElement {
    let (open, menu_for, view) = (r.clone(), r.clone(), cx.entity().downgrade());
    let tip_root = if r.host.is_empty() { format!("this computer: {}", r.root) } else { format!("{}: {}", r.host, r.root) };
    let selector = format!("mount-{}-{}", r.host, r.root);
    let on = picked.is_some();
    h_flex()
        .debug_selector(|| selector.clone())
        .id(SharedString::from(selector.clone()))
        .w_full()
        .min_w_0()
        .h(ROW_H)
        .pl(px(if beside { 8. } else { 40. })) // under it, further in than the host's name
        .pr_2()
        .round()
        .cursor_pointer()
        .when(on, |d| d.bg(hex(theme::TEAL)).text_color(hex(theme::WHITE)))
        .when(!on, |d| d.child(motion::glow(theme::alpha(theme::TEAL, 0.20), theme::RADIUS)))
        .children(picked.map(Reveal::here))
        // only its name: where it is shows when you point at it
        .child(div().flex_1().min_w_0().truncate().text_sm().child(name))
        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
            if ev.modifiers().secondary(cx) {
                crate::open_window_at(Some(Start { mode: open.mode.clone(), host: open.host.clone(), root: open.root.clone() }), cx);
            } else {
                this.fill_in(&open, window, cx);
                if ev.click_count() >= 2 {
                    this.connect(window, cx);
                }
            }
        }))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(format!("{}\nClick to fill in, double-click to connect\n{}-click: in a new window\nRight-click for more", tip_root, if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" })).build(window, cx))
        .context_menu(move |menu, _, _| mount_menu(&menu_for, &view, menu))
}

/// What a right-click on a folder offers.
fn mount_menu(r: &Recent, view: &WeakEntity<ConnectView>, menu: PopupMenu) -> PopupMenu {
    let item = |label: &'static str, act: fn(&mut ConnectView, &Recent, &mut Window, &mut Context<ConnectView>)| {
        let (r, view) = (r.clone(), view.clone());
        PopupMenuItem::new(label).on_click(move |_, window, cx| {
            let _ = view.update(cx, |this, cx| act(this, &r, window, cx));
        })
    };
    menu.item(item("Connect", |this, r, window, cx| {
        this.fill_in(r, window, cx);
        this.connect(window, cx);
    }))
    .item(item("Open in New Window", |_, r, _, cx| {
        crate::open_window_at(Some(Start { mode: r.mode.clone(), host: r.host.clone(), root: r.root.clone() }), cx);
    }))
    .item(item("Copy Path", |_, r, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(r.root.clone()))))
    .separator()
    .item(item("Remove from List", |this, r, _, cx| this.forget(r, cx)))
}

/// The gear that opens an ssh config file in Raylith.
fn gear(id: &str, file: Option<String>, color: u32, cx: &mut Context<ConnectView>) -> impl IntoElement {
    let tip = format!("Edit {}", file.as_deref().unwrap_or("~/.ssh/config"));
    div()
        .id(SharedString::from(format!("gear-{id}")))
        .px_1()
        .text_color(hex(color))
        .hover(|s| s.opacity(0.7))
        .child(gpui_kit::component::Icon::new(IconName::Settings).size(px(13.)))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.edit_config(file.clone(), window, cx);
        }))
}

/// A section's heading. Only its caret folds it: the rest is no button.
fn group_row(name: &str, id: &str, file: Option<String>, count: usize, open: bool, picked: Option<&Reveal>, cx: &mut Context<ConnectView>) -> impl IntoElement {
    let id = id.to_string();
    let gear_id = id.clone();
    let (caret_name, row_name) = (format!("caret-{id}"), format!("group-{id}"));
    let caret = div()
        .id(SharedString::from(caret_name.clone()))
        .debug_selector(move || caret_name)
        .flex_none()
        .w(px(26.)) // as far as the name, to be easy to hit
        .pl_2()
        .py_1()
        .cursor_pointer()
        .hover(|s| s.opacity(0.7))
        .child(if open { "▾" } else { "▸" })
        .on_click(cx.listener(move |this, _, _, cx| {
            let groups = &mut this.store.collapsed_groups;
            if let Some(i) = groups.iter().position(|g| g == &id) {
                groups.remove(i);
            } else {
                groups.push(id.clone());
            }
            this.store.save();
            cx.notify();
        }));
    h_flex()
        .debug_selector(move || row_name)
        .mt_1()
        .pr_2()
        .round_sm()
        .bg(hex(if picked.is_some() { theme::TEAL } else { theme::CHROME }))
        .children(picked.map(Reveal::here))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hex(theme::CARD))
        .child(caret)
        .child(name.to_uppercase())
        .child(div().ml_auto().mr_2().font_weight(FontWeight::NORMAL).child(count.to_string()))
        .children(file.map(|f| gear(&gear_id, Some(f), theme::CARD, cx)))
}

fn field_label(text: &str) -> impl IntoElement {
    div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::CHROME)).child(text.to_uppercase())
}

/// The form's width; the hosts have the rest of the window.
const FORM_W: Pixels = px(340.);
/// A host's name, when its folders are beside it.
const HOST_W: Pixels = px(200.);
/// The least a folder's name and path do with.
const FOLDER_W: Pixels = px(250.);

/// How a host's folders are laid out: in as many columns as there's room for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    /// next to the host's name, else under it
    beside: bool,
    columns: u16,
}

impl Fit {
    /// In a list `room` wide. Beside the name takes the fewest lines, once two columns fit there.
    fn new(room: Pixels) -> Fit {
        let columns = |room: Pixels| (room / FOLDER_W).floor().max(1.) as u16;
        let beside = columns(room - HOST_W);
        if beside >= 2 { Fit { beside: true, columns: beside } } else { Fit { beside: false, columns: columns(room) } }
    }
}

impl Render for ConnectView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.bare {
            return self.how_it_goes(cx);
        }
        theme::use_accent(theme::TEAL, cx);
        let hosts = self.hosts_panel(window, cx).into_any_element();
        v_flex()
            .size_full()
            .bg(hex(theme::WHITE))
            .child(connect_top_bar(self.menus.clone()))
            .child(div().flex_1().min_h_0().flex().child(hosts).child(self.form(window, cx)))
    }
}

impl ConnectView {
    /// The step it's at, what ssh asks, and what went wrong.
    fn how_it_goes(&self, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_1()
            .when(!self.status.is_empty(), |d| d.child(div().text_xs().text_color(hex(theme::CHROME)).child(self.status.clone())))
            .children(self.prompt_panel(cx))
            .when(!self.error.is_empty(), |d| d.child(div().debug_selector(|| "connect-error".into()).text_sm().text_color(hex(theme::DANGER)).child(ScrollBox::new("connect-error", px(180.), theme::copyable("connect-error-text", self.error.clone())))))
    }

    /// Hosts on the left, all the room there is: filter, This computer, ~/.ssh/config's hosts and their folders.
    fn hosts_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fit = Fit::new(window.viewport_size().width - FORM_W - px(22.)); // the list's own margins, and its scrollbar
        let head = h_flex().flex_none().gap_2().p_2().bg(hex(theme::CARD)).child(div().flex_1().child(theme::field(Input::new(&self.filter).small()))).child(gear("main", None, theme::CHROME, cx));
        v_flex().debug_selector(|| "hosts-panel".into()).flex_1().min_w_0().h_full().bg(hex(theme::WHITE)).child(head).child(self.host_list(fit, cx))
    }

    /// The form on the right: host, folder (with suggestions), Connect, progress, prompts, errors.
    fn form(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let exempt = self.exempt(cx);
        let folder_open = self.suggesting && self.folder.focus_handle(cx).is_focused(window);
        let hint = |t: &'static str| div().text_xs().text_color(hex(theme::SIDEBAR)).mb_3().child(t);
        let connect = buttons::main("connect").with_size(gpui_kit::component::Size::Medium).debug_selector(|| "connect".into()).w_full().label("Connect").loading(self.busy).disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.connect(window, cx)));
        // the folder's suggestions get what the rest of the form leaves
        let list_h = (window.viewport_size().height - px(480.)).max(px(180.));
        let form = v_flex()
            .id("form")
            .size_full()
            .overflow_y_scrollbar()
            .p_5()
            .gap_1()
            .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child("Connect"))
            .child(div().text_sm().text_color(hex(theme::CHROME)).mb_4().child("Coding agents, a file tree and an editor, on any machine you can SSH to."))
            .child(field_label("Host"))
            .child(theme::field(Input::new(&self.host)))
            .child(hint("Empty with This computer picked: runs here"))
            .when(exempt, |d| d.child(div().debug_selector(|| "ssh-only".into()).text_sm().mb_3().child("SSH only: opens a terminal logged in to it. It's marked raylith-exempt in your ssh config, so nothing is installed there.")))
            .when(!exempt, |d| d.child(field_label("Project folder")).child(
                v_flex()
                    .debug_selector(|| "folder-box".into())
                    .when(folder_open || self.listing, |d| d.key_context("FolderMenu"))
                    .on_action(cx.listener(|this, _: &DirUp, _, cx| this.step(false, cx)))
                    .on_action(cx.listener(|this, _: &DirDown, _, cx| this.step(true, cx)))
                    .on_action(cx.listener(|this, _: &DirInto, window, cx| this.tab(window, cx)))
                    .on_action(cx.listener(|this, _: &DirClose, _, cx| this.close_suggestions(cx)))
                    .child(theme::field(Input::new(&self.folder).font_family(cx.theme().mono_font_family.clone())))
                    .when(folder_open, |d| {
                        // on letting go, not on the press: the list pushes Connect down, and it
                        // mustn't move out from under a click on it
                        d.child(self.suggestion_list(list_h, cx)).on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.close_suggestions(cx)),
                        )
                    }),
            )
            .child(hint("Type to browse; ↑ ↓ Enter or Tab picks a folder")))
            // Close sits on the prompt while one is up, beside Connect otherwise
            .child(h_flex().gap_2().child(div().flex_1().child(connect)).when(self.busy && self.prompt.is_none(), |d| {
                d.child(buttons::other("connect-close", cx).with_size(gpui_kit::component::Size::Medium).label("Close").on_click(cx.listener(|this, _, _, cx| this.close(cx))))
            }))
            .child(self.how_it_goes(cx));
        // under the hosts, which shade it
        div().relative().flex_none().w(FORM_W).h_full().bg(hex(theme::CARD)).child(form).child(seam::shade(seam::From::Left))
    }
}

fn connect_top_bar(menus: Option<Entity<crate::menus::Strip>>) -> impl IntoElement {
    let keys = if cfg!(target_os = "macos") { "New window (⌘⇧N)" } else { "New window (Ctrl+Shift+N)" };
    theme::top_bar().child(
        h_flex()
            .w_full()
            .gap_2()
            .pr(theme::TOP_BAR_END)
            .text_color(hex(theme::CARD))
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("Raylith Editor"))
            .children(menus)
            .child(div().flex_1())
            .child(crate::workspace::bar_button("new-window", crate::icons::extra(gpui_kit::assets::IconName::AppWindow), keys).on_click(|_, _, cx| crate::open_raylith_window(cx))),
    )
    .child(crate::window_buttons::WindowButtons)
}

#[cfg(test)]
mod ui_tests;

#[cfg(all(test, target_os = "macos"))]
mod shots;
