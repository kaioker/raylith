//! Inspect: everything raylithd can tell about a file or folder on the host
//! (fs.stat): size, lines, type, dates, permissions, link target and git state.
//! Shown in a dialog from the explorer's right-click menu.

use crate::buttons;
use crate::icons;
use crate::rpc::Rpc;
use crate::theme::{self, hex};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct Stat {
    path: String,
    abs: String,
    dir: bool,
    size: u64,
    modified: i64,
    created: i64,
    mode: String,
    octal: String,
    owner: String,
    group: String,
    link: String,
    mime: String,
    binary: bool,
    lines: Option<u64>,
    encoding: String,
    eol: String,
    files: u64,
    folders: u64,
    partial: bool,
    git: Option<GitInfo>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct GitInfo {
    status: String,
    tracked: bool,
    commit: String,
    author: String,
    when: i64,
    subject: String,
    branch: String,
}

pub enum InspectEvent {
    Open(String),
    Mention(Vec<String>),
}

pub struct InspectView {
    stat: Option<Result<Stat, String>>,
    copied: bool,
    _task: Task<()>,
}

impl EventEmitter<InspectEvent> for InspectView {}

impl InspectView {
    pub fn new(rpc: Rpc, path: String, cx: &mut Context<Self>) -> Self {
        let task = cx.spawn(async move |this, cx| {
            let res = rpc.get::<Stat>("fs.stat", json!({ "path": path })).await;
            let _ = this.update(cx, |this, cx| {
                this.stat = Some(res);
                cx.notify();
            });
        });
        Self { stat: None, copied: false, _task: task }
    }

    /// Opens the Inspect dialog for `path`; its buttons come back as events.
    pub fn open(rpc: Rpc, path: String, window: &mut Window, cx: &mut App) -> Entity<InspectView> {
        let view = cx.new(|cx| InspectView::new(rpc, path, cx));
        let v = view.clone();
        window.open_dialog(cx, move |d, _, _| d.w(px(480.)).child(v.clone()));
        view
    }
}

fn bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut v = n as f64 / 1024.;
    let mut i = 0;
    while v >= 1024. && i < units.len() - 1 {
        v /= 1024.;
        i += 1;
    }
    if v < 10. { format!("{v:.1} {}", units[i]) } else { format!("{} {}", v.round(), units[i]) }
}

pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn count(n: u64, word: &str) -> String {
    format!("{} {word}{}", thousands(n), if n == 1 { "" } else { "s" })
}

/// "Dec 17, 2026, 7:30 PM (3 h ago)", in this computer's time zone.
pub fn when(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    let Some(t) = Local.timestamp_millis_opt(ms).single() else { return String::new() };
    let ago = (Local::now().timestamp_millis() - ms) / 1000;
    let rel = match ago {
        a if a < 60 => "just now".to_string(),
        a if a < 3600 => format!("{} min ago", a / 60),
        a if a < 86400 => format!("{} h ago", a / 3600),
        a if a < 86400 * 30 => format!("{} days ago", a / 86400),
        _ => String::new(),
    };
    let abs = t.format("%b %-d, %Y, %-I:%M %p").to_string();
    if rel.is_empty() { abs } else { format!("{abs} ({rel})") }
}

fn kind_of(s: &Stat) -> String {
    if s.dir {
        return if s.link.is_empty() { "Folder".into() } else { "Folder (symlink)".into() };
    }
    if !s.link.is_empty() {
        return "Symlink".into();
    }
    if s.binary {
        return match s.mime.split(';').next() {
            Some(m) if !m.is_empty() && m != "application/octet-stream" => format!("Binary ({m})"),
            _ => "Binary file".into(),
        };
    }
    match s.path.rsplit_once('.') {
        Some((_, e)) if !e.contains('/') => format!("{} text file", e.to_uppercase()),
        _ => "Text file".into(),
    }
}

fn git_status(st: &str, tracked: bool) -> String {
    match st {
        "!!" => return "Ignored".into(),
        "??" => return "Untracked".into(),
        "" => return if tracked { "Unchanged".into() } else { "Not in git".into() },
        _ => {}
    }
    let word = |c: char| match c {
        'M' => "modified".to_string(),
        'A' => "added".into(),
        'D' => "deleted".into(),
        'R' => "renamed".into(),
        'C' => "copied".into(),
        'U' => "conflicted".into(),
        'T' => "type changed".into(),
        c => c.to_string(),
    };
    let mut chars = st.chars();
    let (x, y) = (chars.next().unwrap_or(' '), chars.next().unwrap_or(' '));
    let mut parts = Vec::new();
    if x != ' ' {
        parts.push(format!("{} (staged)", word(x)));
    }
    if y != ' ' {
        parts.push(word(y));
    }
    let text = parts.join(", ");
    let mut c = text.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

enum Line {
    Section(&'static str),
    Row(&'static str, String, bool), // key, value, monospace
}

/// The rows about what it is: kind, size or contents, lines, encoding, type, link.
fn what_lines(s: &Stat, lines: &mut Vec<Line>) {
    let mut add = |k: &'static str, v: String, mono: bool| {
        if !v.is_empty() {
            lines.push(Line::Row(k, v, mono));
        }
    };
    add("Kind", kind_of(s), false);
    if s.dir {
        let more = if s.partial { " (stopped counting)" } else { "" };
        add("Contains", format!("{}, {}{more}", count(s.files, "file"), count(s.folders, "folder")), false);
        add("Size", format!("{}{}", bytes(s.size), if s.partial { "+" } else { "" }), false);
    } else {
        add("Size", if s.size >= 1024 { format!("{} ({} bytes)", bytes(s.size), thousands(s.size)) } else { bytes(s.size) }, false);
        if let Some(l) = s.lines {
            add("Lines", thousands(l), false);
        }
        if !s.binary && !s.encoding.is_empty() {
            add("Encoding", [s.encoding.as_str(), s.eol.as_str()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" · "), false);
        }
        add("Content type", s.mime.clone(), false);
    }
    add("Symlink to", s.link.clone(), true);
}

/// Every row the panel shows, in sections.
fn lines_of(s: &Stat) -> Vec<Line> {
    let mut lines = Vec::new();
    what_lines(s, &mut lines);
    lines.push(Line::Section("Dates"));
    lines.push(Line::Row("Modified", when(s.modified), false));
    if s.created > 0 {
        lines.push(Line::Row("Created", when(s.created), false));
    }
    lines.push(Line::Section("Permissions"));
    lines.push(Line::Row("Mode", format!("{}  {}", s.mode, s.octal), true));
    if !s.owner.is_empty() {
        lines.push(Line::Row("Owner", if s.group.is_empty() { s.owner.clone() } else { format!("{} : {}", s.owner, s.group) }, false));
    }
    if let Some(g) = &s.git {
        lines.push(Line::Section("Git"));
        lines.push(Line::Row("Status", git_status(&g.status, g.tracked), false));
        if !g.commit.is_empty() {
            lines.push(Line::Row("Last commit", format!("{} {}", g.commit, g.subject), false));
            lines.push(Line::Row("By", format!("{}{}", g.author, if g.when > 0 { format!(", {}", when(g.when)) } else { String::new() }), false));
        }
        if !g.branch.is_empty() {
            lines.push(Line::Row("Branch", g.branch.clone(), true));
        }
    }
    lines.push(Line::Section("Location"));
    lines.push(Line::Row("Path", if s.path.is_empty() { ".".into() } else { s.path.clone() }, true));
    lines.push(Line::Row("On host", s.abs.clone(), true));
    lines
}

fn grid(lines: Vec<Line>, mono: SharedString) -> Div {
    v_flex().gap(px(3.)).text_sm().children(lines.into_iter().map(|l| match l {
        Line::Section(t) => div().pt_2().pb(px(2.)).text_xs().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::accent_strong())).child(t.to_uppercase()).into_any_element(),
        Line::Row(k, v, m) => h_flex()
            .items_start()
            .gap_3()
            .child(div().w(px(110.)).flex_none().text_color(hex(theme::CHROME)).child(k))
            .child(div().flex_1().min_w_0().when(m, |d| d.font_family(mono.clone()).text_xs()).child(v))
            .into_any_element(),
    }))
}

/// Icon, name and path.
fn header(s: &Stat) -> Div {
    let name = s.path.rsplit('/').next().filter(|n| !n.is_empty()).or_else(|| s.abs.rsplit('/').next()).unwrap_or_default().to_string();
    let icon = if s.dir { icons::folder_icon(false) } else { icons::file_icon(&name) };
    let icon = if s.link.is_empty() { icon } else { icons::linked(icon, &s.path, &s.link, false) };
    let place = if s.path.is_empty() { "Project folder".to_string() } else { s.path.clone() };
    h_flex()
        .gap_3()
        .child(div().size(px(28.)).flex().items_center().justify_center().child(icon))
        .child(v_flex().min_w_0().child(div().text_base().font_weight(FontWeight::SEMIBOLD).truncate().child(name)).child(div().text_xs().text_color(hex(theme::CHROME)).truncate().child(place)))
}

impl InspectView {
    /// Open (files), Add to Claude, Copy Path, Close.
    fn buttons(&self, s: &Stat, cx: &mut Context<Self>) -> Div {
        let open_path = s.path.clone();
        let mention = format!("{}{}", s.path, if s.dir { "/" } else { "" });
        let abs = s.abs.clone();
        h_flex()
            .pt_2()
            .gap_2()
            .when(!s.dir, |d| {
                d.child(buttons::main("inspect-open").label("Open").on_click(cx.listener(move |_, _, window, cx| {
                    window.close_dialog(cx);
                    cx.emit(InspectEvent::Open(open_path.clone()));
                })))
            })
            .child(buttons::other("inspect-mention", cx).label("Add to Claude").on_click(cx.listener(move |_, _, window, cx| {
                window.close_dialog(cx);
                cx.emit(InspectEvent::Mention(vec![mention.clone()]));
            })))
            .child(buttons::other("inspect-copy", cx).label(if self.copied { "Copied" } else { "Copy Path" }).on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(abs.clone()));
                this.copied = true;
                cx.notify();
            })))
            .child(div().flex_1())
            .child(buttons::other("inspect-close", cx).label("Close").on_click(|_, window, cx| window.close_dialog(cx)))
    }
}

impl Render for InspectView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = match &self.stat {
            None => return div().p_4().text_color(hex(theme::CHROME)).child("Reading…").into_any_element(),
            Some(Err(e)) => return div().p_4().text_color(hex(theme::DANGER)).child(theme::copyable("inspect-error", e.clone())).into_any_element(),
            Some(Ok(s)) => s.clone(),
        };
        let mono = cx.theme().mono_font_family.clone();
        v_flex().gap_3().child(header(&s)).child(grid(lines_of(&s), mono)).child(self.buttons(&s, cx)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{bytes, git_status, thousands};

    #[test]
    fn formats() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(50 * 1024 * 1024), "50 MB");
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(git_status(" M", true), "Modified");
        assert_eq!(git_status("MM", true), "Modified (staged), modified");
        assert_eq!(git_status("", false), "Not in git");
    }
}
