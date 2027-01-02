//! A connected window: top bar, file tree, editor tabs, status bar. Files are
//! read and written through raylithd (fs.read / fs.write), so the same window
//! works on this computer and on any SSH host.

use crate::buttons;
use crate::agent::{AgentEvent, AgentPane, Gone, Begin, ClaudeLine, CodexLine, Draft, EditorContext, HostSummary, ReviewRequest, State};
use crate::review::{ReviewEvent, ReviewView};
use crate::connect::{Connected, Link};
use crate::diffview::{DiffEvent, DiffView, Side as DiffSide};
use crate::files::{FileTree, TreeEvent};
use crate::git::{GitEvent, GitPanel};
use crate::inspect::{InspectEvent, InspectView};
use crate::motion::{self, End, FLARE, OVERLAP, Stack, Strip, TabColors};
use crate::preview::PreviewView;
use crate::rpc::Rpc;
use crate::seam;
use crate::terminal::TerminalView;
use crate::theme::{self, Corners as _, hex};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, Input, InputEvent, InputState, TabSize};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use raylith_connect::Target;
use serde::Deserialize;
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub use quit::{quit, restart};

actions!(raylith_workspace, [Save, CloseTab, NextTab, PrevTab, AskClaude, ToggleTerminal, OpenSettings]);

const CONTEXT: &str = "RaylithWorkspace";

pub fn init(cx: &mut App) {
    use crate::key;
    cx.bind_keys([
        KeyBinding::new(key("cmd-s", "ctrl-s"), Save, Some(CONTEXT)),
        KeyBinding::new(key("cmd-w", "ctrl-w"), CloseTab, Some(CONTEXT)),
        KeyBinding::new("ctrl-tab", NextTab, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-tab", PrevTab, Some(CONTEXT)),
        KeyBinding::new(key("cmd-l", "ctrl-l"), AskClaude, Some(CONTEXT)),
        KeyBinding::new("ctrl-`", ToggleTerminal, Some(CONTEXT)),
        KeyBinding::new(key("cmd-,", "ctrl-,"), OpenSettings, Some(CONTEXT)),
    ]);
}

#[derive(Deserialize, Default)]
struct Info {
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    os: String,
    /// the protocol it speaks
    #[serde(default)]
    version: u32,
    /// its build, as the app tagged it when it started it
    #[serde(default)]
    build: String,
}

/// A tab: a file, a diff, a review, or a conversation.
struct Tab {
    /// its own, whatever it shows and wherever it's dragged
    id: u64,
    /// "" for Claude
    path: String,
    editor: Entity<EditorState>,
    saved: String,
    dirty: bool,
    /// changed on disk while it had unsaved edits
    conflict: bool,
    /// a new document not saved anywhere yet: its tab name ("Untitled-1")
    untitled: Option<String>,
    /// the inline box for its name: the file's, or the conversation's
    naming: Option<(Entity<InputState>, Subscription)>,
    language: &'static str,
    /// a conversation with Claude; `editor` is then an empty one nobody sees
    claude: Option<Claude>,
    /// a review of an edit Claude asks to make: (the view, the pane that asked)
    review: Option<(Entity<ReviewView>, WeakEntity<AgentPane>)>,
    /// a diff tab (HEAD vs working, or a commit); `editor` is then the file's, shared
    diff: Option<Entity<DiffView>>,
    /// a file that isn't text, shown (a picture) or described; `editor` is then an empty one nobody sees
    preview: Option<Entity<PreviewView>>,
    _sub: Subscription,
}

impl Tab {
    fn new(path: String, editor: Entity<EditorState>, sub: Subscription) -> Self {
        let language = language_for(&path);
        Self { id: next_id(), path, editor, saved: String::new(), dirty: false, conflict: false, untitled: None, naming: None, language, claude: None, review: None, diff: None, preview: None, _sub: sub }
    }

    /// a file's own tab, with its text (not Claude's, a review, a diff or a preview)
    fn is_file(&self) -> bool {
        self.claude.is_none() && self.review.is_none() && self.diff.is_none() && self.preview.is_none()
    }
}

/// A number no other tab has, in any window.
fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A conversation's pane, and this window listening to it.
#[derive(Clone)]
struct Claude {
    pane: Entity<AgentPane>,
    _sub: Rc<Subscription>,
}

/// Where the window goes from here: on to a connection made again, or back to the hosts.
type Leave = Box<dyn Fn(Option<Connected>, &mut Window, &mut App)>;

pub struct Workspace {
    rpc: Rpc,
    target: Target,
    /// shared with the windows pulled out of this one; None once disconnected
    link: Option<Rc<Link>>,
    server: String,
    info: Info,
    tree: Entity<FileTree>,
    git: Entity<GitPanel>,
    /// the sidebar shows Changes (git) instead of Files
    show_changes: bool,
    /// the sidebar is there at all
    side_open: bool,
    /// the menus in the top bar, where the system has no menu bar
    menus: Option<Entity<crate::menus::Strip>>,
    changes: usize,
    /// the plan-usage popover over the status bar
    usage_open: crate::popup::Popup,
    settings: prefs::Sheet,
    /// the conversation used last: the status bar's, and where files are mentioned.
    /// Its tab may be closed (or never opened); showing Claude then opens one.
    agent: Claude,
    /// the terminals, side by side (shells.rs); never none
    terms: Vec<shells::Shell>,
    /// the one used last, by place: commands Raylith runs go there
    term_last: usize,
    terminal_open: bool,
    tabs: Vec<Tab>,
    /// the tab in front (None only while there are none)
    active: Option<usize>,
    /// the file looked at last, by tab: it goes along with messages to Claude
    looked_at: Option<u64>,
    /// the tab being dragged
    drag: Option<tabs::Drag>,
    message: SharedString,
    /// the line to go to in a file that's opening
    go_to: Option<(String, u32)>,
    focus: FocusHandle,
    leave: Option<Leave>,
    /// not one a tab was pulled out into: it keeps the project's layout (layout.rs)
    whole: bool,
    /// connecting again after losing the connection
    again: Option<again::Again>,
    /// the idle exit last sent to the daemon (leave.rs)
    idle_sent: Option<String>,
    lost: bool,
    untitled_count: usize,
    /// the tab bar as last painted
    strip: Rc<RefCell<Strip>>,
    /// the same for the explorer's tabs, whose lists scroll under them
    side_strip: Rc<RefCell<Strip>>,
    /// closing with ×: tab widths held still until the pointer leaves the bar
    frozen: Option<Vec<Pixels>>,
    /// the tab under the pointer, and the one showing its whole name for it
    pointer_tab: Option<u64>,
    hover_tab: Option<u64>,
    hover_wait: Option<Task<()>>,
    /// disconnecting or closing after being asked: no more unsaved-changes prompts
    leaving: bool,
    _subs: Vec<Subscription>,
    _tasks: Vec<Task<()>>,
}

/// Tree-sitter language name for a file, from its name.
pub fn language_for(path: &str) -> &'static str {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    if name == "makefile" || name == "gnumakefile" {
        return "make";
    }
    if name == "dockerfile" {
        return "bash";
    }
    match name.rsplit_once('.').map(|(_, e)| e).unwrap_or("") {
        "rs" => "rust",
        "go" => "go",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "json" | "jsonc" => "json",
        "md" | "mdx" | "markdown" => "markdown",
        "py" | "pyi" => "python",
        "rb" => "ruby",
        "sh" | "bash" | "zsh" => "bash",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => "cpp",
        "cs" => "csharp",
        "css" | "scss" => "css",
        "html" | "htm" => "html",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "lua" => "lua",
        "php" => "php",
        "proto" => "proto",
        "sql" => "sql",
        "swift" => "swift",
        "toml" => "toml",
        "yml" | "yaml" => "yaml",
        "zig" => "zig",
        "ex" | "exs" => "elixir",
        "graphql" | "gql" => "graphql",
        "diff" | "patch" => "diff",
        "cmake" => "cmake",
        _ => "text",
    }
}

fn pretty_language(lang: &str) -> &'static str {
    match lang {
        "rust" => "Rust",
        "go" => "Go",
        "typescript" => "TypeScript",
        "tsx" => "TypeScript JSX",
        "javascript" => "JavaScript",
        "json" => "JSON",
        "markdown" => "Markdown",
        "python" => "Python",
        "bash" => "Shell Script",
        "swift" => "Swift",
        "yaml" => "YAML",
        "toml" => "TOML",
        "html" => "HTML",
        "css" => "CSS",
        "c" => "C",
        "cpp" => "C++",
        _ => "Plain Text",
    }
}

impl Workspace {
    pub fn new(conn: Connected, window: &mut Window, cx: &mut Context<Self>, leave: Leave) -> Self {
        let Connected { rpc, target, link, server, open_file, tab, back, .. } = conn;
        let whole = back.as_ref().map_or(tab.is_none(), |b| b.whole);
        let tree = cx.new(|cx| {
            let mut t = FileTree::new(rpc.clone(), target.root.clone(), cx);
            t.local = server.is_empty();
            t
        });
        let git = cx.new(|cx| GitPanel::new(rpc.clone(), window, cx));
        let side_strip = Rc::<RefCell<Strip>>::default();
        crate::servers::assign(&server, cx);
        let begin = match &tab {
            None => Begin::Latest,
            Some(Carried::Claude(draft)) => Begin::This(draft.clone()),
            Some(_) => Begin::This(Box::default()),
        };
        let agent = Self::new_pane(&rpc, &target.root, &server, begin, window, cx);
        let subs = vec![
            crate::servers::watch(cx),
            Self::keep_idle_exit(cx),
            cx.subscribe_in(&tree, window, Self::on_tree),
            cx.subscribe_in(&git, window, Self::on_git),
            // commits, branch switches and pulls made outside Raylith show when you come back
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() && this.show_changes {
                    this.git.update(cx, |g, cx| g.refresh_history(cx));
                }
                cx.notify(); // the menus are this window's now
            }),
            // what had the keyboard went away: the window has it, so its commands still work
            cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx)),
        ];
        carry::register(window, cx);
        let mut tasks = vec![Self::load_info(&rpc, window, cx), Self::watch_closed(&rpc, cx), Self::watch_disk(&rpc, window, cx)];
        tasks.extend([Self::watch_open(&rpc, window, cx), Self::watch_attach(&rpc, window, cx)]);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| weak.upgrade().is_none_or(|ws| ws.update(cx, |this, cx| this.may_close(window, cx))));
        let focus = cx.focus_handle();
        let mut this = Self {
            rpc,
            target,
            link: Some(link),
            server,
            info: Info::default(),
            tree,
            git,
            show_changes: false,
            side_open: true,
            menus: crate::menus::Strip::new(cx),
            changes: 0,
            usage_open: Default::default(),
            settings: prefs::Sheet::new(cx),
            agent,
            terms: Vec::new(),
            term_last: 0,
            terminal_open: tab.is_none(), // a pulled-out tab has its window to itself
            tabs: Vec::new(),
            active: None,
            looked_at: None,
            drag: None,
            message: "".into(),
            go_to: None,
            focus,
            leave: Some(leave),
            whole,
            again: None,
            idle_sent: None,
            lost: false,
            untitled_count: 0,
            strip: Rc::default(),
            side_strip,
            frozen: None,
            pointer_tab: None,
            hover_tab: None,
            hover_wait: None,
            leaving: false,
            _subs: subs,
            _tasks: tasks,
        };
        this.send_idle_exit(cx);
        // the shells left running here come back to a window of its own, not to a tab's
        this.add_terminal(tab.is_none(), window, cx);
        let (layout, unsaved, shells) = match back {
            Some(b) => {
                this.untitled_count = b.untitled;
                (Some(b.layout), b.unsaved, Some(b.shells))
            }
            None => (None, Vec::new(), None),
        };
        if tab.is_none() {
            this.take_shells(shells, window, cx);
        }
        // a window of its own opens as the last one here was left, and keeps the
        // daemon told (layout.rs); a tab pulled out into a window leaves that alone
        if tab.is_none() {
            let kept = this.keep_layout(open_file.is_none(), layout, window, cx);
            this._tasks.push(kept);
        }
        match tab {
            None | Some(Carried::Claude(_)) => this.show_claude(window, cx),
            Some(t) => {
                let here = this.adopt(t, 0, window, cx);
                debug_assert!(here, "nothing is open yet that could be in its way");
            }
        }
        // before anything is read from the server: they're nowhere else
        for f in unsaved {
            let here = this.adopt(Carried::File(Box::new(f)), this.tabs.len(), window, cx);
            debug_assert!(here, "a file is open once in a window");
        }
        // the connect screen's gear: the ssh config, open and ready to edit
        if let Some(f) = open_file {
            cx.defer_in(window, move |this, window, cx| this.open(f, window, cx));
        }
        this
    }

    /// A conversation's pane on its own connection, with this window around it.
    fn new_pane(rpc: &Rpc, root: &str, server: &str, begin: Begin, window: &mut Window, cx: &mut Context<Self>) -> Claude {
        let pane = cx.new(|cx| AgentPane::new(rpc.another(), root.to_string(), server.to_string(), begin, window, cx));
        // what you're looking at in the editor goes along with your messages
        let weak = cx.weak_entity();
        pane.update(cx, |a, _| a.set_context_source(move |cx| weak.upgrade()?.read(cx).editor_context(cx)));
        let sub = cx.subscribe_in(&pane, window, Self::on_agent);
        Claude { pane, _sub: Rc::new(sub) }
    }

    fn on_tree(&mut self, _: &Entity<FileTree>, ev: &TreeEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TreeEvent::Open(path) => self.open(path.clone(), window, cx),
            TreeEvent::Inspect(path) => self.inspect(path.clone(), window, cx),
            TreeEvent::Moved { from, to } => self.moved(from.clone(), to.clone(), window, cx),
            TreeEvent::Error(e) => {
                self.message = e.clone().into();
                cx.notify();
            }
            TreeEvent::Selection => {
                let sel = self.tree.read(cx).selection();
                for pane in self.panes() {
                    pane.update(cx, |a, cx| a.set_tree_selection(sel.clone(), cx));
                }
            }
        }
    }

    fn on_agent(&mut self, pane: &Entity<AgentPane>, ev: &AgentEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            AgentEvent::OpenFile(path, line) => self.open_at(path.clone(), *line, window, cx),
            AgentEvent::TurnEnd => {
                // Claude may have changed files or committed
                self.git.update(cx, |g, cx| {
                    g.refresh_changes(cx);
                    g.refresh_history(cx);
                });
                cx.notify();
            }
            AgentEvent::State => cx.notify(),
            AgentEvent::Show(sid) => match self.tab_showing(sid, cx) {
                Some(i) => self.activate(i, window, cx),
                None => pane.update(cx, |a, cx| a.open(sid.clone(), cx)),
            },
            AgentEvent::RunInTerminal(cmd) => self.run_in_terminal(cmd, cx),
            AgentEvent::FillTerminal(cmd) => self.fill_terminal(cmd, window, cx),
            AgentEvent::Review(r) => self.open_review(pane, r, window, cx),
            AgentEvent::ReviewClosed(id) => {
                if let Some(i) = self.tabs.iter().position(|t| t.review.as_ref().is_some_and(|(r, _)| r.read(cx).id == *id)) {
                    self.remove_tab(i, window, cx);
                }
            }
        }
    }

    fn on_git(&mut self, _: &Entity<GitPanel>, ev: &GitEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            GitEvent::Diff(path) => self.open_diff(path.clone(), window, cx),
            GitEvent::CommitDiff { repo, path, parent, hash, old } => self.open_commit_diff(repo.clone(), path.clone(), [parent.clone(), hash.clone()], old.clone(), window, cx),
            GitEvent::Count(n) => {
                self.changes = *n;
                cx.notify();
            }
            GitEvent::RunInTerminal(cmd) => self.run_in_terminal(cmd, cx),
            GitEvent::Published => cx.notify(),
            GitEvent::ShowPublish => {
                self.close_settings(window, cx);
                self.show_side(true, cx);
            }
        }
    }

    /// The host's name and OS; the window is named after the server (the ssh host as picked, or this machine).
    fn load_info(rpc: &Rpc, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        let r = rpc.clone();
        cx.spawn_in(window, async move |this, cx| {
            let info = r.get::<Info>("info", json!({})).await.unwrap_or_default();
            // a closed window needs no title
            let _ = this.update_in(cx, |this, window, cx| {
                let name = if this.server.is_empty() { info.hostname.trim_end_matches(".local").to_string() } else { this.server.clone() };
                // what a taskbar or window list shows: which server this is
                window.set_window_title(&format!("{name} - Raylith"));
                this.info = info;
                cx.notify();
            });
        })
    }

    /// The connection dropping turns the status bar's dot red.
    fn watch_closed(rpc: &Rpc, cx: &mut Context<Self>) -> Task<()> {
        let closed = rpc.subscribe("_closed");
        cx.spawn(async move |this, cx| {
            if closed.recv().await.is_ok() {
                // as in load_info
                let _ = this.update(cx, |this, cx| {
                    this.lost = true;
                    cx.notify();
                });
            }
        })
    }

    /// Files changed on disk: clean tabs reload, edited ones get a conflict
    /// mark, and the Changes list follows (at most every 400 ms). Ends when the
    /// connection does.
    fn watch_disk(rpc: &Rpc, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        let changes = rpc.subscribe("fs.changed");
        cx.spawn_in(window, async move |this, cx| {
            let mut last_git = Instant::now() - Duration::from_secs(1);
            while let Ok(data) = changes.recv().await {
                let paths: Vec<String> = serde_json::from_value(data["paths"].clone()).unwrap_or_default();
                if last_git.elapsed() >= Duration::from_millis(400) {
                    last_git = Instant::now();
                    if this.update(cx, |this, cx| this.refresh_git_soon(cx)).is_err() {
                        return;
                    }
                }
                for path in paths {
                    // a preview reads its file again itself
                    let reloaded = this.update(cx, |this, cx| {
                        for t in this.tabs.iter().filter(|t| t.path == path) {
                            if let Some(p) = &t.preview {
                                p.update(cx, |p, cx| p.reload(cx));
                            }
                        }
                    });
                    if reloaded.is_err() {
                        return;
                    }
                    let Ok(Some(rpc)) = this.update(cx, |this, _| this.tabs.iter().any(|t| t.path == path && t.is_file() && t.untitled.is_none()).then(|| this.rpc.clone())) else {
                        continue;
                    };
                    // deleted: keep the buffer so nothing is lost
                    let Ok(v) = rpc.call("fs.read", json!({ "path": path })).await else { continue };
                    let Some(content) = v["content"].as_str().map(str::to_string) else { continue };
                    // a closed window has no tabs to update
                    let _ = this.update_in(cx, |this, window, cx| this.disk_changed(&path, content, window, cx));
                }
            }
        })
    }

    /// `open` in a terminal (raylithd's open.go): a file opens in a tab, wherever it is on
    /// the host. A folder of the project shows in the explorer, and any other in a window
    /// of its own, as a window is one folder's.
    fn watch_open(rpc: &Rpc, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        let asked = rpc.subscribe("open");
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(what) = asked.recv().await {
                let Some(path) = what["path"].as_str().map(str::to_string) else { continue };
                let folder = what["dir"].as_bool() == Some(true);
                let shown = this.update_in(cx, |this, window, cx| match folder {
                    false => this.open(path, window, cx),
                    true if crate::preview::is_outside(&path) => {
                        crate::open_window_at(Some(this.start_at(path)), cx);
                    }
                    true => {
                        this.show_side(false, cx);
                        if !path.is_empty() {
                            this.tree.update(cx, |t, cx| {
                                t.reveal(&path, cx);
                                t.expand(&path, cx);
                            });
                        }
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
        })
    }

    /// `attach` in a terminal: a file or folder on the host goes with the next message to the
    /// agent. Its tab comes to the front, and the keyboard stays in the terminal.
    fn watch_attach(rpc: &Rpc, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        let asked = rpc.subscribe("attach");
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(what) = asked.recv().await {
                let Some(path) = what["path"].as_str().map(str::to_string) else { continue };
                let given = this.update_in(cx, |this, window, cx| {
                    let i = this.agent_tab(window, cx);
                    this.bring(i, cx);
                    this.agent.pane.update(cx, |a, cx| a.attach_on_host(path, cx));
                });
                if given.is_err() {
                    return;
                }
            }
        })
    }

    /// Re-reads git status after a short wait, so a burst of writes lands first.
    fn refresh_git_soon(&mut self, cx: &mut Context<Self>) {
        let git = self.git.clone();
        cx.spawn(async move |_, cx| {
            smol::Timer::after(Duration::from_millis(400)).await;
            git.update(cx, |g, cx| g.refresh_changes(cx));
        })
        .detach();
    }

    /// Opens a file an answer or a tool names, at a line counted from 1.
    fn open_at(&mut self, path: String, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to = line.map(|l| (path.clone(), l));
        self.open(path, window, cx);
        self.go_to_line(window, cx);
    }

    /// Goes to the line asked for, if its file is the one in front by now.
    fn go_to_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active.map(|i| &self.tabs[i]).filter(|t| t.is_file()) else { return };
        let Some((_, line)) = self.go_to.take_if(|(path, _)| *path == tab.path) else { return };
        let at = gpui_kit::component::input::Position::new(line.saturating_sub(1), 0);
        tab.editor.update(cx, |e, cx| e.set_cursor_position(at, window, cx));
    }

    fn open(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.path == path && (t.is_file() || t.preview.is_some())) {
            self.activate(i, window, cx);
            return;
        }
        // pictures, videos, sound and PDFs by their name; anything else binary once it's read
        if let Some(kind) = crate::preview::kind_for(&path) {
            self.open_preview(path, kind, window, cx);
            return;
        }
        let rpc = self.rpc.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let res = rpc.call("fs.read", json!({ "path": path })).await;
            let _ = this.update_in(cx, |this, window, cx| match res {
                Ok(v) if v["binary"].as_bool() == Some(true) => this.open_preview(path, crate::preview::Kind::Other, window, cx),
                Ok(v) => match v["content"].as_str() {
                    Some(content) => this.add_tab(path, content.to_string(), None, window, cx),
                    None => {
                        this.message = format!("{path} is too large ({} bytes) to edit here.", v["size"]).into();
                        cx.notify();
                    }
                },
                Err(e) => {
                    this.message = format!("Could not open {path}: {e}").into();
                    cx.notify();
                }
            });
        });
        self._tasks.push(task);
    }

    /// A file that isn't text, in a tab that shows it (a picture) or says what it is and opens it outside.
    /// What changed in a file that isn't text (from Changes): pictures before and after.
    fn open_preview_changes(&mut self, path: String, kind: crate::preview::Kind, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.path == path && t.preview.as_ref().is_some_and(|p| p.read(cx).is_changes())) {
            self.activate(i, window, cx);
            return;
        }
        let host = format!("{}\n{}", self.server, self.target.root);
        let view = cx.new(|cx| PreviewView::changes(self.rpc.clone(), &host, path.clone(), kind, cx));
        let editor = cx.new(|cx| EditorState::new(window, cx));
        self.tabs.push(Tab { preview: Some(view), ..Tab::new(path, editor, Subscription::new(|| {})) });
        self.activate(self.tabs.len() - 1, window, cx);
    }

    fn open_preview(&mut self, path: String, kind: crate::preview::Kind, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.path == path && t.preview.as_ref().is_some_and(|p| !p.read(cx).is_changes())) {
            self.activate(i, window, cx);
            return;
        }
        let host = format!("{}\n{}", self.server, self.target.root);
        let view = cx.new(|cx| PreviewView::new(self.rpc.clone(), &host, path.clone(), kind, cx));
        let editor = cx.new(|cx| EditorState::new(window, cx));
        self.tabs.push(Tab { preview: Some(view), ..Tab::new(path, editor, Subscription::new(|| {})) });
        self.activate(self.tabs.len() - 1, window, cx);
    }

    fn add_tab(&mut self, path: String, content: String, untitled: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let language = language_for(&path);
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language.to_string())
                .line_number(true)
                .indent_guides(true)
                .tab_size(TabSize { tab_size: 4, hard_tabs: false })
                .soft_wrap(false)
                .default_value(content.clone())
        });
        let sub = cx.subscribe(&editor, move |this, editor, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let now = editor.read(cx).value().to_string();
                if let Some(t) = this.tabs.iter_mut().find(|t| t.is_file() && t.editor == editor) {
                    // an empty new document closes without asking
                    t.dirty = if t.untitled.is_some() { !now.is_empty() } else { now != t.saved };
                }
                cx.notify();
            }
        });
        self.tabs.push(Tab { saved: content, untitled, ..Tab::new(path, editor, sub) });
        self.activate(self.tabs.len() - 1, window, cx);
        self.go_to_line(window, cx);
    }

    /// An edit Claude asks to make, in a tab of its own beside the file's.
    fn open_review(&mut self, pane: &Entity<AgentPane>, r: &ReviewRequest, window: &mut Window, cx: &mut Context<Self>) {
        let ReviewRequest { sid, id, path, original, proposed } = r;
        let (sid, path, proposed) = (sid.clone(), path.clone(), proposed.clone());
        if let Some(i) = self.tabs.iter().position(|t| t.review.as_ref().is_some_and(|(r, _)| r.read(cx).id == *id)) {
            self.activate(i, window, cx);
            return;
        }
        let language = language_for(&path);
        let view = cx.new(|cx| ReviewView::new(id.clone(), path.clone(), original.clone(), proposed.clone(), language, window, cx));
        let asked = pane.downgrade();
        let sub = cx.subscribe(&view, move |_, view, ev: &ReviewEvent, cx| {
            let (id, sid) = (view.read(cx).id.clone(), sid.clone());
            // a review closes with its conversation's tab, so the pane is there
            let _ = asked.update(cx, |a, cx| match ev {
                ReviewEvent::Accept(content) => a.accept_review(sid, id, content.clone(), cx),
                ReviewEvent::Reject => a.reject_review(sid, id, cx),
            });
            // the tab closes when the answer comes back (ReviewClosed)
        });
        let editor = view.read(cx).editor.clone();
        self.tabs.push(Tab { saved: proposed, review: Some((view, pane.downgrade())), ..Tab::new(path, editor, sub) });
        self.activate(self.tabs.len() - 1, window, cx);
    }

    fn inspect(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let view = InspectView::open(self.rpc.clone(), path, window, cx);
        let sub = cx.subscribe_in(&view, window, |this, _, ev: &InspectEvent, window, cx| match ev {
            InspectEvent::Open(p) => this.open(p.clone(), window, cx),
            InspectEvent::Mention(p) => this.mention(p.clone(), window, cx),
        });
        self._subs.push(sub);
    }

    /// Shows Claude with `paths` @-mentioned in the message box.
    fn mention(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.show_claude(window, cx);
        self.agent.pane.update(cx, |a, cx| a.mention(&paths, window, cx));
    }

    /// Cmd/Ctrl+L: Claude, bringing along the explorer's selection or the
    /// selected terminal output, whichever has focus.
    fn ask_claude(&mut self, _: &AskClaude, window: &mut Window, cx: &mut Context<Self>) {
        let files = if self.tree.read(cx).has_focus(window, cx) { self.tree.read(cx).selection() } else { Vec::new() };
        let term_focused = self.terminal().read(cx).focus_handle(cx).contains_focused(window, cx);
        let out = if term_focused && self.terminal().read(cx).has_selection() { self.terminal().clone().update(cx, |t, cx| t.take_selection(cx)) } else { None };
        if files.is_empty() {
            self.show_claude(window, cx);
        } else {
            self.mention(files, window, cx);
        }
        if let Some(out) = out {
            self.agent.pane.update(cx, |a, cx| a.add_snippet("terminal output", out, window, cx));
        }
    }

    /// Shows the terminal and types `cmd` into it (installs, logins, gh).
    pub fn run_in_terminal(&mut self, cmd: &str, cx: &mut Context<Self>) {
        self.terminal_open = true;
        self.terminal().clone().update(cx, |t, cx| t.run(cmd, cx));
        cx.notify();
    }

    /// Ctrl+`: hides or shows the terminal (the shell keeps running).
    fn toggle_terminal(&mut self, _: &ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.terminal_open = !self.terminal_open;
        if self.terminal_open {
            self.terminal().read(cx).focus_handle(cx).focus(window, cx);
        } else if self.terminal().read(cx).focus_handle(cx).contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    /// A file or folder was renamed (`to`) or trashed (None) in the explorer:
    /// its clean tabs close, and the one you were looking at opens again under
    /// the new name. Unsaved tabs stay open under the old name.
    fn moved(&mut self, from: String, to: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let inner = format!("{from}/");
        let mut reopen = None;
        let mut i = 0;
        while i < self.tabs.len() {
            let t = &self.tabs[i];
            let hit = t.review.is_none() && (t.path == from || t.path.starts_with(&inner));
            if hit && !t.dirty {
                if self.active == Some(i) {
                    reopen = to.as_ref().map(|to| format!("{to}{}", &t.path[from.len()..]));
                }
                self.remove_tab(i, window, cx);
            } else {
                i += 1;
            }
        }
        if let Some(p) = reopen {
            self.open(p, window, cx);
        }
    }

    /// The file you last looked at, with your selection.
    fn editor_context(&self, cx: &App) -> Option<EditorContext> {
        let tab = self.tabs.get(self.at(self.looked_at?)?).filter(|t| t.untitled.is_none())?;
        let ed = tab.editor.read(cx);
        let range = ed.selected_range();
        let selection = (!range.is_empty()).then(|| {
            let text = ed.value().to_string();
            let start = range.start.min(text.len());
            let end = range.end.min(text.len());
            let first = text[..start].matches('\n').count() + 1;
            // a selection ending at the start of a line doesn't include that line
            let last = text[..end].trim_end_matches('\n').matches('\n').count() + 1;
            (first, last.max(first), text[start..end].to_string())
        });
        Some(EditorContext { path: tab.path.clone(), selection })
    }

    /// Shows the conversation used last, opening a tab for it if it has none.
    fn show_claude(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let i = self.agent_tab(window, cx);
        self.activate(i, window, cx);
    }

    /// The tab of the agent used last, opened again if it's closed.
    fn agent_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let open = self.tabs.iter().position(|t| t.claude.as_ref().is_some_and(|c| c.pane == self.agent.pane));
        open.unwrap_or_else(|| self.add_claude(self.agent.clone(), window, cx))
    }

    /// Puts tab `i` in front, with the keyboard.
    fn activate(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.bring(i, cx);
        let tab = &self.tabs[i];
        let path = tab.path.clone();
        match &tab.claude {
            Some(c) => c.pane.read(cx).composer_focus(cx).focus(window, cx),
            None => {
                tab.editor.read(cx).focus_handle(cx).focus(window, cx);
                if !crate::preview::is_outside(&path) {
                    self.tree.update(cx, |t, cx| t.reveal(&path, cx));
                }
            }
        }
    }

    /// Puts tab `i` in front, leaving the keyboard where it is.
    fn bring(&mut self, i: usize, cx: &mut Context<Self>) {
        self.active = Some(i);
        match &self.tabs[i].claude {
            Some(c) => self.agent = c.clone(),
            None => self.looked_at = Some(self.tabs[i].id),
        }
        cx.notify();
    }

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.active else { return };
        if self.tabs[i].review.is_some() || self.tabs[i].claude.is_some() {
            return; // a review is answered with Accept, not saved
        }
        // a diff tab saves its file
        let i = match &self.tabs[i].diff {
            Some(d) => match self.tabs.iter().position(|t| t.is_file() && t.path == d.read(cx).path) {
                Some(f) => f,
                None => return,
            },
            None => i,
        };
        self.save_tab(i, window, cx).detach();
    }

    fn save_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        let tab = &self.tabs[i];
        if tab.untitled.is_some() {
            // the first save asks where, in the tab
            self.start_naming(i, window, cx);
            return Task::ready(false);
        }
        let (path, content) = (tab.path.clone(), tab.editor.read(cx).value().to_string());
        let ask = tab.conflict.then(|| {
            window.prompt(PromptLevel::Warning, &format!("{path} changed on disk since you opened it."), Some("Overwrite it with your version?"), &["Overwrite", "Cancel"], cx)
        });
        let rpc = self.rpc.clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Some(ask) = ask
                && ask.await != Ok(0)
            {
                return false;
            }
            let res = rpc.call("fs.write", json!({ "path": path, "content": content })).await;
            this.update(cx, |this, cx| {
                let ok = res.is_ok();
                match res {
                    Ok(_) => {
                        if let Some(t) = this.tabs.iter_mut().find(|t| t.is_file() && t.path == path) {
                            t.dirty = t.editor.read(cx).value().as_ref() != content;
                            t.saved = content;
                            t.conflict = false;
                        }
                        this.message = "".into();
                    }
                    Err(e) => this.message = format!("Could not save {path}: {e}").into(),
                }
                cx.notify();
                ok
            })
            .unwrap_or(false)
        })
    }

    /// Closes tab `i`; an unsaved one asks first (Save, Don't Save, Cancel).
    /// Closing Claude's leaves the conversation running; a window's last one stays.
    fn close_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() == 1 && self.tabs[i].claude.is_some() {
            return;
        }
        if !self.tabs[i].dirty {
            self.remove_tab(i, window, cx);
            return;
        }
        let name = tab_name(&self.tabs[i]);
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Do you want to save the changes you made to {name}?"),
            Some("Your changes will be lost if you don't save them."),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        let path = self.tabs[i].path.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let Ok(choice) = answer.await else { return };
            let saved = match choice {
                0 => {
                    let Ok(save) = this.update_in(cx, |this, window, cx| {
                        let i = this.tabs.iter().position(|t| t.is_file() && t.path == path)?;
                        Some(this.save_tab(i, window, cx))
                    }) else {
                        return;
                    };
                    match save {
                        Some(t) => t.await,
                        None => false,
                    }
                }
                1 => true,
                _ => false,
            };
            if saved {
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Some(i) = this.tabs.iter().position(|t| t.is_file() && t.path == path) {
                        this.remove_tab(i, window, cx);
                    }
                });
            }
        });
        self._tasks.push(task);
    }

    fn remove_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let gone = self.tabs.remove(i);
        let front = self.active == Some(i);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            Some(a) if a > i => Some(a - 1),
            Some(a) => Some(a.min(self.tabs.len() - 1)),
            None => None,
        };
        if let Some(c) = gone.claude {
            c.pane.update(cx, |p, _| p.going(Gone::Closed));
            self.left(&c.pane, window, cx);
        }
        match self.active {
            Some(a) if front => self.activate(a, window, cx),
            None => self.show_claude(window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// A conversation's tab closed: its reviews go too, and another open
    /// conversation is the one used last.
    fn left(&mut self, pane: &Entity<AgentPane>, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(r) = self.tabs.iter().position(|t| t.review.as_ref().is_some_and(|(_, p)| *p == pane.downgrade())) {
            self.remove_tab(r, window, cx);
        }
        if self.agent.pane == *pane
            && let Some(c) = self.tabs.iter().rev().find_map(|t| t.claude.clone())
        {
            self.agent = c;
        }
    }

    fn disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.leaving && self.tabs.iter().any(|t| t.dirty) {
            let answer = window.prompt(PromptLevel::Warning, "Some files have unsaved changes.", Some("Disconnect anyway? Your changes will be lost."), &["Disconnect", "Cancel"], cx);
            let task = cx.spawn_in(window, async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.leaving = true;
                        this.go_back(true, window, cx);
                    });
                }
            });
            self._tasks.push(task);
            return;
        }
        self.leaving = true;
        self.go_back(true, window, cx);
    }

    /// Back to the hosts and folders; first, with `stop`, the prompts still
    /// running are stopped if the settings say so (leave.rs).
    fn go_back(&mut self, stop: bool, window: &mut Window, cx: &mut Context<Self>) {
        if stop && self.stops_on_leave(cx) {
            let rpc = self.rpc.clone();
            let task = cx.spawn_in(window, async move |this, cx| {
                leave::stop_running(rpc).await;
                let _ = this.update_in(cx, |this, window, cx| this.go_back(false, window, cx));
            });
            self._tasks.push(task);
            return;
        }
        self.rpc.close();
        self.link = None; // windows pulled out of this one keep it up
        self.stop_connecting(cx);
        if let Some(leave) = self.leave.take() {
            leave(None, window, cx);
        }
    }

    /// The sidebar: Files or Changes (which refreshes as it shows).
    fn show_side(&mut self, changes: bool, cx: &mut Context<Self>) {
        self.show_changes = changes;
        self.side_open = true;
        if changes {
            self.git.update(cx, |g, cx| g.refresh_all(cx));
        }
        cx.notify();
    }

    fn add_diff_tab(&mut self, view: Entity<DiffView>, editor: Entity<EditorState>, window: &mut Window, cx: &mut Context<Self>) {
        let path = view.read(cx).path.clone();
        let sub = cx.subscribe_in(&view, window, |this, _, ev: &DiffEvent, window, cx| match ev {
            DiffEvent::Edit(path) => this.open(path.clone(), window, cx),
        });
        self.tabs.push(Tab { diff: Some(view), ..Tab::new(path, editor, sub) });
        self.bring(self.tabs.len() - 1, cx);
    }

    /// HEAD against the working file, in a tab that follows your edits.
    fn open_diff(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.diff.as_ref().is_some_and(|d| d.read(cx).is_working() && d.read(cx).path == path)) {
            self.bring(i, cx);
            return;
        }
        // pictures, videos, PDFs...: no text to compare
        if let Some(kind) = crate::preview::kind_for(&path) {
            self.open_preview_changes(path, kind, window, cx);
            return;
        }
        let rpc = self.rpc.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let orig = rpc.call("git.original", json!({ "path": path })).await.unwrap_or_default();
            let was_binary = orig["binary"].as_bool() == Some(true);
            let orig = orig["content"].as_str().unwrap_or_default().to_string();
            let read = rpc.call("fs.read", json!({ "path": path })).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if was_binary {
                    this.open_preview_changes(path.clone(), crate::preview::Kind::Other, window, cx);
                    return;
                }
                let content = match read {
                    Ok(v) => match v["content"].as_str() {
                        Some(c) => Some(c.to_string()),
                        None if v["binary"].as_bool() == Some(true) => {
                            this.open_preview_changes(path.clone(), crate::preview::Kind::Other, window, cx);
                            return;
                        }
                        None => {
                            this.message = format!("{path} is too large to compare here.").into();
                            cx.notify();
                            return;
                        }
                    },
                    Err(_) => None, // deleted
                };
                let (side, editor) = match content {
                    Some(content) => {
                        // the file's own tab, so the diff follows (and saves) your edits
                        let i = match this.tabs.iter().position(|t| t.is_file() && t.path == path) {
                            Some(i) => i,
                            None => {
                                let keep = this.active;
                                this.add_tab(path.clone(), content, None, window, cx);
                                this.active = keep;
                                this.tabs.len() - 1
                            }
                        };
                        let e = this.tabs[i].editor.clone();
                        (DiffSide::Working(e.clone()), e)
                    }
                    None => (DiffSide::Fixed(String::new()), cx.new(|cx| EditorState::new(window, cx))),
                };
                let view = cx.new(|cx| DiffView::new(path.clone(), "HEAD".into(), orig, side, cx));
                this.add_diff_tab(view, editor, window, cx);
            });
        });
        self._tasks.push(task);
    }

    /// What one commit of `repo` did to a file (read-only): its parent's version against its own.
    fn open_commit_diff(&mut self, repo: Option<String>, path: String, [parent, hash]: [String; 2], old: String, window: &mut Window, cx: &mut Context<Self>) {
        let short = hash[..hash.len().min(7)].to_string();
        if let Some(i) = self.tabs.iter().position(|t| t.diff.as_ref().is_some_and(|d| d.read(cx).path == path && d.read(cx).label == short)) {
            self.bring(i, cx);
            return;
        }
        let rpc = self.rpc.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            // (text, whether it's binary)
            let at = async |rev: &str, p: &str| -> (String, bool) {
                if rev.is_empty() {
                    return (String::new(), false);
                }
                let v = rpc.call("git.fileAt", json!({ "repo": repo, "rev": rev, "path": p })).await.unwrap_or_default();
                (v["content"].as_str().unwrap_or_default().to_string(), v["binary"].as_bool() == Some(true))
            };
            let (before, b1) = at(&parent, if old.is_empty() { &path } else { &old }).await;
            let (after, b2) = at(&hash, &path).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if b1 || b2 {
                    this.message = format!("{path} isn't text: Raylith can show that this commit changed it, not what changed.").into();
                    cx.notify();
                    return;
                }
                let view = cx.new(|cx| DiffView::new(path.clone(), short.clone(), before, DiffSide::Fixed(after), cx));
                let editor = cx.new(|cx| EditorState::new(window, cx));
                this.add_diff_tab(view, editor, window, cx);
            });
        });
        self._tasks.push(task);
    }

    /// Closing the window: asks first when a tab has unsaved changes.
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.leaving {
            return true;
        }
        let dirty = self.tabs.iter().any(|t| t.dirty);
        let stop = self.stops_on_leave(cx);
        if !dirty && !stop {
            return true;
        }
        let answer = dirty.then(|| window.prompt(PromptLevel::Warning, "Some files have unsaved changes.", Some("Close the window anyway? Your changes will be lost."), &["Close", "Cancel"], cx));
        let rpc = self.rpc.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            if let Some(answer) = answer
                && answer.await != Ok(0)
            {
                return;
            }
            // the prompts still running, as the settings say (leave.rs)
            if stop {
                leave::stop_running(rpc).await;
            }
            let _ = this.update_in(cx, |this, window, _| {
                this.leaving = true;
                window.remove_window();
            });
        });
        self._tasks.push(task);
        false
    }

    /// `path` changed on disk: a clean tab takes the new text (undo still
    /// works), an edited one is marked so saving asks before overwriting.
    fn disk_changed(&mut self, path: &str, content: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.iter_mut().find(|t| t.path == path && t.is_file() && t.untitled.is_none()) else { return };
        if t.editor.read(cx).value().as_ref() == content {
            return;
        }
        if t.dirty {
            t.conflict = true;
        } else {
            t.saved = content.clone();
            t.editor.update(cx, |e, cx| e.replace_all(content, window, cx));
        }
        cx.notify();
    }

    /// A new, empty, unsaved document in its own tab.
    fn new_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.untitled_count += 1;
        let n = self.untitled_count;
        // never a project path: those don't start like this
        self.add_tab(format!("untitled:{}", next_id()), String::new(), Some(format!("Untitled-{n}")), window, cx);
    }

    // ---- rendering ---------------------------------------------------------

    /// The server's name: the ssh host as picked, or this machine's.
    fn place(&self) -> String {
        if !self.server.is_empty() {
            self.server.clone()
        } else if self.info.hostname.is_empty() {
            "this computer".into()
        } else {
            self.info.hostname.trim_end_matches(".local").to_string()
        }
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        theme::top_bar().child(
            h_flex()
                .w_full()
                .gap(px(14.))
                .pr(theme::TOP_BAR_END)
                .text_color(hex(theme::CARD))
                .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("Raylith Editor"))
                .children(self.menus.clone())
                // no width of its own: a long path is cut short rather than pushing the buttons out
                .child(div().w(px(0.)).flex_grow(1.).text_sm().text_color(hex(theme::PAGE)).truncate().child(self.target.root.clone()))
                .child(bar_button("disconnect", crate::icons::extra(gpui_kit::assets::IconName::House), "Disconnect: back to the hosts and folders").on_click(cx.listener(|this, _, window, cx| this.disconnect(window, cx))))
                .child(
                    bar_button("new-window", crate::icons::extra(gpui_kit::assets::IconName::AppWindow), if cfg!(target_os = "macos") { "New window (⌘⇧N)" } else { "New window (Ctrl+Shift+N)" })
                        .on_click(|_, _, cx| crate::open_raylith_window(cx)),
                )
                .child(bar_button("settings", crate::icons::extra(gpui_kit::assets::IconName::Settings), if cfg!(target_os = "macos") { "Settings (⌘,)" } else { "Settings (Ctrl+,)" }).on_click(cx.listener(|this, _, window, cx| this.open_settings(&OpenSettings, window, cx)))),
        )
        .child(crate::window_buttons::WindowButtons)
    }

    /// What the front tab shows. Another tab's fades in.
    fn editor_area(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let front = self.active.and_then(|i| self.tabs.get(i));
        let key = front.map_or(0, |t| t.id);
        let ground = if front.is_some_and(|t| t.claude.is_none()) { theme::editor::BG } else { theme::PAGE };
        div()
            .debug_selector(|| "sheet".into())
            .relative()
            .size_full()
            .bg(hex(ground))
            .child(motion::fade(div().size_full().child(self.pane(cx)), ("pane", key)))

    }

    fn pane(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.active.and_then(|i| self.tabs.get(i)) {
            Some(Tab { claude: Some(c), .. }) => c.pane.clone().into_any_element(),
            Some(Tab { review: Some((view, _)), .. }) => view.clone().into_any_element(),
            Some(Tab { diff: Some(view), .. }) => view.clone().into_any_element(),
            Some(Tab { preview: Some(view), .. }) => view.clone().into_any_element(),
            Some(t) => Editor::new(&t.editor)
                .bordered(false)
                .rounded_none() // it fills its pane
                .p_0()
                .h(relative(1.))
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(px(theme::CODE_SIZE))
                .bg(hex(theme::editor::BG))
                .into_any_element(),
            None => div().into_any_element(), // only before the first one opens
        }
    }

    /// The explorer's two tabs, stacked like the files', over the one in front.
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.show_changes;
        let colors = TabColors { pane: hex(theme::SIDEBAR), near: hex(theme::SIDE_TAB), far: hex(theme::CHROME) };
        let tab = |id: &'static str, label: String, front: bool, ends: (End, End)| {
            h_flex()
                .id(id)
                .debug_selector(|| id.into())
                .flex_1()
                .h_full()
                .pt(px(7.)) // the names in line with the main tabs', which start lower
                .justify_center()
                .text_sm()
                .cursor_pointer()
                .text_color(hex(theme::CARD))
                .block_mouse_except_scroll()
                .child(motion::tab(usize::from(!front), colors, ends))
                .child(label)
        };
        let changes = if self.changes > 0 { format!("Changes ({})", self.changes) } else { "Changes".into() };
        let files = tab("side-files", "Files".into(), !on, (End::Edge, End::Foot)).ml(px(-FLARE)).on_click(cx.listener(|this, _, _, cx| this.show_side(false, cx)));
        let changes = tab("side-changes", changes, on, (End::Foot, End::Edge)).mr(px(-FLARE)).ml(px(-OVERLAP)).on_click(cx.listener(|this, _, _, cx| this.show_side(true, cx)));
        let panel = if on { self.git.clone().into_any_element() } else { self.tree.clone().into_any_element() };
        v_flex()
            .debug_selector(|| "explorer".into())
            .relative()
            .size_full()
            .bg(hex(theme::SIDEBAR))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .h(px(TAB_BAR_H))
                    .bg(hex(theme::SIDE_TAB)) // one with the tab behind, which has no edge of its own
                    .child(Stack::new("side-stack", usize::from(on)).wide().strip(self.side_strip.clone()).tab(0, files).tab(1, changes))
                    .child(motion::sheet_shade(self.side_strip.clone())),
            )
            .child(div().flex_1().min_h_0().child(motion::fade(div().size_full().child(panel), ("side-pane", u64::from(on)))))
    }

    /// The bottom bar for a day of work: where you are (host, branch, changes),
    /// the conversation (model, mode, context), what's left of your plan
    /// (usage windows) and Claude on this host (version, plan).
    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.active.and_then(|i| self.tabs.get(i)).filter(|t| t.is_file());
        let sum = self.agent.pane.read(cx).host_summary();
        let pos = tab.map(|t| {
            let p = t.editor.read(cx).cursor_position();
            format!("Ln {}, Col {}", p.line + 1, p.character + 1)
        });
        let host = self.place();
        let label = if self.lost { format!("{host} (disconnected)") } else { host.clone() };
        let conn_tip = if self.lost { "Connection lost. Click to change this server's color." } else { "Connected. Click to change this server's color." };
        h_flex()
            .debug_selector(|| "footer".into())
            .h(px(26.))
            .pr(px(6.))
            .gap_0p5()
            .bg(hex(theme::FOOTER))
            .text_xs()
            .text_color(hex(theme::CARD))
            .child(server_corner(self.server.clone(), host, label, conn_tip, cx))
            .when(!self.info.os.is_empty(), |d| d.child(div().debug_selector(|| "sb-os".into()).flex_none().px_1p5().text_color(hex(theme::PAGE)).child(self.info.os.clone())))
            .children(self.sb_git(cx))
            .when(!self.message.is_empty(), |d| d.child(div().px_1p5().text_color(hex(theme::DANGER_SOFT)).truncate().child(theme::copyable("message", self.message.clone()))))
            .child(div().flex_1())
            .children(pos.map(|p| sb_item("sb-pos").child(p)))
            .when_some(tab, |d, t| d.child(sb_item("sb-lang").child(pretty_language(t.language))))
            .children(self.sb_agents(cx))
            .when_some(sum.conversation.clone(), |d, c| d.child(sb_item("sb-conv").tooltip(tip("Model and permission mode of this conversation (change them under the message box)")).child(c)))
            .when_some(sum.context.clone(), |d, c| {
                let (used, max) = (crate::inspect::thousands(c.used), crate::inspect::thousands(c.max));
                let t = if sum.codex {
                    format!("Context: {used} of {max} tokens. Codex compacts the conversation when it fills up.")
                } else {
                    format!("Context: {used} of {max} tokens. Claude Code compacts the conversation when it fills up; /compact does it now, /clear starts fresh.")
                };
                d.child(sb_item("sb-ctx").tooltip(tip(t)).child(div().opacity(0.6).child("Context")).child(usage_bar(c.pct)).child(format!("{}%", c.pct)))
            })
            .children(self.sb_usage(&sum, cx))
            .child(self.sb_claude(&sum, cx))
    }

    /// Branch and changed files; clicking shows the Changes sidebar.
    fn sb_git(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let git = self.git.read(cx);
        let b = git.branch()?;
        let n = self.changes;
        let t = format!("Branch {b}{}{}", git.place().map(|p| format!(" of {p}")).unwrap_or_default(), if n > 0 { format!(" · {n} changed file{}", if n == 1 { "" } else { "s" }) } else { " · no changes".into() });
        Some(
            sb_button("sb-git")
                .tooltip(tip(t))
                .child(crate::icons::extra(gpui_kit::assets::IconName::GitBranch).size(px(12.)))
                .child(b)
                .when(n > 0, |d| d.child(div().opacity(0.6).child(format!("· {n} changed"))))
                .on_click(cx.listener(|this, _, _, cx| this.show_side(true, cx))),
        )
    }

    /// Conversations working or waiting for you; clicking shows one.
    fn sb_agents(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (working, waiting) = self.agent.pane.read(cx).counts();
        if working + waiting == 0 {
            return None;
        }
        let text = [(waiting > 0).then(|| format!("{waiting} waiting for you")), (working > 0).then(|| format!("{working} working"))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        Some(
            sb_button("sb-agents")
                .when(waiting > 0, |d| d.text_color(hex(theme::WARNING_LIGHT)))
                .child(if waiting > 0 { crate::agent::dot(State::Waiting) } else { motion::spinner(hex(theme::CARD), px(12.)).into_any_element() })
                .child(text)
                .on_click(cx.listener(|this, _, window, cx| this.show_wanting(window, cx))),
        )
    }

    /// The fullest usage window, or "limit reached"; clicking opens the popover.
    fn sb_usage(&self, sum: &HostSummary, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let top = sum.windows.iter().max_by_key(|w| w.pct);
        if top.is_none() && !sum.rejected {
            return None;
        }
        let (label, pct) = top.map_or(("Limit".into(), 100), |w| (short_window(&w.label), w.pct));
        let lines: Vec<String> = sum.windows.iter().map(|w| format!("{}: {}% used{}", w.label, w.pct, if w.resets.is_empty() { String::new() } else { format!(" · resets {}", w.resets) })).collect();
        Some(
            sb_button("sb-usage")
                .tooltip(tip(format!("{}\nClick for details", lines.join("\n"))))
                .child(div().opacity(0.6).child(label))
                .child(usage_bar(if sum.rejected { 100 } else { pct }))
                .child(if sum.rejected { "limit reached".to_string() } else { format!("{pct}%") })
                .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                    if this.usage_open.clicked(ev) {
                        this.agent.pane.update(cx, |a, cx| a.refresh_usage(cx));
                    }
                    cx.notify();
                })),
        )
    }

    /// Claude Code on this host: version and plan, or what's missing. Codex, with Codex on screen.
    fn sb_claude(&self, sum: &HostSummary, cx: &mut Context<Self>) -> Stateful<Div> {
        if let Some(line) = &sum.codex_line {
            return self.sb_codex(line, cx);
        }
        let (text, t, color) = match &sum.claude {
            None => ("Claude …".to_string(), "Checking Claude Code on this host".to_string(), hex(theme::CARD)),
            Some(ClaudeLine::NotInstalled) => ("Install Claude Code".into(), "Claude Code isn't installed on this host: open the Claude tab to install it".into(), hex(theme::WARNING_LIGHT)),
            Some(ClaudeLine::LoggedOut) => ("Claude: log in".into(), "Claude Code isn't logged in on this host".into(), hex(theme::WARNING_LIGHT)),
            Some(ClaudeLine::Ready(v, plan, true)) => (format!("Claude {v} · {plan}"), format!("Claude Code {v} on this host, using your {plan} subscription.\nClick to see your plan on claude.ai"), hex(theme::CARD)),
            Some(ClaudeLine::Ready(v, plan, false)) => (format!("Claude {v} · {plan}"), "Claude Code here bills per token, not your subscription.\nClick to see billing in the Claude Console".into(), hex(theme::DANGER_LIGHT)),
        };
        sb_button("sb-claude").tooltip(tip(t)).text_color(color).child(text).on_click(cx.listener(|this, _, window, cx| {
            // your plan on Anthropic's site when Claude is set up here; the setup card when it isn't
            let agent = this.agent.pane.read(cx);
            match agent.claude_ready() {
                Some(true) => cx.open_url(if agent.on_subscription() { "https://claude.ai/settings/billing" } else { "https://console.anthropic.com/settings/billing" }),
                _ => this.show_claude(window, cx),
            }
        }))
    }

    /// Codex on this host: its ChatGPT plan, or what's missing.
    fn sb_codex(&self, line: &CodexLine, cx: &mut Context<Self>) -> Stateful<Div> {
        let (text, t, color, ready) = match line {
            CodexLine::Checking => ("Codex".to_string(), "Checking Codex on this host".to_string(), hex(theme::CARD), false),
            CodexLine::Unsupported(why) => ("Codex can't run here".into(), why.clone(), hex(theme::WARNING_LIGHT), false),
            CodexLine::NotInstalled => ("Install Codex".into(), "Codex isn't installed on this host: open the Agent tab to install it".into(), hex(theme::WARNING_LIGHT), false),
            CodexLine::Ready(Some(plan)) => (format!("Codex · {plan}"), format!("Codex on this host, using your ChatGPT {plan} plan.\nClick to see your Codex usage on chatgpt.com"), hex(theme::CARD), true),
            CodexLine::Ready(None) => ("Codex".into(), "Codex on this host.\nClick to see your Codex usage on chatgpt.com".into(), hex(theme::CARD), true),
        };
        sb_button("sb-claude").tooltip(tip(t)).text_color(color).child(text).on_click(cx.listener(move |this, _, window, cx| {
            if ready {
                cx.open_url("https://chatgpt.com/codex/settings/usage");
            } else {
                this.show_claude(window, cx);
            }
        }))
    }

    /// The plan-usage popover: every window, when it resets, Refresh, claude.ai.
    fn usage_popover(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sum = self.agent.pane.read(cx).host_summary();
        let foot = if !sum.usage_error.is_empty() {
            div().text_color(hex(theme::DANGER)).child(theme::copyable("usage-error", sum.usage_error.clone()))
        } else {
            div().text_color(hex(theme::CHROME)).child(match sum.usage_age {
                None => "Checking…".to_string(),
                Some(0) => "Updated just now".to_string(),
                Some(m) => format!("Updated {m} min ago"),
            })
        };
        theme::menu(v_flex().id("usage-pop"))
            .debug_selector(|| "usage-pop".into())
            .absolute()
            .bottom(px(6.)) // over the status bar, inside the area above it
            .right(px(8.))
            .w(px(300.))
            .p_3()
            .gap_2()
            .text_color(hex(theme::INK))
            .text_sm()
            .on_mouse_down_out(cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.usage_open.pressed_outside(ev);
                cx.notify();
            }))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(if sum.codex { "Codex plan usage" } else { "Plan usage" }))
            .children(sum.windows.iter().map(|w| {
                v_flex()
                    .gap_0p5()
                    .child(h_flex().justify_between().child(w.label.clone()).child(div().text_color(hex(theme::CHROME)).child(format!("{}%", w.pct))))
                    .child(usage_bar_wide(&w.label, w.pct))
                    .when(!w.resets.is_empty(), |d| d.child(div().text_xs().text_color(hex(theme::CHROME)).child(format!("resets {}", w.resets))))
            }))
            .child(
                h_flex()
                    .flex_wrap() // the buttons go under a long "Updated …"
                    .justify_end()
                    .gap_2()
                    .text_xs()
                    .child(foot.flex_grow(1.))
                    .child(if sum.codex {
                        buttons::other("usage-site", cx).label("chatgpt.com ↗").on_click(|_, _, cx| cx.open_url("https://chatgpt.com/codex/settings/usage"))
                    } else {
                        buttons::other("usage-site", cx).label("claude.ai ↗").on_click(|_, _, cx| cx.open_url("https://claude.ai/settings/usage"))
                    })
                    .child(buttons::other("usage-refresh", cx).label("Refresh").on_click(cx.listener(|this, _, _, cx| this.agent.pane.update(cx, |a, cx| a.refresh_usage(cx))))),
            )
    }
}

/// A menu item that runs `f` on the workspace (gone: nothing to do).
fn menu_item(v: &WeakEntity<Workspace>, label: &str, f: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static) -> PopupMenuItem {
    let v = v.clone();
    PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
        let _ = v.update(cx, |this, cx| f(this, window, cx));
    })
}

/// A status bar item.
fn sb_item(id: &'static str) -> Stateful<Div> {
    h_flex().debug_selector(|| id.to_string()).id(id).gap_1().px_1p5().h(px(20.)).round_sm().items_center()
}

/// A status bar item you can click.
fn sb_button(id: &'static str) -> Stateful<Div> {
    sb_item(id).cursor_pointer().child(motion::glow(theme::alpha(theme::WHITE, 0.1), theme::RADIUS_SM))
}

/// A tooltip builder for the status bar.
fn tip(t: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let t: SharedString = t.into();
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(t.clone()).build(window, cx)
}

fn level_color(pct: u32) -> Hsla {
    if pct >= 95 {
        hex(theme::DANGER_FILL)
    } else if pct >= 80 {
        hex(theme::WARNING_LIGHT)
    } else {
        hex(theme::accent())
    }
}

/// A small meter for the status bar.
fn usage_bar(pct: u32) -> Div {
    theme::meter("meter", theme::alpha(theme::WHITE, 0.2), pct.max(2) as f32 / 100., level_color(pct)).w(px(40.)).h(px(5.))
}

fn usage_bar_wide(label: &str, pct: u32) -> Div {
    theme::meter(ElementId::Name(format!("meter-{label}").into()), theme::alpha(theme::BLACK, 0.12), pct.max(2) as f32 / 100., level_color(pct)).w_full().h(px(6.))
}

/// "Current week (all models)" -> "Week", as the status bar has little room.
fn short_window(label: &str) -> String {
    match label {
        "Current session" => "Session".into(),
        "Current week (all models)" | "Weekly limit" => "Week".into(),
        "5-hour limit" => "5 hours".into(),
        l => match l.strip_prefix("Current week (").and_then(|r| r.strip_suffix(')')) {
            Some(m) => format!("Week · {m}"),
            None => l.to_string(),
        },
    }
}


const TAB_BAR_H: f32 = 36.;

/// The tab's name: the file's, or "Untitled-1" for a new document.
fn tab_name(t: &Tab) -> String {
    t.untitled.clone().unwrap_or_else(|| t.path.rsplit('/').next().unwrap_or(&t.path).to_string())
}

/// The server a window is on, in the footer's corner: its color fills the corner, top to
/// bottom (the menu's wrapper keeps the button its own height, so the color is on a block
/// behind it), and clicking it picks another. `place` is what the menu calls it.
pub(crate) fn server_corner(server: String, place: String, label: String, tip: &'static str, cx: &App) -> impl IntoElement + use<> {
    let fill = crate::servers::color(&server, cx);
    let mut darker = hex(fill);
    darker.l *= 0.85;
    let clear = gpui_kit::component::button::ButtonCustomVariant::new(cx).color(gpui_kit::transparent_black()).foreground(hex(theme::WHITE)).hover(gpui_kit::transparent_black()).active(gpui_kit::transparent_black());
    let button = Button::new("sb-conn") // design: the footer's corner, filled to its edges
        .custom(clear)
        .debug_selector(|| "sb-conn".into())
        .rounded_none()
        .pl(px(12.))
        .pr(px(10.))
        .text_xs()
        .tooltip(tip)
        .child(label)
        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, cx| crate::servers::color_menu(server.clone(), place.clone(), menu, cx));
    h_flex().id("sb-conn-fill").flex_none().h_full().mr_1().items_center().bg(hex(fill)).hover(move |s| s.bg(darker)).child(button)
}

/// An icon button for the dark top bar: light icon, faint hover, a tooltip.
pub(crate) fn bar_button(id: impl Into<ElementId>, icon: impl Into<gpui_kit::component::Icon>, tip: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .round()
        .cursor_pointer()
        .text_color(hex(theme::CARD))
        .child(motion::glow(theme::alpha(theme::WHITE, 0.12), theme::RADIUS))
        .child(gpui_kit::component::Icon::new(icon).size(px(15.)))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx))
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = crate::servers::color(&self.server, cx);
        theme::use_accent(color, cx);
        let panels = crate::settings::get(cx).panels;
        let here = self.here(cx);
        if let Some(m) = &self.menus {
            m.update(cx, |m, _| m.tell(here.clone()));
        }
        crate::menus::show(Some(here), window, cx);
        self.commands(v_flex().id("workspace"), cx)
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::ask_claude))
            .on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(Self::open_settings))
            .on_key_down(cx.listener(Self::settings_key))
            .size_full()
            .bg(hex(theme::PAGE))
            .child(self.top_bar(cx))
            .child(seam::accent(color).debug_selector(|| "accent-top".into()))
            .child(
                // between the bars: whatever opens here (settings, the usage card, the lost
                // connection) and every shadow stays here, under the bars and their lines
                div().relative().flex_1().min_h_0().overflow_hidden().child(
                    h_resizable("workspace-split")
                        .with_handle_appearance(seam::handle(color))
                        .on_resize(|state, _, cx| {
                            let width = state.read(cx).sizes().first().map(|w| f32::from(*w)).filter(|w| *w > 0.);
                            if width.is_some() {
                                crate::settings::update(cx, |s| s.panels.explorer = width);
                            }
                        })
                        .child(resizable_panel().size(px(panels.explorer())).size_range(px(160.)..px(600.)).visible(self.side_open).child(self.sidebar(cx)))
                        .child(resizable_panel().child(
                            // all of it lies under the explorer
                            div()
                                .relative()
                                .size_full()
                                .child(
                                    v_resizable("center-split")
                                        .with_handle_appearance(seam::handle(color))
                                        .on_resize(|state, _, cx| {
                                            let height = state.read(cx).sizes().get(1).map(|h| f32::from(*h)).filter(|h| *h > 0.);
                                            if height.is_some() {
                                                crate::settings::update(cx, |s| s.panels.terminal = height);
                                            }
                                        })
                                        // the terminal never takes the room Claude's messages and message box need
                                        .child(resizable_panel().size_range(px(300.)..Pixels::MAX).child(v_flex().size_full().child(self.tab_bar(window, cx)).child(div().flex_1().min_h_0().child(self.editor_area(cx)))))
                                        .child(resizable_panel().size(px(panels.terminal())).size_range(px(60.)..Pixels::MAX).visible(self.terminal_open).child(self.terminal_box(cx))),
                                )
                                .child(seam::shade(seam::From::Left)),
                        )),
                )
                .when(self.usage_open.is_open(), |d| d.child(motion::rise(self.usage_popover(cx), "usage-in")))
                .when_some(self.settings.page, |d, page| {
                    // Raylith's own, so teal
                    theme::use_accent(theme::TEAL, cx);
                    let sheet = theme::teal(motion::fade(self.settings_sheet(page, cx), "settings-in"));
                    theme::use_accent(color, cx);
                    d.child(sheet)
                })
                .when(self.lost, |d| d.child(self.lost_notice(cx))),
            )
            .child(seam::accent(color).debug_selector(|| "accent-bottom".into()))
            .child(self.status_bar(cx))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.rpc.close();
    }
}

mod again;
mod carry;
mod commands;
mod layout;
mod leave;
mod miniature;
mod naming;
mod prefs;
mod quit;
mod shells;
mod tabs;

pub use again::Back;
pub use carry::Carried;

#[cfg(test)]
mod ui_tests;

#[cfg(all(test, target_os = "macos"))]
mod shots;

#[cfg(all(test, target_os = "macos"))]
mod site;
