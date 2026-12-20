//! A connected window: top bar, file tree, editor tabs, status bar. Files are
//! read and written through raylithd (fs.read / fs.write), so the same window
//! works on this computer and on any SSH host.

use crate::agent::{AgentEvent, AgentPane, ClaudeLine, EditorContext, HostSummary, ReviewRequest, State};
use crate::review::{ReviewEvent, ReviewView};
use crate::connect::Connected;
use crate::diffview::{DiffEvent, DiffView, Side as DiffSide};
use crate::files::{FileTree, TreeEvent};
use crate::git::{GitEvent, GitPanel};
use crate::inspect::{InspectEvent, InspectView};
use crate::motion::{self, FLARE, OVERLAP, Stack, TabColors};
use crate::rpc::Rpc;
use crate::terminal::TerminalView;
use crate::theme::{self, Corners as _, hex};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, Input, InputEvent, InputState, TabSize};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use raylith_connect::{Session, Target};
use serde::Deserialize;
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

actions!(raylith_workspace, [Save, CloseTab, NextTab, PrevTab, AskClaude, ToggleTerminal]);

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
    ]);
}

#[derive(Deserialize, Default)]
struct Info {
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    os: String,
}

struct OpenFile {
    path: String,
    editor: Entity<EditorState>,
    saved: String,
    dirty: bool,
    /// changed on disk while it had unsaved edits
    conflict: bool,
    /// a new document not saved anywhere yet: its tab name ("Untitled-1")
    untitled: Option<String>,
    /// the inline box asking where to save an untitled document
    naming: Option<(Entity<InputState>, Subscription)>,
    language: &'static str,
    /// a review of an edit Claude asks to make: (the view, its conversation)
    review: Option<(Entity<ReviewView>, String)>,
    /// a diff tab (HEAD vs working, or a commit); `editor` is then the file's, shared
    diff: Option<Entity<DiffView>>,
    _sub: Subscription,
}

impl OpenFile {
    /// a file's own tab (not a review or a diff)
    fn is_file(&self) -> bool {
        self.review.is_none() && self.diff.is_none()
    }
}

type OnDisconnect = Box<dyn Fn(&mut Window, &mut App)>;

pub struct Workspace {
    rpc: Rpc,
    target: Target,
    session: Arc<Session>,
    server: String,
    info: Info,
    tree: Entity<FileTree>,
    git: Entity<GitPanel>,
    /// the sidebar shows Changes (git) instead of Files
    show_changes: bool,
    changes: usize,
    /// the plan-usage popover over the status bar
    usage_open: bool,
    agent: Entity<AgentPane>,
    terminal: Entity<TerminalView>,
    terminal_open: bool,
    /// AI first: the Claude tab is pinned first and shown unless a file is
    claude_active: bool,
    /// the Claude tab's box while you name the conversation
    claude_naming: Option<(Entity<InputState>, Subscription)>,
    tabs: Vec<OpenFile>,
    active: Option<usize>,
    message: SharedString,
    focus: FocusHandle,
    on_disconnect: Option<OnDisconnect>,
    lost: bool,
    untitled_count: usize,
    /// the tab bar's children widths as last painted (Claude's tab first)
    tab_widths: Rc<RefCell<Vec<Pixels>>>,
    /// closing with ×: tab widths held still until the pointer leaves the bar
    frozen: Option<Vec<Pixels>>,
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
    pub fn new(conn: Connected, window: &mut Window, cx: &mut Context<Self>, on_disconnect: OnDisconnect) -> Self {
        let Connected { rpc, target, session, server, open_file } = conn;
        let tree = cx.new(|cx| FileTree::new(rpc.clone(), target.root.clone(), cx));
        let git = cx.new(|cx| GitPanel::new(rpc.clone(), window, cx));
        crate::servers::assign(&server, cx);
        let agent = cx.new(|cx| AgentPane::new(rpc.clone(), target.root.clone(), server.clone(), window, cx));
        let terminal = cx.new(|cx| TerminalView::new(rpc.clone(), cx));
        // what you're looking at in the editor goes along with your messages
        let weak = cx.weak_entity();
        agent.update(cx, |a, _| a.set_context_source(move |cx| weak.upgrade()?.read(cx).editor_context(cx)));
        let subs = vec![
            crate::servers::watch(cx),
            cx.subscribe_in(&tree, window, Self::on_tree),
            cx.subscribe_in(&agent, window, Self::on_agent),
            cx.subscribe_in(&git, window, Self::on_git),
            // commits, branch switches and pulls made outside Raylith show when you come back
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() && this.show_changes {
                    this.git.update(cx, |g, cx| g.refresh_history(cx));
                }
            }),
        ];
        agent.read(cx).composer_focus(cx).focus(window, cx);
        let tasks = vec![Self::load_info(&rpc, window, cx), Self::watch_closed(&rpc, cx), Self::watch_disk(&rpc, window, cx)];
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| weak.upgrade().is_none_or(|ws| ws.update(cx, |this, cx| this.may_close(window, cx))));
        let focus = cx.focus_handle();
        let this = Self {
            rpc,
            target,
            session,
            server,
            info: Info::default(),
            tree,
            git,
            show_changes: false,
            changes: 0,
            usage_open: false,
            agent,
            terminal,
            terminal_open: true,
            claude_active: true,
            claude_naming: None,
            tabs: Vec::new(),
            active: None,
            message: "".into(),
            focus,
            on_disconnect: Some(on_disconnect),
            lost: false,
            untitled_count: 0,
            tab_widths: Rc::default(),
            frozen: None,
            leaving: false,
            _subs: subs,
            _tasks: tasks,
        };
        // the connect screen's gear: the ssh config, open and ready to edit
        if let Some(f) = open_file {
            cx.defer_in(window, move |this, window, cx| this.open(f, window, cx));
        }
        this
    }

    fn on_tree(&mut self, _: &Entity<FileTree>, ev: &TreeEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TreeEvent::Open(path) => self.open(path.clone(), window, cx),
            TreeEvent::Inspect(path) => self.inspect(path.clone(), window, cx),
            TreeEvent::Mention(paths) => self.mention(paths.clone(), window, cx),
            TreeEvent::Moved { from, to } => self.moved(from.clone(), to.clone(), window, cx),
            TreeEvent::Error(e) => {
                self.message = e.clone().into();
                cx.notify();
            }
            TreeEvent::Selection => {
                let sel = self.tree.read(cx).selection();
                self.agent.update(cx, |a, cx| a.set_tree_selection(sel, cx));
            }
        }
    }

    fn on_agent(&mut self, _: &Entity<AgentPane>, ev: &AgentEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            AgentEvent::OpenFile(path) => self.open(path.clone(), window, cx),
            AgentEvent::TurnEnd => {
                // Claude may have changed files or committed
                self.git.update(cx, |g, cx| {
                    g.refresh_changes(cx);
                    g.refresh_history(cx);
                });
                cx.notify();
            }
            AgentEvent::State => cx.notify(),
            AgentEvent::RunInTerminal(cmd) => self.run_in_terminal(cmd, cx),
            AgentEvent::Review(r) => self.open_review(r, window, cx),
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
            GitEvent::CommitDiff { path, parent, hash, old } => self.open_commit_diff(path.clone(), parent.clone(), hash.clone(), old.clone(), window, cx),
            GitEvent::Count(n) => {
                self.changes = *n;
                cx.notify();
            }
            GitEvent::RunInTerminal(cmd) => self.run_in_terminal(cmd, cx),
            GitEvent::Published => cx.notify(),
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
                window.set_window_title(&name);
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

    /// Re-reads git status after a short wait, so a burst of writes lands first.
    fn refresh_git_soon(&mut self, cx: &mut Context<Self>) {
        let git = self.git.clone();
        cx.spawn(async move |_, cx| {
            smol::Timer::after(Duration::from_millis(400)).await;
            git.update(cx, |g, cx| g.refresh_changes(cx));
        })
        .detach();
    }

    fn open(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.path == path && t.is_file()) {
            self.activate(i, window, cx);
            return;
        }
        let rpc = self.rpc.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let res = rpc.call("fs.read", json!({ "path": path })).await;
            let _ = this.update_in(cx, |this, window, cx| match res {
                Ok(v) if v["binary"].as_bool() == Some(true) => {
                    this.message = format!("{path} is a binary file ({} bytes).", v["size"]).into();
                    cx.notify();
                }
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
        self.tabs.push(OpenFile { path, editor, saved: content, dirty: false, conflict: false, untitled, naming: None, language, review: None, diff: None, _sub: sub });
        self.activate(self.tabs.len() - 1, window, cx);
    }

    /// An edit Claude asks to make, in a tab of its own beside the file's.
    fn open_review(&mut self, r: &ReviewRequest, window: &mut Window, cx: &mut Context<Self>) {
        let ReviewRequest { sid, id, path, original, proposed } = r;
        let (sid, path, proposed) = (sid.clone(), path.clone(), proposed.clone());
        if let Some(i) = self.tabs.iter().position(|t| t.review.as_ref().is_some_and(|(r, _)| r.read(cx).id == *id)) {
            self.activate(i, window, cx);
            return;
        }
        let language = language_for(&path);
        let view = cx.new(|cx| ReviewView::new(id.clone(), path.clone(), original.clone(), proposed.clone(), language, window, cx));
        let s = sid.clone();
        let sub = cx.subscribe(&view, move |this, view, ev: &ReviewEvent, cx| {
            let id = view.read(cx).id.clone();
            let sid = s.clone();
            this.agent.update(cx, |a, cx| match ev {
                ReviewEvent::Accept(content) => a.accept_review(sid, id, content.clone(), cx),
                ReviewEvent::Reject => a.reject_review(sid, id, cx),
            });
            // the tab closes when the answer comes back (ReviewClosed)
        });
        let editor = view.read(cx).editor.clone();
        self.tabs.push(OpenFile { path, editor, saved: proposed, dirty: false, conflict: false, untitled: None, naming: None, language, review: Some((view, sid)), diff: None, _sub: sub });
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
        self.agent.update(cx, |a, cx| a.mention(&paths, window, cx));
    }

    /// Cmd/Ctrl+L: Claude, bringing along the explorer's selection or the
    /// selected terminal output, whichever has focus.
    fn ask_claude(&mut self, _: &AskClaude, window: &mut Window, cx: &mut Context<Self>) {
        let files = if self.tree.read(cx).has_focus(window, cx) { self.tree.read(cx).selection() } else { Vec::new() };
        let term_focused = self.terminal.read(cx).focus_handle(cx).contains_focused(window, cx);
        let out = if term_focused && self.terminal.read(cx).has_selection() { self.terminal.update(cx, |t, cx| t.take_selection(cx)) } else { None };
        if files.is_empty() {
            self.show_claude(window, cx);
        } else {
            self.mention(files, window, cx);
        }
        if let Some(out) = out {
            self.agent.update(cx, |a, cx| a.add_snippet("terminal output", out, window, cx));
        }
    }

    /// Shows the terminal and types `cmd` into it (installs, logins, gh).
    pub fn run_in_terminal(&mut self, cmd: &str, cx: &mut Context<Self>) {
        self.terminal_open = true;
        self.terminal.update(cx, |t, cx| t.run(cmd, cx));
        cx.notify();
    }

    /// Ctrl+`: hides or shows the terminal (the shell keeps running).
    fn toggle_terminal(&mut self, _: &ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.terminal_open = !self.terminal_open;
        if self.terminal_open {
            self.terminal.read(cx).focus_handle(cx).focus(window, cx);
        } else if self.terminal.read(cx).focus_handle(cx).contains_focused(window, cx) {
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
                if !self.claude_active && self.active == Some(i) {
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

    /// The file you last looked at (the Claude tab keeps it), with your selection.
    fn editor_context(&self, cx: &App) -> Option<EditorContext> {
        let tab = self.tabs.get(self.active?).filter(|t| t.untitled.is_none())?;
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

    fn show_claude(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.claude_active = true;
        self.agent.read(cx).composer_focus(cx).focus(window, cx);
        cx.notify();
    }

    fn activate(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.claude_active = false;
        self.active = Some(i);
        let tab = &self.tabs[i];
        let path = tab.path.clone();
        tab.editor.read(cx).focus_handle(cx).focus(window, cx);
        self.tree.update(cx, |t, cx| t.reveal(&path, cx));
        cx.notify();
    }

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.active.filter(|_| !self.claude_active) else { return };
        if self.tabs[i].review.is_some() {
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

    fn close_tab_action(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.claude_active {
            return; // Claude's tab stays
        }
        if let Some(i) = self.active {
            self.close_tab(i, window, cx);
        }
    }

    /// Closes tab `i`; an unsaved one asks first (Save, Don't Save, Cancel).
    fn close_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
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
        self.tabs.remove(i);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            Some(a) if a > i => Some(a - 1),
            Some(a) if a == i => Some(i.min(self.tabs.len() - 1)),
            a => a,
        };
        match self.active {
            Some(a) if !self.claude_active => self.activate(a, window, cx),
            None => self.show_claude(window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Ctrl+Tab through Claude and the files, Claude counting as tab 0.
    fn cycle(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.tabs.len() as isize + 1;
        let at = if self.claude_active { 0 } else { self.active.map_or(0, |a| a as isize + 1) };
        match (at + step).rem_euclid(n) {
            0 => self.show_claude(window, cx),
            i => self.activate(i as usize - 1, window, cx),
        }
    }

    fn disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.leaving && self.tabs.iter().any(|t| t.dirty) {
            let answer = window.prompt(PromptLevel::Warning, "Some files have unsaved changes.", Some("Disconnect anyway? Your changes will be lost."), &["Disconnect", "Cancel"], cx);
            let task = cx.spawn_in(window, async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.leaving = true;
                        this.disconnect(window, cx);
                    });
                }
            });
            self._tasks.push(task);
            return;
        }
        self.leaving = true;
        self.session.close();
        if let Some(go) = self.on_disconnect.take() {
            go(window, cx);
        }
    }

    /// The sidebar: Files or Changes (which refreshes as it shows).
    fn show_side(&mut self, changes: bool, cx: &mut Context<Self>) {
        self.show_changes = changes;
        if changes {
            self.git.update(cx, |g, cx| g.refresh_all(cx));
        }
        cx.notify();
    }

    fn add_diff_tab(&mut self, view: Entity<DiffView>, editor: Entity<EditorState>, window: &mut Window, cx: &mut Context<Self>) {
        let (path, language) = {
            let v = view.read(cx);
            (v.path.clone(), language_for(&v.path))
        };
        let sub = cx.subscribe_in(&view, window, |this, _, ev: &DiffEvent, window, cx| match ev {
            DiffEvent::Edit(path) => this.open(path.clone(), window, cx),
        });
        self.tabs.push(OpenFile { path, editor, saved: String::new(), dirty: false, conflict: false, untitled: None, naming: None, language, review: None, diff: Some(view), _sub: sub });
        self.claude_active = false;
        self.active = Some(self.tabs.len() - 1);
        cx.notify();
    }

    /// HEAD against the working file, in a tab that follows your edits.
    fn open_diff(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.diff.as_ref().is_some_and(|d| d.read(cx).is_working() && d.read(cx).path == path)) {
            self.claude_active = false;
            self.active = Some(i);
            cx.notify();
            return;
        }
        let rpc = self.rpc.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let orig = rpc.call("git.original", json!({ "path": path })).await.map(|v| v["content"].as_str().unwrap_or_default().to_string()).unwrap_or_default();
            let read = rpc.call("fs.read", json!({ "path": path })).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let content = match read {
                    Ok(v) => match v["content"].as_str() {
                        Some(c) => Some(c.to_string()),
                        None => {
                            this.message = format!("{path} is {} and has no text diff.", if v["binary"].as_bool() == Some(true) { "a binary file" } else { "too large" }).into();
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
                                let keep = (this.claude_active, this.active);
                                this.add_tab(path.clone(), content, None, window, cx);
                                (this.claude_active, this.active) = keep;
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

    /// What one commit did to a file (read-only): its parent's version against its own.
    fn open_commit_diff(&mut self, path: String, parent: String, hash: String, old: String, window: &mut Window, cx: &mut Context<Self>) {
        let short = hash[..hash.len().min(7)].to_string();
        if let Some(i) = self.tabs.iter().position(|t| t.diff.as_ref().is_some_and(|d| d.read(cx).path == path && d.read(cx).label == short)) {
            self.claude_active = false;
            self.active = Some(i);
            cx.notify();
            return;
        }
        let rpc = self.rpc.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let at = async |rev: &str, p: &str| -> String {
                if rev.is_empty() {
                    return String::new();
                }
                rpc.call("git.fileAt", json!({ "rev": rev, "path": p })).await.map(|v| v["content"].as_str().unwrap_or_default().to_string()).unwrap_or_default()
            };
            let before = at(&parent, if old.is_empty() { &path } else { &old }).await;
            let after = at(&hash, &path).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let view = cx.new(|cx| DiffView::new(path.clone(), short.clone(), before, DiffSide::Fixed(after), cx));
                let editor = cx.new(|cx| EditorState::new(window, cx));
                this.add_diff_tab(view, editor, window, cx);
            });
        });
        self._tasks.push(task);
    }

    /// Closing the window: asks first when a tab has unsaved changes.
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.leaving || !self.tabs.iter().any(|t| t.dirty) {
            return true;
        }
        let answer = window.prompt(PromptLevel::Warning, "Some files have unsaved changes.", Some("Close the window anyway? Your changes will be lost."), &["Close", "Cancel"], cx);
        let task = cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, _| {
                    this.leaving = true;
                    window.remove_window();
                });
            }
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
        self.add_tab(format!("untitled:{n}"), String::new(), Some(format!("Untitled-{n}")), window, cx);
    }

    /// A fresh conversation in the Claude tab (the others keep running).
    fn new_claude(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_claude(window, cx);
        self.agent.update(cx, |a, cx| a.new_conversation(window, cx));
    }

    /// The × on a tab: like Chrome, the tabs keep their places until the
    /// pointer leaves the bar, and the ones after the closed tab take its
    /// width, so the next × slides in under the pointer.
    fn close_from_x(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs[i].dirty {
            self.close_tab(i, window, cx); // asks first; no freezing for that
            return;
        }
        let mut widths = self.frozen.take().unwrap_or_else(|| self.tab_widths.borrow().clone());
        // [Claude, tabs..., filler]: the bar's children as painted
        if widths.len() > i + 1 {
            let w = widths[i + 1];
            for x in widths.iter_mut().skip(i + 2) {
                *x = w;
            }
            widths.remove(i + 1);
            self.frozen = Some(widths);
        }
        self.remove_tab(i, window, cx);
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
        let place = self.place();
        let color = crate::servers::color(&self.server, cx);
        let (server, name) = (self.server.clone(), place.clone());
        theme::top_bar().child(
            h_flex()
                .w_full()
                .gap(px(14.))
                .pr(px(14.))
                .text_color(hex(theme::CARD))
                .child(h_flex().gap(px(10.)).child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("Raylith Editor")).child(div().text_xs().opacity(0.55).child(crate::VERSION)))
                // which server this window is on, in its color
                .child(
                    crate::servers::button("server", crate::servers::short(&place), color, cx)
                        .debug_selector(|| "server".into())
                        .flex_none()
                        .h(px(32.))
                        .px(px(14.))
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .tooltip("The server this window is on. Click to change its color.")
                        .dropdown_menu(move |menu, _, cx| crate::servers::color_menu(server.clone(), name.clone(), menu, cx)),
                )
                .child(div().min_w_0().text_sm().text_color(hex(theme::PAGE)).truncate().child(self.target.root.clone()))
                .child(div().flex_1())
                .child(bar_button("disconnect", IconName::Undo2, "Disconnect: back to the hosts and folders").on_click(cx.listener(|this, _, window, cx| this.disconnect(window, cx))))
                .child(
                    bar_button("new-window", IconName::Plus, if cfg!(target_os = "macos") { "New window (⌘⇧N)" } else { "New window (Ctrl+Shift+N)" })
                        .on_click(|_, _, cx| crate::open_raylith_window(cx)),
                )
                .child(h_flex().gap(px(6.)).text_xs().text_color(hex(theme::PAGE)).child(div().size(px(8.)).rounded_full().bg(hex(theme::TEAL))).child(self.info.os.clone())),
        )
    }

    /// Claude's tab, then a tab per file, diff or review; the rest of the bar
    /// starts a new conversation on double-click.
    fn tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let front = self.active.filter(|_| !self.claude_active).map_or(0, |i| i + 1);
        let depth = |place: usize| place.abs_diff(front);
        let mut stack = Stack::new("tab-stack", front).widths(self.tab_widths.clone()).tab(0, self.claude_tab(depth(0), cx));
        for (i, t) in self.tabs.iter().enumerate() {
            stack = stack.tab(t.editor.entity_id().as_u64(), self.file_tab(i, depth(i + 1), cx));
        }
        let rest = div().debug_selector(|| "tabs-rest".into()).id("tabs-rest").flex_1().h_full().min_w(px(40.)).on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
            if ev.click_count() == 2 {
                this.new_claude(window, cx);
            }
        }));
        let v = cx.entity().downgrade();
        h_flex()
            .id("tabs")
            .h(px(TAB_BAR_H))
            .pt(px(5.))
            .w_full()
            .flex_none()
            .bg(hex(theme::PAGE))
            .overflow_x_scroll()
            .when(self.frozen.is_some(), |d| d.child(self.thaw(cx)))
            .child(stack)
            .child(rest)
            .context_menu(move |menu, _, _| {
                menu.item(menu_item(&v, "New Claude", |this, window, cx| this.new_claude(window, cx)))
                    .item(menu_item(&v, "New Document", |this, window, cx| this.new_document(window, cx)))
            })
    }

    /// Lets the tabs have their own widths again once the pointer leaves the bar.
    fn thaw(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |bar, (), window, _| {
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && !bar.contains(&ev.position) {
                        // the workspace may be gone by now, and then so are its tabs
                        let _ = this.update(cx, |this, cx| {
                            this.frozen = None;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn claude_tab(&self, depth: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.agent.read(cx).state();
        h_flex()
            .debug_selector(|| "tab-claude".into())
            .id("tab-claude")
            .h_full()
            .flex_none()
            .gap_2()
            .px(px(TAB_PAD))
            .block_mouse_except_scroll() // or the tab behind would be clicked too
            .child(motion::tab(depth, tab_colors(theme::CARD)))
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .child(gpui_kit::component::Icon::new(IconName::Bot).size(px(14.)).text_color(hex(theme::TEAL_STRONG)))
            .child(self.claude_label(cx))
            .when(state != State::Idle, |d| d.child(crate::agent::dot(state)))
            .when(self.claude_naming.is_none(), |d| {
                d.tooltip(tip(if cfg!(target_os = "macos") { "Claude (⌘L). Double-click to name the conversation." } else { "Claude (Ctrl+L). Double-click to name the conversation." }))
            })
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                if ev.click_count() == 2 {
                    this.start_claude_naming(window, cx);
                } else {
                    this.show_claude(window, cx);
                }
            }))
    }

    /// Tab `i`: its name (or the save-as box), the close button, its menu.
    fn file_tab(&self, i: usize, depth: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.tabs[i];
        // while closing from the × the tabs keep their widths, so the next × is under the pointer
        let frozen = self.frozen.as_ref().and_then(|f| f.get(i + 1).copied());
        let tab_tip: SharedString = match &t.untitled {
            Some(u) => format!("{u} (not saved yet; {} to pick a name)", if cfg!(target_os = "macos") { "⌘S" } else { "Ctrl+S" }).into(),
            None => t.path.clone().into(),
        };
        let id = ("tab", t.editor.entity_id().as_u64());
        let tab = h_flex()
            .debug_selector(|| format!("tab-{i}"))
            .id(id)
            .h_full()
            .flex_none()
            .gap_2()
            .pl(px(TAB_PAD))
            .pr(px(TAB_PAD - 6.))
            .block_mouse_except_scroll()
            .child(motion::tab(depth, tab_colors(theme::editor::BG)))
            .text_sm()
            .cursor_pointer()
            .when(t.review.is_some(), |d| d.text_color(hex(0x8a5500)))
            .when(t.dirty, |d| d.italic())
            .when_some(frozen, |d, w| d.w(w))
            .when(t.naming.is_none(), |d| d.tooltip(tip(tab_tip)))
            .child(div().flex_1().min_w_0().overflow_hidden().child(self.tab_label(i, cx)))
            .child(
                div()
                    .id(("close", i))
                    .flex_none()
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(hex(theme::CHROME))
                    .child(motion::glow(theme::alpha(0x000000, 0.1), px(4.)))
                    .child(if t.dirty { "●" } else { "×" })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_from_x(i, window, cx);
                    })),
            )
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                // a double-click renames the file (names an untitled one)
                if ev.click_count() == 2 {
                    this.start_naming(i, window, cx);
                } else {
                    this.activate(i, window, cx);
                }
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_tab(i, window, cx)))
            .context_menu(self.tab_menu(i, cx));
        motion::fade(div().h_full().flex_none().ml(px(-OVERLAP)).child(tab), "tab-in")
    }

    /// Right-click a tab: Close, and Close Others / Close All when there are others.
    fn tab_menu(&self, i: usize, cx: &mut Context<Self>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let v = cx.entity().downgrade();
        let count = self.tabs.len();
        move |menu, _, _| {
            let menu = menu.item(menu_item(&v, "Close", move |this, window, cx| this.close_tab(i, window, cx)));
            if count < 2 {
                return menu;
            }
            menu.item(menu_item(&v, "Close Others", move |this, window, cx| this.close_many(Some(i), window, cx)))
                .item(menu_item(&v, "Close All", |this, window, cx| this.close_many(None, window, cx)))
        }
    }

    /// The tab's name ("Diff: x", "x @ abc1234", "Review: x"), or its save-as box while naming.
    fn tab_label(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.tabs[i];
        if let Some((input, _)) = &t.naming {
            let editor = t.editor.clone();
            return naming::name_box(("tab-name-box", i).into(), input, cx.entity().downgrade(), move |this, to, window, cx| this.finish_naming(&editor, to, window, cx));
        }
        let name = tab_name(t);
        let name = match &t.diff {
            _ if t.review.is_some() => format!("Review: {name}"),
            Some(d) if d.read(cx).is_working() => format!("Diff: {name}"),
            Some(d) => format!("{name} @ {}", d.read(cx).label),
            None => name,
        };
        h_flex()
            .min_w_0()
            .gap_1()
            .child(div().truncate().child(name))
            .when(t.conflict, |d| d.child(div().flex_none().text_color(hex(0xb06d00)).child("⚠")))
            .into_any_element()
    }

    /// Close Others (`keep`) / Close All: clean tabs go at once, edited ones ask.
    fn close_many(&mut self, keep: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        // from the end, so closing one doesn't move the ones still to close
        for i in (0..self.tabs.len()).rev() {
            if Some(i) != keep && i < self.tabs.len() {
                self.close_tab(i, window, cx);
            }
        }
    }

    /// What the front tab shows. Another tab's fades in.
    fn editor_area(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let file = self.active.filter(|_| !self.claude_active).and_then(|i| self.tabs.get(i));
        let key = file.map_or(0, |t| t.editor.entity_id().as_u64());
        let ground = if file.is_some() { theme::editor::BG } else { theme::PAGE };
        div().size_full().bg(hex(ground)).child(motion::fade(div().size_full().child(self.pane(cx)), ("pane", key)))
    }

    fn pane(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.claude_active {
            return self.agent.clone().into_any_element();
        }
        match self.active.and_then(|i| self.tabs.get(i)) {
            Some(OpenFile { review: Some((view, _)), .. }) => view.clone().into_any_element(),
            Some(OpenFile { diff: Some(view), .. }) => view.clone().into_any_element(),
            Some(t) => Editor::new(&t.editor)
                .bordered(false)
                .rounded_none() // it fills its pane
                .p_0()
                .h(relative(1.))
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(px(13.))
                .bg(hex(theme::editor::BG))
                .into_any_element(),
            None => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_1()
                .text_color(hex(theme::CHROME))
                .child("Select a file and press Enter to open it.")
                .child(div().text_xs().child(if cfg!(target_os = "macos") { "⌘S saves · ⌘W closes the tab" } else { "Ctrl+S saves · Ctrl+W closes the tab" }))
                .into_any_element(),
        }
    }

    /// The explorer's two tabs, stacked like the files', over the one in front.
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.show_changes;
        let colors = TabColors { pane: hex(theme::SIDEBAR), near: hex(0x525252), far: hex(theme::CHROME) };
        let tab = |id: &'static str, label: String, front: bool| {
            h_flex()
                .id(id)
                .debug_selector(|| id.into())
                .flex_1()
                .h_full()
                .justify_center()
                .text_sm()
                .cursor_pointer()
                .text_color(hex(theme::CARD))
                .block_mouse_except_scroll()
                .child(motion::tab(usize::from(!front), colors))
                .child(label)
        };
        let changes = if self.changes > 0 { format!("Changes ({})", self.changes) } else { "Changes".into() };
        let files = tab("side-files", "Files".into(), !on).on_click(cx.listener(|this, _, _, cx| this.show_side(false, cx)));
        let changes = tab("side-changes", changes, on).ml(px(-OVERLAP)).on_click(cx.listener(|this, _, _, cx| this.show_side(true, cx)));
        let panel = if on { self.git.clone().into_any_element() } else { self.tree.clone().into_any_element() };
        v_flex()
            .size_full()
            .bg(hex(theme::SIDEBAR))
            .child(div().flex_none().h(px(TAB_BAR_H)).pt(px(5.)).bg(hex(theme::CHROME)).child(Stack::new("side-stack", usize::from(on)).wide().tab(0, files).tab(1, changes)))
            .child(div().flex_1().min_h_0().child(motion::fade(div().size_full().child(panel), ("side-pane", u64::from(on)))))
    }

    fn terminal_box(&self, cx: &App) -> impl IntoElement {
        v_flex()
            .size_full()
            .bg(hex(theme::INK))
            .child(
                h_flex()
                    .h(px(34.))
                    .flex_none()
                    .px(px(12.))
                    .gap_2()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hex(theme::PAGE))
                    .child("TERMINAL")
                    .child(div().px_2().py(px(2.)).round_sm().bg(hex(crate::servers::color(&self.server, cx))).text_color(hex(0xffffff)).child(self.place())),
            )
            .child(div().flex_1().min_h_0().child(self.terminal.clone()))
    }

    /// The bottom bar for a day of work: where you are (host, branch, changes),
    /// the conversation (model, mode, context), what's left of your plan
    /// (usage windows) and Claude on this host (version, plan).
    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.active.and_then(|i| self.tabs.get(i)).filter(|t| !self.claude_active && t.is_file());
        let sum = self.agent.read(cx).host_summary();
        let pos = tab.map(|t| {
            let p = t.editor.read(cx).cursor_position();
            format!("Ln {}, Col {}", p.line + 1, p.character + 1)
        });
        let host = self.place();
        h_flex()
            .h(px(26.))
            .px(px(6.))
            .gap_0p5()
            .bg(hex(theme::INK))
            .text_xs()
            .text_color(hex(theme::CARD))
            .child(
                sb_item("sb-conn")
                    .px_2()
                    .bg(hex(crate::servers::color(&self.server, cx)))
                    .text_color(hex(0xffffff))
                    .tooltip(tip(if self.lost { "Connection lost" } else { "Connected" }))
                    .child(div().size(px(7.)).rounded_full().bg(if self.lost { hex(0xc22a1f) } else { hex(0xffffff) }))
                    .child(if self.lost { format!("{host} (disconnected)") } else { host }),
            )
            .children(self.sb_git(cx))
            .when(!self.message.is_empty(), |d| d.child(div().px_1p5().text_color(hex(0xfbd5d1)).truncate().child(self.message.clone())))
            .child(div().flex_1())
            .children(pos.map(|p| sb_item("sb-pos").child(p)))
            .when_some(tab, |d, t| d.child(sb_item("sb-lang").child(pretty_language(t.language))))
            .children(self.sb_agents(cx))
            .when_some(sum.conversation.clone(), |d, c| d.child(sb_item("sb-conv").tooltip(tip("Model and permission mode of this conversation (change them under the message box)")).child(c)))
            .when_some(sum.context.clone(), |d, c| {
                let t = format!("Context: {} of {} tokens. Claude Code compacts the conversation when it fills up; /compact does it now, /clear starts fresh.", crate::inspect::thousands(c.used), crate::inspect::thousands(c.max));
                d.child(sb_item("sb-ctx").tooltip(tip(t)).child(div().opacity(0.6).child("Context")).child(usage_bar(c.pct)).child(format!("{}%", c.pct)))
            })
            .children(self.sb_usage(&sum, cx))
            .child(self.sb_claude(&sum, cx))
    }

    /// Branch and changed files; clicking shows the Changes sidebar.
    fn sb_git(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let b = self.git.read(cx).branch()?;
        let n = self.changes;
        let t = format!("Branch {b}{}", if n > 0 { format!(" · {n} changed file{}", if n == 1 { "" } else { "s" }) } else { " · no changes".into() });
        Some(
            sb_button("sb-git")
                .tooltip(tip(t))
                .child(crate::icons::extra(gpui_kit::assets::IconName::GitBranch).size(px(12.)))
                .child(b)
                .when(n > 0, |d| d.child(div().opacity(0.6).child(format!("· {n} changed"))))
                .on_click(cx.listener(|this, _, _, cx| this.show_side(true, cx))),
        )
    }

    /// Other conversations working or waiting for you; clicking shows Claude.
    fn sb_agents(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (working, waiting) = self.agent.read(cx).counts();
        if working + waiting == 0 {
            return None;
        }
        let text = [(waiting > 0).then(|| format!("{waiting} waiting for you")), (working > 0).then(|| format!("{working} working"))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        Some(
            sb_button("sb-agents")
                .when(waiting > 0, |d| d.text_color(hex(0xf2c94c)))
                .child(crate::agent::dot(if waiting > 0 { State::Waiting } else { State::Busy }))
                .child(text)
                .on_click(cx.listener(|this, _, window, cx| this.show_claude(window, cx))),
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
                .on_click(cx.listener(|this, _, _, cx| {
                    this.usage_open = !this.usage_open;
                    if this.usage_open {
                        this.agent.update(cx, |a, cx| a.refresh_usage(cx));
                    }
                    cx.notify();
                })),
        )
    }

    /// Claude Code on this host: version and plan, or what's missing.
    fn sb_claude(&self, sum: &HostSummary, cx: &mut Context<Self>) -> impl IntoElement {
        let (text, t, color) = match &sum.claude {
            None => ("Claude …".to_string(), "Checking Claude Code on this host".to_string(), hex(theme::CARD)),
            Some(ClaudeLine::NotInstalled) => ("Install Claude Code".into(), "Claude Code isn't installed on this host: open the Claude tab to install it".into(), hex(0xf2c94c)),
            Some(ClaudeLine::LoggedOut) => ("Claude: log in".into(), "Claude Code isn't logged in on this host".into(), hex(0xf2c94c)),
            Some(ClaudeLine::Ready(v, plan, true)) => (format!("Claude {v} · {plan}"), format!("Claude Code {v} on this host, using your {plan} subscription.\nClick to see your plan on claude.ai"), hex(theme::CARD)),
            Some(ClaudeLine::Ready(v, plan, false)) => (format!("Claude {v} · {plan}"), "Claude Code here bills per token, not your subscription.\nClick to see billing in the Claude Console".into(), hex(0xff8a7a)),
        };
        sb_button("sb-claude").tooltip(tip(t)).text_color(color).child(text).on_click(cx.listener(|this, _, window, cx| {
            // your plan on Anthropic's site when Claude is set up here; the setup card when it isn't
            let agent = this.agent.read(cx);
            match agent.claude_ready() {
                Some(true) => cx.open_url(if agent.on_subscription() { "https://claude.ai/settings/billing" } else { "https://console.anthropic.com/settings/billing" }),
                _ => this.show_claude(window, cx),
            }
        }))
    }

    /// The plan-usage popover: every window, when it resets, Refresh, claude.ai.
    fn usage_popover(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sum = self.agent.read(cx).host_summary();
        let foot = if !sum.usage_error.is_empty() {
            div().text_color(hex(0xc22a1f)).child(sum.usage_error.clone())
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
            .bottom(px(32.))
            .right(px(8.))
            .w(px(300.))
            .p_3()
            .gap_2()
            .text_color(hex(theme::INK))
            .text_sm()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.usage_open = false;
                cx.notify();
            }))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Plan usage"))
            .children(sum.windows.iter().map(|w| {
                v_flex()
                    .gap_0p5()
                    .child(h_flex().justify_between().child(w.label.clone()).child(div().text_color(hex(theme::CHROME)).child(format!("{}%", w.pct))))
                    .child(usage_bar_wide(&w.label, w.pct))
                    .when(!w.resets.is_empty(), |d| d.child(div().text_xs().text_color(hex(theme::CHROME)).child(format!("resets {}", w.resets))))
            }))
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .child(foot)
                    .child(div().flex_1())
                    .child(Button::new("usage-site").small().ghost().label("claude.ai ↗").on_click(|_, _, cx| cx.open_url("https://claude.ai/settings/usage")))
                    .child(Button::new("usage-refresh").small().ghost().label("Refresh").on_click(cx.listener(|this, _, _, cx| this.agent.update(cx, |a, cx| a.refresh_usage(cx))))),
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
    sb_item(id).cursor_pointer().child(motion::glow(theme::alpha(0xffffff, 0.1), px(4.)))
}

/// A tooltip builder for the status bar.
fn tip(t: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let t: SharedString = t.into();
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(t.clone()).build(window, cx)
}

fn level_color(pct: u32) -> Hsla {
    if pct >= 95 {
        hex(0xe0533f)
    } else if pct >= 80 {
        hex(0xf2c94c)
    } else {
        hex(theme::TEAL)
    }
}

/// A small meter for the status bar.
fn usage_bar(pct: u32) -> Div {
    theme::meter("meter", theme::alpha(0xffffff, 0.2), pct.max(2) as f32 / 100., level_color(pct)).w(px(40.)).h(px(5.))
}

fn usage_bar_wide(label: &str, pct: u32) -> Div {
    theme::meter(ElementId::Name(format!("meter-{label}").into()), theme::alpha(0x000000, 0.12), pct.max(2) as f32 / 100., level_color(pct)).w_full().h(px(6.))
}

/// "Current week (all models)" -> "Week", as the status bar has little room.
fn short_window(label: &str) -> String {
    match label {
        "Current session" => "Session".into(),
        "Current week (all models)" => "Week".into(),
        l => match l.strip_prefix("Current week (").and_then(|r| r.strip_suffix(')')) {
            Some(m) => format!("Week · {m}"),
            None => l.to_string(),
        },
    }
}


const TAB_BAR_H: f32 = 36.;
/// From a tab's side to its text: the curved foot, what a neighbour may cover, and some air.
const TAB_PAD: f32 = OVERLAP - FLARE + 10.;

/// The main tabs' colours, over a `pane` of this one.
fn tab_colors(pane: u32) -> TabColors {
    TabColors { pane: hex(pane), near: hex(0xc3cbcf), far: hex(0x98a4a9) }
}

/// The tab's name: the file's, or "Untitled-1" for a new document.
fn tab_name(t: &OpenFile) -> String {
    t.untitled.clone().unwrap_or_else(|| t.path.rsplit('/').next().unwrap_or(&t.path).to_string())
}

/// An icon button for the dark top bar: light icon, faint hover, a tooltip.
pub(crate) fn bar_button(id: &'static str, icon: IconName, tip: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .round()
        .cursor_pointer()
        .text_color(hex(theme::CARD))
        .child(motion::glow(theme::alpha(0xffffff, 0.12), theme::RADIUS))
        .child(gpui_kit::component::Icon::new(icon).size(px(15.)))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx))
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // the server's colour under the top bar and over the footer
        let color = hex(crate::servers::color(&self.server, cx));
        let rule = |h: f32| div().flex_none().w_full().h(px(h)).bg(color);
        v_flex()
            .id("workspace")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::close_tab_action))
            .on_action(cx.listener(Self::ask_claude))
            .on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| this.cycle(-1, window, cx)))
            .size_full()
            .bg(hex(theme::PAGE))
            .child(self.top_bar(cx))
            .child(rule(4.))
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("workspace-split")
                        .child(resizable_panel().size(px(250.)).size_range(px(160.)..px(600.)).child(self.sidebar(cx)))
                        .child(resizable_panel().child(
                            v_resizable("center-split")
                                // the terminal never takes the room Claude's messages and message box need
                                .child(resizable_panel().size_range(px(300.)..Pixels::MAX).child(v_flex().size_full().child(self.tab_bar(cx)).child(div().flex_1().min_h_0().child(self.editor_area(cx)))))
                                .child(resizable_panel().size(px(240.)).size_range(px(60.)..Pixels::MAX).visible(self.terminal_open).child(self.terminal_box(cx))),
                        )),
                ),
            )
            // keeps the footer apart from the terminal, which is as dark
            .child(rule(2.))
            .child(self.status_bar(cx))
            .when(self.usage_open, |d| d.child(motion::rise(self.usage_popover(cx), "usage-in")))
            .when(self.lost, |d| {
                let lost = div()
                        .absolute()
                        .inset_0()
                        .bg(theme::alpha(theme::INK, 0.6))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .text_color(hex(theme::CARD))
                        .child("Connection lost.")
                        .child(div().text_sm().child("Claude keeps working on the host. Reconnect to pick up where it is."))
                        .child(Button::new("reconnect").primary().label("Back to hosts").on_click(cx.listener(|this, _, window, cx| this.disconnect(window, cx))));
                d.child(motion::fade(lost, "lost-in"))
            })
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.session.close();
    }
}

mod naming;

#[cfg(test)]
mod ui_tests;
