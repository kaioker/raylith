//! A connected window: top bar, file tree, editor tabs, status bar. Files are
//! read and written through raylithd (fs.read / fs.write), so the same window
//! works on this computer and on any SSH host.

use crate::agent::{AgentEvent, AgentPane, EditorContext, State};
use crate::review::{ReviewEvent, ReviewView};
use crate::connect::Connected;
use crate::files::{FileTree, TreeEvent};
use crate::rpc::Rpc;
use crate::theme::{self, hex};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, InputEvent, TabSize};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::{ActiveTheme as _, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use raylith_connect::{Session, Target};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

actions!(raylith_workspace, [Save, CloseTab, NextTab, PrevTab]);

const CONTEXT: &str = "RaylithWorkspace";

pub fn init(cx: &mut App) {
    use crate::key;
    cx.bind_keys([
        KeyBinding::new(key("cmd-s", "ctrl-s"), Save, Some(CONTEXT)),
        KeyBinding::new(key("cmd-w", "ctrl-w"), CloseTab, Some(CONTEXT)),
        KeyBinding::new("ctrl-tab", NextTab, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-tab", PrevTab, Some(CONTEXT)),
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
    language: &'static str,
    /// a review of an edit Claude asks to make: (the view, its conversation)
    review: Option<(Entity<ReviewView>, String)>,
    _sub: Subscription,
}

type OnDisconnect = Box<dyn Fn(&mut Window, &mut App)>;

pub struct Workspace {
    rpc: Rpc,
    target: Target,
    session: Arc<Session>,
    server: String,
    info: Info,
    tree: Entity<FileTree>,
    agent: Entity<AgentPane>,
    /// AI first: the Claude tab is pinned first and shown unless a file is
    claude_active: bool,
    tabs: Vec<OpenFile>,
    active: Option<usize>,
    message: SharedString,
    focus: FocusHandle,
    on_disconnect: Option<OnDisconnect>,
    lost: bool,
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
        let Connected { rpc, target, session, server } = conn;
        let tree = cx.new(|cx| FileTree::new(rpc.clone(), cx));
        let host = if server.is_empty() { "this computer".to_string() } else { server.clone() };
        let agent = cx.new(|cx| AgentPane::new(rpc.clone(), target.root.clone(), host, window, cx));
        // what you're looking at in the editor goes along with your messages
        let weak = cx.weak_entity();
        agent.update(cx, |a, _| a.set_context_source(move |cx| weak.upgrade()?.read(cx).editor_context(cx)));
        let subs = vec![
            cx.subscribe_in(&tree, window, |this, _, ev: &TreeEvent, window, cx| match ev {
                TreeEvent::Open(path) => this.open(path.clone(), window, cx),
            }),
            cx.subscribe_in(&agent, window, |this, _, ev: &AgentEvent, window, cx| match ev {
                AgentEvent::OpenFile(path) => this.open(path.clone(), window, cx),
                AgentEvent::TurnEnd | AgentEvent::State => cx.notify(),
                AgentEvent::Review { sid, id, path, original, proposed } => {
                    this.open_review(sid.clone(), id.clone(), path.clone(), original.clone(), proposed.clone(), window, cx)
                }
                AgentEvent::ReviewClosed(id) => {
                    if let Some(i) = this.tabs.iter().position(|t| t.review.as_ref().is_some_and(|(r, _)| r.read(cx).id == *id)) {
                        this.remove_tab(i, window, cx);
                    }
                }
            }),
        ];
        agent.read(cx).composer_focus(cx).focus(window, cx);
        let mut tasks = Vec::new();
        // the window is named after the server: the ssh host as picked, or this machine's name
        let r = rpc.clone();
        tasks.push(cx.spawn_in(window, async move |this, cx| {
            let info = r.get::<Info>("info", json!({})).await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                let name = if this.server.is_empty() { info.hostname.trim_end_matches(".local").to_string() } else { this.server.clone() };
                window.set_window_title(&name);
                this.info = info;
                cx.notify();
            });
        }));
        let closed = rpc.subscribe("_closed");
        tasks.push(cx.spawn(async move |this, cx| {
            if closed.recv().await.is_ok() {
                let _ = this.update(cx, |this, cx| {
                    this.lost = true;
                    cx.notify();
                });
            }
        }));
        let focus = cx.focus_handle();
        Self {
            rpc,
            target,
            session,
            server,
            info: Info::default(),
            tree,
            agent,
            claude_active: true,
            tabs: Vec::new(),
            active: None,
            message: "".into(),
            focus,
            on_disconnect: Some(on_disconnect),
            lost: false,
            _subs: subs,
            _tasks: tasks,
        }
    }

    fn open(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.path == path && t.review.is_none()) {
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
                Ok(v) => {
                    let content = v["content"].as_str().unwrap_or_default().to_string();
                    this.add_tab(path, content, window, cx);
                }
                Err(e) => {
                    this.message = format!("Could not open {path}: {e}").into();
                    cx.notify();
                }
            });
        });
        self._tasks.push(task);
    }

    fn add_tab(&mut self, path: String, content: String, window: &mut Window, cx: &mut Context<Self>) {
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
        let p = path.clone();
        let sub = cx.subscribe(&editor, move |this, editor, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let now = editor.read(cx).value().to_string();
                if let Some(t) = this.tabs.iter_mut().find(|t| t.path == p && t.review.is_none()) {
                    t.dirty = now != t.saved;
                }
                cx.notify();
            }
        });
        self.tabs.push(OpenFile { path, editor, saved: content, dirty: false, language, review: None, _sub: sub });
        self.activate(self.tabs.len() - 1, window, cx);
    }

    /// An edit Claude asks to make, in a tab of its own beside the file's.
    fn open_review(&mut self, sid: String, id: String, path: String, original: String, proposed: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.review.as_ref().is_some_and(|(r, _)| r.read(cx).id == id)) {
            self.activate(i, window, cx);
            return;
        }
        let language = language_for(&path);
        let view = cx.new(|cx| ReviewView::new(id.clone(), path.clone(), original, proposed.clone(), language, window, cx));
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
        self.tabs.push(OpenFile { path, editor, saved: proposed, dirty: false, language, review: Some((view, sid)), _sub: sub });
        self.activate(self.tabs.len() - 1, window, cx);
    }

    /// The file you last looked at (the Claude tab keeps it), with your selection.
    fn editor_context(&self, cx: &App) -> Option<EditorContext> {
        let tab = self.tabs.get(self.active?)?;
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
        self.save_tab(i, window, cx).detach();
    }

    fn save_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        let tab = &self.tabs[i];
        let (path, content) = (tab.path.clone(), tab.editor.read(cx).value().to_string());
        let rpc = self.rpc.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = rpc.call("fs.write", json!({ "path": path, "content": content })).await;
            this.update(cx, |this, cx| {
                let ok = res.is_ok();
                match res {
                    Ok(_) => {
                        if let Some(t) = this.tabs.iter_mut().find(|t| t.path == path) {
                            t.saved = content;
                            t.dirty = false;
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
        let name = self.tabs[i].path.rsplit('/').next().unwrap_or_default().to_string();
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
                        let i = this.tabs.iter().position(|t| t.path == path)?;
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
                    if let Some(i) = this.tabs.iter().position(|t| t.path == path) {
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
        self.session.close();
        if let Some(go) = self.on_disconnect.take() {
            go(window, cx);
        }
    }

    // ---- rendering ---------------------------------------------------------

    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let place = if self.server.is_empty() { self.info.hostname.clone() } else { self.server.clone() };
        theme::top_bar().child(
            h_flex()
                .w_full()
                .gap(px(14.))
                .pr(px(14.))
                .text_color(hex(theme::CARD))
                .child(h_flex().gap(px(10.)).child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("Raylith Editor")).child(div().text_xs().opacity(0.55).child(crate::VERSION)))
                .child(div().text_sm().px(px(10.)).py(px(4.)).bg(hex(theme::CHROME)).text_color(hex(theme::PAGE)).truncate().child(format!("{place} · {}", self.target.root)))
                .child(div().flex_1())
                .child(bar_button("disconnect", IconName::Undo2, "Disconnect: back to the hosts and folders").on_click(cx.listener(|this, _, window, cx| this.disconnect(window, cx))))
                .child(
                    bar_button("new-window", IconName::Plus, if cfg!(target_os = "macos") { "New window (⌘⇧N)" } else { "New window (Ctrl+Shift+N)" })
                        .on_click(|_, _, cx| crate::open_raylith_window(cx)),
                )
                .child(h_flex().gap(px(6.)).text_xs().text_color(hex(theme::PAGE)).child(div().size(px(8.)).rounded_full().bg(hex(theme::TEAL))).child(self.info.os.clone())),
        )
    }

    fn tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = h_flex().id("tabs").h(px(35.)).w_full().flex_none().bg(hex(theme::PAGE)).overflow_x_scroll();
        let state = self.agent.read(cx).state();
        bar = bar.child(
            h_flex()
                .id("tab-claude")
                .h_full()
                .gap_2()
                .px_3()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .border_r_1()
                .border_color(hex(theme::PAGE))
                .bg(if self.claude_active { hex(theme::CARD) } else { hex(0xd5dade) })
                .when(self.claude_active, |d| d.border_t_2().border_color(hex(theme::TEAL)))
                .child(gpui_kit::component::Icon::new(IconName::Bot).size(px(14.)).text_color(hex(theme::TEAL_STRONG)))
                .child("Claude")
                .when(state != State::Idle, |d| d.child(crate::agent::dot(state)))
                .on_click(cx.listener(|this, _, window, cx| this.show_claude(window, cx))),
        );
        for (i, t) in self.tabs.iter().enumerate() {
            let active = !self.claude_active && self.active == Some(i);
            let name = t.path.rsplit('/').next().unwrap_or(&t.path).to_string();
            let name = if t.review.is_some() { format!("Review: {name}") } else { name };
            bar = bar.child(
                h_flex()
                    .id(("tab", i))
                    .h_full()
                    .gap_2()
                    .pl_3()
                    .pr_1()
                    .text_sm()
                    .cursor_pointer()
                    .border_r_1()
                    .border_color(hex(theme::PAGE))
                    .bg(if active { hex(theme::editor::BG) } else { hex(0xd5dade) })
                    .when(active, |d| d.border_t_2().border_color(hex(theme::TEAL)))
                    .when(t.review.is_some(), |d| d.text_color(hex(0x8a5500)))
                    .when(t.dirty, |d| d.italic())
                    .child(name)
                    .child(
                        div()
                            .id(("close", i))
                            .w(px(18.))
                            .h(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(hex(theme::CHROME))
                            .hover(|s| s.bg(theme::alpha(0x000000, 0.08)))
                            .child(if t.dirty { "●" } else { "×" })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(i, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.activate(i, window, cx)))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_tab(i, window, cx))),
            );
        }
        bar
    }

    fn editor_area(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.claude_active {
            return self.agent.clone().into_any_element();
        }
        match self.active.and_then(|i| self.tabs.get(i)) {
            Some(OpenFile { review: Some((view, _)), .. }) => view.clone().into_any_element(),
            Some(t) => Editor::new(&t.editor)
                .bordered(false)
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
                .child("Double-click a file to open it.")
                .child(div().text_xs().child(if cfg!(target_os = "macos") { "⌘S saves · ⌘W closes the tab" } else { "Ctrl+S saves · Ctrl+W closes the tab" }))
                .into_any_element(),
        }
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.active.and_then(|i| self.tabs.get(i)).filter(|_| !self.claude_active);
        let (working, waiting) = self.agent.read(cx).counts();
        let claude = match (working, waiting) {
            (_, w) if w > 0 => Some(format!("Claude: {w} waiting for you")),
            (n, _) if n > 0 => Some(format!("Claude: {n} working")),
            _ => None,
        };
        let pos = tab.map(|t| {
            let p = t.editor.read(cx).cursor_position();
            format!("Ln {}, Col {}", p.line + 1, p.character + 1)
        });
        h_flex()
            .h(px(24.))
            .px_2()
            .gap_4()
            .bg(hex(theme::INK))
            .text_xs()
            .text_color(hex(theme::CARD))
            .child(h_flex().gap_1().child(div().size(px(7.)).rounded_full().bg(if self.lost { hex(0xc22a1f) } else { hex(theme::TEAL) })).child(if self.server.is_empty() { self.info.hostname.clone() } else { self.server.clone() }))
            .children(claude.map(|c| div().id("status-claude").cursor_pointer().child(c).on_click(cx.listener(|this, _, window, cx| this.show_claude(window, cx)))))
            .when(!self.message.is_empty(), |d| d.child(div().text_color(hex(0xfbd5d1)).truncate().child(self.message.clone())))
            .child(div().flex_1())
            .children(pos)
            .when_some(tab, |d, t| d.child("Spaces: 4").child("UTF-8").child(pretty_language(t.language)))
            .child(div().opacity(0.6).child(self.info.os.clone()))
    }
}

/// An icon button for the dark top bar: light icon, faint hover, a tooltip.
fn bar_button(id: &'static str, icon: IconName, tip: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .cursor_pointer()
        .text_color(hex(theme::CARD))
        .hover(|s| s.bg(theme::alpha(0xffffff, 0.12)))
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
        v_flex()
            .id("workspace")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::close_tab_action))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| this.cycle(-1, window, cx)))
            .size_full()
            .bg(hex(theme::PAGE))
            .child(self.top_bar(cx))
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("workspace-split")
                        .child(resizable_panel().size(px(250.)).size_range(px(160.)..px(600.)).child(self.tree.clone()))
                        .child(resizable_panel().child(v_flex().size_full().child(self.tab_bar(cx)).child(div().flex_1().min_h_0().child(self.editor_area(cx))))),
                ),
            )
            .child(self.status_bar(cx))
            .when(self.lost, |d| {
                d.child(
                    div()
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
                        .child(Button::new("reconnect").primary().label("Back to hosts").on_click(cx.listener(|this, _, window, cx| this.disconnect(window, cx)))),
                )
            })
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.session.close();
    }
}
