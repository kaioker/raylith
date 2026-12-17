//! The file tree: folders load as they open (fs.list), refresh on fs.changed,
//! and draw as one virtual list, so huge folders stay fast. Icons, no carets;
//! a single click selects (and expands a folder), a double click opens a file.

use crate::rpc::Rpc;
use crate::theme::{self, hex};
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::json;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize, Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
}

pub enum TreeEvent {
    Open(String),
}

pub struct FileTree {
    rpc: Rpc,
    children: HashMap<String, Vec<Entry>>, // by folder path ("" = the project root)
    expanded: HashSet<String>,
    loading: HashSet<String>,
    selected: Option<String>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    _tasks: Vec<Task<()>>,
}

impl EventEmitter<TreeEvent> for FileTree {}

struct Row {
    entry: Entry,
    depth: usize,
}

fn parent_of(path: &str) -> String {
    path.rfind('/').map(|i| path[..i].to_string()).unwrap_or_default()
}

impl FileTree {
    pub fn new(rpc: Rpc, cx: &mut Context<Self>) -> Self {
        let changes = rpc.subscribe("fs.changed");
        let watch = cx.spawn(async move |this, cx| {
            while let Ok(data) = changes.recv().await {
                let paths: Vec<String> = serde_json::from_value(data["paths"].clone()).unwrap_or_default();
                let _ = this.update(cx, |this, cx| {
                    // reload each loaded folder that holds a changed path
                    let dirs: HashSet<String> = paths.iter().map(|p| parent_of(p)).filter(|d| this.children.contains_key(d)).collect();
                    for d in dirs {
                        this.load(d, cx);
                    }
                });
            }
        });
        let mut this = Self {
            rpc,
            children: HashMap::new(),
            expanded: HashSet::from([String::new()]),
            loading: HashSet::new(),
            selected: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            _tasks: vec![watch],
        };
        this.load(String::new(), cx);
        this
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
                if let Ok(mut list) = res {
                    list.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
                    this.children.insert(dir, list);
                    cx.notify();
                }
            });
        });
        self._tasks.push(task);
        self._tasks.retain(|t| !t.is_ready());
    }

    fn rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        fn walk(t: &FileTree, dir: &str, depth: usize, out: &mut Vec<Row>) {
            for e in t.children.get(dir).into_iter().flatten() {
                out.push(Row { entry: e.clone(), depth });
                if e.dir && t.expanded.contains(&e.path) {
                    walk(t, &e.path, depth + 1, out);
                }
            }
        }
        walk(self, "", 0, &mut out);
        out
    }

    fn click(&mut self, entry: &Entry, count: usize, cx: &mut Context<Self>) {
        self.selected = Some(entry.path.clone());
        if entry.dir {
            if !self.expanded.remove(&entry.path) {
                self.expanded.insert(entry.path.clone());
                if !self.children.contains_key(&entry.path) {
                    self.load(entry.path.clone(), cx);
                }
            }
        } else if count >= 2 {
            cx.emit(TreeEvent::Open(entry.path.clone()));
        }
        cx.notify();
    }

    /// Selects (and reveals) the file open in the editor.
    pub fn reveal(&mut self, path: &str, cx: &mut Context<Self>) {
        self.selected = Some(path.to_string());
        cx.notify();
    }
}

fn file_icon(name: &str) -> IconName {
    let lower = name.to_lowercase();
    match lower.rsplit('.').next().unwrap_or("") {
        "md" | "txt" | "markdown" => IconName::BookOpen,
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" => IconName::GalleryVerticalEnd,
        _ => IconName::File,
    }
}

impl Render for FileTree {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows();
        let count = rows.len();
        let selected = self.selected.clone();
        let expanded = self.expanded.clone();
        let view = cx.entity();
        div()
            .id("file-tree")
            .track_focus(&self.focus)
            .size_full()
            .bg(hex(theme::SIDEBAR))
            .text_color(hex(theme::CARD))
            .child(
                uniform_list("files", count, move |range, _window, _cx| {
                    range
                        .map(|i| {
                            let row = &rows[i];
                            let e = row.entry.clone();
                            let is_sel = selected.as_deref() == Some(e.path.as_str());
                            let icon = if e.dir {
                                if expanded.contains(&e.path) { IconName::FolderOpen } else { IconName::Folder }
                            } else {
                                file_icon(&e.name)
                            };
                            let view = view.clone();
                            h_flex()
                                .id(("row", i))
                                .w_full()
                                .h(px(24.))
                                .gap_1p5()
                                .pl(px(8. + 16. * row.depth as f32))
                                .pr_2()
                                .text_sm()
                                .when(e.dir, |d| d.font_weight(FontWeight::MEDIUM))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::alpha(theme::TEAL, 0.35)))
                                .when(is_sel, |d| d.bg(theme::alpha(theme::TEAL, 0.32)).border_1().border_color(hex(theme::TEAL)))
                                .child(Icon::new(icon).small().text_color(if e.dir { hex(theme::CARD) } else { hex(0xd0d6da) }))
                                .child(div().truncate().child(e.name.clone()))
                                .on_click(move |ev: &ClickEvent, _, cx| {
                                    let count = ev.click_count();
                                    view.update(cx, |t, cx| t.click(&e, count, cx));
                                })
                        })
                        .collect()
                })
                .track_scroll(&self.scroll)
                .size_full(),
            )
    }
}
