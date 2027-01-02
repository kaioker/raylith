//! The sidebar's Changes tab: GitHub (a link, or Publish to GitHub), Commit (a
//! message and the files ticked, pushed too if you like), the files that differ
//! from HEAD (click for a diff, ↺ to put one back), and every branch's commits
//! as a graph (click one for its files).

use crate::buttons;
use crate::motion;
use crate::rpc::Rpc;
use crate::scrollbars;
use crate::theme::{self, Corners as _, alpha, hex};
use crate::wheel::ScrollBox;
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use crate::signin::{SignIn, SignInEvent, Site};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::radio::Radio;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::{Duration, Instant};

// the dark sidebar's colours
const SURFACE: u32 = theme::CHROME;
const INK: u32 = theme::CARD;
/// On a card only: on the sidebar's own grey anything dimmer than INK is too faint to read.
const INK_DIM: u32 = theme::PAGE;

/// What can be done with the project's git now.
#[derive(Default)]
pub(crate) struct Can {
    pub commit: bool,
    pub push: bool,
    pub publish: bool,
    /// it has a remote to open
    pub open: bool,
}

#[derive(Deserialize, Clone)]
pub struct Change {
    pub path: String,
    pub status: String,
    /// a rename's old path, which goes in its commit too
    #[serde(default)]
    pub old: Option<String>,
}

#[derive(Deserialize, Default)]
struct Status {
    repo: bool,
    #[serde(default)]
    changes: Vec<Change>,
    #[serde(default)]
    branch: String,
    /// commits not pushed yet; -1 (or 0) with none, or no upstream to count from
    #[serde(default)]
    ahead: i64,
    /// it has somewhere to push to
    #[serde(default)]
    remote: bool,
    /// git knows who's committing (an older raylithd doesn't say: assume so)
    #[serde(default = "yes")]
    identity: bool,
    /// the repository this is about: its folder in the project, "" for the project's own
    /// (an older raylithd doesn't say: it knows only that one)
    #[serde(default)]
    at: Option<String>,
    /// every repository there is to show
    #[serde(default)]
    repos: Vec<String>,
    /// there's a repository, but git won't read it: why
    #[serde(default)]
    problem: String,
}

fn yes() -> bool {
    true
}

/// What a commit made: its id, and where it went, or why it didn't.
#[derive(Deserialize, Default)]
struct Committed {
    #[serde(default)]
    hash: String,
    #[serde(default)]
    pushed: String,
    #[serde(default, rename = "pushError")]
    push_error: String,
}

/// The commit being written, above the changed files: they get ticks.
struct CommitForm {
    message: Entity<TextareaState>,
    /// changed files left out (unticked)
    skip: HashSet<String>,
    busy: bool,
    error: String,
    /// name and email, when git doesn't know who's committing here
    who: Option<(Entity<InputState>, Entity<InputState>)>,
    /// redraws as you type: the buttons wait for a message
    _typing: Subscription,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Commit {
    pub hash: String,
    #[serde(default)]
    pub parents: Vec<String>,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub time: i64,
    #[serde(default)]
    pub refs: Vec<String>,
    #[serde(default)]
    pub subject: String,
}

#[derive(Deserialize, Default)]
struct Log {
    #[serde(default)]
    commits: Vec<Commit>,
    #[serde(default)]
    head: String,
}

#[derive(Deserialize, Clone)]
struct CommitFile {
    status: String,
    path: String,
    #[serde(default)]
    old: String,
}

#[derive(Deserialize, Clone)]
struct Detail {
    #[serde(default)]
    author: String,
    #[serde(default)]
    time: i64,
    #[serde(default)]
    message: String,
    #[serde(default)]
    parent: String,
    #[serde(default)]
    files: Vec<CommitFile>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct GhCli {
    installed: bool,
    logged_in: bool,
    user: String,
    install_cmd: String,
    login_cmd: String,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct GhState {
    repo: bool,
    top: String,
    has_commits: bool,
    remote: String,
    /// where the remote is: github, gitlab or other ("" with none)
    forge: String,
    host: String,
    slug: String,
    url: String,
    name: String,
    gh: GhCli,
    /// the GitLab server a project goes to, or is on
    gitlab_host: String,
    glab: GhCli,
}

impl GhState {
    fn cli(&self, t: Target) -> &GhCli {
        if t == Target::GitLab { &self.glab } else { &self.gh }
    }
}

/// Where a project without a remote can go: a new GitHub repository, a new
/// GitLab project, or a remote of your own.
#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) enum Target {
    #[default]
    GitHub,
    GitLab,
    Remote,
}

impl Target {
    fn site(self) -> &'static str {
        match self {
            Target::GitLab => "GitLab",
            _ => "GitHub",
        }
    }
    fn tool(self) -> &'static str {
        if self == Target::GitLab { "glab" } else { "gh" }
    }
    fn install_page(self) -> &'static str {
        if self == Target::GitLab { "https://gitlab.com/gitlab-org/cli#installation" } else { "https://github.com/cli/cli#installation" }
    }
    fn installed(self) -> fn(&GhState) -> bool {
        if self == Target::GitLab { |x| x.glab.installed } else { |x| x.gh.installed }
    }
    fn signed_in(self) -> fn(&GhState) -> bool {
        if self == Target::GitLab { |x| x.glab.logged_in } else { |x| x.gh.logged_in }
    }
}

#[derive(Deserialize, Clone)]
struct Warning {
    path: String,
    why: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    block: bool,
}

#[derive(Deserialize, Clone)]
struct Preview {
    files: u64,
    bytes: u64,
    #[serde(default)]
    warnings: Vec<Warning>,
    /// more like these than fit the list: the helper leaves them out as well
    #[serde(default)]
    more: usize,
}

impl Preview {
    /// The listed files you want in the first commit after all.
    fn wanted(&self, left_out: &HashSet<String>) -> Vec<&str> {
        self.warnings.iter().filter(|w| !w.block && !left_out.contains(&w.path)).map(|w| w.path.as_str()).collect()
    }
}

pub enum GitEvent {
    /// HEAD against the working file
    Diff(String),
    /// what one commit did to a file (paths from the top of `repo`)
    CommitDiff { repo: Option<String>, path: String, parent: String, hash: String, old: String },
    /// how many files differ from HEAD
    Count(usize),
    RunInTerminal(String),
    /// the repository changed (published): refresh what shows it
    Published,
    /// the publish steps opened: show them, in the Changes tab
    ShowPublish,
}

/// One row of the graph: the commit, its lane, and what each lane waits for
/// above (`before`) and below (`after`) it.
#[derive(Debug, PartialEq)]
pub struct Row {
    pub c: Commit,
    pub col: usize,
    pub before: Vec<Option<String>>,
    pub after: Vec<Option<String>>,
}

/// Lays commits (newest first, topological) out in lanes: each lane holds the
/// commit it is waiting for. A commit takes the lane waiting for it (or a free
/// one when it's a branch tip), hands it to its first parent, and opens lanes
/// for other parents (merges); lanes waiting for the same commit join it.
pub fn layout(commits: &[Commit]) -> Vec<Row> {
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut rows = Vec::new();
    let find = |v: &[Option<String>], h: &str| v.iter().position(|x| x.as_deref() == Some(h));
    for c in commits {
        let col = find(&lanes, &c.hash).or_else(|| lanes.iter().position(Option::is_none)).unwrap_or(lanes.len());
        let before = lanes.clone();
        let mut next = lanes.clone();
        while next.len() <= col {
            next.push(None);
        }
        for x in next.iter_mut() {
            if x.as_deref() == Some(c.hash.as_str()) {
                *x = None;
            }
        }
        let mut parents = c.parents.iter();
        if let Some(first) = parents.next() {
            match find(&next, first) {
                // a lane to the left already leads there: join it
                Some(k) if k < col => next[col] = None,
                k => {
                    // one to the right does: it moves over to this lane
                    if let Some(k) = k {
                        next[k] = None;
                    }
                    next[col] = Some(first.clone());
                }
            }
        }
        for p in parents {
            if find(&next, p).is_some() {
                continue;
            }
            let mut k = next.iter().position(Option::is_none);
            if k.is_none() || k == Some(col) {
                k = next.iter().skip(col + 1).position(Option::is_none).map(|i| i + col + 1);
            }
            let k = k.unwrap_or(next.len());
            if k == next.len() {
                next.push(None);
            }
            next[k] = Some(p.clone());
        }
        while next.last().is_some_and(Option::is_none) {
            next.pop();
        }
        rows.push(Row { c: c.clone(), col, before, after: next.clone() });
        lanes = next;
    }
    rows
}

/// How many commits the history starts with, and how many more each time you ask.
const FIRST_COMMITS: usize = 300;

/// What a repository is called in the list.
fn repo_label(dir: &str) -> String {
    if dir.is_empty() { "the open folder".into() } else { dir.to_string() }
}

const LANE: f32 = 12.;
const ROW_H: f32 = 24.;
const MAX_LANES: usize = 12;

fn lane_color(i: usize) -> Hsla {
    hex(match i % (theme::LANES.len() + 1) {
        0 => theme::accent(),
        n => theme::LANES[n - 1],
    })
}

fn lane_x(i: usize) -> f32 {
    LANE / 2. + 2. + i.min(MAX_LANES - 1) as f32 * LANE
}

/// A commit's age: minutes, hours, days, then the date.
fn ago(t: i64) -> String {
    let now = chrono::Utc::now().timestamp();
    let s = now - t;
    if s < 3600 {
        return format!("{}m", (s / 60).max(1));
    }
    if s < 86400 {
        return format!("{}h", (s as f64 / 3600.).round() as i64);
    }
    if s < 86400 * 7 {
        return format!("{}d", (s as f64 / 86400.).round() as i64);
    }
    use chrono::{Datelike as _, TimeZone as _};
    let Some(d) = chrono::Local.timestamp_opt(t, 0).single() else { return String::new() };
    if d.year() == chrono::Local::now().year() { d.format("%b %-d").to_string() } else { d.format("%b %Y").to_string() }
}

fn full_time(t: i64) -> String {
    use chrono::TimeZone as _;
    chrono::Local.timestamp_opt(t, 0).single().map(|d| d.format("%b %-d, %Y, %-I:%M %p").to_string()).unwrap_or_default()
}

fn mb(n: u64) -> String {
    if n >= 1 << 20 {
        let v = n as f64 / (1 << 20) as f64;
        if n >= 10 << 20 { format!("{v:.0} MB") } else { format!("{v:.1} MB") }
    } else {
        format!("{} KB", ((n as f64 / 1024.).round() as u64).max(1))
    }
}

fn status_label(s: &str) -> &'static str {
    match s {
        "M" => "modified",
        "A" => "added",
        "D" => "deleted",
        "R" => "renamed",
        "C" => "copied",
        "T" => "type changed",
        "?" => "new",
        _ => "changed",
    }
}

/// The coloured letter in front of a changed file.
fn status_badge(s: &str) -> Div {
    let (letter, bg, fg) = match s {
        "M" => ("M", hex(theme::WARNING_SOFT), hex(theme::WARNING_STRONG)),
        "A" | "C" => (if s == "C" { "C" } else { "A" }, hex(theme::ADDED), hex(theme::WHITE)),
        "?" => ("U", hex(theme::ADDED), hex(theme::WHITE)),
        "D" => ("D", hex(theme::DANGER_SOFT), hex(theme::DANGER)),
        _ => ("R", hex(theme::INK), hex(INK)),
    };
    div().flex_none().w(px(16.)).h(px(16.)).round_sm().flex().items_center().justify_center().text_xs().font_weight(FontWeight::BOLD).bg(bg).text_color(fg).child(letter)
}

fn split_path(p: &str) -> (String, String) {
    match p.rsplit_once('/') {
        Some((d, n)) => (n.to_string(), d.to_string()),
        None => (p.to_string(), String::new()),
    }
}

/// A changed file: its status, name and folder; `lead` goes first (a tick, while committing).
fn file_row(id: impl Into<ElementId>, lead: Option<AnyElement>, status: &str, path: &str, tip: String) -> Stateful<Div> {
    let (name, dir) = split_path(path);
    h_flex()
        .id(id)
        .gap_2()
        .px(px(6.))
        .py(px(3.))
        .round()
        .text_sm()
        .cursor_pointer()
        .child(motion::glow(alpha(theme::accent(), 0.35), theme::RADIUS))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .children(lead)
        .child(status_badge(status))
        .child(div().flex_none().max_w(relative(0.7)).truncate().child(name))
        .child(div().flex_1().min_w_0().truncate().text_xs().text_color(hex(INK)).child(dir))
}

fn ref_badge(r: &str) -> Div {
    let (label, bg, fg, outline) = if let Some(b) = r.strip_prefix("HEAD -> ") {
        (b.to_string(), hex(theme::accent()), hex(theme::WHITE), false)
    } else if r == "HEAD" {
        ("HEAD".into(), hex(theme::accent()), hex(theme::WHITE), false)
    } else if let Some(t) = r.strip_prefix("tag: ") {
        (t.to_string(), hex(theme::WARNING_SOFT), hex(theme::WARNING_STRONG), false)
    } else if r.contains('/') {
        (r.to_string(), alpha(theme::BLACK, 0.), hex(INK), true)
    } else {
        (r.to_string(), alpha(theme::accent(), 0.35), hex(INK), false)
    };
    div().flex_none().max_w(px(110.)).truncate().px(px(5.)).round_sm().text_size(px(theme::BADGE_SIZE)).line_height(px(16.)).bg(bg).text_color(fg).when(outline, |d| d.border_1().border_color(alpha(theme::accent(), 0.35))).child(label)
}

/// Paints one row of the graph.
fn graph(r: &Row, lanes: usize, head: bool) -> impl IntoElement {
    let width = lanes as f32 * LANE + 4.;
    // the segments to draw: (x1, y1, x2, y2, colour lane)
    let mid = ROW_H / 2.;
    let mut segs = Vec::new();
    for (i, h) in r.before.iter().enumerate() {
        let Some(h) = h else { continue };
        if *h == r.c.hash {
            segs.push((lane_x(i), 0., lane_x(r.col), mid, i));
        } else if let Some(j) = r.after.iter().position(|x| x.as_deref() == Some(h.as_str())) {
            segs.push((lane_x(i), 0., lane_x(j), ROW_H, j));
        }
    }
    for p in &r.c.parents {
        if let Some(k) = r.after.iter().position(|x| x.as_deref() == Some(p.as_str())) {
            segs.push((lane_x(r.col), mid, lane_x(k), ROW_H, k));
        }
    }
    let (dot_x, col) = (lane_x(r.col), r.col);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let o = bounds.origin;
            let p = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
            for &(x1, y1, x2, y2, c) in &segs {
                let mut b = PathBuilder::stroke(px(2.));
                b.move_to(p(x1, y1));
                if x1 == x2 {
                    b.line_to(p(x2, y2));
                } else {
                    let ym = (y1 + y2) / 2.;
                    b.cubic_bezier_to(p(x2, y2), p(x1, ym), p(x2, ym));
                }
                if let Ok(path) = b.build() {
                    window.paint_path(path, lane_color(c));
                }
            }
            let r = if head { 5. } else { 4. };
            let dot = Bounds::new(p(dot_x - r, mid - r), size(px(r * 2.), px(r * 2.)));
            let fill_c = if head { hex(SURFACE) } else { lane_color(col) };
            window.paint_quad(quad(dot, px(r), fill_c, px(2.), lane_color(col), BorderStyle::Solid));
        },
    )
    .flex_none()
    .w(px(width))
    .h(px(ROW_H))
}

pub struct GitPanel {
    rpc: Rpc,
    /// the repository shown, by its folder in the project; None until the host says which
    repo: Option<String>,
    repos: Vec<String>,
    /// goes up when another one is shown, so that answers about the last one don't count
    shown: usize,
    status: Option<Result<Status, String>>,
    log: Option<Result<Log, String>>,
    rows: Vec<Row>,
    limit: usize,
    selected: Option<String>,
    detail: Option<Result<Detail, String>>,
    copied: bool,
    gh: Option<GhState>,
    /// goes up with each question about it, so that only the last answer counts
    gh_asked: usize,
    gh_open: bool,
    gh_busy: bool,
    gh_error: String,
    preview: Option<Preview>,
    exclude: HashSet<String>,
    name: Entity<InputState>,
    /// the name last put there for you: another project's gets its own
    suggested: String,
    desc: Entity<InputState>,
    private: bool,
    gh_watch: Option<Task<()>>,
    signin: Option<Signing>,
    /// which publish steps are open (with gh_open)
    target: Target,
    remote_url: Entity<InputState>,
    remote_create: bool,
    /// redraws the remote box as you type: Add waits for an address
    _remote_typing: Subscription,
    commit: Option<CommitForm>,
    /// what the last commit or push did, until the next
    commit_note: Option<String>,
    scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    _tasks: Vec<Task<()>>,
}

/// Signing in to GitHub or GitLab, and where its card shows.
struct Signing {
    card: Entity<SignIn>,
    in_settings: bool,
    _sub: Subscription,
}

impl EventEmitter<GitEvent> for GitPanel {}

impl GitPanel {
    pub fn new(rpc: Rpc, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let desc = cx.new(|cx| InputState::new(window, cx).placeholder("Description (optional)"));
        let remote_url = cx.new(|cx| InputState::new(window, cx).placeholder("https://…, user@host:path or /srv/git/app.git"));
        let typing = cx.subscribe(&remote_url, |_, _, _: &InputEvent, cx| cx.notify());
        let mut this = Self {
            rpc,
            repo: None,
            repos: Vec::new(),
            shown: 0,
            status: None,
            log: None,
            rows: Vec::new(),
            limit: FIRST_COMMITS,
            selected: None,
            detail: None,
            copied: false,
            gh: None,
            gh_asked: 0,
            gh_open: false,
            gh_busy: false,
            gh_error: String::new(),
            preview: None,
            exclude: HashSet::new(),
            name,
            suggested: String::new(),
            desc,
            private: !crate::settings::get(cx).github.public,
            gh_watch: None,
            signin: None,
            target: Target::GitHub,
            remote_url,
            remote_create: true,
            _remote_typing: typing,
            commit: None,
            commit_note: None,
            scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            _tasks: Vec::new(),
        };
        this.refresh_changes(cx);
        this.refresh_github(cx);
        this
    }

    fn spawn(&mut self, f: impl AsyncFnOnce(WeakEntity<Self>, &mut AsyncApp) + 'static, cx: &mut Context<Self>) {
        self._tasks.retain(|t| !t.is_ready());
        self._tasks.push(cx.spawn(f));
    }

    // ---- which repository ------------------------------------------------------

    /// A question to the host, about the repository shown.
    fn about(&self, mut question: Value) -> Value {
        if let (Some(repo), Some(q)) = (&self.repo, question.as_object_mut()) {
            q.insert("repo".into(), json!(repo));
        }
        question
    }

    /// The folder in the project whose repository is shown, if it isn't the project's own.
    pub fn place(&self) -> Option<&str> {
        self.repo.as_deref().filter(|r| !r.is_empty())
    }

    /// Nothing of the last repository stays: not what was on its way either.
    fn leave_for(&mut self, repo: String) {
        self.repo = Some(repo);
        self.shown += 1;
        self.gh_asked += 1;
        (self.status, self.log, self.gh) = (None, None, None);
        self.rows.clear();
        self.limit = FIRST_COMMITS;
        (self.selected, self.detail) = (None, None);
        (self.commit, self.commit_note) = (None, None);
        (self.gh_open, self.gh_watch) = (false, None);
        self.gh_error.clear();
        self.preview = None;
        self.exclude.clear();
    }

    /// Shows another of the project's repositories.
    pub(crate) fn show_repo(&mut self, repo: String, cx: &mut Context<Self>) {
        if self.repo.as_ref() == Some(&repo) || self.must_stay() {
            return;
        }
        self.leave_for(repo);
        self.refresh_all(cx);
        cx.notify();
    }

    /// A commit being written, or something on its way to the remote: that's about this one.
    fn must_stay(&self) -> bool {
        self.commit.is_some() || self.gh_busy
    }

    /// Takes the host's answer on what changed. It says which repository that's about: the
    /// one to start with, or what's left when the one shown was deleted.
    fn take_status(&mut self, res: Result<Status, String>, cx: &mut Context<Self>) {
        if let Ok(s) = &res {
            self.repos = s.repos.clone();
            match (&self.repo, &s.at) {
                (None, at) => self.repo = at.clone(),
                (Some(shown), Some(at)) if shown != at => {
                    self.leave_for(at.clone());
                    self.refresh_history(cx);
                    self.refresh_github(cx);
                }
                _ => {}
            }
        }
        self.status = Some(res);
        cx.emit(GitEvent::Count(self.count()));
        cx.notify();
    }

    /// A changed file's path as its repository has it: the folder that's in is above the list.
    fn short<'a>(&self, path: &'a str) -> &'a str {
        self.place().and_then(|r| path.strip_prefix(r)?.strip_prefix('/')).unwrap_or(path)
    }

    /// Which repository this is, where that isn't plain: a list to choose from with several,
    /// its folder's name with one inside the project.
    fn repo_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.repo.clone()?;
        if self.repos.len() > 1 {
            let (view, repos, stay) = (cx.entity().downgrade(), self.repos.clone(), self.must_stay());
            let button = buttons::dropdown("git-repo", cx)
                .debug_selector(|| "git-repo".into())
                .w_full()
                .label(format!("Repository: {}", repo_label(&shown)))
                .disabled(stay)
                .tooltip(if stay { "Finish or cancel what you're doing in this one first" } else { "Which of the repositories in this project to show" })
                .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                    for repo in &repos {
                        let (view, r) = (view.clone(), repo.clone());
                        menu = menu.item(PopupMenuItem::new(repo_label(repo)).checked(*repo == shown).on_click(move |_, _, cx| {
                            // the window may have closed with the menu open
                            let _ = view.update(cx, |this, cx| this.show_repo(r.clone(), cx));
                        }));
                    }
                    menu.scrollable(true).max_h(px(420.))
                });
            return Some(div().mb_2().child(button).into_any_element());
        }
        let place = self.place()?.to_string();
        let tip: SharedString = format!("The folder you opened isn't a repository itself: this is the one in {place}").into();
        Some(
            h_flex()
                .id("git-place")
                .debug_selector(|| "git-place".into())
                .gap(px(6.))
                .px_2()
                .pb_2()
                .text_sm()
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .child(extra_icon(gpui_kit::assets::IconName::GitBranch))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(place))
                .into_any_element(),
        )
    }

    /// The checked-out branch, when this is a repository.
    pub fn branch(&self) -> Option<String> {
        match &self.status {
            Some(Ok(s)) if s.repo && !s.branch.is_empty() => Some(s.branch.clone()),
            _ => None,
        }
    }

    pub fn count(&self) -> usize {
        match &self.status {
            Some(Ok(s)) => s.changes.len(),
            _ => 0,
        }
    }

    /// What there is to do, for the menus.
    pub(crate) fn can(&self) -> Can {
        let Some(Ok(s)) = &self.status else { return Can::default() };
        Can { commit: s.repo && !s.changes.is_empty(), push: s.repo && s.remote && s.ahead > 0, publish: !s.remote && s.problem.is_empty(), open: s.repo && s.remote }
    }

    pub(crate) fn changed(&self, path: &str) -> bool {
        self.changes().iter().any(|c| c.path == path)
    }

    /// ↺ for the file at `path`.
    pub(crate) fn discard(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.changes().iter().find(|c| c.path == path).cloned() {
            self.revert(c, window, cx);
        }
    }

    /// The repository's page in the browser, asking the host where that is.
    pub(crate) fn open_page(&mut self, cx: &mut Context<Self>) {
        let (rpc, question) = (self.rpc.clone(), self.about(json!({})));
        self.spawn(
            async move |this, cx| {
                let res = rpc.get::<GhState>("git.github", question).await;
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(s) if s.url.starts_with("https://") => cx.open_url(&s.url),
                        Ok(_) => this.commit_note = Some("This project's remote has no web page.".into()),
                        Err(e) => this.commit_note = Some(e),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Everything: the changed files, the graph, GitHub.
    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        self.refresh_changes(cx);
        self.refresh_history(cx);
        self.refresh_github(cx);
    }

    pub fn refresh_changes(&mut self, cx: &mut Context<Self>) {
        let (rpc, question, shown) = (self.rpc.clone(), self.about(json!({})), self.shown);
        self.spawn(
            async move |this, cx| {
                let res = rpc.get::<Status>("git.status", question).await;
                let _ = this.update(cx, |this, cx| {
                    if this.shown == shown {
                        this.take_status(res, cx);
                    }
                });
            },
            cx,
        );
    }

    pub fn refresh_history(&mut self, cx: &mut Context<Self>) {
        let (rpc, question, shown) = (self.rpc.clone(), self.about(json!({ "limit": self.limit })), self.shown);
        self.spawn(
            async move |this, cx| {
                let res = rpc.get::<Log>("git.log", question).await;
                let _ = this.update(cx, |this, cx| {
                    if this.shown != shown {
                        return;
                    }
                    if let Ok(log) = &res {
                        this.rows = layout(&log.commits);
                        if this.selected.as_ref().is_some_and(|s| !log.commits.iter().any(|c| c.hash == *s)) {
                            this.selected = None;
                            this.detail = None;
                        }
                    }
                    this.log = Some(res);
                    cx.notify();
                });
            },
            cx,
        );
    }

    pub fn refresh_github(&mut self, cx: &mut Context<Self>) {
        let (rpc, question) = (self.rpc.clone(), self.about(json!({})));
        self.gh_asked += 1;
        let asked = self.gh_asked;
        self.spawn(
            async move |this, cx| {
                // an older raylithd has none: no card
                let res = rpc.get::<GhState>("git.github", question).await.ok();
                let _ = this.update(cx, |this, cx| {
                    if this.gh_asked == asked {
                        this.gh = res;
                        cx.notify();
                    }
                });
            },
            cx,
        );
    }

    /// Where it lives now that it's been changed: what was asked before that is out of
    /// date, whenever the answer comes.
    fn lives_at(&mut self, s: GhState) {
        self.gh_asked += 1;
        self.gh = Some(s);
    }

    fn select(&mut self, hash: String, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&hash) {
            self.selected = None;
            self.detail = None;
            cx.notify();
            return;
        }
        self.selected = Some(hash.clone());
        self.detail = None;
        self.copied = false;
        cx.notify();
        let (rpc, question) = (self.rpc.clone(), self.about(json!({ "hash": hash })));
        self.spawn(
            async move |this, cx| {
                let res = rpc.get::<Detail>("git.commit", question).await;
                let _ = this.update(cx, |this, cx| {
                    if this.selected.as_ref() == Some(&hash) {
                        this.detail = Some(res);
                        cx.notify();
                    }
                });
            },
            cx,
        );
    }

    /// ↺: a changed file back to HEAD, or a new one deleted, after asking.
    fn revert(&mut self, c: Change, window: &mut Window, cx: &mut Context<Self>) {
        let new = c.status == "?" || c.status == "A";
        let what = if new { format!("Delete the new file {}?", c.path) } else { format!("Discard all changes to {}?", c.path) };
        let answer = window.prompt(PromptLevel::Warning, &what, Some("This can't be undone."), &[if new { "Delete" } else { "Discard" }, "Cancel"], cx);
        let rpc = self.rpc.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let res = rpc.call("git.revert", json!({ "path": c.path })).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(e) = res {
                    drop(window.prompt(PromptLevel::Critical, &e, None, &["OK"], cx));
                }
                this.refresh_changes(cx);
            });
        });
        self._tasks.push(task);
    }

    // ---- GitHub --------------------------------------------------------------

    /// Runs `cmd` in the terminal, then watches git.github until `done` (10 minutes at most).
    fn in_terminal(&mut self, cmd: String, done: fn(&GhState) -> bool, cx: &mut Context<Self>) {
        self.gh_error.clear();
        cx.emit(GitEvent::RunInTerminal(cmd));
        let (rpc, question) = (self.rpc.clone(), self.about(json!({})));
        self.gh_watch = Some(cx.spawn(async move |this, cx| {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(600) {
                smol::Timer::after(Duration::from_secs(3)).await;
                let Ok(s) = rpc.get::<GhState>("git.github", question.clone()).await else { continue };
                let finished = done(&s);
                if this
                    .update(cx, |this, cx| {
                        this.lives_at(s);
                        cx.notify();
                    })
                    .is_err()
                    || finished
                {
                    return;
                }
            }
        }));
        cx.notify();
    }

    /// Opens the steps for `target`: publishing there, or adding a remote.
    pub(crate) fn start_publish(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.gh_open = true;
        self.target = target;
        self.gh_error.clear();
        let Some(s) = self.gh.clone() else { return };
        if target == Target::Remote {
            self.remote_url.read(cx).focus_handle(cx).focus(window, cx);
            cx.notify();
            return;
        }
        let typed = self.name.read(cx).value();
        if typed.is_empty() || typed == self.suggested {
            self.suggested = s.name.clone();
            self.name.update(cx, |i, cx| i.set_value(s.name.clone(), window, cx));
        }
        cx.notify();
        if !s.has_commits {
            self.preview = None;
            let (rpc, question, shown) = (self.rpc.clone(), self.about(json!({})), self.shown);
            self.spawn(
                async move |this, cx| {
                    let res = rpc.get::<Preview>("git.preview", question).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.shown != shown {
                            return;
                        }
                        match res {
                            Ok(p) => {
                                // all left out unless you tick them back in
                                this.exclude = p.warnings.iter().map(|w| w.path.clone()).collect();
                                this.preview = Some(p);
                            }
                            Err(e) => this.gh_error = e,
                        }
                        cx.notify();
                    });
                },
                cx,
            );
        }
    }

    fn publish(&mut self, cx: &mut Context<Self>) {
        if self.gh_busy {
            return;
        }
        self.gh_busy = true;
        self.gh_error.clear();
        cx.notify();
        let params = self.about(json!({
            "name": self.name.read(cx).value().trim(),
            "private": self.private,
            "description": self.desc.read(cx).value().to_string(),
            "exclude": self.exclude.iter().collect::<Vec<_>>(),
            "include": self.preview.as_ref().map(|p| p.wanted(&self.exclude)).unwrap_or_default(),
            "branch": crate::settings::get(cx).github.branch(),
            "forge": if self.target == Target::GitLab { "gitlab" } else { "github" },
        }));
        let rpc = self.rpc.clone();
        self.spawn(
            async move |this, cx| {
                let res = rpc.get::<GhState>("git.publish", params).await;
                let _ = this.update(cx, |this, cx| {
                    this.gh_busy = false;
                    match res {
                        Ok(s) => {
                            this.lives_at(s);
                            this.gh_open = false;
                            cx.emit(GitEvent::Published);
                            this.refresh_changes(cx);
                            this.refresh_history(cx);
                        }
                        Err(e) => this.gh_error = e,
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Add a remote: origin, at the address typed (made a repository first if
    /// need be). A folder on this host can be made an empty repository.
    fn add_remote(&mut self, cx: &mut Context<Self>) {
        let url = self.remote_url.read(cx).value().trim().to_string();
        if self.gh_busy || url.is_empty() {
            return;
        }
        self.gh_busy = true;
        self.gh_error.clear();
        cx.notify();
        let params = self.about(json!({ "url": url, "create": self.remote_create && local_path(&url), "branch": crate::settings::get(cx).github.branch() }));
        let rpc = self.rpc.clone();
        self.spawn(
            async move |this, cx| {
                let res = rpc.get::<GhState>("git.addRemote", params).await;
                let _ = this.update(cx, |this, cx| {
                    this.gh_busy = false;
                    match res {
                        Ok(s) => {
                            this.lives_at(s);
                            this.gh_open = false;
                            cx.emit(GitEvent::Published);
                            this.refresh_changes(cx);
                            this.refresh_history(cx);
                        }
                        Err(e) => this.gh_error = e,
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Above the changes: where the repository lives (GitHub, GitLab or a
    /// server of its own), or, with no remote, the ways to give it one.
    fn repo_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.gh.as_ref()?;
        // inside a bigger repository: that one's business
        if !s.top.is_empty() {
            return None;
        }
        if let Some(card) = self.signing(false) {
            return Some(div().mb_2().child(card).into_any_element());
        }
        Some(if !s.slug.is_empty() {
            remote_link(s)
        } else if !s.remote.is_empty() {
            remote_row(s)
        } else if !self.gh_open {
            self.offer(s, cx)
        } else if self.target == Target::Remote {
            self.remote_form(cx)
        } else if !s.cli(self.target).installed {
            self.needs_cli(s, cx)
        } else if !s.cli(self.target).logged_in {
            self.needs_login(cx)
        } else {
            self.publish_form(s, cx)
        })
    }

    /// Settings' Git page for this project: where it lives and who you are
    /// there, with links; with no remote, the ways to give it one.
    pub fn repo_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let row = |name: &'static str, value: AnyElement| {
            h_flex().gap_4().py_2().justify_between().child(div().flex_none().text_sm().font_weight(FontWeight::SEMIBOLD).child(name)).child(h_flex().min_w_0().justify_end().child(value))
        };
        let text = |t: String| div().min_w_0().truncate().text_sm().child(t).into_any_element();
        let mono = |t: String| div().min_w_0().truncate().text_xs().font_family(theme::mono(cx)).child(t).into_any_element();
        let dim = |t: String| div().text_xs().text_color(hex(theme::CHROME)).child(t);
        if let Some(Ok(s)) = &self.status
            && !s.problem.is_empty()
        {
            return div().text_xs().text_color(hex(theme::CHROME)).child(theme::copyable("git-page-problem", s.problem.clone())).into_any_element();
        }
        let Some(s) = self.gh.as_ref() else { return dim("Looking at this project's repository…".into()).into_any_element() };
        let page = v_flex().children(self.signing(true).map(|card| div().pb_2().child(card))).children(self.place().map(|p| row("Folder", mono(p.to_string()))));
        if !s.top.is_empty() {
            return page.child(dim(format!("This folder is inside the repository at {}: its settings are that repository's.", s.top))).into_any_element();
        }
        let branch = self.branch().map(|b| row("Branch", text(b)));
        let gitlab = s.forge == "gitlab";
        if !s.slug.is_empty() {
            let (site, t) = if gitlab { ("GitLab", Target::GitLab) } else { ("GitHub", Target::GitHub) };
            let url = s.url.clone();
            let link = |id: &'static str, label: String, path: &'static str| {
                let to = format!("{url}{path}");
                let b = if path.is_empty() { buttons::main(id) } else { buttons::other(id, cx) };
                b.label(label).on_click(move |_, _, cx| cx.open_url(&to))
            };
            let links = if gitlab {
                [("git-page-2", "Merge requests ↗", "/-/merge_requests"), ("git-page-3", "Issues ↗", "/-/issues"), ("git-page-4", "Pipelines ↗", "/-/pipelines")]
            } else {
                [("git-page-2", "Pull requests ↗", "/pulls"), ("git-page-3", "Issues ↗", "/issues"), ("git-page-4", "Actions ↗", "/actions")]
            };
            let mut buttons = h_flex().flex_wrap().gap_2().pt_2().child(link("git-page-open", format!("Open on {site} ↗"), ""));
            for (id, label, path) in links {
                buttons = buttons.child(link(id, label.into(), path));
            }
            return page
                .child(row(if gitlab { "Project" } else { "Repository" }, text(s.slug.clone())))
                .child(row("Remote", mono(s.remote.clone())))
                .children(branch)
                .child(row(if gitlab { "GitLab account" } else { "GitHub account" }, self.account(s, t, cx)))
                .child(buttons)
                .into_any_element();
        }
        if !s.remote.is_empty() {
            return page
                .child(row("Remote", mono(s.remote.clone())))
                .children(branch)
                .child(dim("A git server of its own: Commit & Push in Changes goes there, signed in as your git and ssh setup on this host says.".into()))
                .into_any_element();
        }
        let what = if s.repo { "A git repository with nowhere to push to yet." } else { "Not a git repository yet: publishing or adding a remote makes it one." };
        let (github, gitlab) = (self.account(s, Target::GitHub, cx), self.account(s, Target::GitLab, cx));
        let start = |id: &'static str, label: &'static str, t: Target| {
            let b = if t == Target::GitHub { buttons::main(id) } else { buttons::other(id, cx) };
            b.label(label).on_click(cx.listener(move |this, _, window, cx| {
                this.start_publish(t, window, cx);
                cx.emit(GitEvent::ShowPublish);
            }))
        };
        page.child(dim(what.into()))
            .child(row("GitHub account", github))
            .child(row("GitLab account", gitlab))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .pt_2()
                    .child(start("git-page-github", "Publish to GitHub…", Target::GitHub))
                    .child(start("git-page-gitlab", "Publish to GitLab…", Target::GitLab))
                    .child(start("git-page-remote", "Add a remote…", Target::Remote)),
            )
            .child(dim("GitHub and GitLab go through their own command-line tools (gh, glab) on this host. The steps open in the Changes tab.".into()).pt_2())
            .into_any_element()
    }

    /// Who you are on GitHub or GitLab, or the button that gets you there.
    fn account(&self, s: &GhState, t: Target, cx: &mut Context<Self>) -> AnyElement {
        let cli = s.cli(t);
        let id = |what: &str| SharedString::from(format!("git-page-{what}-{}", t.tool()));
        if !cli.installed {
            let cmd = cli.install_cmd.clone();
            if cmd.is_empty() {
                let page = t.install_page();
                return buttons::other(id("how"), cx).label(format!("How to install {} ↗", t.tool())).on_click(move |_, _, cx| cx.open_url(page)).into_any_element();
            }
            return buttons::other(id("install"), cx).label(format!("Install {} CLI", t.site())).on_click(cx.listener(move |this, _, _, cx| this.in_terminal(cmd.clone(), t.installed(), cx))).into_any_element();
        }
        if !cli.logged_in {
            return self.login_button(id("login"), t, true, cx).into_any_element();
        }
        let who = if cli.user.is_empty() { "Signed in".to_string() } else { cli.user.clone() };
        let on = if t == Target::GitLab && s.gitlab_host != "gitlab.com" && !s.gitlab_host.is_empty() { format!("{who} on {}", s.gitlab_host) } else { who };
        div().min_w_0().truncate().text_sm().child(on).into_any_element()
    }

    fn gh_cancel(&self, cx: &mut Context<Self>) -> Button {
        buttons::other("gh-cancel", cx).label("Cancel").on_click(cx.listener(|this, _, _, cx| {
            this.gh_open = false;
            this.gh_watch = None;
            cx.notify();
        }))
    }

    fn gh_err(&self) -> Option<Div> {
        (!self.gh_error.is_empty()).then(|| div().text_xs().text_color(hex(theme::DANGER_LIGHT)).child(theme::copyable("gh-error", self.gh_error.clone())))
    }

    /// No remote: the ways to give it one.
    fn offer(&self, s: &GhState, cx: &mut Context<Self>) -> AnyElement {
        let what = if s.repo {
            "Somewhere to push this repository: a new GitHub repository or GitLab project, or a git server of your own."
        } else {
            "Somewhere to keep this folder: Raylith makes it a git repository with a first commit, then a new GitHub repository or GitLab project, and pushes it. Or add a git server of your own."
        };
        let start = |id: &'static str, label: &'static str, t: Target, primary: bool| {
            let b = if primary { buttons::main(id) } else { buttons::other(id, cx) };
            b.label(label).on_click(cx.listener(move |this, _, window, cx| this.start_publish(t, window, cx)))
        };
        gh_card()
            .debug_selector(|| "git-offer".into())
            .child(card_title(extra_icon(gpui_kit::assets::IconName::GitBranch), "Not shared anywhere yet"))
            .child(gh_note(what))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(start("gh-start", "Publish to GitHub…", Target::GitHub, true))
                    .child(start("gl-start", "Publish to GitLab…", Target::GitLab, false))
                    .child(start("remote-start", "Add a remote…", Target::Remote, false)),
            )
            .into_any_element()
    }

    /// gh or glab isn't on this host: install it in the terminal (or say where to get it).
    fn needs_cli(&self, s: &GhState, cx: &mut Context<Self>) -> AnyElement {
        let t = self.target;
        let cmd = s.cli(t).install_cmd.clone();
        let action = if cmd.is_empty() {
            let page = t.install_page();
            buttons::main("gh-how").label(format!("How to install {} ↗", t.tool())).on_click(move |_, _, cx| cx.open_url(page))
        } else {
            let c = cmd.clone();
            buttons::main("gh-install").label(format!("Install {} CLI", t.site())).on_click(cx.listener(move |this, _, _, cx| this.in_terminal(c.clone(), t.installed(), cx)))
        };
        gh_card()
            .child(card_title(forge_icon(t), format!("Needs the {} CLI", t.site())))
            .child(gh_note(format!("Publishing uses {}'s own command-line tool ({}) on this host, signed in to your account.", t.site(), t.tool())))
            .child(h_flex().gap(px(6.)).child(action).child(self.gh_cancel(cx)))
            .when(!cmd.is_empty(), |d| d.child(div().px_2().py_1().round().bg(hex(theme::INK)).font_family(theme::mono(cx)).text_xs().child(cmd)))
            .children(self.gh_err())
            .into_any_element()
    }

    /// gh or glab isn't signed in.
    fn needs_login(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.target;
        gh_card()
            .child(card_title(forge_icon(t), format!("Sign in to {}", t.site())))
            .child(gh_note(format!("Once on this host. It opens {}'s page in your browser, and git pushes with the same sign-in.", t.site())))
            .child(h_flex().gap(px(6.)).child(self.login_button("gh-login".into(), t, false, cx)).child(self.gh_cancel(cx)))
            .children(self.gh_err())
            .into_any_element()
    }

    fn login_button(&self, id: SharedString, t: Target, in_settings: bool, cx: &mut Context<Self>) -> Button {
        let selector = id.to_string();
        // in settings it's beside others; in Changes it's what the card is for
        let b = if in_settings { buttons::other(id, cx) } else { buttons::main(id) };
        b.debug_selector(move || selector).label(format!("Sign in to {}", t.site())).on_click(cx.listener(move |this, _, _, cx| this.sign_in(t, in_settings, cx)))
    }

    /// Signs in to `t`: a card in Changes, or on settings' Git page, takes you through it.
    fn sign_in(&mut self, t: Target, in_settings: bool, cx: &mut Context<Self>) {
        let Some(s) = &self.gh else { return };
        let site = if t == Target::GitLab { Site::GitLab(s.gitlab_host.clone()) } else { Site::GitHub };
        if let Some(old) = self.signin.take() {
            old.card.update(cx, |s, _| s.stop());
        }
        self.gh_error.clear();
        let rpc = self.rpc.clone();
        let card = cx.new(|cx| SignIn::new(rpc, site, "this host".into(), false, cx));
        let _sub = cx.subscribe(&card, move |this, _, ev: &SignInEvent, cx| {
            this.signin = None;
            match ev {
                SignInEvent::Done => this.refresh_github(cx),
                SignInEvent::Cancelled => {}
                SignInEvent::Unsupported => {
                    if let Some(cmd) = this.gh.as_ref().map(|s| s.cli(t).login_cmd.clone()) {
                        this.in_terminal(cmd, t.signed_in(), cx);
                    }
                }
            }
            cx.notify();
        });
        self.signin = Some(Signing { card, in_settings, _sub });
        cx.notify();
    }

    fn signing(&self, in_settings: bool) -> Option<Entity<SignIn>> {
        self.signin.as_ref().filter(|s| s.in_settings == in_settings).map(|s| s.card.clone())
    }

    /// The publish form: name, description, private or public, what goes in, Create.
    fn publish_form(&self, s: &GhState, cx: &mut Context<Self>) -> AnyElement {
        let t = self.target;
        let cli = s.cli(t);
        let at = if t == Target::GitLab { format!(" at {}", s.gitlab_host) } else { String::new() };
        let who = if cli.user.is_empty() { at } else { format!(" (on {}{at})", cli.user) };
        let can = !self.gh_busy && (s.has_commits || self.preview.is_some());
        let what = if t == Target::GitLab { "Create project" } else { "Create repository" };
        let create = buttons::main("gh-create").disabled(!can).label(if self.gh_busy { "Publishing…" } else { what }).on_click(cx.listener(|this, _, _, cx| this.publish(cx)));
        let radio = |id: &'static str, private: bool, label: &'static str| {
            Radio::new(id).checked(self.private == private).label(label).on_click(cx.listener(move |this, _, _, cx| {
                this.private = private;
                cx.notify();
            }))
        };
        gh_card()
            .child(card_title(forge_icon(t), format!("Publish to {}", t.site())))
            .child(v_flex().gap_1().child(gh_note(format!("{} name{who}", if t == Target::GitLab { "Project" } else { "Repository" }))).child(theme::field(Input::new(&self.name).small())))
            .child(theme::field(Input::new(&self.desc).small()))
            .child(v_flex().gap_1().child(radio("gh-private", true, "Private: only you and people you invite")).child(radio("gh-public", false, "Public: anyone can see it")))
            .child(self.gh_files(s, cx))
            .children(self.gh_err())
            .child(h_flex().gap(px(6.)).child(create).child(self.gh_cancel(cx)))
            .into_any_element()
    }

    /// Add a remote: its address, and for a folder on this host, whether to make it.
    fn remote_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let url = self.remote_url.read(cx).value().trim().to_string();
        let local = local_path(&url);
        let add = buttons::main("remote-add").disabled(self.gh_busy || url.is_empty()).label(if self.gh_busy { "Adding…" } else { "Add remote" }).on_click(cx.listener(|this, _, _, cx| this.add_remote(cx)));
        let make = Checkbox::new("remote-create").checked(self.remote_create).label("Make an empty repository there if there isn't one").on_click(cx.listener(|this, on: &bool, _, cx| {
            this.remote_create = *on;
            cx.notify();
        }));
        gh_card()
            .debug_selector(|| "remote-form".into())
            .child(card_title(extra_icon(gpui_kit::assets::IconName::Server), "Add a remote"))
            .child(gh_note("Where Commit & Push sends your commits: a git server's address (https://…, ssh://… or user@host:path), or a folder on this host. It's added as origin."))
            .child(theme::field(Input::new(&self.remote_url).small().font_family(theme::mono(cx))))
            .when(local, |d| d.child(make))
            .children(self.gh_err())
            .child(h_flex().gap(px(6.)).child(add).child(self.gh_cancel(cx)))
            .into_any_element()
    }

    /// What the first commit holds, with files that look out of place to leave out.
    fn gh_files(&self, s: &GhState, cx: &mut Context<Self>) -> AnyElement {
        if s.has_commits {
            return gh_note("Pushes your commits as they are. Uncommitted changes stay here until you commit them.").into_any_element();
        }
        let Some(p) = &self.preview else {
            return gh_note("Looking at what the first commit would include…").into_any_element();
        };
        let size = if p.bytes > 0 { format!(", {}", mb(p.bytes)) } else { String::new() };
        let tail = if p.warnings.is_empty() { "." } else { ". These look like they don't belong in a shared repository; ticked ones are left out (added to .gitignore):" };
        let mut list = v_flex().gap_1().child(gh_note(format!("First commit: {} file{}{size}{tail}", p.files, if p.files == 1 { "" } else { "s" })));
        for (k, w) in p.warnings.iter().enumerate() {
            list = list.child(self.gh_warning(k, w, cx));
        }
        if p.more > 0 {
            list = list.child(gh_note(format!("And {} more like these, all left out. If one should go up after all, commit it afterwards.", p.more)));
        }
        ScrollBox::new("gh-preview", px(180.), list).into_any_element()
    }

    /// One file the first commit may leave out: ticked means left out.
    fn gh_warning(&self, k: usize, w: &Warning, cx: &mut Context<Self>) -> Div {
        let path = w.path.clone();
        let why = if w.size > 0 { format!("{}, {}", w.why, mb(w.size)) } else { w.why.clone() };
        let check = Checkbox::new(("gh-warn", k)).checked(self.exclude.contains(&w.path)).disabled(w.block).on_click(cx.listener(move |this, on: &bool, _, cx| {
            if *on {
                this.exclude.insert(path.clone());
            } else {
                this.exclude.remove(&path);
            }
            cx.notify();
        }));
        h_flex()
            .gap(px(6.))
            .items_start()
            .child(check)
            .child(v_flex().min_w_0().child(div().truncate().font_family(theme::mono(cx)).text_xs().child(w.path.clone())).child(gh_note(why)))
    }

    // ---- committing ------------------------------------------------------------

    fn changes(&self) -> &[Change] {
        match &self.status {
            Some(Ok(s)) => &s.changes,
            _ => &[],
        }
    }

    /// Opens the commit box, every changed file ticked.
    pub(crate) fn start_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8).placeholder("What changed, and why"));
        message.read(cx).focus_handle(cx).focus(window, cx);
        let _typing = cx.subscribe(&message, |_, _, _: &InputEvent, cx| cx.notify());
        let who = matches!(&self.status, Some(Ok(s)) if !s.identity).then(|| {
            let name = cx.new(|cx| InputState::new(window, cx).placeholder("Your name"));
            let email = cx.new(|cx| InputState::new(window, cx).placeholder("Your email"));
            (name, email)
        });
        self.commit = Some(CommitForm { message, skip: HashSet::new(), busy: false, error: String::new(), who, _typing });
        self.commit_note = None;
        cx.notify();
    }

    pub(crate) fn cancel_commit(&mut self, cx: &mut Context<Self>) {
        self.commit = None;
        cx.notify();
    }

    pub(crate) fn tick(&mut self, path: String, on: bool, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.commit {
            if on {
                f.skip.remove(&path);
            } else {
                f.skip.insert(path);
            }
            cx.notify();
        }
    }

    #[cfg(test)]
    pub(crate) fn set_commit_message(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &self.commit {
            f.message.update(cx, |m, cx| m.set_value(text.to_string(), window, cx));
        }
    }

    /// The ticked files, a rename's old path with it.
    fn ticked(&self) -> Vec<String> {
        let Some(f) = &self.commit else { return vec![] };
        let mut paths = Vec::new();
        for c in self.changes().iter().filter(|c| !f.skip.contains(&c.path)) {
            paths.push(c.path.clone());
            paths.extend(c.old.clone());
        }
        paths
    }

    /// Commits the ticked files with the message, and pushes them with `push`.
    fn commit(&mut self, push: bool, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.ticked();
        let repo = self.repo.clone();
        let Some(f) = &mut self.commit else { return };
        if f.busy {
            return;
        }
        let message = f.message.read(cx).value().trim().to_string();
        let (name, email) = f.who.as_ref().map(|(n, e)| (n.read(cx).value().trim().to_string(), e.read(cx).value().trim().to_string())).unwrap_or_default();
        // as the buttons are: nothing to do without a message and a file
        if message.is_empty() || paths.is_empty() {
            return;
        }
        f.busy = true;
        f.error.clear();
        cx.notify();
        let rpc = self.rpc.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let res = rpc.get::<Committed>("git.commitChanges", json!({ "repo": repo, "message": message, "paths": paths, "push": push, "name": name, "email": email })).await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(done) => {
                        this.commit = None;
                        this.commit_note = Some(match (done.pushed.is_empty(), done.push_error.is_empty()) {
                            (false, _) => format!("Committed {} and pushed to {}.", done.hash, done.pushed),
                            (true, false) => format!("Committed {}, but it wasn't pushed: {}", done.hash, done.push_error),
                            _ => format!("Committed {}.", done.hash),
                        });
                        this.refresh_changes(cx);
                        this.refresh_history(cx);
                    }
                    Err(e) => {
                        if let Some(f) = &mut this.commit {
                            f.busy = false;
                            f.error = e;
                        }
                    }
                }
                cx.notify();
            });
        });
        self._tasks.push(task);
    }

    /// Pushes the commits not on the remote yet.
    pub(crate) fn push(&mut self, cx: &mut Context<Self>) {
        self.commit_note = Some("Pushing…".into());
        cx.notify();
        let (rpc, question, shown) = (self.rpc.clone(), self.about(json!({})), self.shown);
        self.spawn(
            async move |this, cx| {
                let res = rpc.get::<Committed>("git.push", question).await;
                let _ = this.update(cx, |this, cx| {
                    if this.shown != shown {
                        return;
                    }
                    this.commit_note = Some(match res {
                        Ok(done) => format!("Pushed to {}.", done.pushed),
                        Err(e) => e,
                    });
                    this.refresh_changes(cx);
                    this.refresh_history(cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Above the changed files: Commit (or Push, with only commits to send), or the commit box.
    fn commit_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Ok(s)) = &self.status else { return None };
        if !s.repo {
            return None;
        }
        let note = self.commit_note.clone().map(|n| div().px(px(6.)).pb_2().text_xs().text_color(hex(INK)).child(n));
        if let Some(f) = &self.commit {
            let n = s.changes.len();
            let k = n - s.changes.iter().filter(|c| f.skip.contains(&c.path)).count();
            let can = !f.busy && k > 0 && !f.message.read(cx).value().trim().is_empty();
            let label = |push: bool| match (f.busy, push) {
                (true, _) => "Committing…",
                (false, true) => "Commit & Push",
                (false, false) => "Commit",
            };
            let go = |id: &'static str, push: bool, primary: bool| {
                let b = if primary { buttons::main(id) } else { buttons::other(id, cx) };
                b.disabled(!can).label(label(push)).on_click(cx.listener(move |this, _, window, cx| this.commit(push, window, cx)))
            };
            let buttons = if s.remote { h_flex().flex_wrap().gap(px(6.)).child(go("commit-push", true, true)).child(go("commit-only", false, false)) } else { h_flex().gap(px(6.)).child(go("commit-only", false, true)) };
            let cancel = buttons::other("commit-cancel", cx).label("Cancel").on_click(cx.listener(|this, _, _, cx| this.cancel_commit(cx)));
            let which = if k == n { format!("All {n} changed file{} below.", if n == 1 { "" } else { "s" }) } else { format!("{k} of {n} files below: untick any to leave it out.") };
            let error = (!f.error.is_empty()).then(|| div().text_xs().text_color(hex(theme::DANGER_SOFT)).child(theme::copyable("commit-error", f.error.clone())));
            return Some(
                gh_card()
                    .debug_selector(|| "commit-form".into())
                    .child(h_flex().gap(px(6.)).font_weight(FontWeight::SEMIBOLD).child("Commit").when(!s.branch.is_empty(), |d| d.child(div().font_weight(FontWeight::NORMAL).text_xs().text_color(hex(INK_DIM)).child(format!("on {}", s.branch)))))
                    .child(div().text_color(hex(theme::INK)).bg(hex(theme::WHITE)).round().child(theme::field(Textarea::new(&f.message))))
                    .children(f.who.as_ref().map(|(name, email)| {
                        v_flex()
                            .gap_1()
                            .child(gh_note("Git doesn't know who you are here. These are kept in this repository's settings; left empty, your GitHub or GitLab account is used."))
                            .child(h_flex().gap(px(6.)).child(div().flex_1().child(theme::field(Input::new(name).small()))).child(div().flex_1().child(theme::field(Input::new(email).small()))))
                    }))
                    .child(gh_note(which))
                    .children(error)
                    .child(buttons.child(cancel))
                    .into_any_element(),
            );
        }
        let button = if !s.changes.is_empty() {
            Some(buttons::main("commit").w_full().label("Commit").on_click(cx.listener(|this, _, window, cx| this.start_commit(window, cx))))
        } else if s.ahead > 0 {
            let label = format!("Push {} commit{}", s.ahead, if s.ahead == 1 { "" } else { "s" });
            Some(buttons::main("push").w_full().label(label).on_click(cx.listener(|this, _, _, cx| this.push(cx))))
        } else {
            None
        };
        if button.is_none() && note.is_none() {
            return None;
        }
        Some(v_flex().children(button.map(|b| div().debug_selector(|| "commit-button".into()).px(px(2.)).pb_2().child(b))).children(note).into_any_element())
    }

    // ---- rendering -------------------------------------------------------------

    fn head(label: String) -> Div {
        div().mt(px(10.)).mb_1().px(px(6.)).text_xs().font_weight(FontWeight::SEMIBOLD).text_color(hex(INK)).child(label.to_uppercase())
    }

    fn changes_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let empty = |t: String| div().px(px(6.)).py_1().text_xs().text_color(hex(INK)).child(t).into_any_element();
        match &self.status {
            None => empty("Loading…".into()),
            Some(Err(e)) => empty(e.clone()),
            Some(Ok(s)) if !s.problem.is_empty() => div().px(px(6.)).py_1().text_xs().text_color(hex(INK)).child(theme::copyable("git-problem", s.problem.clone())).into_any_element(),
            Some(Ok(s)) if !s.repo => empty("Not a git repository yet, so there are no changes to show.".into()),
            Some(Ok(s)) if s.changes.is_empty() => empty("No changes since the last commit.".into()),
            Some(Ok(s)) => v_flex()
                .children(s.changes.iter().enumerate().map(|(k, c)| {
                    let (p, c2) = (c.path.clone(), c.clone());
                    let new = c.status == "?" || c.status == "A";
                    let tip_x: SharedString = if new { "Delete this new file".into() } else { "Discard changes (back to HEAD)".into() };
                    // ticked into the commit being written
                    let tick = self.commit.as_ref().map(|f| {
                        let path = c.path.clone();
                        Checkbox::new(("commit-tick", k)).checked(!f.skip.contains(&c.path)).on_click(cx.listener(move |this, on: &bool, _, cx| {
                            cx.stop_propagation();
                            this.tick(path.clone(), *on, cx);
                        }))
                    });
                    file_row(("change", k), tick.map(IntoElement::into_any_element), &c.status, self.short(&c.path), format!("{} ({})", c.path, status_label(&c.status)))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(GitEvent::Diff(p.clone()))))
                        .child(
                            div()
                                .id(("revert", k))
                                .flex_none()
                                .px_1()
                                .text_color(hex(INK))
                                .hover(|st| st.text_color(hex(theme::WHITE)))
                                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip_x.clone()).build(window, cx))
                                .child("↺")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.revert(c2.clone(), window, cx);
                                })),
                        )
                }))
                .into_any_element(),
        }
    }

    fn history_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let empty = |t: String| div().px(px(6.)).py_1().text_xs().text_color(hex(INK)).child(t).into_any_element();
        let log = match &self.log {
            None => return empty("Loading…".into()),
            Some(Err(e)) => return empty(e.clone()),
            Some(Ok(l)) => l,
        };
        if log.commits.is_empty() {
            return empty("No commits yet. Once there are some, every branch shows here as a graph.".into());
        }
        let lanes = self.rows.iter().map(|r| r.before.len().max(r.after.len()).max(r.col + 1)).max().unwrap_or(1).clamp(1, MAX_LANES);
        let mut list = v_flex().mx(px(-4.));
        for (k, r) in self.rows.iter().enumerate() {
            let c = &r.c;
            let is_head = c.hash == log.head;
            let selected = self.selected.as_ref() == Some(&c.hash);
            let tip: SharedString = format!("{}\n{} · {} · {}", c.subject, &c.hash[..c.hash.len().min(8)], c.author, full_time(c.time)).into();
            let hash = c.hash.clone();
            list = list.child(
                h_flex()
                    .id(("commit", k))
                    .h(px(ROW_H))
                    .pr_2()
                    .round()
                    .text_sm()
                    .cursor_pointer()
                    // dark, not teal: the graph's first lane and the branch badges are teal
                    .child(motion::fill(alpha(theme::INK, if selected { 0.5 } else { 0. }), alpha(theme::INK, if selected { 0.6 } else { 0.25 }), theme::RADIUS))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .child(graph(r, lanes, is_head))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .overflow_hidden()
                            .children(c.refs.iter().map(|x| ref_badge(x)))
                            .child(div().truncate().when(is_head, |d| d.font_weight(FontWeight::SEMIBOLD)).child(c.subject.clone())),
                    )
                    .child(div().flex_none().ml(px(6.)).text_xs().text_color(hex(INK)).child(ago(c.time)))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(hash.clone(), cx))),
            );
        }
        if log.commits.len() >= self.limit {
            list = list.child(div().mx_2().my(px(6.)).child(buttons::other("hist-more", cx).label("Show older commits").on_click(cx.listener(|this, _, _, cx| {
                this.limit += FIRST_COMMITS;
                this.refresh_history(cx);
            }))));
        }
        list.into_any_element()
    }

    fn detail_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hash = self.selected.clone()?;
        let pane = v_flex().flex_none().max_h(px(320.)).px(px(10.)).pt(px(10.)).pb_2().rounded_t(theme::RADIUS_LG).bg(hex(SURFACE)).text_sm();
        let d = match &self.detail {
            None => return Some(pane.child(div().text_xs().text_color(hex(INK_DIM)).child("Loading…")).into_any_element()),
            Some(Err(e)) => return Some(pane.child(div().text_xs().text_color(hex(INK_DIM)).child(e.clone())).into_any_element()),
            Some(Ok(d)) => d,
        };
        let (subject, body) = d.message.split_once('\n').unwrap_or((&d.message, ""));
        let author = d.author.split(" <").next().unwrap_or_default().to_string();
        let full = hash.clone();
        let files = v_flex().children(d.files.iter().enumerate().map(|(k, f)| {
            let tip = format!("{}{} ({})", if f.old.is_empty() { String::new() } else { format!("{} → ", f.old) }, f.path, status_label(&f.status));
            let ev = (self.repo.clone(), f.path.clone(), d.parent.clone(), hash.clone(), f.old.clone());
            file_row(("cfile", k), None, &f.status, &f.path, tip).on_click(cx.listener(move |_, _, _, cx| {
                let (repo, path, parent, hash, old) = ev.clone();
                cx.emit(GitEvent::CommitDiff { repo, path, parent, hash, old });
            }))
        }));
        let pane = pane
                .id("hist-detail")
                .overflow_y_scroll()
                .track_scroll(&self.detail_scroll)
                .child(div().font_weight(FontWeight::SEMIBOLD).mb_1().child(subject.to_string()))
                .when(!body.trim().is_empty(), |p| p.child(div().text_xs().text_color(hex(INK_DIM)).mb(px(6.)).child(body.trim().to_string())))
                .child(
                    h_flex()
                        .gap(px(6.))
                        .mb(px(6.))
                        .text_xs()
                        .text_color(hex(INK_DIM))
                        .child(
                            div()
                                .id("hist-hash")
                                .px(px(5.))
                                .round_sm()
                                .bg(alpha(theme::accent(), 0.35))
                                .text_color(hex(INK))
                                .font_family(theme::mono(cx))
                                .cursor_pointer()
                                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Copy the full commit id").build(window, cx))
                                .child(if self.copied { "copied".to_string() } else { hash[..hash.len().min(8)].to_string() })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(full.clone()));
                                    this.copied = true;
                                    cx.notify();
                                    cx.spawn(async move |this, cx| {
                                        smol::Timer::after(Duration::from_millis(1200)).await;
                                        let _ = this.update(cx, |this, cx| {
                                            this.copied = false;
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                })),
                        )
                        .child(format!("{author} · {}", full_time(d.time))),
                )
                .child(files)
                .when(d.files.is_empty(), |p| p.child(div().text_xs().text_color(hex(INK_DIM)).child("No file changes (a merge or an empty commit).")));
        Some(div().relative().flex_none().child(pane).child(scrollbars::dark("detail-bar", &self.detail_scroll)).into_any_element())
    }
}

impl Render for GitPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.count();
        let which = self.repo_row(cx);
        let card = self.repo_card(cx);
        let commit = self.commit_bar(cx);
        let changes = self.changes_list(cx);
        let history = self.history_list(cx);
        let detail = self.detail_view(cx).map(|d| motion::rise(div().flex_none().child(d), "detail-in"));
        v_flex()
            .size_full()
            .bg(hex(theme::SIDEBAR))
            .text_color(hex(INK))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div().id("git-scroll").size_full().overflow_y_scroll().track_scroll(&self.scroll).px_2().pt_2().pb_2().child(
                            v_flex()
                                .children(which)
                                .children(card)
                                .children(commit)
                                .child(Self::head(if n > 0 { format!("Changes · {n}") } else { "Changes".into() }))
                                .child(changes)
                                .child(Self::head("History".into()))
                                .child(history),
                        ),
                    )
                    .child(scrollbars::dark("git-bar", &self.scroll)),
            )
            .children(detail)
    }
}

fn gh_icon() -> gpui_kit::component::Icon {
    gpui_kit::component::Icon::new(gpui_kit::component::IconName::Github).size(px(14.))
}

fn gh_card() -> Div {
    theme::card(alpha(theme::accent(), 0.6)).bg(hex(SURFACE)).gap_2().mb_2().px_3().py(px(10.)).text_sm()
}

fn extra_icon(name: gpui_kit::assets::IconName) -> gpui_kit::component::Icon {
    crate::icons::extra(name).size(px(14.))
}

/// GitHub's mark; GitLab and other servers have none in the icon set.
fn forge_icon(t: Target) -> gpui_kit::component::Icon {
    if t == Target::GitLab { extra_icon(gpui_kit::assets::IconName::GitFork) } else { gh_icon() }
}

fn card_title(icon: gpui_kit::component::Icon, t: impl Into<SharedString>) -> Div {
    h_flex().gap(px(6.)).font_weight(FontWeight::SEMIBOLD).child(icon).child(t.into())
}

/// A remote address that's a folder on the host (an empty repository can be made there).
fn local_path(url: &str) -> bool {
    url.starts_with('/') || url.starts_with("file://") || (url.len() > 2 && url.as_bytes()[1] == b':' && matches!(url.as_bytes()[2], b'\\' | b'/'))
}

fn gh_note(t: impl Into<SharedString>) -> Div {
    div().text_xs().text_color(hex(INK_DIM)).child(t.into())
}

/// On GitHub or GitLab already: its name, opening it in the browser.
fn remote_link(s: &GhState) -> AnyElement {
    let url = s.url.clone();
    let icon = if s.forge == "gitlab" { forge_icon(Target::GitLab) } else { gh_icon() };
    let tip: SharedString = format!("Open {url} in your browser").into();
    h_flex()
        .id("gh-link")
        .gap(px(6.))
        .px_2()
        .py(px(6.))
        .mb_2()
        .text_sm()
        .round()
        .cursor_pointer()
        .child(motion::fill(hex(SURFACE), alpha(theme::accent(), 0.35), theme::RADIUS))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .child(icon)
        .child(div().flex_1().truncate().child(s.slug.clone()))
        .child(div().text_color(hex(INK_DIM)).child("↗"))
        .on_click(move |_, _, cx| cx.open_url(&url))
        .into_any_element()
}

/// A git server of its own: where pushes go, nothing to open.
fn remote_row(s: &GhState) -> AnyElement {
    let shown = if s.host.is_empty() { s.remote.clone() } else { s.remote.rsplit_once(&s.host).map(|(_, rest)| format!("{}{rest}", s.host)).unwrap_or_else(|| s.remote.clone()) };
    let tip: SharedString = format!("Commit & Push sends commits to {}", s.remote).into();
    h_flex()
        .id("remote-row")
        .gap(px(6.))
        .px_2()
        .py(px(6.))
        .mb_2()
        .text_sm()
        .text_color(hex(INK_DIM))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .child(extra_icon(gpui_kit::assets::IconName::Server))
        .child(div().flex_1().truncate().child(shown))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Commit, Preview, layout};

    fn c(hash: &str, parents: &[&str]) -> Commit {
        Commit { hash: hash.into(), parents: parents.iter().map(|p| p.to_string()).collect(), author: String::new(), time: 0, refs: vec![], subject: String::new() }
    }

    #[test]
    fn publish_asks_only_for_what_you_untick() {
        let p: Preview = serde_json::from_value(serde_json::json!({
            "files": 3, "bytes": 10, "more": 51,
            "warnings": [{ "path": ".env", "why": "k" }, { "path": "public.pem", "why": "k" }, { "path": "big.iso", "why": "b", "block": true }],
        }))
        .expect("a preview");
        assert_eq!(p.more, 51);
        assert_eq!(p.wanted(&[".env".to_string()].into()), ["public.pem"], "GitHub would refuse big.iso, ticked or not");
    }

    #[test]
    fn lanes() {
        // a straight line stays in lane 0
        let rows = layout(&[c("c", &["b"]), c("b", &["a"]), c("a", &[])]);
        assert!(rows.iter().all(|r| r.col == 0));
        assert!(rows[2].after.is_empty());
        // a merge opens a lane for its second parent, which joins back
        let rows = layout(&[c("m", &["a", "x"]), c("x", &["a"]), c("a", &[])]);
        assert_eq!(rows[0].col, 0);
        assert_eq!(rows[0].after, vec![Some("a".into()), Some("x".into())]);
        assert_eq!(rows[1].col, 1);
        // x's first parent `a` is already waited for in a lane to the left: join it
        assert_eq!(rows[1].after, vec![Some("a".into())]);
        assert_eq!(rows[2].col, 0);
        // two branch tips: the second takes a free lane
        let rows = layout(&[c("t1", &["a"]), c("t2", &["a"]), c("a", &[])]);
        assert_eq!((rows[0].col, rows[1].col, rows[2].col), (0, 1, 0));
    }
}

/// Against a real raylithd: `cargo test -- --ignored` (see testkit).
#[cfg(test)]
mod wire {
    use super::{GhState, Log, Status, layout};
    use serde_json::json;

    #[test]
    #[ignore]
    fn status_log_github() {
        let d = crate::testkit::daemon("git");
        smol::block_on(async {
            let st: Status = d.rpc.get("git.status", json!({})).await.expect("git.status");
            let log: Log = d.rpc.get("git.log", json!({ "limit": 300 })).await.expect("git.log");
            let gh: GhState = d.rpc.get("git.github", json!({})).await.expect("git.github");
            let rows = layout(&log.commits);
            assert_eq!(rows.len(), log.commits.len());
            if d.remote {
                eprintln!("repo {} branch {:?}, {} changes, {} commits, github {:?}", st.repo, st.branch, st.changes.len(), log.commits.len(), gh.slug);
                return;
            }
            assert!(st.repo);
            assert_eq!(st.branch, "main");
            let mut ch: Vec<_> = st.changes.iter().map(|c| (c.path.as_str(), c.status.as_str())).collect();
            ch.sort();
            assert_eq!(ch, [("README.md", "M"), ("new.txt", "?")], "{ch:?}");
            assert_eq!(log.commits.len(), 2);
            assert_eq!(log.commits[0].subject, "Second");
            assert!(log.commits[0].refs.iter().any(|r| r.contains("v1")), "{:?}", log.commits[0].refs);
            assert_eq!(log.head, log.commits[0].hash);
            assert!(gh.repo && gh.has_commits && gh.slug.is_empty());
        });
    }
}

#[cfg(test)]
mod ui_tests;
