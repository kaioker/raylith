//! The file tree: folders load as they open (fs.list), refresh on fs.changed,
//! and draw as one virtual list, so huge folders stay fast. Icons, no carets.
//!
//! A click selects (Shift extends the range, Cmd/Ctrl toggles one) and opens or
//! closes a folder; Enter or a double-click opens files; F2 or the right-click menu renames.
//! Right-click opens the file menu, Inspect first.

use crate::icons;
use crate::motion;
use crate::upload;
use crate::rpc::Rpc;
use crate::theme::{self, Corners as _, hex};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

actions!(raylith_tree, [OpenSelected, RenameSelected, DeleteSelected, ClearSelection, SelectAllRows, SelectPrev, SelectNext, ExtendPrev, ExtendNext]);

const CONTEXT: &str = "RaylithTree";

pub fn init(cx: &mut App) {
    use crate::key;
    let ctx = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("enter", OpenSelected, ctx),
        KeyBinding::new("f2", RenameSelected, ctx),
        KeyBinding::new("delete", DeleteSelected, ctx),
        KeyBinding::new(key("cmd-backspace", "ctrl-backspace"), DeleteSelected, ctx),
        KeyBinding::new("escape", ClearSelection, ctx),
        KeyBinding::new(key("cmd-a", "ctrl-a"), SelectAllRows, ctx),
        KeyBinding::new("up", SelectPrev, ctx),
        KeyBinding::new("down", SelectNext, ctx),
        KeyBinding::new("shift-up", ExtendPrev, ctx),
        KeyBinding::new("shift-down", ExtendNext, ctx),
    ]);
}

#[derive(Deserialize, Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    /// where a symlink leads, as it's written; and whether there's nothing there
    #[serde(default)]
    pub link: String,
    #[serde(default)]
    pub broken: bool,
}

pub enum TreeEvent {
    /// open a file in the editor
    Open(String),
    Inspect(String),
    /// a file or folder was renamed (`to`) or moved to the trash (None)
    Moved { from: String, to: Option<String> },
    Error(String),
    /// the selection changed
    Selection,
}

enum EditKind {
    Rename(String),
    New { dir: String, folder: bool },
}

/// The inline name box (rename, or a new file or folder's row).
struct Editing {
    kind: EditKind,
    input: Entity<InputState>,
    initial: String,
    _sub: Subscription,
}

/// What showing a file in the system's file manager is called there.
/// What the menu bar asks of the explorer.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Do {
    NewFile,
    NewFolder,
    Open,
    Inspect,
    Rename,
    Duplicate,
    Trash,
    CopyPaths,
    CopyRelativePaths,
    Reveal,
}

pub const REVEAL: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else if cfg!(windows) {
    "Show in File Explorer"
} else {
    "Show in Files"
};

pub struct FileTree {
    rpc: Rpc,
    root: String, // the project folder on the host, for Copy Path
    /// the host is this computer: the menu can show a file in the Finder
    pub local: bool,
    children: HashMap<String, Vec<Entry>>, // by folder path ("" = the project root)
    expanded: HashSet<String>,
    loading: HashSet<String>,
    selected: HashSet<String>,
    anchor: Option<String>, // where a Shift-click range starts
    editing: Option<Editing>,
    /// after a create, rename or reveal: select this path once its folder lists it
    pending_select: Option<String>,
    /// the folder whose contents came into view last, and when: they fade in
    opened: Option<(String, Instant)>,
    /// files dropped from your computer going up: (what, how far 0..1), or done ("Uploaded 3 files")
    upload: Option<(String, f32)>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    _tasks: Vec<Task<()>>,
}

impl EventEmitter<TreeEvent> for FileTree {}

enum RowKind {
    Entry(Entry),
    /// where a new file or folder's name is typed
    Ghost { folder: bool },
}

struct Row {
    kind: RowKind,
    depth: usize,
}

pub fn parent_of(path: &str) -> String {
    path.rfind('/').map(|i| path[..i].to_string()).unwrap_or_default()
}

pub fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") }
}

/// A name the box may give: no slashes, not . or ..
fn valid_name(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty() && !t.contains('/') && t != "." && t != "..").then(|| t.to_string())
}

impl FileTree {
    pub fn new(rpc: Rpc, root: String, cx: &mut Context<Self>) -> Self {
        let changes = rpc.subscribe("fs.changed");
        let watch = cx.spawn(async move |this, cx| {
            while let Ok(data) = changes.recv().await {
                let paths: Vec<String> = serde_json::from_value(data["paths"].clone()).unwrap_or_default();
                let _ = this.update(cx, |this, cx| this.refresh(&paths, cx));
            }
        });
        let mut this = Self {
            rpc,
            root,
            local: false,
            children: HashMap::new(),
            expanded: HashSet::from([String::new()]),
            loading: HashSet::new(),
            selected: HashSet::new(),
            anchor: None,
            editing: None,
            pending_select: None,
            opened: None,
            upload: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            _tasks: vec![watch],
        };
        this.load(String::new(), cx);
        this
    }

    /// Re-lists every loaded folder that holds a changed path (or is one).
    pub fn refresh(&mut self, paths: &[String], cx: &mut Context<Self>) {
        let mut dirs: HashSet<String> = paths.iter().map(|p| parent_of(p)).collect();
        for p in paths {
            if self.children.contains_key(p) {
                dirs.insert(p.clone());
            }
        }
        let dirs: Vec<String> = dirs.into_iter().filter(|d| self.children.contains_key(d)).collect();
        for d in dirs {
            self.load(d, cx);
        }
    }

    fn load(&mut self, dir: String, cx: &mut Context<Self>) {
        if !self.loading.insert(dir.clone()) {
            return;
        }
        let rpc = self.rpc.clone();
        let task = cx.spawn(async move |this, cx| {
            let res = rpc.get::<Vec<Entry>>("fs.list", json!({ "path": dir })).await;
            let _ = this.update(cx, |this, cx| {
                this.loading.remove(&dir);
                match res {
                    Ok(mut list) => {
                        list.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
                        if this.children.insert(dir.clone(), list).is_none() {
                            this.opened = Some((dir, Instant::now()));
                        }
                    }
                    // a folder that went away: forget it and what was open under it
                    Err(_) if !dir.is_empty() => {
                        this.children.remove(&dir);
                        this.expanded.remove(&dir);
                    }
                    Err(e) => cx.emit(TreeEvent::Error(e)),
                }
                this.prune_selection(cx);
                if let Some(p) = this.pending_select.clone()
                    && this.order().iter().any(|(q, _)| *q == p) {
                        this.pending_select = None;
                        this.select_only(&p, cx);
                        this.scroll_to(&p);
                    }
                cx.notify();
            });
        });
        self._tasks.push(task);
        self._tasks.retain(|t| !t.is_ready());
    }

    fn rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        fn walk(t: &FileTree, dir: &str, depth: usize, out: &mut Vec<Row>) {
            if let Some(Editing { kind: EditKind::New { dir: d, folder }, .. }) = &t.editing
                && d == dir {
                    out.push(Row { kind: RowKind::Ghost { folder: *folder }, depth });
                }
            for e in t.children.get(dir).into_iter().flatten() {
                out.push(Row { kind: RowKind::Entry(e.clone()), depth });
                if e.dir && t.expanded.contains(&e.path) {
                    walk(t, &e.path, depth + 1, out);
                }
            }
        }
        walk(self, "", 0, &mut out);
        out
    }

    /// The visible entries (path, is a folder), in tree order.
    pub(crate) fn order(&self) -> Vec<(String, bool)> {
        self.rows()
            .into_iter()
            .filter_map(|r| match r.kind {
                RowKind::Entry(e) => Some((e.path, e.dir)),
                RowKind::Ghost { .. } => None,
            })
            .collect()
    }

    fn scroll_to(&self, path: &str) {
        if let Some(i) = self.rows().iter().position(|r| matches!(&r.kind, RowKind::Entry(e) if e.path == path)) {
            self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
    }

    // ---- selection ----------------------------------------------------------

    /// Selected paths in tree order; folders end with / (for @mentions).
    pub fn selection(&self) -> Vec<String> {
        self.order().into_iter().filter(|(p, _)| self.selected.contains(p)).map(|(p, d)| if d { format!("{p}/") } else { p }).collect()
    }

    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    fn selected_paths(&self) -> Vec<String> {
        self.order().into_iter().filter(|(p, _)| self.selected.contains(p)).map(|(p, _)| p).collect()
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected = self.order().into_iter().map(|(p, _)| p).collect();
        cx.emit(TreeEvent::Selection);
        cx.notify();
    }

    fn select_only(&mut self, path: &str, cx: &mut Context<Self>) {
        self.selected = HashSet::from([path.to_string()]);
        self.anchor = Some(path.to_string());
        cx.emit(TreeEvent::Selection);
        cx.notify();
    }

    /// Drops selected paths that are no longer shown.
    fn prune_selection(&mut self, cx: &mut Context<Self>) {
        if self.pending_select.is_some() {
            return; // a reveal is still opening folders
        }
        let shown: HashSet<String> = self.order().into_iter().map(|(p, _)| p).collect();
        let before = self.selected.len();
        self.selected.retain(|p| shown.contains(p));
        if self.selected.len() != before {
            cx.emit(TreeEvent::Selection);
        }
    }

    /// Updates the selection for a click; true for a plain one.
    fn click_select(&mut self, path: &str, mods: Modifiers, cx: &mut Context<Self>) -> bool {
        let toggle = mods.secondary(cx);
        if mods.shift && self.anchor.is_some() {
            let order: Vec<String> = self.order().into_iter().map(|(p, _)| p).collect();
            let b = order.iter().position(|p| p == path).unwrap_or(0);
            let a = self.anchor.as_ref().and_then(|a| order.iter().position(|p| p == a)).unwrap_or(b);
            let (a, b) = if a > b { (b, a) } else { (a, b) };
            if !toggle {
                self.selected.clear();
            }
            self.selected.extend(order[a..=b].iter().cloned());
        } else if toggle {
            if !self.selected.remove(path) {
                self.selected.insert(path.to_string());
            }
            self.anchor = Some(path.to_string());
        } else {
            self.selected = HashSet::from([path.to_string()]);
            self.anchor = Some(path.to_string());
        }
        cx.emit(TreeEvent::Selection);
        cx.notify();
        !(mods.shift || toggle)
    }

    /// A click selects (and so attaches to Claude's next message, see
    /// TreeEvent::Selection); a folder opens or closes; a double-click opens a
    /// file in the editor. A click on a selected file lets it go. Renaming is in the
    /// right-click menu and on F2.
    fn click(&mut self, entry: &Entry, ev: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        // (a double-click's second click has it selected again)
        let plain = !ev.modifiers().shift && !ev.modifiers().secondary(cx);
        if plain && !entry.dir && ev.click_count() == 1 && self.selected.remove(&entry.path) {
            self.anchor = Some(entry.path.clone());
            cx.emit(TreeEvent::Selection);
            cx.notify();
            return;
        }
        if !self.click_select(&entry.path, ev.modifiers(), cx) {
            return;
        }
        match (entry.dir, ev.click_count()) {
            // a double-click's second click leaves the folder as its first one left it
            (true, 1) => self.toggle(&entry.path, cx),
            (false, 2) => cx.emit(TreeEvent::Open(entry.path.clone())),
            _ => {}
        }
    }

    fn toggle(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.expanded.remove(path) {
            let inner = format!("{path}/");
            self.expanded.retain(|p| !p.starts_with(&inner));
        } else {
            self.expand(path, cx);
        }
        cx.notify();
    }

    /// The folders open now, the top one left out.
    pub(crate) fn open_folders(&self) -> Vec<String> {
        self.expanded.iter().filter(|p| !p.is_empty()).cloned().collect()
    }

    /// Opens `path` and every folder above it.
    pub(crate) fn expand(&mut self, path: &str, cx: &mut Context<Self>) {
        let mut at = String::new();
        for part in path.split('/') {
            at = join(&at, part);
            let opened_now = self.expanded.insert(at.clone());
            if !self.children.contains_key(&at) {
                self.load(at.clone(), cx); // and fades in when it's there
            } else if opened_now {
                self.opened = Some((at.clone(), Instant::now()));
            }
        }
    }

    /// Selects the file open in the editor, opening the folders above it.
    pub fn reveal(&mut self, path: &str, cx: &mut Context<Self>) {
        let dir = parent_of(path);
        if !dir.is_empty() {
            self.expand(&dir, cx);
        }
        if self.order().iter().any(|(p, _)| p == path) {
            self.select_only(path, cx);
            self.scroll_to(path);
        } else {
            self.selected = HashSet::from([path.to_string()]);
            self.pending_select = Some(path.to_string());
        }
        cx.notify();
    }

    fn step(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let order: Vec<String> = self.order().into_iter().map(|(p, _)| p).collect();
        if order.is_empty() {
            return;
        }
        let cur = self.anchor.as_ref().and_then(|a| order.iter().position(|p| p == a));
        let next = match cur {
            None => 0,
            Some(i) if down => (i + 1).min(order.len() - 1),
            Some(i) => i.saturating_sub(1),
        };
        let p = order[next].clone();
        if extend {
            self.selected.insert(p.clone());
        } else {
            self.selected = HashSet::from([p.clone()]);
        }
        self.anchor = Some(p.clone());
        self.scroll_to(&p);
        cx.emit(TreeEvent::Selection);
        cx.notify();
    }

    // ---- keyboard -----------------------------------------------------------

    fn open_selected(&mut self, _: &OpenSelected, _: &mut Window, cx: &mut Context<Self>) {
        for (p, dir) in self.order() {
            if !dir && self.selected.contains(&p) {
                cx.emit(TreeEvent::Open(p));
            }
        }
    }

    fn rename_selected(&mut self, _: &RenameSelected, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.len() == 1 {
            let p = self.selected.iter().next().cloned().unwrap_or_default();
            self.rename(p, window, cx);
        }
    }

    fn delete_selected(&mut self, _: &DeleteSelected, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.selected_paths();
        if !paths.is_empty() {
            self.confirm_trash(paths, window, cx);
        }
    }

    // ---- the menu bar --------------------------------------------------------

    /// Where something new goes: the folder selected, or the selected file's.
    fn new_in(&self) -> String {
        match self.order().into_iter().find(|(p, _)| self.selected.contains(p)) {
            Some((p, true)) => p,
            Some((p, false)) => parent_of(&p),
            None => String::new(),
        }
    }

    /// What the right-click menu does, for what's selected.
    pub(crate) fn run(&mut self, what: Do, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.selected_paths();
        let root = self.root.trim_end_matches('/').to_string();
        let full = |p: &String| format!("{root}/{p}");
        let first = paths.first().cloned();
        match (what, first) {
            (Do::NewFile | Do::NewFolder, _) => self.create(self.new_in(), what == Do::NewFolder, window, cx),
            (_, None) => {} // the rest are about a selection
            (Do::Open, _) => self.open_selected(&OpenSelected, window, cx),
            (Do::Inspect, Some(p)) => cx.emit(TreeEvent::Inspect(p)),
            (Do::Rename, Some(p)) => self.rename(p, window, cx),
            (Do::Duplicate, _) => self.duplicate(paths, cx),
            (Do::Trash, _) => self.confirm_trash(paths, window, cx),
            (Do::CopyPaths, _) => cx.write_to_clipboard(ClipboardItem::new_string(paths.iter().map(full).collect::<Vec<_>>().join("\n"))),
            (Do::CopyRelativePaths, _) => cx.write_to_clipboard(ClipboardItem::new_string(paths.join("\n"))),
            (Do::Reveal, Some(p)) => cx.reveal_path(std::path::Path::new(&full(&p))),
        }
    }

    /// Files from this computer, as if dropped on the selected folder.
    pub(crate) fn upload(&mut self, paths: Vec<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_files(self.new_in(), paths, window, cx);
    }

    // ---- the right-click menu -----------------------------------------------

    /// The menu for `entry`: it acts on the selection when the entry is in it.
    fn entry_menu(&mut self, entry: &Entry, menu: PopupMenu, cx: &mut Context<Self>) -> PopupMenu {
        if !self.selected.contains(&entry.path) {
            self.select_only(&entry.path, cx);
        }
        let paths = self.selected_paths();
        let files: Vec<String> = self.order().into_iter().filter(|(p, d)| !d && self.selected.contains(p)).map(|(p, _)| p).collect();
        let n = paths.len();
        let many = n > 1;
        let abs_root = self.root.trim_end_matches('/').to_string();
        let abs: Vec<String> = paths.iter().map(|p| format!("{abs_root}/{p}")).collect();
        let view = cx.entity().downgrade();

        // a click already adds to Claude: the menu has what a click doesn't
        let mut menu = menu;
        if !files.is_empty() {
            let label = if files.len() > 1 { format!("Open {} Files", files.len()) } else { "Open".into() };
            menu = menu.item(PopupMenuItem::new(label).on_click({
                let view = view.clone();
                move |_, _, cx| {
                    let _ = view.update(cx, |_, cx| {
                        for f in &files {
                            cx.emit(TreeEvent::Open(f.clone()));
                        }
                    });
                }
            }));
        }
        menu = menu.item(PopupMenuItem::new("Inspect").on_click({
            let (view, p) = (view.clone(), entry.path.clone());
            move |_, _, cx| {
                let _ = view.update(cx, |_, cx| cx.emit(TreeEvent::Inspect(p.clone())));
            }
        }));
        if entry.dir && !many {
            menu = self.new_items(menu.separator(), entry.path.clone(), cx);
        }
        let copy = |label: &str, text: String| PopupMenuItem::new(label.to_string()).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())));
        menu = menu
            .separator()
            .item(copy(if many { "Copy Paths" } else { "Copy Path" }, abs.join("\n")))
            .item(copy(if many { "Copy Relative Paths" } else { "Copy Relative Path" }, paths.join("\n")));
        if self.local && !many {
            let path = std::path::PathBuf::from(&abs[0]);
            menu = menu.item(PopupMenuItem::new(REVEAL).on_click(move |_, _, cx| cx.reveal_path(&path)));
        }
        menu = menu.separator();
        if !many {
            menu = menu.item(PopupMenuItem::new("Rename…").on_click({
                let (view, p) = (view.clone(), entry.path.clone());
                move |_, window, cx| {
                    let _ = view.update(cx, |t, cx| t.rename(p.clone(), window, cx));
                }
            }));
        }
        menu = menu.item(PopupMenuItem::new(if many { format!("Duplicate {n} Items") } else { "Duplicate".into() }).on_click({
            let (view, paths) = (view.clone(), paths.clone());
            move |_, _, cx| {
                let _ = view.update(cx, |t, cx| t.duplicate(paths.clone(), cx));
            }
        }));
        menu.item(PopupMenuItem::new(if many { format!("Delete {n} Items") } else { "Delete".into() }).danger().on_click({
            let view = view.clone();
            move |_, window, cx| {
                let _ = view.update(cx, |t, cx| t.confirm_trash(paths.clone(), window, cx));
            }
        }))
    }

    fn new_items(&self, menu: PopupMenu, dir: String, cx: &mut Context<Self>) -> PopupMenu {
        let view = cx.entity().downgrade();
        let item = |label: &'static str, folder: bool| {
            let (view, dir) = (view.clone(), dir.clone());
            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                let _ = view.update(cx, |t, cx| t.create(dir.clone(), folder, window, cx));
            })
        };
        menu.item(item("New File…", false)).item(item("New Folder…", true))
    }

    /// Right-click on empty space: new file or folder at the top.
    fn empty_menu(&mut self, menu: PopupMenu, cx: &mut Context<Self>) -> PopupMenu {
        if !self.selected.is_empty() {
            self.selected.clear();
            cx.emit(TreeEvent::Selection);
            cx.notify();
        }
        let root = self.root.clone();
        self.new_items(menu, String::new(), cx)
            .separator()
            .item(PopupMenuItem::new("Copy Path").on_click({
                let root = root.clone();
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(root.clone()))
            }))
            .when(self.local, |m| m.item(PopupMenuItem::new(REVEAL).on_click(move |_, _, cx| cx.reveal_path(std::path::Path::new(&root)))))
    }

    // ---- file operations ----------------------------------------------------

    fn start_edit(&mut self, kind: EditKind, initial: String, select_stem: bool, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(initial.clone()));
        let end = if select_stem { initial.rfind('.').filter(|&i| i > 0).unwrap_or(initial.len()) } else { initial.len() };
        input.update(cx, |s, cx| s.set_selected_range(0..end, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.finish_edit(window, cx);
            }
        });
        let focus = input.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        self.editing = Some(Editing { kind, input, initial, _sub: sub });
        cx.notify();
    }

    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Ends the name box, renaming or creating when the name is new and valid.
    fn finish_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.editing.take() else { return };
        let value = ed.input.read(cx).value().to_string();
        if ed.input.read(cx).focus_handle(cx).is_focused(window) {
            self.focus.focus(window, cx);
        }
        cx.notify();
        if value.trim() == ed.initial {
            return;
        }
        let Some(name) = valid_name(&value) else { return };
        let rpc = self.rpc.clone();
        let task = match ed.kind {
            EditKind::Rename(from) => {
                let to = join(&parent_of(&from), &name);
                cx.spawn(async move |this, cx| {
                    let res = rpc.call("fs.rename", json!({ "from": from, "to": to })).await;
                    let _ = this.update(cx, |this, cx| match res {
                        Ok(_) => {
                            this.selected.remove(&from);
                            this.pending_select = Some(to.clone());
                            this.refresh(&[from.clone(), to.clone()], cx);
                            cx.emit(TreeEvent::Moved { from, to: Some(to) });
                        }
                        Err(e) => cx.emit(TreeEvent::Error(e)),
                    });
                })
            }
            EditKind::New { dir, folder } => {
                let path = join(&dir, &name);
                cx.spawn(async move |this, cx| {
                    let res = rpc.call(if folder { "fs.mkdir" } else { "fs.create" }, json!({ "path": path })).await;
                    let _ = this.update(cx, |this, cx| match res {
                        Ok(_) => {
                            this.pending_select = Some(path.clone());
                            this.refresh(std::slice::from_ref(&path), cx);
                            if !folder {
                                cx.emit(TreeEvent::Open(path));
                            }
                        }
                        Err(e) => cx.emit(TreeEvent::Error(e)),
                    });
                })
            }
        };
        self._tasks.push(task);
    }

    /// A copy beside each of `paths` ("name copy.ext"), the last one selected.
    pub(crate) fn duplicate(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let rpc = self.rpc.clone();
        let task = cx.spawn(async move |this, cx| {
            let res = rpc.call("fs.duplicate", json!({ "paths": paths })).await;
            let _ = this.update(cx, |this, cx| {
                // what was made before anything failed still shows
                let made: Vec<String> = match &res {
                    Ok(v) => serde_json::from_value(v["made"].clone()).unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                if let Some(last) = made.last() {
                    this.pending_select = Some(last.clone());
                    this.refresh(&made, cx);
                }
                if let Err(e) = res {
                    cx.emit(TreeEvent::Error(e));
                }
            });
        });
        self._tasks.push(task);
    }

    fn rename(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let is_file = !self.order().iter().any(|(p, d)| *p == path && *d);
        let name = base_name(&path).to_string();
        self.start_edit(EditKind::Rename(path), name, is_file, window, cx);
    }

    /// A name box for a new file or folder at the top of `dir` (opened first).
    fn create(&mut self, dir: String, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !dir.is_empty() {
            self.expand(&dir, cx);
        }
        self.start_edit(EditKind::New { dir, folder }, String::new(), false, window, cx);
        if let Some(i) = self.rows().iter().position(|r| matches!(r.kind, RowKind::Ghost { .. })) {
            self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
    }

    /// Asks once, then moves `paths` to the trash in the project's .raylith on the host.
    fn confirm_trash(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let what = if paths.len() == 1 { base_name(&paths[0]).to_string() } else { format!("{} items", paths.len()) };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Move {what} to Raylith's trash?"),
            Some("It goes to the trash in this project's .raylith folder on the server, where you can get it back for at least a day (30 days if there's room)."),
            &["Move to Trash", "Cancel"],
            cx,
        );
        let rpc = self.rpc.clone();
        let task = cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let res = rpc.call("fs.trash", json!({ "paths": paths })).await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(v) => {
                    let moved: Vec<String> = serde_json::from_value(v["moved"].clone()).unwrap_or_default();
                    for p in &moved {
                        this.selected.remove(p);
                        cx.emit(TreeEvent::Moved { from: p.clone(), to: None });
                    }
                    this.refresh(&moved, cx);
                    cx.emit(TreeEvent::Selection);
                }
                Err(e) => cx.emit(TreeEvent::Error(e)),
            });
        });
        self._tasks.push(task);
    }
}

impl FileTree {
    // ---- drop files from your computer to upload them -------------------------

    /// Uploads dropped files and folders into `dir` on the host, asking once
    /// before replacing files that are already there, then shows where they went.
    fn drop_files(&mut self, dir: String, tops: Vec<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let (mut items, names) = upload::collect(&tops, &dir, str::to_string);
        if items.is_empty() {
            return;
        }
        let rpc = self.rpc.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let there = upload::existing(&rpc, &items).await;
            let mut overwrite = false;
            if !there.is_empty() {
                let (msg, list) = upload::replace_question(&there, &dir);
                let buttons = ["Replace", "Keep Them", "Cancel"];
                let Ok(answer) = this.update_in(cx, |_, window, cx| window.prompt(PromptLevel::Warning, &msg, Some(&list), &buttons, cx)) else { return };
                match answer.await {
                    Ok(0) => overwrite = true,
                    Ok(1) => items.retain(|it| !there.contains(&it.remote)),
                    _ => return,
                }
            }
            let (done, failed) = Self::send_all(&rpc, &items, overwrite, &this, cx).await;
            // the tree may be gone (window closed): nothing left to show then
            let _ = this.update_in(cx, |this, window, cx| this.uploaded(&dir, &names, &done, failed, window, cx));
        });
        self._tasks.push(task);
    }

    /// Sends every item, updating the progress box; the paths sent, and why it stopped if it did.
    async fn send_all(rpc: &Rpc, items: &[upload::Item], overwrite: bool, this: &WeakEntity<Self>, cx: &mut AsyncWindowContext) -> (Vec<String>, Option<String>) {
        let total = upload::total_size(items);
        let count = items.len();
        let mut sent = 0u64;
        let mut done = Vec::new();
        for (i, it) in items.iter().enumerate() {
            let name = base_name(&it.remote);
            let label = if count > 1 { format!("Uploading {} of {count}: {name}", i + 1) } else { format!("Uploading {name}") };
            let mut file = match upload::Sending::open(it, overwrite).await {
                Ok(f) => f,
                Err(e) => return (done, Some(e)),
            };
            loop {
                match file.step(rpc).await {
                    Ok(Some(n)) => sent += n,
                    Ok(None) => break,
                    Err(e) => return (done, Some(e)),
                }
                let frac = sent as f32 / total as f32;
                // progress only: a closed tree just stops showing it
                let _ = this.update(cx, |this, cx| {
                    this.upload = Some((label.clone(), frac));
                    cx.notify();
                });
            }
            done.push(it.remote.clone());
        }
        (done, None)
    }

    /// After an upload: say how it went, then reveal and select what was dropped.
    fn uploaded(&mut self, dir: &str, names: &[String], done: &[String], failed: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        match failed {
            Some(e) => {
                self.upload = None;
                let made = (!done.is_empty()).then(|| format!("{} file{} made it.", done.len(), if done.len() == 1 { "" } else { "s" }));
                // an OK-only notice: the answer is not needed
                drop(window.prompt(PromptLevel::Critical, &format!("Upload stopped: {e}"), made.as_deref(), &["OK"], cx));
            }
            None => {
                let msg = if done.len() == 1 { format!("Uploaded {}", base_name(&done[0])) } else { format!("Uploaded {} files", done.len()) };
                self.upload = Some((msg, 1.));
                cx.spawn(async move |this, cx| {
                    smol::Timer::after(std::time::Duration::from_millis(2500)).await;
                    // a closed tree has no box to hide
                    let _ = this.update(cx, |this, cx| {
                        this.upload = None;
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        if !done.is_empty() {
            if !dir.is_empty() {
                self.expand(dir, cx);
            }
            self.refresh(done, cx);
            if let Some(first) = names.first() {
                self.reveal(first, cx);
            }
            self.selected = names.iter().cloned().collect();
            cx.emit(TreeEvent::Selection);
        }
        cx.notify();
    }
}

impl Focusable for FileTree {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FileTree {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows();
        let count = rows.len();
        let look = RowLook {
            selected: self.selected.clone(),
            expanded: self.expanded.clone(),
            editing: self.editing.as_ref().map(|e| {
                let path = match &e.kind {
                    EditKind::Rename(p) => Some(p.clone()),
                    EditKind::New { .. } => None,
                };
                (path, e.input.clone())
            }),
            opened: self.opened.as_ref().map(|(dir, at)| (if dir.is_empty() { String::new() } else { format!("{dir}/") }, motion::since(*at, window, cx))),
            view: cx.entity(),
        };
        let empty_view = cx.entity().downgrade();
        let list = uniform_list("files", count, move |range, _, _| range.map(|i| look.row(i, &rows[i])).collect()).track_scroll(&self.scroll).size_full().py_1();
        self.keys(div().debug_selector(|| "file-tree".into()).id("file-tree"), cx)
            .size_full()
            .relative()
            .bg(hex(theme::SIDEBAR))
            .text_color(hex(theme::CARD))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.focus.focus(window, cx)))
            // dropped on the empty part: into the project folder
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(theme::alpha(theme::accent(), 0.2)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| this.drop_files(String::new(), paths.paths().to_vec(), window, cx)))
            .children(self.upload.clone().map(|(label, frac)| upload_box(label, frac)))
            .child(list)
            .child(crate::scrollbars::dark("files-bar", &self.scroll))
            .context_menu(move |menu, _, cx| match empty_view.upgrade() {
                Some(t) => t.update(cx, |t, cx| t.empty_menu(menu, cx)),
                None => menu,
            })
    }
}

impl FileTree {
    /// The tree's keyboard: open, rename, delete, select, move.
    fn keys(&self, d: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        d.key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::open_selected))
            .on_action(cx.listener(Self::rename_selected))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(|this, _: &ClearSelection, _, cx| {
                this.selected.clear();
                cx.emit(TreeEvent::Selection);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SelectAllRows, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &gpui_kit::component::input::SelectAll, _, cx| this.select_all(cx))) // the Edit menu's
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.step(false, false, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(true, false, cx)))
            .on_action(cx.listener(|this, _: &ExtendPrev, _, cx| this.step(false, true, cx)))
            .on_action(cx.listener(|this, _: &ExtendNext, _, cx| this.step(true, true, cx)))
    }
}

/// What the rows need to draw themselves, taken once per frame.
struct RowLook {
    selected: HashSet<String>,
    expanded: HashSet<String>,
    /// the row being renamed (None: a new one) and its box
    editing: Option<(Option<String>, Entity<InputState>)>,
    /// what was just opened (the start of its paths) and how far it has faded in
    opened: Option<(String, f32)>,
    view: Entity<FileTree>,
}

impl RowLook {
    fn row(&self, i: usize, row: &Row) -> AnyElement {
        let (pad, depth) = (px(4. + 12. * row.depth as f32), row.depth);
        // by path, so the highlight stays with its file when rows above it open or close
        let id: ElementId = match &row.kind {
            RowKind::Entry(e) => ElementId::Name(format!("row-{}", e.path).into()),
            RowKind::Ghost { .. } => ("row", i).into(),
        };
        let come = match (&row.kind, &self.opened) {
            (RowKind::Entry(e), Some((under, t))) if e.path.starts_with(under.as_str()) => *t,
            _ => 1.,
        };
        let base = h_flex().id(id).w_full().h(ROW_H).gap_2().pl(pad).pr_2().round().text_sm();
        let row = match &row.kind {
            RowKind::Ghost { folder } => {
                let input = self.editing.as_ref().map(|(_, i)| i.clone());
                base.child(if *folder { icons::folder_icon(false) } else { icons::file_icon("") })
                    .children(input.map(|i| name_box(&i, self.view.clone())))
                    .into_any_element()
            }
            RowKind::Entry(e) => self.entry(base, e),
        };
        // a line down from each folder this row is in, from the left edge of the folder's
        // icon (drawn half a pixel into its box)
        let guides = (0..depth).map(|k| div().absolute().top_0().bottom_0().left(px(4. + 4. + 12. * k as f32 + 0.5)).w(px(1.)).bg(theme::alpha(theme::CARD, 0.3)));
        div().relative().w_full().px_1().opacity(come).top(px(-6. * (1. - come))).children(guides).child(row).into_any_element()
    }

    /// A file or folder: click, right-click, drop onto it (a folder, or a file's folder).
    fn entry(&self, base: Stateful<Div>, e: &Entry) -> AnyElement {
        let base = base.debug_selector(|| format!("row-{}", e.path));
        let is_sel = self.selected.contains(&e.path);
        let icon = if e.dir { icons::folder_icon(self.expanded.contains(&e.path)) } else { icons::file_icon(&e.name) };
        let icon = if e.link.is_empty() { icon } else { icons::linked(icon, &e.path, &e.link, e.broken) };
        let renaming = self.editing.as_ref().filter(|(p, _)| p.as_deref() == Some(e.path.as_str())).map(|(_, i)| i.clone());
        let drop_dir = if e.dir { e.path.clone() } else { parent_of(&e.path) };
        let (v1, v2, v3) = (self.view.clone(), self.view.downgrade(), self.view.clone());
        let (click, menu_entry) = (e.clone(), e.clone());
        base.when(e.dir, |d| d.font_weight(FontWeight::MEDIUM))
            .cursor_pointer()
            .when(e.dir, |d| d.drag_over::<ExternalPaths>(|s, _, _, _| s.bg(theme::alpha(theme::accent(), 0.7))))
            .on_drop(move |paths: &ExternalPaths, window, cx| {
                let (dir, paths) = (drop_dir.clone(), paths.paths().to_vec());
                v3.update(cx, |t, cx| t.drop_files(dir, paths, window, cx));
            })
            .child(motion::fill(theme::alpha(theme::accent(), if is_sel { 0.65 } else { 0. }), theme::alpha(theme::accent(), if is_sel { 0.75 } else { 0.35 }), theme::RADIUS))
            .child(icon)
            .map(|d| match renaming {
                Some(input) => d.child(name_box(&input, self.view.clone())),
                None => d.child(div().truncate().child(e.name.clone())),
            })
            .on_click(move |ev: &ClickEvent, window, cx| v1.update(cx, |t, cx| t.click(&click, ev, window, cx)))
            .context_menu(move |menu, _, cx| match v2.upgrade() {
                Some(t) => t.update(cx, |t, cx| t.entry_menu(&menu_entry, menu, cx)),
                None => menu,
            })
            .into_any_element()
    }
}

/// A file's row, with some air around the name.
const ROW_H: Pixels = px(28.);

/// Upload progress, over the bottom of the tree (painted after the list, on top of it).
fn upload_box(label: String, frac: f32) -> impl IntoElement {
    let bar = theme::meter("upload-bar", theme::alpha(theme::WHITE, 0.15), frac, hex(theme::accent())).w_full().h(px(4.));
    deferred(
        v_flex()
            .absolute()
            .bottom(px(8.))
            .left(px(8.))
            .right(px(8.))
            .gap_1()
            .p_2()
            .bg(hex(theme::INK))
            .lift()
            .text_xs()
            .child(div().truncate().child(label))
            .child(bar),
    )
}

/// The inline name box: Enter (or clicking away) keeps the name, Escape doesn't.
fn name_box(input: &Entity<InputState>, view: Entity<FileTree>) -> AnyElement {
    div()
        .id("name-box")
        .flex_1()
        .min_w_0()
        .text_color(hex(theme::INK))
        .capture_key_down(move |ev: &KeyDownEvent, window, cx| {
            // handled here, so the tree's own Enter (open) and Escape never see them
            match ev.keystroke.key.as_str() {
                "escape" => {
                    cx.stop_propagation();
                    view.update(cx, |t, cx| t.cancel_edit(window, cx));
                }
                "enter" => {
                    cx.stop_propagation();
                    view.update(cx, |t, cx| t.finish_edit(window, cx));
                }
                _ => {}
            }
        })
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(theme::field(Input::new(input).xsmall()))
        .into_any_element()
}
