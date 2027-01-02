//! The Claude pane: several conversations at once, each a headless `claude` on
//! the host that raylithd keeps running while the app is away. The pane
//! attaches, shows one conversation at a time (agent.open replays it, then
//! streams it), and talks back: messages, permission answers, Stop.
//!
//! Claude Code's stream-json output arrives raw as "agent" events; your own
//! messages come back as "agent.user", so every window shows them.

use crate::buttons;
use crate::motion;
use crate::review;
use crate::rpc::Rpc;
use crate::scrollbars;
use crate::seam;
use crate::theme::{self, Corners as _, alpha, hex};
use crate::shell;
use crate::signin::{SignIn, SignInEvent, Site};
use crate::wheel::ScrollBox;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::diff::{Diff, DiffState};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Instant;

mod attach;
mod code;
mod codex;
mod commands;
mod models;
mod edits;
mod follow;
mod keeping;
mod links;
mod pictures;
mod prompts;
#[cfg(all(test, target_os = "macos"))]
mod site;
mod unsent;
mod working;

use attach::Attachment;
use codex::{CodexOffer, CodexStatus};
pub use keeping::Gone;
use unsent::{Along, Outgoing};

/// New conversations start in Auto: Claude decides what needs asking.
pub const DEFAULT_MODE: &str = "auto";
pub(crate) const MODES: [(&str, &str); 4] = [("default", "Ask"), ("acceptEdits", "Edit automatically"), ("plan", "Plan"), ("auto", "Auto")];
pub(crate) const MODELS: [(&str, &str); 4] = [("", "Default"), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")];
/// Who a new conversation talks to: "" is Claude; Codex lists its own modes and models.
pub(crate) const AGENTS: [(&str, &str); 2] = [("", "Claude"), (CODEX, "Codex")];
pub const CODEX: &str = "codex";
/// What a dropdown offers: (value, label).
type Options = Vec<(String, String)>;
const EDIT_TOOLS: [&str; 4] = ["Edit", "MultiEdit", "Write", "NotebookEdit"];

/// Commands Raylith handles itself, before Claude sees them.
const LOCAL_COMMANDS: [(&str, &str); 5] = [
    ("clear", "Start a new conversation (the others keep running)"),
    ("resume", "Open a past conversation"),
    ("model", "Switch model: /model opus, sonnet, haiku or default"),
    ("plan", "Switch this conversation to plan mode"),
    ("help", "List the commands"),
];

/// Short descriptions for Claude Code's own commands (anything else is a custom command or skill).
fn command_help(c: &str) -> Option<&'static str> {
    if let Some((_, d)) = LOCAL_COMMANDS.iter().find(|(n, _)| *n == c) {
        return Some(d);
    }
    Some(match c {
        "compact" => "Summarize the conversation to free up context (/compact focus on …)",
        "context" => "Show what fills the context window",
        "usage" => "Show your plan's usage limits",
        "effort" => "Set how hard Claude thinks (low, medium, high, xhigh, max)",
        "init" => "Write a CLAUDE.md with notes about this project",
        "code-review" => "Review the current changes for bugs",
        "review" => "Review a pull request",
        "security-review" => "Security review of the pending changes",
        "simplify" => "Clean up the changed code",
        "memory" => "Edit Claude memory files",
        "mcp" => "MCP servers",
        "agents" => "Subagents",
        "config" => "Settings",
        "output-style" => "How Claude writes its answers",
        "fast" => "Toggle fast mode",
        "recap" => "Summarize this session",
        "insights" => "What your sessions spend tokens on",
        "rename" => "Rename this conversation",
        "pr-comments" => "Pull request comments",
        "release-notes" => "What's new in Claude Code",
        "add-dir" => "Let Claude use another folder",
        "goal" => "Set a goal Claude keeps working toward",
        "loop" => "Run a prompt on an interval",
        "verify" => "Check that a change works",
        "debug" => "Debug a problem step by step",
        _ => return None,
    })
}


actions!(raylith_agent, [MenuUp, MenuDown, MenuPick, MenuClose, TakeSuggestion]);

/// The / and @ menu's keys. They sit on the message box's own context, so they
/// win over its Enter and arrows while the menu is open.
pub fn init(cx: &mut App) {
    let ctx = Some("AgentMenu > Input");
    cx.bind_keys([
        KeyBinding::new("up", MenuUp, ctx),
        KeyBinding::new("down", MenuDown, ctx),
        KeyBinding::new("enter", MenuPick, ctx),
        KeyBinding::new("tab", MenuPick, ctx),
        KeyBinding::new("escape", MenuClose, ctx),
        KeyBinding::new("tab", TakeSuggestion, Some("AgentSuggest > Input")),
        KeyBinding::new("alt-up", crate::menus::PreviousPrompt, Some("Agent")),
        KeyBinding::new("alt-down", crate::menus::NextPrompt, Some("Agent")),
    ]);
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionInfo {
    pub sid: String,
    pub title: String,
    /// what opens it again once closed: Claude Code's id for it, or raylithd's own
    pub claude_id: String,
    pub running: bool,
    pub busy: bool,
    pub waiting: bool,
    pub mode: String,
    pub model: String,
    pub created: i64,
    pub updated: i64,
    pub context: Option<ContextUsage>,
    /// "codex", or empty for Claude
    pub agent: String,
    /// what the agent offers, when it isn't Claude
    pub modes: Vec<Choice>,
    pub models: Vec<Choice>,
    /// has talked to more than one agent: no rewinding then
    pub switched: bool,
    /// how long the turn has been going; 0 from an older daemon
    pub busy_ms: u64,
    /// your messages (their `n`) the agent hasn't got to
    pub unread: Vec<i64>,
}

/// The name of the agent the daemon calls `agent`.
fn name_of(agent: &str) -> &'static str {
    if agent == CODEX { "Codex" } else { "Claude" }
}

/// A mode or model the agent offers.
#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Choice {
    pub id: String,
    pub name: String,
}


#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct ContextUsage {
    pub used: u64,
    pub max: u64,
    pub pct: u32,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct Past {
    /// as in [`SessionInfo`]
    claude_id: String,
    /// who talked last: "codex", or empty for Claude
    agent: String,
    title: String,
    updated: i64,
}

/// Claude Code on the host (claude.status).
#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct ClaudeStatus {
    installed: bool,
    logged_in: bool,
    version: String,
    subscription: String,
    auth_method: String,
    install_cmd: String,
    login_cmd: String,
}

impl ClaudeStatus {
    /// logged in with the Claude subscription, not an API key
    fn uses_subscription(&self) -> bool {
        self.logged_in && (self.auth_method.is_empty() || self.auth_method == "claude.ai")
    }
}

/// Where the one-click setup is (the installer or the login running in the terminal).
#[derive(Clone, Copy, PartialEq)]
enum Setup {
    Idle,
    Installing,
    Login,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct Probe {
    commands: Vec<String>,
    term_commands: Vec<String>,
    windows: Vec<LimitWindow>,
    /// unix ms
    at: i64,
}

/// One of the plan's usage windows, as /usage prints it.
#[derive(Deserialize, Clone, Default)]
#[serde(default)]
pub struct LimitWindow {
    pub label: String,
    pub pct: u32,
    pub resets: String,
}

/// A turn's rate_limit_info (the parts used here).
#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct Limits {
    status: String,
    unified_windows: HashMap<String, LiveWindow>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct LiveWindow {
    utilization: Option<f64>,
    resets_at: Option<i64>,
}

/// Codex's plan limits, as the daemon read them.
#[derive(Deserialize, Clone, Default)]
#[serde(default)]
struct CodexLimits {
    windows: Vec<LimitWindow>,
    exhausted: bool,
    /// unix ms
    at: i64,
    /// the ChatGPT plan, as Codex's log names it: "plus", "pro"…
    plan: String,
}

/// What the status bar says about Codex on this host, when it's Codex on screen.
pub enum CodexLine {
    /// not known yet
    Checking,
    /// why it can't run here
    Unsupported(String),
    NotInstalled,
    /// its ChatGPT plan, if known ("Plus")
    Ready(Option<String>),
}

/// What the status bar shows about Claude on this host and the conversation.
pub struct HostSummary {
    /// the limits are Codex's (the conversation on screen is Codex's), not Claude's
    pub codex: bool,
    /// Codex on this host, when it's Codex on screen
    pub codex_line: Option<CodexLine>,
    /// None while checking
    pub claude: Option<ClaudeLine>,
    pub windows: Vec<LimitWindow>,
    pub rejected: bool,
    /// minutes since /usage was read; None before it has been
    pub usage_age: Option<i64>,
    pub usage_error: String,
    /// "Opus · Ask" for the conversation on screen
    pub conversation: Option<String>,
    pub context: Option<ContextUsage>,
}

pub enum ClaudeLine {
    NotInstalled,
    LoggedOut,
    /// version, plan ("Max", or "API billing"), on the subscription?
    Ready(String, String, bool),
}

/// What you're looking at in the editor, shared with Claude as context.
#[derive(Clone)]
pub struct EditorContext {
    /// relative to the project
    pub path: String,
    /// (first line, last line, text), lines from 1; none when nothing is selected
    pub selection: Option<(usize, usize, String)>,
}

impl EditorContext {
    fn label(&self) -> String {
        match &self.selection {
            Some((a, b, _)) if a == b => format!("{}:{a}", self.path),
            Some((a, b, _)) => format!("{}:{a}-{b}", self.path),
            None => self.path.clone(),
        }
    }
}

type ContextSource = Box<dyn Fn(&App) -> Option<EditorContext>>;

struct MenuItem {
    label: String,
    detail: String,
    insert: String,
}

struct CompletionMenu {
    items: Vec<MenuItem>,
    index: usize,
    /// the typed text the pick replaces (byte offsets)
    range: std::ops::Range<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    Busy,
    Waiting,
}

fn state_of(s: Option<&SessionInfo>) -> State {
    match s {
        Some(s) if s.waiting => State::Waiting,
        Some(s) if s.busy => State::Busy,
        _ => State::Idle,
    }
}

/// What the pane asks of the window around it.
/// An edit Claude asks to make, for a tab where you can change it first.
pub struct ReviewRequest {
    pub sid: String,
    pub id: String,
    pub path: String,
    pub original: String,
    pub proposed: String,
}

pub enum AgentEvent {
    /// open a file (a tool card's "open", a picture, a link in an answer), at a line counted from 1
    OpenFile(String, Option<u32>),
    /// a turn ended: files may have changed
    TurnEnd,
    /// a conversation's state or name changed (for the tabs and the status bar)
    State,
    /// show this conversation: in its own tab if it has one, else here
    Show(String),
    /// open an edit Claude asks to make, to change it before accepting
    Review(ReviewRequest),
    /// that edit was answered (here, in another window, or by Claude giving up)
    ReviewClosed(String),
    /// type this into the terminal (install, login, /doctor)
    RunInTerminal(String),
    /// put this at the terminal's prompt, for you to run
    FillTerminal(String),
}

/// A rewind being decided, shown under the message it goes back to.
struct Rewind {
    at: usize,
    sid: String,
    uuid: String,
    text: String,
    state: RewindState,
}

enum RewindState {
    Checking,
    Ready(Value),
    Going,
    Failed(String),
}

/// The message box's hint.
fn hint(who: &str, host: &str) -> String {
    format!("Ask {who} on {host}…  @ for files, / for commands")
}

/// What a new pane starts on.
pub enum Begin {
    /// the conversation used last, if any is open
    Latest,
    This(Box<Draft>),
}

/// A conversation and the message being written in it, to show in a new tab or
/// carry to another window. Empty: a new conversation.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Draft {
    sid: Option<String>,
    title: Option<String>,
    agent: String,
    mode: String,
    model: String,
    text: String,
    images: Vec<Attachment>,
    snippets: Vec<(String, String)>,
    uploads: Vec<String>,
}

impl Draft {
    /// An open conversation, with nothing typed yet.
    pub fn of(sid: String) -> Self {
        Self { sid: Some(sid), ..Self::default() }
    }

    /// A new conversation with these picks ("" for Claude; "" mode or model leaves it to the agent).
    pub fn starting(agent: String, mode: String, model: String) -> Self {
        Self { agent, mode, model, ..Self::default() }
    }

    /// The same message for another conversation, or for a new one.
    pub fn for_sid(self, sid: Option<String>) -> Self {
        Self { sid, ..self }
    }

    /// The conversation it's for, if that has begun.
    pub fn sid(&self) -> Option<&str> {
        self.sid.as_deref()
    }

    /// Nothing picked: a new conversation as the settings say.
    fn unpicked(&self) -> bool {
        self.sid.is_none() && self.agent.is_empty() && self.mode.is_empty() && self.model.is_empty()
    }

    #[cfg(test)]
    pub fn picks(&self) -> (&str, &str, &str) {
        (&self.agent, &self.mode, &self.model)
    }
}

/// yyyymmdd-hhmmss in UTC, for the attachments folder
fn stamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil-from-days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", rem / 3600, rem / 60 % 60, rem % 60)
}

/// An edit Claude asks to make, as it would leave the file.
struct EditReview {
    tool: String,
    input: Value,
    path: String,
    original: String,
    proposed: String,
    diff: Entity<DiffState>,
    rows: usize,
}

struct Question {
    question: String,
    options: Vec<(String, String)>,
    multi: bool,
}

enum Perm {
    /// `shell`: the detail is a command for the shell
    Tool { title: String, summary: String, detail: String, shell: bool },
    Plan { plan: String },
    Ask { input: Value, questions: Vec<Question> },
}

enum Item {
    User { text: String, context: Vec<String>, n: i64, uuid: Option<String>, images: usize },
    /// `last`: what its turn came to, the final message
    Assistant { text: SharedString, live: bool, last: bool },
    Thinking { text: SharedString, secs: Option<f32>, start: Instant, live: bool, hidden: bool },
    Tool { name: String, summary: String, detail: String, result: Option<(String, bool)>, open: bool, file: Option<(String, bool)> },
    Permission { request_id: String, perm: Perm, resolved: Option<String>, review: Option<Box<EditReview>> },
    Note(String),
    Error(String),
    TurnEnd(String),
}

pub struct AgentPane {
    /// this pane's own connection: the daemon streams one conversation to each
    rpc: Rpc,
    /// what to show once attached
    begin: Option<Begin>,
    root: String,
    host: String,
    /// the ssh host as picked, "" for this computer: whose color the message box has
    server: String,
    sessions: HashMap<String, SessionInfo>,
    current: Option<String>,
    opening: bool,
    held: Vec<(String, Value)>, // events that arrived while a conversation was opening
    open_seq: u64,

    items: Vec<Item>,
    tools: HashMap<String, usize>,
    /// the pictures shown under rows (pictures.rs), by the row's place in `items`
    pictures: std::cell::RefCell<HashMap<usize, Entity<pictures::Picture>>>,
    perms: HashMap<String, usize>,
    live_text: Option<usize>,
    live_thinking: Option<usize>,
    banner: String,
    last_text: String,
    turn_start: Option<Instant>,
    /// when each working conversation's turn began (working.rs)
    began: HashMap<String, Instant>,
    /// messages the host hasn't said it has, and how many have gone (unsent.rs)
    outbox: Vec<Outgoing>,
    sent: u64,
    /// there's something in the box, as last told to the window around
    drafting: bool,
    /// your message (its number) that the host just took: unread until it says
    landing: Option<i64>,
    /// the row coming in was drawn already, on its way
    landed: bool,
    /// the box as it's kept on this computer (keeping.rs): its file, and the wait to write it
    kept: Option<String>,
    /// the conversation being opened
    aim: Option<String>,
    keeping: Option<Task<()>>,
    drafts_held: bool,
    gone: Option<Gone>,
    window: AnyWindowHandle,
    /// the next second of the working bar's clock
    tick: Option<Task<()>>,
    replaying: bool,

    composer: Entity<TextareaState>,
    /// who a new conversation here talks to (AGENTS); an open one says itself
    agent: String,
    /// the agent the message box's hint names
    /// who the message box's hint names, or the suggestion it shows
    hint_for: (&'static str, Option<SharedString>),
    /// what Claude Code thinks you'll say next
    suggestion: Option<SharedString>,
    /// Codex's modes and models, asked for when Codex is picked
    codex_offer: Option<CodexOffer>,
    /// Codex on the host, asked for when Codex is picked
    codex_status: Option<CodexStatus>,
    codex_installing: bool,
    codex_watch: Option<Task<()>>,
    mode: String,
    model: String,
    commands: Vec<String>,
    term_commands: Vec<String>,
    saw_init: bool,
    menu: Option<CompletionMenu>,
    find_seq: u64,
    context_source: Option<ContextSource>,
    share_editor: bool,
    /// the explorer's selection (folders end with /), and whether it goes along
    tree_selection: Vec<String>,
    share_tree: bool,
    /// a name given to the new conversation before its first message
    pending_title: Option<String>,
    claude: Option<ClaudeStatus>,
    /// you picked the agent of the conversation not started yet: the host's doesn't change it
    picked_agent: bool,
    probe: Option<Probe>,
    probe_error: String,
    limits: Option<Limits>,
    /// Codex's plan limits on this host, and what went wrong reading them again
    codex_limits: Option<CodexLimits>,
    codex_limits_error: String,
    answers: HashMap<String, HashMap<String, String>>,
    /// edit permissions whose file still has to be read for the diff
    to_review: Vec<(String, String, Value)>,
    rewind: Option<Rewind>,
    images: Vec<Attachment>,
    /// text added with Cmd/Ctrl+L (selected terminal output): (label, text)
    snippets: Vec<(String, String)>,
    /// files put on the host for the next message: their paths in the project
    uploads: Vec<String>,
    uploading: Option<String>,
    /// how many uploads are going
    uploads_going: usize,
    feedback: Option<(String, Entity<TextareaState>)>,
    setup: Setup,
    /// signing in to Claude, above the message box
    signin: Option<(Entity<SignIn>, Subscription)>,
    /// dismissed the API-billing warning
    setup_not_now: bool,
    setup_watch: Option<Task<()>>,

    /// the conversations, under the title
    menu_open: crate::popup::Popup,
    past: Option<Result<Vec<Past>, String>>,
    /// the conversation: row 0 is the setup notice or the empty screen, then a row per item
    log: ListState,
    /// on its way to the end as messages come in (follow.rs)
    glide: Option<follow::Glide>,
    sessions_scroll: ScrollHandle,
    completion_scroll: ScrollHandle,
    /// the row of a long answer you've gone past the top of: its end is followed
    past_answer: Option<usize>,
    arrivals: motion::Arrivals,
    /// thinking shows its text, not a line of it: one setting for all of it
    thoughts_open: bool,
    /// commands show what they said: one setting for all of them, though one that fails opens by itself
    outputs_open: bool,
    /// edits show what they changed, everywhere
    edits_open: bool,
    /// when all the thinking, or all the commands, were told to open or close, while they're moving
    settling: Option<Instant>,
    /// the row clicked to do that, and where it was: it stays there
    pinned: Option<(usize, Pixels)>,
    _tasks: Vec<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<AgentEvent> for AgentPane {}

impl AgentPane {
    /// `rpc` is the pane's alone, and closes with it.
    pub fn new(rpc: Rpc, root: String, server: String, begin: Begin, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut draft = if let Begin::This(d) = &begin { (**d).clone() } else { Draft::default() };
        if draft.unpicked() {
            let d = crate::settings::get(cx).draft(&server, None);
            (draft.agent, draft.mode, draft.model) = (d.agent, d.mode, d.model);
        }
        let host = if server.is_empty() { "this computer".to_string() } else { server.clone() };
        let who = if draft.agent == CODEX { "Codex" } else { "Claude" };
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 12)
                .submit_on_enter(true)
                .placeholder(hint(who, &host))
                .default_value(draft.text)
        });
        // a conversation not started yet starts as the settings now say
        let settings = cx.observe_global::<crate::settings::Settings>(|this: &mut Self, cx| {
            let s = crate::settings::get(cx);
            cx.notify(); // whether a message waiting for the agent says so
            let (thoughts, outputs, edits) = (!s.thoughts_folded, s.outputs_shown, !s.edits_folded);
            if (thoughts, outputs, edits) != (this.thoughts_open, this.outputs_open, this.edits_open) {
                // only that: what's picked for a new conversation stays
                this.thoughts_open = thoughts;
                let (new_outputs, new_edits) = (outputs != this.outputs_open, edits != this.edits_open);
                (this.outputs_open, this.edits_open) = (outputs, edits);
                for item in &mut this.items {
                    if let Item::Tool { name, open, .. } = item {
                        if new_outputs && name == "Bash" {
                            *open = outputs;
                        } else if new_edits && edits::is_edit(name) {
                            *open = edits;
                        }
                    }
                }
                this.settling = Some(cx.background_executor().now());
                this.log.remeasure_items(0..this.log.item_count());
                cx.notify();
            } else if this.current.is_none() {
                this.take_defaults(None, cx);
            }
        });
        let subs = vec![crate::servers::watch(cx), settings, cx.subscribe_in(&composer, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { .. } => this.submit(window, cx),
            InputEvent::Change => {
                this.note_draft(cx);
                this.update_menu(cx);
            }
            InputEvent::Blur
                if this.menu.take().is_some() => {
                    cx.notify();
                }
            _ => {}
        }), cx.on_release(|this, cx| this.leave_draft(cx)), cx.on_app_quit(|this, cx| {
            this.save_draft(cx);
            async {}
        })];
        let events = rpc.stream("agent");
        let mut tasks = vec![cx.spawn(async move |this, cx| {
            while let Ok((name, data)) = events.recv().await {
                if this.update(cx, |this, cx| this.on_event(name, data, cx)).is_err() {
                    break;
                }
            }
        })];
        let r = rpc.clone();
        tasks.push(cx.spawn(async move |this, cx| {
            let res = r.call("agent.attach", json!({})).await;
            let _ = this.update(cx, |this, cx| this.attached(res, cx));
        }));
        tasks.extend(Self::watch_claude(&rpc, cx));
        tasks.push(Self::watch_codex_limits(&rpc, cx));
        let mut pane = Self {
            rpc,
            begin: Some(begin),
            root,
            host,
            server,
            sessions: HashMap::new(),
            current: None,
            opening: false,
            held: Vec::new(),
            open_seq: 0,
            items: Vec::new(),
            tools: HashMap::new(),
            pictures: Default::default(),
            perms: HashMap::new(),
            live_text: None,
            live_thinking: None,
            banner: String::new(),
            last_text: String::new(),
            turn_start: None,
            began: HashMap::new(),
            outbox: Vec::new(),
            sent: 0,
            drafting: false,
            landing: None,
            landed: false,
            kept: None,
            aim: None,
            keeping: None,
            drafts_held: false,
            gone: None,
            window: window.window_handle(),
            tick: None,
            replaying: false,
            composer,
            hint_for: (who, None),
            suggestion: None,
            codex_offer: None,
            codex_status: None,
            codex_installing: false,
            picked_agent: false,
            codex_watch: None,
            // Codex says which modes it has once it starts
            mode: if draft.mode.is_empty() && draft.agent.is_empty() { DEFAULT_MODE.into() } else { draft.mode },
            agent: draft.agent,
            model: draft.model,
            commands: Vec::new(),
            term_commands: Vec::new(),
            saw_init: false,
            menu: None,
            find_seq: 0,
            context_source: None,
            share_editor: true,
            tree_selection: Vec::new(),
            share_tree: true,
            pending_title: draft.title,
            claude: None,
            probe: None,
            probe_error: String::new(),
            codex_limits: None,
            codex_limits_error: String::new(),
            limits: None,
            answers: HashMap::new(),
            to_review: Vec::new(),
            rewind: None,
            images: draft.images,
            snippets: draft.snippets,
            uploads: draft.uploads,
            uploading: None,
            uploads_going: 0,
            feedback: None,
            setup: Setup::Idle,
            signin: None,
            setup_not_now: false,
            setup_watch: None,
            menu_open: Default::default(),
            thoughts_open: !crate::settings::get(cx).thoughts_folded,
            outputs_open: crate::settings::get(cx).outputs_shown,
            edits_open: !crate::settings::get(cx).edits_folded,
            settling: None,
            pinned: None,
            past: None,
            log: log_state(),
            glide: None,
            sessions_scroll: ScrollHandle::new(),
            completion_scroll: ScrollHandle::new(),
            past_answer: None,
            arrivals: motion::Arrivals::default(),
            _tasks: tasks,
            _subs: subs,
        };
        pane.set_commands(Vec::new(), Vec::new());
        pane.ask_codex(cx); // is it there (agents_here), and its models, for the Model menu
        if pane.has_draft(cx) {
            pane.save_draft(cx); // it may have come from another window, or a file
            pane.note_draft(cx);
        }
        pane
    }

    /// This conversation and what's typed but not sent, for a pane in another window.
    pub fn draft(&self, cx: &App) -> Draft {
        Draft {
            sid: self.current.clone(),
            title: self.pending_title.clone(),
            text: self.composer.read(cx).value().to_string(),
            images: self.images.clone(),
            snippets: self.snippets.clone(),
            uploads: self.uploads.clone(),
            ..self.blank()
        }
    }

    /// A new conversation like this one: same agent, permission mode and model.
    pub fn blank(&self) -> Draft {
        Draft { agent: self.agent().to_string(), mode: self.mode.clone(), model: self.model.clone(), ..Draft::default() }
    }

    /// Who the shown conversation talks to, or a new one would: "" is Claude.
    pub fn agent(&self) -> &str {
        self.current_session().map_or(self.agent.as_str(), |s| s.agent.as_str())
    }

    pub fn is_codex(&self) -> bool {
        self.agent() == CODEX
    }

    /// The agent's name, for what the pane says.
    pub fn who(&self) -> &'static str {
        name_of(self.agent())
    }

    /// Picks who a new conversation talks to; the modes and models are that agent's.
    fn set_agent(&mut self, agent: &str, cx: &mut Context<Self>) {
        if self.current.is_some() {
            if agent != self.agent() {
                self.switch_agent(agent, None, cx); // the open conversation goes on with it
            }
            return;
        }
        self.picked_agent = true;
        if agent == self.agent {
            return;
        }
        self.take_defaults(Some(agent), cx);
    }

    /// Whether Claude and Codex are on this host, once it's said.
    pub fn agents_here(&self) -> (Option<bool>, Option<bool>) {
        (self.claude.as_ref().map(|s| s.installed), self.codex_status.as_ref().map(|s| s.installed && s.unsupported.is_empty()))
    }

    /// Has Codex offer these modes and models: (id, name).
    #[cfg(test)]
    pub fn pretend_codex_offer(&mut self, modes: &[(&str, &str)], models: &[(&str, &str)], cx: &mut Context<Self>) {
        let list = |l: &[(&str, &str)]| l.iter().map(|(id, name)| Choice { id: id.to_string(), name: name.to_string() }).collect();
        self.codex_offer = Some(CodexOffer { modes: list(modes), models: list(models), ..Default::default() });
        cx.notify();
    }

    /// Puts these agents on the host, whatever the computer running the tests has. For
    /// once the host has answered for both (agents_here), so its answer can't undo it.
    #[cfg(test)]
    pub fn pretend_agents(&mut self, claude: bool, codex: bool, cx: &mut Context<Self>) {
        self.claude = Some(ClaudeStatus { installed: claude, ..Default::default() });
        self.codex_status = Some(codex::CodexStatus { installed: codex, ..Default::default() });
        self.fit_to_host(cx);
        cx.notify();
    }

    /// Has the plan's usage known, so the status bar shows it.
    #[cfg(test)]
    pub fn pretend_usage(&mut self, cx: &mut Context<Self>) {
        self.probe = Some(Probe { windows: vec![LimitWindow { label: "Current session".into(), pct: 41, ..Default::default() }], ..Default::default() });
        cx.notify();
    }

    /// What's on the host comes before the settings: a conversation not started yet
    /// that would talk to an agent the host hasn't got talks to the one it has.
    pub(super) fn fit_to_host(&mut self, cx: &mut Context<Self>) {
        if self.current.is_some() || self.picked_agent || !self.items.is_empty() {
            return;
        }
        let other = match self.agents_here() {
            (Some(true), Some(false)) if self.agent == CODEX => "",
            (Some(false), Some(true)) if self.agent != CODEX => CODEX,
            _ => return,
        };
        self.take_defaults(Some(other), cx);
    }

    /// Who a conversation not started yet talks to, `agent` or the settings', and the
    /// mode and model the settings give it.
    fn take_defaults(&mut self, agent: Option<&str>, cx: &mut Context<Self>) {
        let d = crate::settings::get(cx).draft(&self.server, agent);
        let was = std::mem::replace(&mut self.agent, d.agent);
        (self.mode, self.model) = (d.mode, d.model);
        if self.agent == CODEX && was != CODEX {
            self.ask_codex(cx);
        }
        cx.emit(AgentEvent::State);
        cx.notify();
    }

    /// The modes and models Codex offers on this host, as (id, name), if it's said yet.
    pub fn codex_offered(&self) -> (Options, Options) {
        let list = |c: &Vec<Choice>| c.iter().map(|c| (c.id.clone(), c.name.clone())).collect();
        self.codex_offer.as_ref().map_or_else(Default::default, |o| (list(&o.modes), list(&o.models)))
    }

    /// The modes and models to pick from: Claude's own, or what the agent offered.
    fn choices(&self) -> (Options, Options) {
        let own = |l: &[(&str, &str)]| l.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect();
        if !self.is_codex() {
            return (own(&MODES), own(&MODELS));
        }
        // the conversation's own, else what Codex offered before it started
        let s = self.current_session();
        let offer = self.codex_offer.as_ref();
        let list = |own: Option<&Vec<Choice>>, offered: Option<&Vec<Choice>>| -> Options {
            let c = own.filter(|c| !c.is_empty()).or(offered).map(|c| c.iter().map(|c| (c.id.clone(), c.name.clone())).collect());
            c.filter(|v: &Options| !v.is_empty()).unwrap_or_else(|| vec![(String::new(), "Default".into())])
        };
        (list(s.map(|s| &s.modes), offer.map(|o| &o.modes)), list(s.map(|s| &s.models), offer.map(|o| &o.models)))
    }

    /// The conversation shown, None for one not started yet.
    pub fn shown(&self) -> Option<&str> {
        self.current.as_deref()
    }

    /// A conversation that wants you: one waiting for an answer, else one working.
    pub fn wanting(&self) -> Option<String> {
        let of = |f: fn(&SessionInfo) -> bool| self.sessions.values().filter(|s| f(s)).max_by_key(|s| s.updated).map(|s| s.sid.clone());
        of(|s| s.waiting).or_else(|| of(|s| s.busy))
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.composer_focus(cx).focus(window, cx);
    }

    /// Claude Code on the host (installed? logged in? which commands?), /usage
    /// every 5 minutes while connected, and each turn's rate-limit info.
    fn watch_claude(rpc: &Rpc, cx: &mut Context<Self>) -> [Task<()>; 2] {
        let r = rpc.clone();
        let status = cx.spawn(async move |this, cx| {
            let Ok(status) = r.get::<ClaudeStatus>("claude.status", json!({})).await else { return };
            let ready = status.installed && status.logged_in;
            let shown = this.update(cx, |this, cx| {
                this.claude = Some(status);
                this.fit_to_host(cx);
                cx.notify();
            });
            if shown.is_err() {
                return;
            }
            if ready {
                load_probe(r.clone(), this.clone(), false, cx).await;
            }
            // the plan's limits move with every turn in any window; /usage keeps them honest
            while !r.is_closed() {
                smol::Timer::after(std::time::Duration::from_secs(310)).await;
                let Ok(ready) = this.update(cx, |this, _| this.claude_ready() == Some(true)) else { return };
                if ready {
                    // the daemon keeps it 5 minutes, so several Claude tabs share one reading
                    load_probe(r.clone(), this.clone(), false, cx).await;
                }
            }
        });
        let r = rpc.clone();
        let pushed = rpc.subscribe("claude.limits");
        let limits = cx.spawn(async move |this, cx| {
            if let Ok(l) = r.get::<Option<Limits>>("claude.limits", json!({})).await {
                let set = this.update(cx, |this, cx| {
                    if this.limits.is_none() {
                        this.limits = l;
                        cx.emit(AgentEvent::State);
                    }
                });
                if set.is_err() {
                    return;
                }
            }
            // ends when the connection closes (the channel with it) or the pane goes
            while let Ok(v) = pushed.recv().await {
                let l = serde_json::from_value::<Limits>(v).ok();
                let set = this.update(cx, |this, cx| {
                    this.limits = l;
                    cx.emit(AgentEvent::State);
                });
                if set.is_err() {
                    return;
                }
            }
        });
        [status, limits]
    }

    /// Codex's plan limits: what the daemon knows now, then each change it passes on.
    fn watch_codex_limits(rpc: &Rpc, cx: &mut Context<Self>) -> Task<()> {
        let (r, pushed) = (rpc.clone(), rpc.subscribe("codex.limits"));
        cx.spawn(async move |this, cx| {
            if let Ok(l) = r.get::<Option<CodexLimits>>("codex.limits", json!({})).await {
                let set = this.update(cx, |this, cx| {
                    this.codex_limits = this.codex_limits.take().or(l);
                    cx.emit(AgentEvent::State);
                });
                if set.is_err() {
                    return;
                }
            }
            // ends when the connection closes (the channel with it) or the pane goes
            while let Ok(v) = pushed.recv().await {
                let Ok(l) = serde_json::from_value::<CodexLimits>(v) else { continue };
                let set = this.update(cx, |this, cx| {
                    this.codex_limits = Some(l);
                    this.codex_limits_error.clear();
                    cx.emit(AgentEvent::State);
                });
                if set.is_err() {
                    return;
                }
            }
        })
    }

    /// The message box's focus handle (focus it through the window around).
    pub fn composer_focus(&self, cx: &App) -> FocusHandle {
        self.composer.read(cx).focus_handle(cx)
    }

    /// Where the editor context comes from (the window around asks its editor).
    pub fn set_context_source(&mut self, f: impl Fn(&App) -> Option<EditorContext> + 'static) {
        self.context_source = Some(Box::new(f));
    }

    /// The explorer's selection changed: share it again (clicking its chip stops that until the next change).
    pub fn set_tree_selection(&mut self, sel: Vec<String>, cx: &mut Context<Self>) {
        self.tree_selection = sel;
        self.share_tree = true;
        cx.notify();
    }

    /// Explorer selection worth sharing: not just the file already open in the editor.
    pub(crate) fn tree_files(&self, cx: &App) -> Vec<String> {
        let open = self.editor_context(cx).map(|c| c.path);
        if self.tree_selection.len() == 1 && Some(&self.tree_selection[0]) == open.as_ref() {
            return Vec::new();
        }
        self.tree_selection.clone()
    }

    /// Adds @mentions for files (the tree, dropped uploads).
    pub fn mention(&mut self, paths: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let add = paths.iter().map(|p| format!("@{p}")).collect::<Vec<_>>().join(" ");
        self.composer.update(cx, |c, cx| {
            let v = c.value().to_string();
            let text = if v.is_empty() || v.ends_with(char::is_whitespace) { format!("{v}{add} ") } else { format!("{v} {add} ") };
            c.set_value(text.clone(), window, cx);
            c.set_selected_range(text.len()..text.len(), cx);
        });
        self.focus(window, cx);
    }

    /// Adds text (selected terminal output) to go along with the next message, as a chip.
    pub fn add_snippet(&mut self, label: &str, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.snippets.push((label.to_string(), text));
        self.note_draft(cx);
        self.focus(window, cx);
        cx.notify();
    }

    /// Reads the limits again (the status bar's Refresh): Codex's when it's Codex on screen, else
    /// /usage (the daemon runs at most one every 10 s).
    pub fn refresh_usage(&mut self, cx: &mut Context<Self>) {
        if self.is_codex() {
            let r = self.rpc.clone();
            cx.spawn(async move |this, cx| {
                let res = r.get::<CodexLimits>("codex.limits.refresh", json!({})).await;
                // the pane may be gone by now, and then nothing shows it
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(l) => (this.codex_limits, this.codex_limits_error) = (Some(l), String::new()),
                        Err(e) => this.codex_limits_error = e,
                    }
                    cx.emit(AgentEvent::State);
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        if !self.claude.as_ref().is_some_and(|s| s.installed && s.logged_in) {
            return;
        }
        let r = self.rpc.clone();
        cx.spawn(async move |this, cx| load_probe(r, this, true, cx).await).detach();
    }

    /// Claude Code on this host is installed and logged in (with anything).
    pub fn claude_ready(&self) -> Option<bool> {
        self.claude.as_ref().map(|s| s.installed && s.logged_in)
    }

    /// Logged in with the Claude subscription (not an API key).
    pub fn on_subscription(&self) -> bool {
        self.claude.as_ref().is_some_and(|s| s.uses_subscription())
    }

    /// For the status bar.
    pub fn host_summary(&self) -> HostSummary {
        let claude = self.claude.as_ref().map(|s| {
            if !s.installed {
                ClaudeLine::NotInstalled
            } else if !s.logged_in {
                ClaudeLine::LoggedOut
            } else {
                let sub = s.uses_subscription();
                let plan = if !sub {
                    "API billing".to_string()
                } else if s.subscription.is_empty() {
                    "Subscription".to_string()
                } else {
                    let mut c = s.subscription.chars();
                    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                };
                ClaudeLine::Ready(s.version.clone(), plan, sub)
            }
        });
        // /usage's windows, with live updates from turns laid over them
        let mut windows = self.probe.as_ref().map(|p| p.windows.clone()).unwrap_or_default();
        if let Some(l) = &self.limits {
            for (key, live) in &l.unified_windows {
                let Some(u) = live.utilization else { continue };
                let label = match key.as_str() {
                    "five_hour" => "Current session",
                    "seven_day" => "Current week (all models)",
                    _ => continue,
                };
                let pct = (u * 100.).round() as u32;
                match windows.iter_mut().find(|w| w.label == label) {
                    Some(w) => w.pct = pct,
                    None => {
                        use chrono::TimeZone as _;
                        let resets = live.resets_at.and_then(|t| chrono::Local.timestamp_opt(t, 0).single()).map(|d| d.format("%a %-I:%M %p").to_string()).unwrap_or_default();
                        windows.push(LimitWindow { label: label.into(), pct, resets });
                    }
                }
            }
        }
        let now = chrono::Utc::now().timestamp_millis();
        let current = self.current_session();
        let age = |at: i64| ((now - at) / 60000).max(0);
        let codex = self.is_codex();
        let (windows, rejected, usage_age, usage_error) = if codex {
            let l = self.codex_limits.as_ref();
            (l.map(|l| l.windows.clone()).unwrap_or_default(), l.is_some_and(|l| l.exhausted), l.map(|l| age(l.at)), self.codex_limits_error.clone())
        } else {
            (windows, self.limits.as_ref().is_some_and(|l| l.status == "rejected"), self.probe.as_ref().map(|p| age(p.at)), self.probe_error.clone())
        };
        HostSummary {
            codex,
            codex_line: codex.then(|| self.codex_line()),
            claude,
            windows,
            rejected,
            usage_age,
            usage_error,
            conversation: current.map(|c| {
                let (modes, models) = self.choices();
                let name = |list: &[(String, String)], v: &str| list.iter().find(|(id, _)| id == v).map_or_else(|| if v.is_empty() { "Default".into() } else { v.to_string() }, |(_, l)| l.clone());
                let mode = if c.mode.is_empty() && c.agent.is_empty() { "default" } else { c.mode.as_str() };
                format!("{} · {}", name(&models, &c.model), name(&modes, mode))
            }),
            context: current.and_then(|c| c.context.clone()),
        }
    }

    /// The shown conversation's: waiting on you, working, or neither.
    pub fn state(&self) -> State {
        state_of(self.current_session())
    }

    pub fn current_session(&self) -> Option<&SessionInfo> {
        self.current.as_ref().and_then(|c| self.sessions.get(c))
    }

    /// (working, waiting) across the conversations, for the status bar
    pub fn counts(&self) -> (usize, usize) {
        let waiting = self.sessions.values().filter(|s| s.waiting).count();
        let working = self.sessions.values().filter(|s| s.busy && !s.waiting).count();
        (working, waiting)
    }

    /// Claude's sign-in, in a card above the message box: the page opens in your browser
    /// and the card takes the code.
    fn sign_in(&mut self, cx: &mut Context<Self>) {
        if let Some((old, _)) = self.signin.take() {
            old.update(cx, |s, _| s.stop());
        }
        let (rpc, host, here) = (self.rpc.clone(), self.host.clone(), self.server.is_empty());
        let card = cx.new(|cx| SignIn::new(rpc, Site::Claude, host, here, cx));
        let sub = cx.subscribe(&card, |this, _, ev: &SignInEvent, cx| {
            this.signin = None;
            this.setup = Setup::Idle;
            match ev {
                SignInEvent::Done => this.signed_in(cx),
                SignInEvent::Cancelled => {}
                SignInEvent::Unsupported => this.run_setup(Setup::Login, cx),
            }
            cx.notify();
        });
        self.setup_watch = None;
        self.setup = Setup::Login;
        self.signin = Some((card, sub));
        cx.notify();
    }

    /// Claude is signed in: who as, and what there is to use.
    fn signed_in(&mut self, cx: &mut Context<Self>) {
        let r = self.rpc.clone();
        self.setup_watch = Some(cx.spawn(async move |this, cx| {
            if let Ok(s) = r.get::<ClaudeStatus>("claude.status", json!({})).await {
                let _ = this.update(cx, |this, cx| {
                    this.claude = Some(s);
                    cx.notify();
                });
            }
            load_probe(r, this, true, cx).await;
        }));
    }

    /// Runs the installer (then the login) or the login in the terminal, and
    /// watches claude.status every 3 s until it's done (15 minutes at most).
    fn run_setup(&mut self, step: Setup, cx: &mut Context<Self>) {
        let Some(s) = &self.claude else { return };
        let cmd = if step == Setup::Installing { s.install_cmd.clone() } else { s.login_cmd.clone() };
        if cmd.is_empty() {
            return;
        }
        self.setup = step;
        cx.emit(AgentEvent::RunInTerminal(cmd));
        cx.notify();
        let r = self.rpc.clone();
        self.setup_watch = Some(cx.spawn(async move |this, cx| {
            let started = std::time::Instant::now();
            while started.elapsed() < std::time::Duration::from_secs(15 * 60) {
                smol::Timer::after(std::time::Duration::from_secs(3)).await;
                let Ok(s) = r.get::<ClaudeStatus>("claude.status", json!({})).await else { continue };
                let (installed, logged_in, subscription) = (s.installed, s.logged_in, s.uses_subscription());
                let Ok(step) = this.update(cx, |this, cx| {
                    this.claude = Some(s);
                    cx.notify();
                    this.setup
                }) else {
                    return;
                };
                let done = match step {
                    Setup::Installing if installed && logged_in => true,
                    Setup::Installing if installed => {
                        // installed: straight on to the login
                        let _ = this.update(cx, |this, cx| this.sign_in(cx));
                        return;
                    }
                    Setup::Login => subscription,
                    _ => false,
                };
                if done {
                    let _ = this.update(cx, |this, cx| {
                        this.setup = Setup::Idle;
                        cx.notify();
                    });
                    load_probe(r, this, true, cx).await;
                    return;
                }
            }
        }));
    }

    fn set_commands(&mut self, cmds: Vec<String>, terminal_only: Vec<String>) {
        let mut all: Vec<String> = LOCAL_COMMANDS.iter().map(|(c, _)| c.to_string()).collect();
        for c in cmds {
            let c = c.trim_start_matches('/').to_string();
            if !all.contains(&c) && !c.starts_with("__") && !terminal_only.contains(&c) {
                all.push(c);
            }
        }
        all.sort();
        self.commands = all;
        self.term_commands = terminal_only;
    }

    // ---- sessions ----------------------------------------------------------

    fn attached(&mut self, res: Result<Value, String>, cx: &mut Context<Self>) {
        let sessions = res.ok().and_then(|v| v.get("sessions").cloned());
        let Some(Value::Array(list)) = sessions else {
            self.note("This raylithd is older than the app. Reconnect when Claude is idle to update it.");
            cx.notify();
            return;
        };
        for s in list.into_iter().filter_map(|v| serde_json::from_value::<SessionInfo>(v).ok()) {
            self.take_session(s);
        }
        match self.begin.take() {
            Some(Begin::This(d)) => {
                if let Some(sid) = d.sid {
                    self.open(sid, cx);
                }
            }
            // attaching is asynchronous: leave a conversation started meanwhile alone
            Some(Begin::Latest) if self.current.is_none() && !self.opening => {
                let pick = self.sessions.values().max_by_key(|s| s.updated).map(|s| (s.sid.clone(), s.busy));
                if let Some((sid, busy)) = pick {
                    self.open(sid, cx);
                    if busy {
                        self.note("Claude kept working while you were away; still going.");
                    }
                }
            }
            _ => {}
        }
        cx.emit(AgentEvent::State);
        cx.notify();
    }

    /// Shows `sid` first: instead of the latest when it hasn't attached yet, else now.
    pub fn begin_with(&mut self, sid: String, cx: &mut Context<Self>) {
        if self.begin.is_some() {
            self.begin = Some(Begin::This(Box::new(Draft::of(sid))));
        } else if self.current.as_deref() != Some(sid.as_str()) {
            self.open(sid, cx);
        }
    }

    pub fn open(&mut self, sid: String, cx: &mut Context<Self>) {
        self.open_seq += 1;
        let seq = self.open_seq;
        self.opening = true;
        self.aim = Some(sid.clone());
        let rpc = self.rpc.clone();
        let task = cx.spawn(async move |this, cx| {
            let res = rpc.call("agent.open", json!({ "sid": sid })).await;
            let _ = this.update(cx, |this, cx| {
                if seq != this.open_seq {
                    return; // a later switch won
                }
                this.opening = false;
                let v = match res {
                    Ok(v) => v,
                    Err(e) => {
                        this.error(format!("Could not open the conversation: {e}"));
                        this.find_draft(cx); // it may be gone; what you wrote isn't
                        cx.notify();
                        return;
                    }
                };
                if let Ok(s) = serde_json::from_value::<SessionInfo>(v["session"].clone()) {
                    this.mode = s.mode.clone();
                    this.model = s.model.clone();
                    this.take_session(s);
                }
                this.current = Some(sid.clone());
                this.clear();
                this.replaying = true;
                if v["truncated"].as_bool() == Some(true) {
                    this.note("Earlier messages are not shown.");
                }
                if let Some(history) = v["history"].as_array() {
                    for ev in history {
                        let name = ev["event"].as_str().unwrap_or_default().to_string();
                        this.apply(&name, ev["data"].clone());
                    }
                }
                this.replaying = false;
                // what came in while the history was on its way
                for (name, data) in std::mem::take(&mut this.held) {
                    if data["sid"].as_str() == Some(sid.as_str()) {
                        this.apply(&name, data);
                    }
                }
                this.landing = None; // the host has said since what's unread
                // only edits still waiting for an answer get a diff
                let perms = this.perms.clone();
                this.to_review.retain(|(id, _, _)| perms.contains_key(id));
                this.load_reviews(cx);
                this.log.set_follow_mode(FollowMode::Tail);
                this.keep_draft(cx); // what's in the box is for this one now
                this.find_draft(cx);
                cx.emit(AgentEvent::State);
                cx.notify();
            });
        });
        self._tasks.push(task);
    }

    pub fn new_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_seq += 1;
        self.opening = false;
        self.current = None;
        self.aim = None;
        self.pending_title = None;
        self.clear();
        self.take_defaults(None, cx);
        self.menu_open.close();
        self.focus(window, cx);
        self.keep_draft(cx);
        cx.notify();
    }

    /// What's in the message box (for tests).
    #[cfg(test)]
    pub fn typed(&self, cx: &App) -> String {
        self.composer.read(cx).value().to_string()
    }

    /// The permission mode and model the next message uses (for tests).
    #[cfg(test)]
    pub fn mode_and_model(&self) -> (String, String) {
        (self.mode.clone(), self.model.clone())
    }

    /// The shown conversation's name ("" for a new one with none yet).
    pub fn conversation_title(&self) -> String {
        match self.current_session() {
            Some(s) => s.title.clone(),
            None => self.pending_title.clone().unwrap_or_default(),
        }
    }

    /// Names the shown conversation (the Claude tab's double-click). A new one
    /// gets the name when it starts; Claude Code's session file keeps it.
    pub fn rename_conversation(&mut self, title: &str, cx: &mut Context<Self>) {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() {
            return; // nothing typed: keep the name it has
        }
        let Some(sid) = self.current.clone() else {
            self.pending_title = Some(title);
            cx.emit(AgentEvent::State);
            return;
        };
        if let Some(s) = self.sessions.get_mut(&sid) {
            s.title = title.clone(); // shown now; agent.status confirms it
        }
        cx.emit(AgentEvent::State);
        let rpc = self.rpc.clone();
        self._tasks.push(cx.spawn(async move |this, cx| {
            if let Err(e) = rpc.call("agent.rename", json!({ "sid": sid, "title": title })).await {
                let _ = this.update(cx, |this, cx| {
                    this.error(format!("Couldn't rename the conversation: {e}"));
                    cx.notify();
                });
            }
        }));
    }

    /// Reads the past conversations, for the menu that just opened.
    fn load_past(&mut self, cx: &mut Context<Self>) {
        self.past = None;
        let rpc = self.rpc.clone();
        self._tasks.push(cx.spawn(async move |this, cx| {
            let res = rpc.get::<Vec<Past>>("agent.past", json!({})).await;
            let _ = this.update(cx, |this, cx| {
                this.past = Some(res);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn resume_past(&mut self, claude_id: String, cx: &mut Context<Self>) {
        self.menu_open.close();
        let rpc = self.rpc.clone();
        // these are the agent's here: left out if it's another one that talks there
        let (agent, mode, model) = (self.agent().to_string(), self.mode.clone(), self.model.clone());
        self._tasks.push(cx.spawn(async move |this, cx| {
            let res = rpc.get::<SessionInfo>("agent.resumePast", json!({ "claudeId": claude_id, "agent": agent, "mode": mode, "model": model })).await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(s) => {
                    let sid = s.sid.clone();
                    this.take_session(s);
                    this.open(sid, cx);
                }
                Err(e) => {
                    this.error(e);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn close_session(&mut self, sid: String, cx: &mut Context<Self>) {
        let rpc = self.rpc.clone();
        self._tasks.push(cx.spawn(async move |this, cx| {
            if let Err(e) = rpc.call("agent.close", json!({ "sid": sid })).await {
                let _ = this.update(cx, |this, cx| {
                    this.error(e);
                    cx.notify();
                });
            }
        }));
    }

    fn configure(&mut self, change: Value, cx: &mut Context<Self>) {
        if let Some(c) = change.get("mode").and_then(Value::as_str) {
            self.mode = c.to_string();
        }
        if let Some(m) = change.get("model").and_then(Value::as_str) {
            self.model = m.to_string();
        }
        cx.notify();
        let Some(sid) = self.current.clone() else { return }; // a new conversation starts with these
        let mut params = change;
        params["sid"] = json!(sid);
        let rpc = self.rpc.clone();
        self._tasks.push(cx.spawn(async move |this, cx| {
            if let Err(e) = rpc.call("agent.config", params).await {
                let _ = this.update(cx, |this, cx| {
                    this.error(format!("Couldn't change that: {e}"));
                    cx.notify();
                });
            }
        }));
    }

    fn interrupt(&mut self, cx: &mut Context<Self>) {
        if let Some(sid) = self.current.clone() {
            let rpc = self.rpc.clone();
            cx.background_spawn(async move {
                let _ = rpc.call("agent.interrupt", json!({ "sid": sid })).await;
            })
            .detach();
        }
    }

    // ---- sending -----------------------------------------------------------

    fn editor_context(&self, cx: &App) -> Option<EditorContext> {
        self.context_source.as_ref().and_then(|f| f(cx))
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().trim().to_string();
        if self.uploading.is_some() || (text.is_empty() && !self.has_attached()) {
            return; // an upload still going would miss its message
        }
        if self.must_wait() {
            return; // it stays in the box, which says so
        }
        self.menu = None;
        if let Some(rest) = text.strip_prefix('/') {
            let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            if self.slash(name, args.trim(), window, cx) {
                self.composer.update(cx, |c, cx| c.set_value("", window, cx));
                return;
            }
        }
        // what you're looking at goes along, as the VS Code extension sends it
        let mut prelude = Vec::new();
        let mut labels = Vec::new();
        if let Some(c) = self.editor_context(cx).filter(|_| self.share_editor) {
            let abs = format!("{}/{}", self.root.trim_end_matches('/'), c.path);
            match &c.selection {
                Some((a, b, sel)) if sel.len() <= 20000 => prelude.push(format!(
                    "<ide_selection>The user selected the lines {a} to {b} from {abs}:\n{sel}\n\nThis may or may not be related to the current task.</ide_selection>"
                )),
                _ => prelude.push(format!("<ide_opened_file>The user opened the file {abs} in the IDE. This may or may not be related to the current task.</ide_opened_file>")),
            }
            labels.push(c.label());
        }
        let sel = if self.share_tree { self.tree_files(cx) } else { Vec::new() };
        if !sel.is_empty() {
            let base = self.root.trim_end_matches('/');
            let list = sel.iter().map(|p| format!("- {base}/{p}")).collect::<Vec<_>>().join("\n");
            prelude.push(format!("<ide_selected_files>The user selected these in the file explorer:\n{list}\n\nThis may or may not be related to the current task.</ide_selected_files>"));
            labels.push(tree_label(&sel));
        }
        let along = Along { images: self.images.clone(), snippets: self.snippets.clone(), uploads: self.uploads.clone() };
        for (label, body) in self.snippets.drain(..) {
            prelude.push(format!("<ide_attachment label=\"{label}\">\n{body}\n</ide_attachment>"));
            labels.push(label);
        }
        if let Some((files, names)) = self.take_uploads() {
            prelude.push(files);
            labels.extend(names);
        }
        self.composer.update(cx, |c, cx| c.set_value("", window, cx));
        let mut out = json!({ "text": text });
        if !self.images.is_empty() {
            let images: Vec<Value> = self.images.drain(..).map(|a| json!({ "mediaType": a.media, "data": a.data })).collect();
            out["images"] = json!(images);
        }
        if !prelude.is_empty() {
            out["prelude"] = json!(prelude.join("\n\n"));
            out["context"] = json!(labels);
        }
        self.send(out, along, cx);
        self.note_draft(cx);
    }

    /// /clear, /plan, /model, /help, /resume: true when handled here (the rest go to Claude).
    fn slash(&mut self, name: &str, args: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match name {
            // Codex has its own: they go to it
            "plan" | "model" | "login" | "doctor" if self.is_codex() => return false,
            "clear" | "new" => self.new_conversation(window, cx),
            "resume" => {
                if !self.menu_open.is_open() {
                    self.menu_open.open();
                    self.load_past(cx);
                }
            }
            "plan" => {
                self.configure(json!({ "mode": "plan" }), cx);
                self.note("Plan mode: Claude plans first and asks before changing anything.");
            }
            "model" => {
                let want = args.to_lowercase();
                match MODELS.iter().find(|(v, l)| *v == want || l.to_lowercase() == want) {
                    Some((v, l)) => {
                        self.configure(json!({ "model": v }), cx);
                        self.note(format!("Model: {l}"));
                    }
                    None => self.note(format!("Pick a model: {}.", MODELS.iter().map(|(v, _)| if v.is_empty() { "default" } else { v }).collect::<Vec<_>>().join(", "))),
                }
            }
            "help" => {
                let mut list = String::from("**Commands**\n");
                for c in &self.commands {
                    list.push_str(&format!("\n- `/{c}` {}", command_help(c).unwrap_or("custom command or skill")));
                }
                list.push_str("\n\nType / in the message box to pick one.");
                self.items.push(Item::Assistant { text: list.into(), live: false, last: false });
            }
            "login" => match self.claude.as_ref().filter(|s| !s.login_cmd.is_empty()) {
                Some(_) => self.sign_in(cx),
                None => self.note("Claude Code isn't installed on this host yet: use the Install button above."),
            },
            "doctor" => match self.claude.as_ref().and_then(|s| s.login_cmd.strip_suffix(" auth login --claudeai").map(|c| format!("{c} doctor"))) {
                Some(cmd) => cx.emit(AgentEvent::RunInTerminal(cmd)),
                None => self.note("Claude Code isn't installed on this host yet."),
            },
            _ if self.term_commands.iter().any(|c| c == name) => {
                self.note(format!("/{name} only works in Claude Code's own terminal screen: run claude in the terminal below for it."));
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    // ---- @ and / completion --------------------------------------------------

    fn update_menu(&mut self, cx: &mut Context<Self>) {
        let (value, cursor) = {
            let c = self.composer.read(cx);
            let v = c.value().to_string();
            // text set from outside (dictation, accessibility) leaves the caret at 0,
            // where nothing could be completed: read it as typed up to the end
            let cur = if c.cursor() == 0 { v.len() } else { c.cursor() };
            (v, cur)
        };
        let before = &value[..cursor.min(value.len())];
        // "/name" at the very start: commands
        if let Some(q) = before.strip_prefix('/').filter(|q| q.chars().all(|ch| ch.is_alphanumeric() || "_:-".contains(ch))) {
            let q = q.to_lowercase();
            let mut hits: Vec<(&String, u8)> = self
                .commands
                .iter()
                .filter(|c| c.to_lowercase().contains(&q))
                .map(|c| (c, if c.to_lowercase().starts_with(&q) { 0 } else { 4 } + if command_help(c).is_some() { 0 } else if c.contains(':') { 2 } else { 1 }))
                .collect();
            hits.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(b.0)));
            let items = hits.into_iter().take(40).map(|(c, _)| MenuItem { label: format!("/{c}"), detail: command_help(c).unwrap_or_default().to_string(), insert: format!("/{c} ") }).collect();
            self.show_menu(items, 0..cursor, cx);
            return;
        }
        // "@part" at the start or after a space: files and folders
        let word_start = before.rfind(char::is_whitespace).map(|i| i + before[i..].chars().next().map_or(1, char::len_utf8)).unwrap_or(0);
        let Some(q) = before[word_start..].strip_prefix('@').filter(|q| !q.contains('@')) else {
            self.find_seq += 1;
            if self.menu.take().is_some() {
                cx.notify();
            }
            return;
        };
        self.find_seq += 1;
        let seq = self.find_seq;
        let rpc = self.rpc.clone();
        let q = q.to_string();
        self._tasks.push(cx.spawn(async move |this, cx| {
            let Ok(Value::Array(hits)) = rpc.call("fs.find", json!({ "query": q, "limit": 30 })).await else { return };
            let _ = this.update(cx, |this, cx| {
                if seq != this.find_seq {
                    return;
                }
                let items = hits
                    .iter()
                    .filter_map(|h| {
                        let path = h["path"].as_str()?;
                        let dir = h["dir"].as_bool() == Some(true);
                        let slash = if dir { "/" } else { "" };
                        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
                        Some(MenuItem { label: format!("{name}{slash}"), detail: parent.to_string(), insert: format!("@{path}{slash} ") })
                    })
                    .collect();
                this.show_menu(items, word_start..cursor, cx);
            });
        }));
    }

    /// Closes the @ and / suggestions, and drops a search still on its way to them.
    fn close_completion(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.find_seq += 1;
        cx.notify();
    }

    fn show_menu(&mut self, items: Vec<MenuItem>, range: std::ops::Range<usize>, cx: &mut Context<Self>) {
        self.menu = if items.is_empty() { None } else { Some(CompletionMenu { items, index: 0, range }) };
        cx.notify();
    }

    fn pick(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else { return };
        let Some(item) = menu.items.get(index) else { return };
        let (range, insert) = (menu.range, item.insert.clone());
        self.find_seq += 1;
        self.composer.update(cx, |c, cx| {
            let end = range.start + insert.len();
            c.set_selected_range(range, cx);
            c.replace(insert, window, cx);
            c.set_selected_range(end..end, cx);
        });
        // the replace reports a change, which may reopen the menu for the new text
        self.menu = None;
        self.find_seq += 1;
        cx.notify();
    }

    fn menu_move(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(m) = self.menu.as_mut() {
            let n = m.items.len() as isize;
            m.index = (m.index as isize + step).rem_euclid(n) as usize;
            self.completion_scroll.scroll_to_item(m.index);
            cx.notify();
        }
    }

    // ---- rewind ----------------------------------------------------------------

    /// Rewind to before one of your messages: first find out what it would undo.
    fn start_rewind(&mut self, at: usize, cx: &mut Context<Self>) {
        let (Some(sid), Some(Item::User { uuid: Some(uuid), text, .. })) = (self.current.clone(), self.items.get(at)) else { return };
        let (uuid, text) = (uuid.clone(), text.clone());
        self.rewind = Some(Rewind { at, sid: sid.clone(), uuid: uuid.clone(), text, state: RewindState::Checking });
        let rpc = self.rpc.clone();
        self._tasks.push(cx.spawn(async move |this, cx| {
            let res = rpc.call("agent.rewind", json!({ "sid": sid, "uuid": uuid, "dryRun": true })).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(r) = this.rewind.as_mut().filter(|r| r.uuid == uuid) {
                    r.state = match res {
                        Ok(v) => RewindState::Ready(v),
                        Err(e) => RewindState::Failed(e),
                    };
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn go_rewind(&mut self, files: bool, conversation: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.rewind.as_mut() else { return };
        r.state = RewindState::Going;
        let (sid, uuid, text) = (r.sid.clone(), r.uuid.clone(), r.text.clone());
        let rpc = self.rpc.clone();
        self._tasks.push(cx.spawn_in(window, async move |this, cx| {
            let res = rpc.call("agent.rewind", json!({ "sid": sid, "uuid": uuid, "files": files, "conversation": conversation })).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok(v) => {
                        this.rewind = None;
                        if conversation {
                            // the message comes back to the input box, to send again or change
                            let again = v["text"].as_str().map(String::from).unwrap_or(text);
                            this.composer.update(cx, |c, cx| {
                                c.set_value(again.clone(), window, cx);
                                c.set_selected_range(again.len()..again.len(), cx);
                            });
                            this.focus(window, cx);
                        } else {
                            this.note(format!("Restored the code to before “{}”.", clip(&text, 60)));
                        }
                        cx.emit(AgentEvent::TurnEnd);
                    }
                    Err(e) => {
                        if let Some(r) = this.rewind.as_mut() {
                            r.state = RewindState::Failed(e);
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn rewind_card(&self, r: &Rewind, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.sessions.get(&r.sid).is_some_and(|s| s.busy);
        let title = |t: &str| div().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::INK)).child(t.to_string());
        let sum = |t: String| div().text_xs().text_color(hex(theme::CHROME)).child(t);
        let mut card = theme::card(hex(theme::accent())).gap_1p5().px_3().py(px(10.)).text_sm();
        let cancel = buttons::other("rw-cancel", cx).label("Cancel").on_click(cx.listener(|this, _, _, cx| {
            this.rewind = None;
            cx.notify();
        }));
        match &r.state {
            RewindState::Checking => return card.child(title("Rewind to before this message")).child(sum("Checking what changed…".into())).into_any_element(),
            RewindState::Going => return card.child(title("Rewinding…")).into_any_element(),
            RewindState::Failed(e) => return card.child(title("Can't rewind")).child(sum(e.clone())).child(h_flex().child(cancel)).into_any_element(),
            RewindState::Ready(dry) => {
                let files = &dry["files"];
                let changed: Vec<String> = files["filesChanged"].as_array().map(|a| a.iter().filter_map(|f| f.as_str()).map(|f| self.rel(f)).collect()).unwrap_or_default();
                let can_files = files["canRewind"].as_bool() == Some(true) && !changed.is_empty();
                card = card.child(title("Rewind to before this message"));
                if can_files {
                    card = card.child(sum(format!(
                        "Restores {} file{} (+{} −{}):",
                        changed.len(),
                        if changed.len() == 1 { "" } else { "s" },
                        files["insertions"].as_u64().unwrap_or(0),
                        files["deletions"].as_u64().unwrap_or(0)
                    )));
                    let mono = cx.theme().mono_font_family.clone();
                    card = card.child(v_flex().pl_2().text_xs().font_family(mono).children(changed.iter().take(20).map(|f| div().child(f.clone()))));
                } else {
                    let why = match dry["filesError"].as_str().filter(|e| !e.is_empty()) {
                        Some(e) => format!("Files can't be restored: {e}"),
                        None if files.is_object() && files["canRewind"].as_bool() == Some(false) => "Files from this point can't be restored (no checkpoint).".into(),
                        None => "No file changes since this message.".into(),
                    };
                    card = card.child(sum(why));
                }
                if busy {
                    card = card.child(div().text_xs().text_color(hex(theme::WARNING_STRONG)).child("Claude is working: press Stop first."));
                }
                let mut actions = h_flex().flex_wrap().gap_2().pt_1();
                actions = actions.child(
                    buttons::main("rw-both")
                        .label(if can_files { "Code and conversation" } else { "Rewind conversation" })
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| this.go_rewind(can_files, true, window, cx))),
                );
                if can_files {
                    actions = actions
                        .child(buttons::other("rw-conv", cx).label("Conversation only").disabled(busy).on_click(cx.listener(|this, _, window, cx| this.go_rewind(false, true, window, cx))))
                        .child(buttons::other("rw-code", cx).label("Code only").disabled(busy).on_click(cx.listener(|this, _, window, cx| this.go_rewind(true, false, window, cx))));
                }
                card = card.child(actions.child(cancel)).child(sum(
                    "Rewinding the conversation forks it: Claude forgets everything from this message on, and the message comes back to the input box.".into(),
                ));
            }
        }
        card.into_any_element()
    }

    // ---- reviewing edits -----------------------------------------------------

    /// Reads the files of edits waiting for an answer, for their diffs.
    fn load_reviews(&mut self, cx: &mut Context<Self>) {
        if self.replaying {
            return;
        }
        for (id, tool, input) in std::mem::take(&mut self.to_review) {
            let path = self.rel(input["file_path"].as_str().unwrap_or_default());
            let rpc = self.rpc.clone();
            self._tasks.push(cx.spawn(async move |this, cx| {
                let res = rpc.call("fs.read", json!({ "path": path })).await;
                let original = match res {
                    Ok(v) if v["content"].is_string() => v["content"].as_str().unwrap_or_default().to_string(),
                    Ok(_) => return,         // binary or too big to show
                    Err(_) => String::new(), // a new file
                };
                let Some(proposed) = review::apply_edit(&tool, &input, &original) else { return };
                let _ = this.update(cx, |this, cx| {
                    let Some(&i) = this.perms.get(&id) else { return }; // answered meanwhile
                    let files = review::diff_files(&path, &original, &proposed);
                    let rows = review::patch(&path, &original, &proposed)
                        .lines()
                        .filter(|l| !l.starts_with("diff ") && !l.starts_with("---") && !l.starts_with("+++") && !l.starts_with("new file"))
                        .count();
                    let diff = cx.new(|cx| DiffState::new(files, cx));
                    if let Some(Item::Permission { review, .. }) = this.items.get_mut(i) {
                        *review = Some(Box::new(EditReview { tool, input, path, original, proposed, diff, rows }));
                    }
                    cx.notify();
                });
            }));
        }
    }

    fn open_review(&mut self, request_id: &str, cx: &mut Context<Self>) {
        let (Some(sid), Some(&i)) = (self.current.clone(), self.perms.get(request_id)) else { return };
        if let Some(Item::Permission { review: Some(r), .. }) = self.items.get(i) {
            cx.emit(AgentEvent::Review(ReviewRequest { sid, id: request_id.to_string(), path: r.path.clone(), original: r.original.clone(), proposed: r.proposed.clone() }));
        }
    }

    /// The review tab's Accept: Claude's version as it was, or yours instead.
    pub fn accept_review(&mut self, sid: String, request_id: String, content: String, cx: &mut Context<Self>) {
        let review = self.perms.get(&request_id).and_then(|&i| match self.items.get(i) {
            Some(Item::Permission { review: Some(r), .. }) => Some((r.tool.clone(), r.input.clone(), r.original.clone(), r.proposed.clone())),
            _ => None,
        });
        let Some((tool, input, original, proposed)) = review.filter(|_| self.current.as_ref() == Some(&sid)) else {
            // that conversation isn't on screen: an unchanged accept still works
            self.answer_in(sid, request_id, json!({ "allow": true }), cx);
            return;
        };
        let decision = if content == proposed {
            json!({ "allow": true })
        } else if content == original {
            json!({ "allow": false, "message": "The user reviewed this edit and rejected all of it." })
        } else if tool != "Write" && original.is_empty() {
            json!({ "allow": true }) // a "create" edit can't be rewritten as a replace
        } else {
            // your version wins: the edit becomes "replace the whole file with what you accepted"
            let file = input["file_path"].clone();
            let updated = match tool.as_str() {
                "Write" => {
                    let mut i = input.clone();
                    i["content"] = json!(content);
                    i
                }
                "MultiEdit" => json!({ "file_path": file, "edits": [{ "old_string": original, "new_string": content }] }),
                _ => json!({ "file_path": file, "old_string": original, "new_string": content, "replace_all": false }),
            };
            json!({ "allow": true, "updatedInput": updated })
        };
        self.answer_in(sid, request_id, decision, cx);
    }

    pub fn reject_review(&mut self, sid: String, request_id: String, cx: &mut Context<Self>) {
        self.answer_in(sid, request_id, json!({ "allow": false }), cx);
    }

    // ---- permission answers --------------------------------------------------

    fn answer(&mut self, request_id: String, decision: Value, cx: &mut Context<Self>) {
        let Some(sid) = self.current.clone() else { return };
        self.answer_in(sid, request_id, decision, cx);
    }

    fn answer_in(&mut self, sid: String, request_id: String, decision: Value, cx: &mut Context<Self>) {
        let mut params = decision;
        params["sid"] = json!(sid);
        params["requestId"] = json!(request_id);
        self.feedback = None;
        let rpc = self.rpc.clone();
        self._tasks.push(cx.spawn(async move |this, cx| {
            if let Err(e) = rpc.call("agent.permission", params).await {
                let _ = this.update(cx, |this, cx| {
                    this.error(e);
                    cx.notify();
                });
            }
        }));
    }

    fn open_feedback(&mut self, request_id: String, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.feedback.as_ref().is_some_and(|(id, _)| *id == request_id) {
            self.feedback = None;
            cx.notify();
            return;
        }
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 6).submit_on_enter(true).placeholder(placeholder));
        let id = request_id.clone();
        let sub = cx.subscribe_in(&input, window, move |this, input, ev: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                let msg = input.read(cx).value().trim().to_string();
                this.answer(id.clone(), json!({ "allow": false, "message": msg }), cx);
            }
        });
        self._subs.push(sub);
        input.read(cx).focus_handle(cx).focus(window, cx);
        self.feedback = Some((request_id, input));
        cx.notify();
    }

    fn submit_answers(&mut self, request_id: String, cx: &mut Context<Self>) {
        let Some(&i) = self.perms.get(&request_id) else { return };
        let Some(Item::Permission { perm: Perm::Ask { input, .. }, .. }) = self.items.get(i) else { return };
        let mut updated = input.clone();
        let answers: serde_json::Map<String, Value> = self.answers.get(&request_id).map(|a| a.iter().map(|(k, v)| (k.clone(), json!(v))).collect()).unwrap_or_default();
        updated["answers"] = Value::Object(answers);
        self.answer(request_id, json!({ "allow": true, "updatedInput": updated }), cx);
    }

    // ---- events --------------------------------------------------------------

    fn on_event(&mut self, name: String, data: Value, cx: &mut Context<Self>) {
        match name.as_str() {
            "agent.status" => {
                if let Ok(s) = serde_json::from_value::<SessionInfo>(data) {
                    if Some(&s.sid) == self.current.as_ref() {
                        if s.busy && self.turn_start.is_none() {
                            self.turn_start = Some(Instant::now());
                        }
                        self.mode = s.mode.clone();
                        self.model = s.model.clone();
                    }
                    self.take_session(s);
                    cx.emit(AgentEvent::State);
                }
            }
            "agent.closed" => {
                let sid = data["sid"].as_str().unwrap_or_default().to_string();
                self.sessions.remove(&sid);
                self.began.remove(&sid);
                if Some(&sid) == self.current.as_ref() {
                    match self.sessions.values().max_by_key(|s| s.updated).map(|s| s.sid.clone()) {
                        Some(next) => self.open(next, cx),
                        None => {
                            self.current = None;
                            self.clear();
                        }
                    }
                }
                cx.emit(AgentEvent::State);
            }
            "agent.reload" => {
                if let Some(sid) = self.current.clone().filter(|c| data["sid"].as_str() == Some(c)) {
                    self.open(sid, cx);
                }
            }
            // Codex's sign-in: the message says the same, for who comes later
            "agent.page" => {
                let (url, code) = (data["url"].as_str().unwrap_or_default(), data["code"].as_str().unwrap_or_default());
                if data["sid"].as_str() == self.current.as_deref() && crate::signin::on_site(url, &["openai.com", "chatgpt.com"]) {
                    if !code.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
                    }
                    cx.open_url(url);
                }
            }
            _ if self.opening => self.held.push((name, data)),
            _ => {
                if name == "agent.permission.resolved" {
                    // a review tab may be open for it, whichever conversation is on screen
                    cx.emit(AgentEvent::ReviewClosed(data["requestId"].as_str().unwrap_or_default().to_string()));
                }
                if data["sid"].as_str() != self.current.as_deref() {
                    return;
                }
                let ended = self.apply(&name, data);
                self.load_reviews(cx);
                if ended {
                    cx.emit(AgentEvent::TurnEnd);
                }
            }
        }
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn has_attached_to_host(&self) -> bool {
        self.begin.is_none()
    }

    #[cfg(test)]
    pub(crate) fn pretend_suggestion(&mut self, text: &str, cx: &mut Context<Self>) {
        self.suggestion = Some(text.to_string().into());
        cx.notify();
    }

    /// As when Rewind was clicked and the host has said what it would undo.
    #[cfg(test)]
    pub(crate) fn pretend_rewind(&mut self, cx: &mut Context<Self>) {
        let could = json!({ "canRewind": true, "filesChanged": ["src/lib.rs"], "insertions": 4, "deletions": 1 });
        self.items.push(Item::User { text: "Make it quicker".into(), context: vec![], uuid: None, images: 0, n: 0 });
        self.rewind = Some(Rewind { at: self.items.len() - 1, sid: "s".into(), uuid: "u".into(), text: "Make it quicker".into(), state: RewindState::Ready(could) });
        cx.notify();
    }

    /// Something went wrong.
    #[cfg(test)]
    pub(crate) fn pretend_error(&mut self, text: &str, cx: &mut Context<Self>) {
        self.error(text);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn pretend_thinking(&mut self, text: &str, cx: &mut Context<Self>) {
        self.items.push(Item::Thinking { text: text.to_string().into(), secs: Some(1.), start: Instant::now(), live: false, hidden: false });
        cx.notify();
    }

    /// Claude's sign-in, with a stand-in for the daemon at the other end; None: not signing in.
    #[cfg(test)]
    pub(crate) fn pretend_signin(&mut self, rpc: Option<Rpc>, cx: &mut Context<Self>) {
        self.signin = None;
        if let Some(rpc) = rpc {
            let real = std::mem::replace(&mut self.rpc, rpc);
            let server = std::mem::replace(&mut self.server, "CEDAR".into());
            self.sign_in(cx);
            (self.rpc, self.server) = (real, server);
        }
        cx.notify();
    }

    /// A message from Claude.
    #[cfg(test)]
    pub(crate) fn pretend_said(&mut self, text: &str, cx: &mut Context<Self>) {
        self.items.push(Item::Assistant { text: text.to_string().into(), live: false, last: false });
        cx.notify();
    }

    /// A command that's run, and whether it failed; its row.
    #[cfg(test)]
    pub(crate) fn pretend_ran(&mut self, cmd: &str, out: &str, failed: bool, cx: &mut Context<Self>) -> usize {
        self.items.push(Item::Tool { name: "Bash".into(), summary: cmd.into(), detail: cmd.into(), result: Some((out.into(), failed)), open: failed || self.outputs_open, file: None });
        cx.notify();
        self.items.len() - 1
    }

    /// You asked `text`, and `n` commands have run since.
    #[cfg(test)]
    pub(crate) fn pretend_asked(&mut self, text: &str, n: usize, cx: &mut Context<Self>) {
        self.items.push(Item::User { text: text.into(), context: vec![], uuid: None, images: 0, n: 0 });
        for _ in 0..n {
            self.pretend_ran("ls", "line\nline", true, cx);
        }
    }

    /// How much of the conversation is further down.
    #[cfg(test)]
    pub(crate) fn left_below(&self) -> Pixels {
        seam::list_left(&self.log)
    }

    #[cfg(test)]
    pub(crate) fn is_open(&self, i: usize) -> bool {
        matches!(self.items.get(i), Some(Item::Tool { open: true, .. }))
    }

    /// An edit it made; its place among the items.
    #[cfg(test)]
    pub(crate) fn pretend_edit(&mut self, old: &str, new: &str, cx: &mut Context<Self>) -> usize {
        let input = json!({ "file_path": format!("{}/src/lib.rs", self.root), "old_string": old, "new_string": new });
        self.tool_use(&json!({ "id": format!("edit-{}", self.items.len()), "name": "Edit", "input": input }));
        let i = self.items.len() - 1;
        self.tool_result(&json!({ "tool_use_id": format!("edit-{i}"), "content": "The file has been updated." }));
        cx.notify();
        i
    }

    /// Claude asks to run a command.
    #[cfg(test)]
    pub(crate) fn pretend_ask(&mut self, cmd: &str, cx: &mut Context<Self>) {
        self.permission("ask".into(), &json!({ "tool_name": "Bash", "input": { "command": cmd }, "description": "Run the tests" }));
        cx.notify();
    }

    /// A short conversation, for pictures of the pane (testkit::shots).
    #[cfg(test)]
    pub(crate) fn demo(&mut self, cx: &mut Context<Self>) {
        self.apply("agent.user", json!({ "text": "Why is the build slow?", "n": 1 }));
        let thinking = "The user wants to know why the build is slow. I should look at the timings first, then at the profile settings in Cargo.toml.";
        self.items.push(Item::Thinking { text: thinking.into(), secs: Some(3.2), start: Instant::now(), live: false, hidden: false });
        self.items.push(Item::Assistant { text: "I'll time a build, then look at the profile.".into(), live: false, last: false });
        let bash = |cmd: &str, out: &str, open: bool| Item::Tool { name: "Bash".into(), summary: cmd.into(), detail: cmd.into(), result: Some((out.into(), false)), open, file: None };
        self.items.push(bash("cargo build --timings 2>&1 | tail -n 3 && echo \"done: $?\"", "   Compiling raylith v0.1.0\n    Finished `dev` profile in 41.2s\ndone: 0", true));
        self.items.push(bash("rg -n 'opt-level' Cargo.toml # any overrides?", "12:opt-level = 3", false));
        self.items.push(Item::Tool { name: "Read".into(), summary: "Cargo.toml".into(), detail: "{\n  \"file_path\": \"Cargo.toml\"\n}".into(), result: Some(("[profile.dev]\nopt-level = 3".into(), false)), open: false, file: None });
        self.items.push(Item::Assistant { text: "Your dev profile has **opt-level = 3**, so every debug build is fully optimized. Dropping it to `1` should cut the build to about a third.".into(), live: false, last: true });
        cx.notify();
    }

    /// One event of the conversation on screen; true when a turn ended.
    fn apply(&mut self, name: &str, data: Value) -> bool {
        match name {
            "agent" => return self.on_message(&data["m"]),
            "agent.user" => {
                let context = data["context"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
                self.suggestion = None;
                self.has_landed(&data);
                self.items.push(Item::User {
                    text: data["text"].as_str().unwrap_or_default().to_string(),
                    context,
                    n: data["n"].as_i64().unwrap_or(-1),
                    uuid: data["uuid"].as_str().filter(|u| !u.is_empty()).map(String::from),
                    images: data["images"].as_array().map_or(0, |a| a.len()),
                });
            }
            "agent.user.uuid" => {
                // the checkpoint Rewind goes back to, once Claude has it
                let n = data["n"].as_i64();
                for item in self.items.iter_mut().rev() {
                    if let Item::User { n: m, uuid, .. } = item
                        && Some(*m) == n {
                            *uuid = data["uuid"].as_str().map(String::from);
                            break;
                        }
                }
            }
            "agent.exit" => {
                let err = data["error"].as_str().unwrap_or_default();
                if !err.is_empty() && !err.contains("signal: killed") {
                    let stderr = data["stderr"].as_str().unwrap_or_default().trim();
                    self.error(if stderr.is_empty() { format!("claude exited: {err}") } else { format!("claude exited: {err}\n{stderr}") });
                }
            }
            "agent.permission.resolved" => {
                let id = data["requestId"].as_str().unwrap_or_default();
                if let Some(&i) = self.perms.get(id) {
                    let what = if data["allow"].as_bool() == Some(true) {
                        if data["edited"].as_bool() == Some(true) { "Allowed, with your changes".to_string() } else { "Allowed".to_string() }
                    } else {
                        match data["message"].as_str().filter(|m| !m.is_empty()) {
                            Some(m) => format!("Denied: “{}”", clip(m, 120)),
                            None => "Denied".to_string(),
                        }
                    };
                    if let Item::Permission { resolved, .. } = &mut self.items[i] {
                        *resolved = Some(what);
                    }
                    self.perms.remove(id);
                }
            }
            _ => {}
        }
        false
    }

    fn on_message(&mut self, m: &Value) -> bool {
        // subagent traffic belongs to its Task card
        if !m["parent_tool_use_id"].is_null() && m["type"] != "control_request" {
            return false;
        }
        match m["type"].as_str().unwrap_or_default() {
            "system" if m["subtype"] == "raylith_note" => self.note(m["text"].as_str().unwrap_or_default().to_string()),
            "system" if m["subtype"] == "init" || m["subtype"] == "commands" => {
                if m["subtype"] == "init" {
                    let parts = [m["agent"].as_str().unwrap_or("Claude Code"), m["claude_code_version"].as_str().unwrap_or_default()];
                    let model = m["model"].as_str().unwrap_or_default();
                    let banner = format!("{} · {model}", parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" "));
                    if banner != self.banner {
                        self.note(banner.clone());
                    }
                    self.banner = banner;
                }
                if let Some(list) = m["slash_commands"].as_array() {
                    self.saw_init = true;
                    let term = m["terminal_slash_commands"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
                    self.set_commands(list.iter().filter_map(|v| v.as_str().map(String::from)).collect(), term);
                }
            }
            "stream_event" => {
                let ev = &m["event"];
                match (ev["type"].as_str().unwrap_or_default(), ev["delta"]["type"].as_str().unwrap_or_default()) {
                    ("content_block_start", _) if ev["content_block"]["type"] == "thinking" => self.start_thinking(),
                    ("content_block_delta", "thinking_delta") => {
                        self.start_thinking();
                        if let Some(Item::Thinking { text, .. }) = self.live_thinking.and_then(|i| self.items.get_mut(i)) {
                            *text = format!("{text}{}", ev["delta"]["thinking"].as_str().unwrap_or_default()).into();
                        }
                    }
                    ("content_block_stop", _) => {
                        if let Some(Item::Thinking { secs, start, .. }) = self.live_thinking.and_then(|i| self.items.get_mut(i))
                            && secs.is_none() {
                                *secs = Some(start.elapsed().as_secs_f32());
                            }
                    }
                    ("content_block_delta", "text_delta") => {
                        let delta = ev["delta"]["text"].as_str().unwrap_or_default();
                        match self.live_text.and_then(|i| self.items.get_mut(i)) {
                            Some(Item::Assistant { text, .. }) => *text = format!("{text}{delta}").into(),
                            _ => {
                                self.items.push(Item::Assistant { text: delta.to_string().into(), live: true, last: false });
                                self.live_text = Some(self.items.len() - 1);
                            }
                        }
                    }
                    _ => {}
                }
            }
            "assistant" => {
                let blocks = m["message"]["content"].as_array().map(Vec::as_slice).unwrap_or_default();
                for block in blocks {
                    match block["type"].as_str().unwrap_or_default() {
                        "thinking" => self.finish_thinking(Some(block["thinking"].as_str().unwrap_or_default().to_string())),
                        "redacted_thinking" => self.finish_thinking(None),
                        "text" => {
                            let text = block["text"].as_str().unwrap_or_default().trim().to_string();
                            if text.is_empty() {
                                continue;
                            }
                            self.drop_live_text();
                            self.last_text = text.clone();
                            self.items.push(Item::Assistant { text: text.into(), live: false, last: false });
                        }
                        "tool_use" => {
                            self.drop_live_text();
                            self.tool_use(block);
                        }
                        _ => {}
                    }
                }
                // a stored conversation has no "result": its messages say why they stopped
                if m["message"]["stop_reason"] == "end_turn" && blocks.iter().any(|b| b["type"] == "text") {
                    self.mark_last();
                }
            }
            "user" => {
                for block in m["message"]["content"].as_array().cloned().unwrap_or_default() {
                    if block["type"] == "tool_result" {
                        self.tool_result(&block);
                    }
                }
            }
            "control_request" if m["request"]["subtype"] == "can_use_tool" => {
                self.permission(m["request_id"].as_str().unwrap_or_default().to_string(), &m["request"]);
            }
            "prompt_suggestion" => {
                let text = m["suggestion"].as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
                self.suggestion = (!text.is_empty()).then(|| text.into());
            }
            "result" => {
                self.live_text = None;
                self.suggestion = None;
                let secs = m["duration_ms"].as_f64().map(|ms| ms / 1000.).or_else(|| self.turn_start.filter(|_| !self.replaying).map(|t| t.elapsed().as_secs_f64()));
                self.turn_start = None;
                let secs = secs.map(|s| format!(" · {s:.1}s")).unwrap_or_default();
                let subtype = m["subtype"].as_str().unwrap_or_default();
                if m["is_error"].as_bool() == Some(true) || (!subtype.is_empty() && subtype != "success") {
                    // an expired login arrives as "success" with is_error set: give the reason
                    let reason = m["result"].as_str().unwrap_or_default().trim().to_string();
                    let detail = if !reason.is_empty() && reason != self.last_text {
                        reason
                    } else if subtype != "success" {
                        subtype.replace('_', " ")
                    } else {
                        String::new()
                    };
                    self.last_text.clear();
                    self.error(format!("Turn failed{}{secs}", if detail.is_empty() { String::new() } else { format!(": {detail}") }));
                } else {
                    self.mark_last();
                    self.items.push(Item::TurnEnd(format!("DONE{secs}")));
                }
                return !self.replaying;
            }
            _ => {}
        }
        false
    }

    /// The turn is over: its latest message is the one it came to.
    fn mark_last(&mut self) {
        let mut found = false;
        for item in self.items.iter_mut().rev() {
            match item {
                Item::Assistant { last, .. } => *last = !std::mem::replace(&mut found, true),
                Item::TurnEnd(_) | Item::Error(_) => break,
                Item::User { .. } if found => break, // what you say meanwhile can come after the answer
                _ => {}
            }
        }
    }

    fn drop_live_text(&mut self) {
        if let Some(i) = self.live_text.take()
            && matches!(self.items.get(i), Some(Item::Assistant { live: true, .. })) {
                self.items.remove(i);
                self.reindex_after(i);
            }
    }

    /// Item `i` was removed: shift the indexes that pointed past it.
    fn reindex_after(&mut self, i: usize) {
        for v in self.tools.values_mut().chain(self.perms.values_mut()) {
            if *v > i {
                *v -= 1;
            }
        }
        if let Some(t) = self.live_thinking.as_mut()
            && *t > i {
                *t -= 1;
            }
    }

    fn start_thinking(&mut self) {
        if self.live_thinking.is_some() {
            return;
        }
        self.items.push(Item::Thinking { text: "".into(), secs: None, start: Instant::now(), live: true, hidden: false });
        self.live_thinking = Some(self.items.len() - 1);
    }

    fn finish_thinking(&mut self, text: Option<String>) {
        let live = self.live_thinking.take();
        let (start, secs) = match live.and_then(|i| self.items.get(i)) {
            Some(Item::Thinking { start, secs, .. }) => (*start, *secs),
            _ => (Instant::now(), None),
        };
        if text.as_deref().is_some_and(|t| t.trim().is_empty()) {
            // this Claude Code doesn't share its thinking text
            if let Some(i) = live {
                self.items.remove(i);
                self.reindex_after(i);
            }
            return;
        }
        let secs = if self.replaying || live.is_none() { None } else { Some(secs.unwrap_or_else(|| start.elapsed().as_secs_f32())) };
        let item = Item::Thinking { hidden: text.is_none(), text: text.unwrap_or_default().into(), secs, start, live: false };
        match live {
            Some(i) => self.items[i] = item,
            None => self.items.push(item),
        }
    }

    fn rel(&self, p: &str) -> String {
        let norm = p.replace('\\', "/");
        let root = self.root.replace('\\', "/");
        let root = root.trim_end_matches('/');
        norm.strip_prefix(&format!("{root}/")).map(String::from).unwrap_or(norm)
    }

    fn in_project(&self, p: &str) -> bool {
        let rel = self.rel(p);
        !rel.is_empty() && !rel.starts_with('/') && !(rel.len() > 1 && rel.as_bytes()[1] == b':')
    }

    fn summarize(&self, name: &str, input: &Value) -> String {
        let s = |k: &str| input[k].as_str().map(String::from);
        if let Some(c) = s("command") {
            return c;
        }
        if let Some(p) = s("file_path").or_else(|| s("notebook_path")) {
            if name == "Image" {
                return p.rsplit(['/', '\\']).next().unwrap_or(&p).to_string(); // Codex's folder for them says nothing
            }
            return self.rel(&p);
        }
        if let Some(p) = s("pattern") {
            return match s("path") {
                Some(dir) => format!("{p}  in {}", self.rel(&dir)),
                None => p,
            };
        }
        if let Some(v) = s("url").or_else(|| s("query")).or_else(|| s("description")) {
            return v;
        }
        if name == "TodoWrite"
            && let Some(t) = input["todos"].as_array() {
                return format!("{} items", t.len());
            }
        String::new()
    }

    fn tool_use(&mut self, block: &Value) {
        let name = block["name"].as_str().unwrap_or_default().to_string();
        let input = &block["input"];
        // what "open" opens: the project's files, and pictures wherever they are; not one that's gone
        let opens = |_: &&str| name != "Delete";
        let file = input["file_path"].as_str().or(input["notebook_path"].as_str()).filter(opens).map(|p| (self.rel(p), EDIT_TOOLS.contains(&name.as_str())));
        let id = block["id"].as_str().unwrap_or_default().to_string();
        let (summary, detail) = (self.summarize(&name, input), tool_detail(&name, input));
        // shown again (Codex says more about a tool as it goes): the same row, updated
        if let Some(&i) = self.tools.get(&id)
            && let Some(Item::Tool { result, open, .. }) = self.items.get(i) {
                let (result, open) = (result.clone(), *open);
                self.items[i] = Item::Tool { summary, detail, name, result, open, file };
                return;
            }
        let open = self.all_open(&name) == Some(true);
        self.items.push(Item::Tool { summary, detail, name, result: None, open, file });
        self.tools.insert(id, self.items.len() - 1);
    }

    fn tool_result(&mut self, block: &Value) {
        let Some(&i) = block["tool_use_id"].as_str().and_then(|id| self.tools.get(id)) else { return };
        let mut text = match &block["content"] {
            Value::String(s) => s.clone(),
            Value::Array(parts) => parts
                .iter()
                .map(|c| if c["type"] == "text" { c["text"].as_str().unwrap_or_default().to_string() } else { format!("[{}]", c["type"].as_str().unwrap_or_default()) })
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        if text.chars().count() > 4000 {
            let more = text.chars().count() - 4000;
            text = text.chars().take(4000).collect::<String>() + &format!("\n… ({more} more characters)");
        }
        let failed = block["is_error"].as_bool() == Some(true);
        if let Item::Tool { result, open, .. } = &mut self.items[i] {
            *result = Some((text, failed));
            if failed {
                *open = true;
            }
        }
    }

    fn permission(&mut self, request_id: String, req: &Value) {
        let tool = req["tool_name"].as_str().unwrap_or_default();
        let input = &req["input"];
        let perm = if tool == "ExitPlanMode" {
            Perm::Plan { plan: input["plan"].as_str().unwrap_or_default().to_string() }
        } else if let (true, Some(qs)) = (tool == "AskUserQuestion", input["questions"].as_array()) {
            let questions = qs
                .iter()
                .map(|q| Question {
                    question: q["question"].as_str().unwrap_or_default().to_string(),
                    options: q["options"].as_array().map(|o| o.iter().map(|o| (o["label"].as_str().unwrap_or_default().to_string(), o["description"].as_str().unwrap_or_default().to_string())).collect()).unwrap_or_default(),
                    multi: q["multiSelect"].as_bool() == Some(true),
                })
                .collect();
            Perm::Ask { input: input.clone(), questions }
        } else {
            let desc = req["description"].as_str().filter(|d| !d.is_empty()).map(String::from);
            Perm::Tool {
                title: format!("Allow {}?", req["display_name"].as_str().unwrap_or(tool)),
                summary: desc.unwrap_or_else(|| self.summarize(tool, input)),
                detail: tool_detail(tool, input),
                shell: tool == "Bash",
            }
        };
        // Codex takes a change as it is or not at all: nothing to review and edit
        let edit = !self.is_codex() && EDIT_TOOLS.contains(&tool) && tool != "NotebookEdit" && input["file_path"].as_str().is_some_and(|p| self.in_project(p));
        if edit {
            self.to_review.push((request_id.clone(), tool.to_string(), input.clone()));
        }
        self.items.push(Item::Permission { request_id: request_id.clone(), perm, resolved: None, review: None });
        self.perms.insert(request_id, self.items.len() - 1);
    }

    /// What Claude Code thinks you'll say next, while it's your turn.
    fn suggested(&self) -> Option<&SharedString> {
        self.suggestion.as_ref().filter(|_| state_of(self.current_session()) == State::Idle)
    }

    /// Puts the suggestion in the message box, to send or change.
    fn take_suggestion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.suggested().cloned() {
            self.composer.update(cx, |c, cx| {
                c.set_value(text.clone(), window, cx);
                c.set_selected_range(text.len()..text.len(), cx); // to go on from there
            });
            cx.notify();
        }
    }

    fn clear(&mut self) {
        self.items.clear();
        self.suggestion = None;
        self.log.reset(1);
        (self.glide, self.past_answer) = (None, None);
        self.follow();
        self.tools.clear();
        self.pictures.borrow_mut().clear();
        self.perms.clear();
        self.live_text = None;
        self.live_thinking = None;
        self.banner.clear();
        self.last_text.clear();
        self.turn_start = None;
        self.answers.clear();
        self.to_review.clear();
        self.rewind = None;
        self.feedback = None;
    }

    fn note(&mut self, text: impl Into<String>) {
        self.items.push(Item::Note(text.into()));
    }

    fn error(&mut self, text: impl Into<String>) {
        self.items.push(Item::Error(text.into()));
    }

    // ---- rendering -----------------------------------------------------------

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.current_session();
        let state = state_of(s);
        let others: Vec<&SessionInfo> = self.sessions.values().filter(|o| Some(&o.sid) != self.current.as_ref()).collect();
        let others_waiting = others.iter().any(|o| o.waiting);
        seam::strip(theme::CARD)
            .child(
                h_flex()
                    .id("session-btn")
                    .debug_selector(|| "session-btn".into())
                    .gap_2()
                    .px_2()
                    .py_1()
                    .min_w_0()
                    .round()
                    .cursor_pointer()
                    .child(motion::glow(alpha(theme::accent(), 0.2), theme::RADIUS))
                    .child(div().font_weight(FontWeight::SEMIBOLD).truncate().max_w(px(380.)).child(Some(self.conversation_title()).filter(|t| !t.is_empty()).unwrap_or_else(|| "New conversation".into())))
                    .when(!others.is_empty(), |d| {
                        d.child(div().text_xs().px_1p5().rounded_full().bg(if others_waiting { hex(theme::WARNING_STRONG) } else { hex(theme::SIDEBAR) }).text_color(hex(theme::WHITE)).child(format!("+{}", others.len())))
                    })
                    .child(div().text_xs().text_color(hex(theme::SIDEBAR)).child("▾"))
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        if this.menu_open.clicked(ev) {
                            this.load_past(cx);
                        }
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .debug_selector(|| "doing".into())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(match state {
                        State::Waiting => hex(theme::WARNING),
                        _ => hex(theme::accent_strong()),
                    })
                    .child(match state {
                        State::Waiting => "waiting for you".to_string(),
                        State::Busy => Some(self.doing()).filter(|d| !d.is_empty()).unwrap_or_else(|| "Working…".into()),
                        State::Idle => String::new(),
                    }),
            )
            .children(self.prompt_arrows(cx))
            .when_some(s.and_then(|s| s.context.clone()), |d, c| {
                let high = c.pct >= 70;
                let color = if high { hex(theme::WARNING) } else { hex(theme::accent()) };
                d.child(
                    h_flex()
                        .id("ctx")
                        .gap_1p5()
                        .text_xs()
                        .text_color(if high { hex(theme::WARNING_STRONG) } else { hex(theme::CHROME) })
                        .child(theme::meter("ctx-meter", alpha(theme::BLACK, 0.1), c.pct as f32 / 100., color).w(px(48.)).h(px(5.)))
                        .child(format!("{}%", c.pct))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(format!("Context: {} of {} tokens. Claude Code compacts the conversation when it gets full.", c.used, c.max)).build(window, cx)
                        }),
                )
            })
    }

    fn sessions_menu(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut live: Vec<&SessionInfo> = self.sessions.values().collect();
        live.sort_by_key(|s| -s.updated);
        let live_ids: Vec<String> = live.iter().map(|s| s.claude_id.clone()).collect();
        let row = |id: ElementId| h_flex().id(id).gap_2().px_2().py_1p5().round().text_sm().cursor_pointer();
        let head = |t: &'static str| div().px_2().pt_2().pb_1().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::SIDEBAR)).child(t);
        let menu = theme::menu(div().id("session-menu"))
            .debug_selector(|| "session-menu".into())
            .absolute()
            .top(px(38.))
            .left(px(8.))
            .w(px(460.))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.menu_open.pressed_outside(ev);
                cx.notify();
            }));
        let mut list = v_flex().child(
            row("menu-new".into())
                .debug_selector(|| "menu-new".into())
                .child(motion::glow(alpha(theme::accent(), 0.2), theme::RADIUS))
                .child(div().text_color(hex(theme::accent_strong())).font_weight(FontWeight::SEMIBOLD).child("+"))
                .child("New conversation")
                .on_click(cx.listener(|this, _, window, cx| this.new_conversation(window, cx))),
        );
        if !live.is_empty() {
            list = list.child(head("OPEN"));
        }
        for s in live {
            let sid = s.sid.clone();
            let close_sid = s.sid.clone();
            let state = state_of(Some(s));
            list = list.child(
                row(ElementId::Name(format!("open-{}", s.sid).into()))
                    .child(motion::fill(alpha(theme::accent(), if Some(&s.sid) == self.current.as_ref() { 0.12 } else { 0. }), alpha(theme::accent(), 0.2), theme::RADIUS))
                    .child(dot(state))
                    .child(div().flex_1().min_w_0().truncate().child(if s.title.is_empty() { "New conversation".to_string() } else { s.title.clone() }))
                    .child(div().text_xs().text_color(hex(theme::SIDEBAR)).child(name_of(&s.agent)))
                    .child(div().text_xs().text_color(hex(theme::SIDEBAR)).child(match state {
                        State::Waiting => "waiting for you".to_string(),
                        State::Busy => "working".to_string(),
                        State::Idle => ago(s.updated),
                    }))
                    .child(
                        div()
                            .id(ElementId::Name(format!("close-{}", s.sid).into()))
                            .px_1()
                            .text_color(hex(theme::SIDEBAR))
                            .hover(|st| st.text_color(hex(theme::DANGER)))
                            .child("×")
                            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Close: stops the agent in this conversation; it goes to the past ones").build(window, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_session(close_sid.clone(), cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu_open.close();
                        cx.emit(AgentEvent::Show(sid.clone()));
                        cx.notify();
                    })),
            );
        }
        list = list.child(head("PAST CONVERSATIONS IN THIS FOLDER"));
        match &self.past {
            None => list = list.child(div().px_2().py_1().text_xs().text_color(hex(theme::SIDEBAR)).child("Loading…")),
            Some(Err(e)) => list = list.child(div().px_2().py_1().text_xs().text_color(hex(theme::DANGER)).child(theme::copyable("past-error", e.clone()))),
            Some(Ok(past)) => {
                let rows: Vec<&Past> = past.iter().filter(|p| !live_ids.contains(&p.claude_id)).collect();
                if rows.is_empty() {
                    list = list.child(div().px_2().py_1().pb_2().text_xs().text_color(hex(theme::SIDEBAR)).child("None yet."));
                }
                for p in rows {
                    let id = p.claude_id.clone();
                    list = list.child(
                        row(ElementId::Name(format!("past-{}", p.claude_id).into()))
                            .child(motion::glow(alpha(theme::accent(), 0.2), theme::RADIUS))
                            .child(div().size(px(8.)).rounded_full().border_1().border_color(hex(theme::PAGE)))
                            .child(div().flex_1().min_w_0().truncate().child(p.title.clone()))
                            .child(div().text_xs().text_color(hex(theme::SIDEBAR)).child(name_of(&p.agent)))
                            .child(div().text_xs().text_color(hex(theme::SIDEBAR)).child(ago(p.updated)))
                            .on_click(cx.listener(move |this, _, _, cx| this.resume_past(id.clone(), cx))),
                    );
                }
            }
        }
        menu.child(scrollbars::menu_rows("session-rows", px(410.), &self.sessions_scroll, list))
    }

    /// Shown while this host has no usable Claude: what to run (the terminal
    /// will run it with one click once the native terminal lands).
    /// The card shown while this host has no usable Claude: one button installs
    /// Claude Code (official installer, in the terminal) and goes straight on to
    /// the subscription login; another just logs in.
    fn setup_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.signin.is_some() {
            return None; // its card is above the message box
        }
        if self.is_codex() {
            return self.codex_notice(cx); // Claude Code's install and login: nothing to do with Codex
        }
        let s = self.claude.as_ref()?;
        let api_only = s.logged_in && !s.uses_subscription();
        if self.setup == Setup::Idle && (s.uses_subscription() || (api_only && self.setup_not_now)) {
            return None;
        }
        let host = &self.host;
        let mut card = theme::card(alpha(theme::WARNING, 0.6)).bg(hex(theme::WARNING_SOFT)).gap_2().px_3().py(px(10.)).text_sm();
        let title = |t: String| div().font_weight(FontWeight::SEMIBOLD).child(theme::copyable_text(t));
        let body = |t: String| div().text_xs().text_color(hex(theme::CHROME)).child(theme::copyable_text(t));
        let buttons = h_flex().gap_2();
        if self.setup == Setup::Installing {
            card = card
                .child(title(format!("Installing Claude Code on {host}…")))
                .child(body("The official installer is running in the terminal below. Raylith goes on to the login when it's done.".into()));
        } else if self.setup == Setup::Login || (s.installed && !s.logged_in) {
            let running = self.setup == Setup::Login;
            card = card
                .child(title(if running { "Log in to Claude".into() } else { format!("Claude Code isn't logged in on {host}") }))
                .child(body(if running {
                    "In the terminal below: open the link it prints, sign in with your Claude account, then paste the code back into the terminal. This uses your Claude subscription.".into()
                } else {
                    "Log in once with your Claude subscription (Pro or Max). Raylith never uses an API key.".into()
                }))
                .child(buttons.child(if running {
                    buttons::main("setup-login").label("Run the login again").on_click(cx.listener(|this, _, _, cx| this.run_setup(Setup::Login, cx)))
                } else {
                    buttons::main("setup-login").label("Sign in").on_click(cx.listener(|this, _, _, cx| this.sign_in(cx)))
                }));
        } else if !s.installed {
            card = card
                .child(title(format!("Claude Code isn't installed on {host}")))
                .child(body("One click installs it with Anthropic's official installer (into your home folder, no sudo), then logs in with your Claude subscription.".into()))
                .child(buttons.child(buttons::main("setup-install").label("Install Claude Code").on_click(cx.listener(|this, _, _, cx| this.run_setup(Setup::Installing, cx)))))
                .child(codex::command_box("setup-cmd", s.install_cmd.clone(), cx));
        } else {
            // logged in, but not with the subscription: it bills an API account
            let how = if s.auth_method.is_empty() { "an API key".to_string() } else { s.auth_method.clone() };
            card = card
                .child(title("Claude here bills an API account".into()))
                .child(body(format!("Claude Code on {host} is logged in with {how}, so usage is charged per token. Log in with your Claude subscription instead?")))
                .child(
                    buttons
                        .child(buttons::main("setup-sub").label("Use my subscription").on_click(cx.listener(|this, _, _, cx| this.sign_in(cx))))
                        .child(buttons::other("setup-not-now", cx).label("Not now").on_click(cx.listener(|this, _, _, cx| {
                            this.setup_not_now = true;
                            cx.notify();
                        }))),
                );
        }
        Some(card.into_any_element())
    }

    fn render_item(&self, i: usize, item: &Item, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mono = cx.theme().mono_font_family.clone();
        match item {
            Item::User { text, context, uuid, images, n } => {
                let sign = self.is_unread(*n, cx).then(|| self.unread_line());
                let context: Vec<&str> = context.iter().map(String::as_str).collect();
                v_flex()
                .group("user-msg")
                .items_end()
                .gap_0p5()
                .child(self.bubble(("user", i), text, &context, *images, sign.is_some(), cx))
                .children(sign)
                .when(uuid.is_some() && !self.current_session().is_some_and(|s| s.switched || s.agent == CODEX), |d| {
                    d.child(
                        div()
                            .id(("rewind", i))
                            .px_1()
                            .text_xs()
                            .text_color(hex(theme::CHROME))
                            .cursor_pointer()
                            .opacity(0.)
                            .group_hover("user-msg", |s| s.opacity(1.))
                            .hover(|s| s.text_color(hex(theme::accent_strong())))
                            .child("Rewind")
                            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Rewind to before this message").build(window, cx))
                            .on_click(cx.listener(move |this, _, _, cx| this.start_rewind(i, cx))),
                    )
                })
                .into_any_element()
            }
            // the final one has the server's color around it; the others have the same room for it
            Item::Assistant { text, live, last } => theme::card(hex(if *live || *last { theme::accent() } else { theme::CARD }))
                .when(*last, |d| d.debug_selector(|| "final-message".into()))
                .border_2()
                .px(px(11.))
                .py(px(9.))
                .child(code::markdown(("msg", i), text.clone(), cx))
                .into_any_element(),
            Item::Thinking { text, secs, live, hidden, .. } => {
                let open = self.thoughts_open && !hidden;
                let label = if *hidden {
                    "Thinking hidden".to_string()
                } else if !open {
                    "Thinking".to_string()
                } else if *live {
                    "Thinking…".to_string()
                } else {
                    match secs {
                        Some(s) if *s < 10. => format!("Thought for {s:.1}s"),
                        Some(s) => format!("Thought for {}s", s.round()),
                        None => "Thought".to_string(),
                    }
                };
                let turn = motion::chevron(self.row_key("think-turn", i), open, window, cx);
                let body = motion::reveal(self.row_key("think-open", i), open && !text.is_empty(), window, cx, || div().debug_selector(|| "thinking-text".into()).child(TextView::markdown(("thinkmd", i), text.clone()).selectable(true)).into_any_element());
                // folded, it's a word on the page and not a card
                let card = if open {
                    theme::plain_card(if *live { hex(theme::accent()) } else { alpha(theme::SIDEBAR, 0.25) }).bg(alpha(theme::CARD, 0.35)).py(THOUGHT_PAD)
                } else {
                    v_flex().border_1().border_color(transparent_black())
                };
                card.px_3()
                    .text_xs()
                    .text_color(hex(theme::CHROME))
                    .child(
                        h_flex()
                            .id(("think", i))
                            .debug_selector(move || format!("think-{i}"))
                            .gap_2()
                            .py_0p5()
                            .min_w_0()
                            .when(!*hidden, |d| d.child(div().flex_none().child(turn)))
                            .child(div().flex_none().child(label))
                            .when(!*hidden, |d| d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.fold_thoughts(i, cx)))),
                    )
                    .children(body)
                    .into_any_element()
            }
            Item::Tool { name, summary, detail, result, open, .. } if name == "Bash" => self.render_command(i, summary, detail, result.as_ref(), *open, mono, window, cx),
            Item::Tool { name, summary, detail, result, open, file } if edits::is_edit(name) => self.render_edit(i, name, summary, detail, result.as_ref(), *open, file.as_ref(), mono, window, cx),
            Item::Tool { name, summary, detail, result, open, file } => {
                let failed = result.as_ref().is_some_and(|r| r.1);
                let body = motion::reveal(self.row_key("tool-open", i), *open, window, cx, || {
                    // what went in and what came out, each under its name
                    let caption = |t: &'static str| div().mx(px(10.)).mb_0p5().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::CHROME)).child(t);
                    let detail = pre(("tool-detail", i), theme::copyable(("tool-in", i), detail.clone()), mono.clone(), hex(theme::WHITE), hex(theme::INK)).rounded_none().mx(px(10.)).mb(px(8.));
                    let result = result.clone().map(|(text, failed)| {
                        let (bg, fg) = if failed { (hex(theme::DANGER_SOFT), hex(theme::DANGER)) } else { (alpha(theme::BLACK, 0.05), hex(theme::INK)) };
                        let text = if text.trim().is_empty() { "(nothing)".to_string() } else { text };
                        v_flex().child(caption("RESULT")).child(pre(("tool-result", i), theme::copyable(("tool-out", i), text), mono.clone(), bg, fg).rounded_none().mx(px(10.)).mb(px(8.)))
                    });
                    v_flex().child(caption("INPUT")).child(detail).children(result).into_any_element()
                });
                let picture = self.picture(i, name, file.as_ref().map(|f| &f.0), result.as_ref().is_some_and(|r| !r.1), cx);
                let edge = match result {
                    None => alpha(theme::SIDEBAR, 0.5),
                    Some((_, false)) => alpha(theme::accent(), 0.5),
                    Some((_, true)) => hex(theme::DANGER),
                };
                theme::plain_card(edge)
                    .bg(hex(theme::TOOL))
                    .text_xs()
                    .child(
                        h_flex()
                            .id(("tool", i))
                            .gap_2()
                            .px(px(10.))
                            .py(px(6.))
                            .cursor_pointer()
                            .child(motion::glow(alpha(theme::accent(), 0.2), px(0.)))
                            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(if failed { hex(theme::DANGER_DEEP) } else { hex(theme::accent_deep()) }).child(name.clone()))
                            .child(div().flex_1().min_w_0().truncate().font_family(mono.clone()).text_color(hex(theme::CHROME)).child(summary.clone()))
                            .child(div().flex_none().text_color(hex(theme::CHROME)).child(if *open { "Hide" } else { "Details" }))
                            .when(result.is_none(), |d| d.child(div().text_color(hex(theme::CHROME)).child("…")))
                            .when_some(file.clone(), |d, (path, _)| {
                                d.child(
                                    div()
                                        .id(("tool-open", i))
                                        .px_1()
                                        .text_color(hex(theme::accent_deep()))
                                        .hover(|s| s.underline())
                                        .child("open")
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.stop_propagation();
                                            cx.emit(AgentEvent::OpenFile(path.clone(), None));
                                        })),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.hold_still();
                                if let Some(Item::Tool { open, .. }) = this.items.get_mut(i) {
                                    *open = !*open;
                                }
                                cx.notify();
                            })),
                    )
                    .children(body)
                    .children(picture)
                    .into_any_element()
            }
            Item::Permission { request_id, perm, resolved, review } => self.render_permission(i, request_id, perm, resolved.as_ref(), review.as_deref(), cx),
            Item::Note(t) => div().px_1().py_0p5().text_xs().text_color(hex(theme::CHROME)).child(theme::copyable(("note", i), t.clone())).into_any_element(),
            Item::Error(t) => theme::card(alpha(theme::DANGER, 0.6))
                .gap_2()
                .bg(hex(theme::DANGER_SOFT))
                .px_3()
                .py(px(10.))
                .text_color(hex(theme::DANGER))
                .text_sm()
                .child(
                    h_flex()
                        .items_start()
                        .gap_2()
                        .child(div().debug_selector(|| "error-text".into()).flex_1().min_w_0().child(theme::copyable(("error", i), t.clone())))
                        .child(buttons::copy(("copy-error", i), t.clone())),
                )
                // Claude's sign-in ran out, which only its own terminal's /login would mend
                .when(!self.is_codex() && t.contains("/login"), |d| {
                    d.child(h_flex().child(buttons::main(("error-login", i)).label("Sign in").on_click(cx.listener(|this, _, _, cx| this.sign_in(cx)))))
                })
                .into_any_element(),
            Item::TurnEnd(t) => div().w_full().flex().justify_center().text_xs().text_color(hex(theme::CHROME)).child(t.clone()).into_any_element(),
        }
    }

    /// A command, as in the terminal: $ and its first line, or once it's open
    /// all of it with what it said underneath, as long as that is. A click anywhere
    /// opens it; open, it's text to read, and only the caret folds it.
    #[allow(clippy::too_many_arguments)]
    fn render_command(&self, i: usize, summary: &str, detail: &str, result: Option<&(String, bool)>, open: bool, mono: SharedString, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let failed = result.is_some_and(|r| r.1);
        let body = motion::reveal(self.row_key("tool-open", i), open, window, cx, || {
            let said = result.map(|(text, failed)| {
                let nothing = text.trim().is_empty();
                let color = if *failed { theme::DANGER_LIGHT } else if nothing { theme::PAGE } else { theme::CARD };
                let text = if nothing { "(no output)".to_string() } else { text.clone() };
                div().debug_selector(|| "command-output".into()).px(px(10.)).pb(px(8.)).text_color(hex(color)).child(theme::terminal_text(("tool-out", i), text))
            });
            div().children(said).into_any_element()
        });
        let command = if open {
            theme::terminal_text(("tool-in", i), detail.to_string()).highlights(shell::highlights(detail)).into_any_element()
        } else {
            let line = summary.lines().next().unwrap_or_default();
            let more = if summary.lines().nth(1).is_some() { " …" } else { "" };
            div().truncate().child(shell::styled(format!("{line}{more}"))).into_any_element()
        };
        let edge = if failed { hex(theme::DANGER_FILL) } else { hex(theme::TERMINAL) };
        theme::like_terminal(theme::plain_card(edge), mono)
            .whitespace_normal()
            .child(
                h_flex()
                    .id(("tool", i))
                    .debug_selector(move || format!("command-{i}"))
                    .items_start()
                    .gap_2()
                    .px(px(10.))
                    .py(px(6.))
                    .when(!open, |d| {
                        d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.fold_tool(i, cx)))
                    })
                    .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(hex(if failed { theme::DANGER_LIGHT } else { theme::shell::PROMPT })).child("$"))
                    .child(div().flex_1().min_w_0().child(command))
                    .when(result.is_none(), |d| d.child(div().flex_none().text_color(hex(theme::PAGE)).child("…"))) // still at it
                    .child(
                        h_flex()
                            .id(("tool-caret", i))
                            .debug_selector(move || format!("caret-{i}"))
                            .flex_none()
                            .px_1()
                            .child("\u{200b}") // as tall as the line it's on, so it sits in its middle
                            .text_color(hex(theme::PAGE))
                            .child(Icon::new(if open { IconName::ChevronUp } else { IconName::ChevronDown }).size(px(14.)))
                            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(if open { "Hide what commands said" } else { "Show what commands said" }).build(window, cx))
                            // folded, a click anywhere on the row opens it
                            .when(open, |d| d.cursor_pointer().hover(|s| s.text_color(hex(theme::WHITE))).on_click(cx.listener(move |this, _, _, cx| this.fold_tool(i, cx)))),
                    ),
            )
            .children(body)
            .into_any_element()
    }

    fn render_permission(&self, i: usize, request_id: &str, perm: &Perm, resolved: Option<&String>, review: Option<&EditReview>, cx: &mut Context<Self>) -> AnyElement {
        let mono = cx.theme().mono_font_family.clone();
        let (bg, edge) = match (resolved, perm) {
            (Some(_), _) => (hex(theme::CARD), alpha(theme::SIDEBAR, 0.5)),
            (None, Perm::Tool { .. }) => (hex(theme::WARNING_SOFT), alpha(theme::WARNING, 0.6)),
            (None, _) => (hex(theme::CARD), hex(theme::accent())),
        };
        let mut card = theme::card(edge).bg(bg).gap_1p5().px_3().py(px(10.)).text_sm();
        let title = |t: String| div().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::INK)).child(theme::copyable(ElementId::Name(format!("perm-title-{i}-{t}").into()), t));
        let id = request_id.to_string();
        match perm {
            Perm::Tool { title: t, summary, detail, shell } => {
                card = card.child(title(t.clone())).child(div().text_xs().text_color(hex(theme::CHROME)).child(theme::copyable(("perm-summary", i), summary.clone())));
                match (resolved, review) {
                    (Some(_), _) => {}
                    // the edit as a diff of the file, like the VS Code extension shows it
                    (None, Some(r)) => {
                        let (add, del) = review::counts(&r.original, &r.proposed);
                        card = card
                            .child(h_flex().gap_2().text_xs().child(div().text_color(hex(theme::ADDED)).child(format!("+{add}"))).child(div().text_color(hex(theme::DANGER)).child(format!("−{del}"))))
                            .child(
                                div()
                                    .h(px((r.rows.max(1) as f32 * 20.).min(340.) + 10.))
                                    .p(px(3.))
                                    .round()
                                    .bg(hex(theme::WHITE))
                                    .border_1()
                                    .border_color(hex(theme::PAGE))
                                    .child(Diff::new(&r.diff).border_0().header_visible(false).line_number(true).syntax_highlight(true).size_full()),
                            );
                    }
                    // a command looks as it will when it runs
                    (None, None) if *shell => {
                        let text = theme::terminal_text(("perm-text", i), detail.clone()).highlights(shell::highlights(detail));
                        card = card.child(theme::like_terminal(div().px_2().py_1p5().round().whitespace_normal(), mono).child(ScrollBox::new(("perm-detail", i), px(300.), text)));
                    }
                    (None, None) => card = card.child(pre(("perm-detail", i), theme::copyable(("perm-text", i), detail.clone()), mono, alpha(theme::WHITE, 0.55), hex(theme::INK))),
                }
            }
            Perm::Plan { plan } => {
                card = card.child(title("Claude's plan".into())).child(div().round().bg(hex(theme::WHITE)).px_3().py_2().child(code::markdown(("plan", i), plan.clone(), cx)));
            }
            Perm::Ask { questions, .. } => {
                let chosen = self.answers.get(request_id);
                for (qi, q) in questions.iter().enumerate() {
                    card = card.child(title(q.question.clone()));
                    let mut opts = h_flex().flex_wrap().gap_1p5();
                    for (oi, (label, desc)) in q.options.iter().enumerate() {
                        let on = chosen.and_then(|a| a.get(&q.question)).is_some_and(|v| v.split(", ").any(|x| x == label));
                        let (rid, qtext, l, multi, single) = (id.clone(), q.question.clone(), label.clone(), q.multi, questions.len() == 1 && !q.multi);
                        opts = opts.child(
                            v_flex()
                                .id(ElementId::Name(format!("ask-{i}-{qi}-{oi}").into()))
                                .px_2()
                                .py_1()
                                .max_w(px(260.))
                                .round()
                                .border_1()
                                .border_color(if on { hex(theme::accent()) } else { hex(theme::PAGE) })
                                .bg(if on { alpha(theme::accent(), 0.15) } else { hex(theme::WHITE) })
                                .cursor_pointer()
                                .hover(|s| s.border_color(hex(theme::accent())))
                                .when(resolved.is_none(), |d| {
                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                        let a = this.answers.entry(rid.clone()).or_default();
                                        if multi {
                                            let mut picked: Vec<String> = a.get(&qtext).map(|v| v.split(", ").map(String::from).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
                                            if let Some(p) = picked.iter().position(|x| *x == l) {
                                                picked.remove(p);
                                            } else {
                                                picked.push(l.clone());
                                            }
                                            a.insert(qtext.clone(), picked.join(", "));
                                        } else {
                                            a.insert(qtext.clone(), l.clone());
                                        }
                                        if single {
                                            this.submit_answers(rid.clone(), cx);
                                        }
                                        cx.notify();
                                    }))
                                })
                                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(label.clone()))
                                .when(!desc.is_empty(), |d| d.child(div().text_xs().text_color(hex(theme::CHROME)).child(desc.clone()))),
                        );
                    }
                    card = card.child(opts);
                }
            }
        }
        if let Some(done) = resolved {
            return card.child(div().text_xs().text_color(hex(theme::CHROME)).child(done.clone())).into_any_element();
        }
        let mut actions = h_flex().flex_wrap().gap_2().pt_1();
        let feedback_label: Option<(&'static str, &'static str)>;
        match perm {
            Perm::Tool { .. } => {
                let (a, b) = (id.clone(), id.clone());
                actions = actions
                    .child(buttons::main(("allow", i)).label("Allow").on_click(cx.listener(move |this, _, _, cx| this.answer(a.clone(), json!({ "allow": true }), cx))))
                    .child(buttons::other(("deny", i), cx).label("Deny").on_click(cx.listener(move |this, _, _, cx| this.answer(b.clone(), json!({ "allow": false }), cx))));
                if review.is_some() {
                    let r = id.clone();
                    actions = actions.child(
                        buttons::other(("review", i), cx)
                            .label("Review & edit…")
                            .tooltip("Open the change side by side, and change Claude's version before accepting it")
                            .on_click(cx.listener(move |this, _, _, cx| this.open_review(&r, cx))),
                    );
                }
                // Codex takes no reason with a refusal: you tell it in your next message
                feedback_label = (!self.is_codex()).then_some(("Tell Claude instead…", "What should Claude do instead?"));
            }
            Perm::Plan { .. } => {
                let (a, b) = (id.clone(), id.clone());
                actions = actions
                    .child(buttons::main(("plan-auto", i)).label("Approve, edit automatically").on_click(cx.listener(move |this, _, _, cx| this.answer(a.clone(), json!({ "allow": true, "mode": "acceptEdits" }), cx))))
                    .child(buttons::other(("plan-ask", i), cx).label("Approve, ask before edits").on_click(cx.listener(move |this, _, _, cx| this.answer(b.clone(), json!({ "allow": true, "mode": "default" }), cx))));
                feedback_label = Some(("Keep planning…", "What should change in the plan?"));
            }
            Perm::Ask { questions, .. } => {
                let (a, b) = (id.clone(), id.clone());
                if !(questions.len() == 1 && !questions[0].multi) {
                    actions = actions.child(buttons::main(("ask-go", i)).label("Answer").on_click(cx.listener(move |this, _, _, cx| this.submit_answers(a.clone(), cx))));
                }
                actions = actions.child(buttons::other(("ask-skip", i), cx).label("Skip").on_click(cx.listener(move |this, _, _, cx| this.answer(b.clone(), json!({ "allow": false, "message": "The user declined to answer." }), cx))));
                feedback_label = Some(("Something else…", "Your answer, in your own words"));
            }
        }
        if let Some((label, prompt)) = feedback_label {
            let f = id.clone();
            actions = actions.child(buttons::other(("fb", i), cx).label(label).on_click(cx.listener(move |this, _, window, cx| this.open_feedback(f.clone(), prompt, window, cx))));
        }
        card = card.child(actions);
        if let Some((fid, input)) = &self.feedback
            && fid == request_id {
                let s = id.clone();
                let input2 = input.clone();
                card = card.child(
                    h_flex()
                        .gap_2()
                        .items_end()
                        .child(div().flex_1().child(theme::field(Textarea::new(input))))
                        .child(buttons::main(("fb-send", i)).label("Send").on_click(cx.listener(move |this, _, _, cx| {
                            let msg = input2.read(cx).value().trim().to_string();
                            this.answer(s.clone(), json!({ "allow": false, "message": msg }), cx);
                        }))),
                );
            }
        card.into_any_element()
    }

    fn completion_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.menu.as_ref()?;
        let mono = cx.theme().mono_font_family.clone();
        let menu = theme::menu(div().id("completion"))
            .debug_selector(|| "completion".into())
            .absolute()
            .bottom(px(4.))
            .left_0()
            .right_0()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_completion(cx)));
        let mut list = v_flex();
        for (i, it) in m.items.iter().enumerate() {
            list = list.child(
                h_flex()
                    .id(("ac", i))
                    .round()
                    .gap_3()
                    .px_2()
                    .py_1()
                    .text_sm()
                    .cursor_pointer()
                    .child(motion::fill(alpha(theme::accent(), if i == m.index { 0.25 } else { 0. }), alpha(theme::accent(), if i == m.index { 0.3 } else { 0.15 }), theme::RADIUS))
                    .child(div().flex_none().font_family(mono.clone()).child(it.label.clone()))
                    .child(div().flex_1().min_w_0().truncate().text_xs().text_color(hex(theme::CHROME)).child(it.detail.clone()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.pick(i, window, cx);
                        }),
                    ),
            );
        }
        // sits above the message box: a zero-height anchor the list hangs up from
        Some(div().relative().h_0().w_full().child(motion::rise(menu.child(scrollbars::menu_rows("completion-rows", px(250.), &self.completion_scroll, list)), "completion-in")).into_any_element())
    }

    /// A dropdown under the message box: every option, the current one ticked;
    /// picking one changes it at once (for the running conversation too).
    fn picker(&self, key: &'static str, title: &'static str, options: Options, current: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let label = options.iter().find(|(v, _)| v == current).map_or_else(|| if current.is_empty() { "Default".into() } else { current.to_string() }, |(_, l)| l.clone());
        let view = cx.entity().downgrade();
        let current = current.to_string();
        buttons::dropdown(SharedString::from(format!("{key}-picker")), cx)
            .debug_selector(move || format!("{key}-picker"))
            .label(format!("{title}: {label}"))
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                for (v, l) in &options {
                    let (view, v) = (view.clone(), v.clone());
                    let item = PopupMenuItem::new(l.clone()).checked(v == current).on_click(move |_, _, cx| {
                        // the pane may have closed while the menu was open: nothing to change then
                        let _ = view.update(cx, |this, cx| this.configure(json!({ key: v }), cx));
                    });
                    menu = menu.item(item);
                }
                menu
            })
    }

    /// Who a new conversation talks to; once it starts, that's settled.
    fn agent_picker(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity().downgrade();
        let current = self.agent().to_string();
        buttons::dropdown("agent-picker", cx)
            .debug_selector(|| "agent-picker".into())
            .label(format!("Agent: {}", self.who()))
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                for (v, l) in AGENTS {
                    let view = view.clone();
                    let item = PopupMenuItem::new(l).checked(v == current).on_click(move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| this.set_agent(v, cx));
                    });
                    menu = menu.item(item);
                }
                menu
            })
    }

    fn composer_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (mode_list, _) = self.choices(); // the Model menu lists every agent's (models.rs)
        let agent = Some(self.agent_picker(cx));
        let modes = self.picker("mode", if self.is_codex() { "Mode" } else { "Permission mode" }, mode_list, &self.mode, cx);
        let models = self.model_menu(cx);
        let busy = state_of(self.current_session()) != State::Idle;
        let send_next = busy && !self.must_wait() && self.has_draft(cx);
        let suggested = self.menu.is_none() && self.suggested().is_some() && self.composer.read(cx).value().is_empty();
        let color = crate::servers::color(&self.server, cx);
        // the file you're looking at (and your selection) goes along; click to stop sharing it
        let who = self.who();
        let context = self.editor_context(cx).map(|c| {
            let on = self.share_editor;
            h_flex()
                .id("ctx-chip")
                .gap_1p5()
                .px_2()
                .py_0p5()
                .round_sm()
                .text_xs()
                .cursor_pointer()
                .border_1()
                .border_color(if on { hex(theme::accent()) } else { hex(theme::PAGE) })
                .bg(if on { hex(theme::WHITE) } else { hex(theme::CARD) })
                .text_color(if on { hex(theme::INK) } else { hex(theme::SIDEBAR) })
                .when(!on, |d| d.line_through())
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::accent_strong())).child(if c.selection.is_some() { "selection" } else { "file" }))
                .child(c.label())
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(if on { format!("{who} sees this. Click to stop sharing it.") } else { format!("Not shared with {who}. Click to share it.") }).build(window, cx)
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.share_editor = !this.share_editor;
                    cx.notify();
                }))
        });
        // what you selected in the explorer goes along too
        let sel = self.tree_files(cx);
        let tree_chip = (!sel.is_empty()).then(|| {
            let on = self.share_tree;
            let tip = format!(
                "{}\n\n{}",
                if on { format!("{who} sees what you selected in the explorer. Click to stop sharing it.") } else { format!("Not shared with {who}. Click to share your explorer selection.") },
                sel.join("\n")
            );
            h_flex()
                .id("tree-chip")
                .gap_1p5()
                .px_2()
                .py_0p5()
                .round_sm()
                .text_xs()
                .cursor_pointer()
                .border_1()
                .border_color(if on { hex(theme::accent()) } else { hex(theme::PAGE) })
                .bg(if on { hex(theme::WHITE) } else { hex(theme::CARD) })
                .text_color(if on { hex(theme::INK) } else { hex(theme::SIDEBAR) })
                .when(!on, |d| d.line_through())
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::accent_strong())).child("selected"))
                .child(tree_label(&sel))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.share_tree = !this.share_tree;
                    cx.notify();
                }))
        });
        v_flex()
            .flex_none()
            .w_full()
            .max_w(px(900.))
            .mx_auto()
            .gap_2()
            .px_3()
            .pb_3()
            .pt_2()
            .children(self.outbox_cards(cx))
            .children(self.completion_menu(cx))
            .when(tree_chip.is_some() || context.is_some() || self.has_attached() || self.uploading.is_some(), |d| {
                let mut row = h_flex().flex_wrap().gap_1p5().children(tree_chip).children(context);
                row = row.children(self.attached_chips(cx));
                if let Some(u) = &self.uploading {
                    row = row.child(div().text_xs().text_color(hex(theme::CHROME)).child(u.clone()));
                }
                d.child(row)
            })
            .child(
                div()
                    .when(self.menu.is_some(), |d| d.key_context("AgentMenu"))
                    .when(suggested, |d| d.key_context("AgentSuggest"))
                    .on_action(cx.listener(|this, _: &TakeSuggestion, window, cx| this.take_suggestion(window, cx)))
                    .on_action(cx.listener(|this, _: &MenuUp, _, cx| this.menu_move(-1, cx)))
                    .on_action(cx.listener(|this, _: &MenuDown, _, cx| this.menu_move(1, cx)))
                    .on_action(cx.listener(|this, _: &MenuPick, window, cx| {
                        let i = this.menu.as_ref().map_or(0, |m| m.index);
                        this.pick(i, window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &MenuClose, _, cx| this.close_completion(cx)))
                    .bg(hex(color)) // the header and the border are one shape
                    .border_2()
                    .border_color(hex(color))
                    .round_lg()
                    // where this message goes, in the server's color, right above what you type
                    .child(
                        h_flex()
                            .debug_selector(|| "composer-server".into())
                            .gap_2()
                            .px(px(10.))
                            .py(px(3.))
                            .text_sm()
                            .text_color(hex(theme::WHITE))
                            .child(div().flex_none().max_w(relative(0.6)).truncate().font_weight(FontWeight::BOLD).child(self.host.clone()))
                            .child(div().flex_1().min_w_0().truncate().text_xs().child(self.root.clone()))
                            .children(self.hold_sign(cx))
                            .children(self.working_sign()),
                    )
                    .child(div().rounded_b(theme::inner_radius(2.)).bg(hex(theme::WHITE)).child(theme::field(Textarea::new(&self.composer).appearance(false).p_2()))),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(self.attach_button(cx))
                    .children(agent)
                    .child(modes)
                    .child(models)
                    .child(div().flex_1())
                    // the first to make room
                    .child(div().debug_selector(|| "send-hint".into()).min_w_0().truncate().text_xs().text_color(hex(theme::CHROME)).child(if suggested { "Tab to use the suggestion" } else { "Enter to send · Shift+Enter for a new line" }))
                    // while it works too: Claude reads it when it gets there
                    .when(send_next, |d| {
                        d.child(buttons::main("send-next").flex_none().label("Send").disabled(self.uploading.is_some()).on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))))
                    })
                    .child(if busy {
                        let stop = if send_next { buttons::other("stop2", cx) } else { buttons::main("stop2") };
                        stop.debug_selector(|| "stop2".into()).flex_none().label("Stop").on_click(cx.listener(|this, _, _, cx| this.interrupt(cx)))
                    } else {
                        buttons::main("send").flex_none().label(format!("Send to {}", crate::servers::short(&self.host))).disabled(self.uploading.is_some()).on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                    }),
            )
    }
}

/// The conversation's rows. It stays at the end while messages come in, until you scroll up.
fn log_state() -> ListState {
    let log = ListState::new(1, ListAlignment::Top, px(600.));
    log.set_follow_mode(FollowMode::Tail);
    log
}

impl AgentPane {
    /// Row `ix` of the conversation. Only rows on screen (and just off it) are
    /// made, so a long conversation scrolls as fast as a short one.
    fn log_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let last = ix == self.items.len();
        let row = v_flex().w_full().max_w(px(900.)).mx_auto().px_3().gap_2().pb(px(if last { 12. } else { 8. }));
        let going = if last { self.on_its_way(cx) } else { Vec::new() };
        let Some(i) = ix.checked_sub(1) else {
            return div().w_full().child(self.log_top(row, going, cx)).into_any_element();
        };
        let Some(item) = self.items.get(i) else {
            return div().into_any_element(); // removed since the last frame
        };
        let item = self.render_item(i, item, window, cx);
        let rewind = self.rewind.as_ref().filter(|r| r.at == i).map(|r| self.rewind_card(r, cx));
        let come = self.arrivals.progress(ix, window, cx);
        let item = v_flex().gap_2().opacity(come).top(px(10. * (1. - come))).child(item).children(rewind);
        div().w_full().child(row.child(item).children(going)).into_any_element()
    }

    /// Above the first message: the setup notice, and what an empty conversation shows.
    fn log_top(&self, row: Div, going: Vec<AnyElement>, cx: &mut Context<Self>) -> Div {
        let setup = self.setup_notice(cx);
        let empty = self.items.is_empty() && self.current.is_none() && going.is_empty();
        let bare = setup.is_none() && !empty && going.is_empty();
        row.pt_3().when(bare, |d| d.pb_0()).children(setup).children(going).when(empty, |d| {
            d.child(
                v_flex()
                    .pt(px(80.))
                    .items_center()
                    .gap_2()
                    .text_color(hex(theme::CHROME))
                    .child(Icon::new(IconName::Bot).size(px(32.)).text_color(hex(theme::accent())))
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::INK)).child(format!("What should {} do?", self.who())))
                    .child(div().text_sm().child(format!("{} works in this folder on the host. Conversations keep running when you disconnect.", self.who()))),
            )
        })
    }

    /// Names row `i`'s motion: another conversation's row `i` is not the same card.
    fn row_key(&self, what: &str, i: usize) -> ElementId {
        ElementId::Name(format!("{what}-{}-{i}", self.open_seq).into())
    }

    /// Before a card opens or closes: what you clicked stays put, unless Claude is
    /// writing, when only scrolling up stops the view following.
    fn hold_still(&mut self) {
        if !self.current_session().is_some_and(|s| s.busy) {
            self.glide = None;
            self.log.pause_following_tail();
        }
    }

    /// Opens or folds all the thinking, here and in every other conversation, from
    /// now on. The one clicked, item `i`, stays where it is while the others change.
    fn fold_thoughts(&mut self, i: usize, cx: &mut Context<Self>) {
        self.pin(i);
        let fold = self.thoughts_open;
        if let Some((_, top)) = &mut self.pinned {
            // it's the words that stay, and a folded one has no card around them
            *top += if fold { THOUGHT_PAD } else { -THOUGHT_PAD };
        }
        crate::settings::update(cx, |s| s.thoughts_folded = fold); // every pane hears of it
    }

    /// Whether tools like `name` show all of themselves, where that goes for all of them.
    fn all_open(&self, name: &str) -> Option<bool> {
        if name == "Bash" { Some(self.outputs_open) } else { edits::is_edit(name).then_some(self.edits_open) }
    }

    /// The same for commands and what they said, and for edits and what they changed. One
    /// that opened by itself, because it failed, folds alone.
    fn fold_tool(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(Item::Tool { open, name, .. }) = self.items.get_mut(i) else { return };
        *open = !*open;
        let (open, edit) = (*open, edits::is_edit(name));
        let all = if edit { self.edits_open } else { self.outputs_open };
        if open == all {
            self.hold_still();
        } else {
            self.pin(i);
            crate::settings::update(cx, |s| if edit { s.edits_folded = !open } else { s.outputs_shown = open });
        }
        cx.notify();
    }

    /// Item `i` was clicked, and others will change height with it: it stays where it is.
    fn pin(&mut self, i: usize) {
        self.hold_still();
        self.pinned = self.log.bounds_for_item(i + 1).filter(|_| !self.follows()).map(|b| (i + 1, b.top()));
    }

    /// While the thinking or the commands open or close: keeps the row clicked in its place, and
    /// has rows out of sight measured again once they've got their new height.
    fn settle_folds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(start) = self.settling else { return };
        if let Some((row, top)) = self.pinned
            && let Some(now) = self.log.bounds_for_item(row) {
                self.log.scroll_by(now.top() - top);
            }
        if motion::settling(start, cx) {
            window.request_animation_frame();
        } else {
            (self.settling, self.pinned) = (None, None);
            self.log.remeasure_items(0..self.log.item_count());
        }
    }

    /// Tells the list how many rows there are now. Rows on screen are measured
    /// every frame, so only the count has to be kept in step.
    fn sync_log(&mut self) {
        let (had, now) = (self.log.item_count(), self.items.len() + 1);
        let kept = had.min(now);
        if had != now {
            self.log.splice(kept..had, now - kept);
            // your message was on screen already, on its way
            if now > had && !std::mem::take(&mut self.landed) {
                self.arrivals.add(had);
            }
            // a guess for rows never shown; with none, a fast scroll up lands at the very top
            let _ = self.log.clone().with_uniform_item_height(px(80.));
        }
    }
}

impl Drop for AgentPane {
    fn drop(&mut self) {
        self.rpc.close(); // Claude keeps working on the host
    }
}

impl Render for AgentPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // these go by where the rows were drawn, which adding rows makes the list forget
        self.glide_on(window, cx);
        let jump = self.jump_button(cx);
        self.settle_folds(window, cx);
        self.sync_log();
        self.keep_time(cx);
        let hinted = (self.who(), self.suggested().cloned());
        if self.hint_for != hinted {
            let text = hinted.1.clone().unwrap_or_else(|| hint(hinted.0, &self.host).into());
            self.hint_for = hinted;
            self.composer.update(cx, |c, cx| c.set_placeholder(text, window, cx));
        }
        let rows = cx.processor(|this, ix, window, cx| this.log_row(ix, window, cx));
        let (log, fading) = (self.log.clone(), self.log.clone());
        v_flex()
            .key_context("Agent")
            .size_full()
            .relative()
            .bg(hex(theme::PAGE))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(alpha(theme::accent(), 0.25)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| this.attach(paths.paths().to_vec(), window, cx)))
            .child(self.header(cx))
            .child(div().id("agent-log").relative().flex_1().min_h_0().child(list(self.log.clone(), rows).size_full()).child(seam::scrolled(move |_| seam::list_scroll(&log))).child(seam::more_below(fading, theme::PAGE)).child(self.keep_gliding()).child(scrollbars::light("log-bar", &self.log)).children(jump))
            .children(self.signin.as_ref().map(|(card, _)| div().flex_none().w_full().max_w(px(900.)).mx_auto().px_3().pt_2().child(card.clone())))
            .child(self.composer_view(cx))
            .when(self.menu_open.is_open(), |d| d.child(motion::drop_in(self.sessions_menu(cx), "sessions-in")))
    }
}

/// Reads claude.probe (the slash commands; `fresh` asks Claude Code again).
async fn load_probe(r: Rpc, this: WeakEntity<AgentPane>, fresh: bool, cx: &mut AsyncApp) {
    let res = r.get::<Probe>("claude.probe", json!({ "fresh": fresh })).await;
    let _ = this.update(cx, |this, cx| {
        match res {
            Ok(p) => {
                if !this.saw_init {
                    this.set_commands(p.commands.clone(), p.term_commands.clone());
                }
                this.probe = Some(p);
                this.probe_error.clear();
            }
            Err(e) => this.probe_error = e,
        }
        cx.emit(AgentEvent::State);
        cx.notify();
    });
}

/// "src/main.rs", or "3 items".
fn tree_label(sel: &[String]) -> String {
    if sel.len() == 1 { sel[0].clone() } else { format!("{} items", sel.len()) }
}

/// A conversation's state: a spinner while the agent works, an amber dot when it waits for you.
pub fn dot(state: State) -> AnyElement {
    let dot = |color| div().size(px(8.)).flex_none().rounded_full().bg(hex(color));
    match state {
        State::Waiting => dot(theme::WARNING).into_any_element(),
        State::Busy => motion::spinner(hex(theme::accent_strong()), px(14.)).into_any_element(),
        State::Idle => dot(theme::SIDEBAR).into_any_element(),
    }
}

/// Above and below what's in a thought's card.
const THOUGHT_PAD: Pixels = px(6.);

fn pre(id: impl Into<ElementId>, text: impl IntoElement, font: SharedString, bg: Hsla, fg: Hsla) -> Div {
    // the padding is outside the part that scrolls, so text never meets the corners
    div().px_2().py_1p5().round().bg(bg).text_color(fg).font_family(font).text_xs().whitespace_normal().child(ScrollBox::new(id, px(300.), text))
}

fn tool_detail(name: &str, input: &Value) -> String {
    let s = |k: &str| input[k].as_str().unwrap_or_default().to_string();
    match name {
        "Bash" => s("command"),
        _ if edits::is_edit(name) => edits::lines(name, input),
        _ => serde_json::to_string_pretty(input).unwrap_or_default(),
    }
}

fn clip(s: &str, n: usize) -> String {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > n { t.chars().take(n - 1).collect::<String>() + "…" } else { t }
}

fn ago(ms: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let s = ((now - ms) / 1000).max(0);
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", s / 60),
        3600..86400 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86400),
    }
}

#[cfg(test)]
mod tests {
    // not super::*: gpui's own `test` macro would shadow the standard one
    use super::attach::image_type;
    use super::stamp;

    #[test]
    fn attachment_folder_names() {
        let s = stamp();
        assert_eq!(s.len(), 15, "{s}");
        assert!(s.starts_with("20") && s.as_bytes()[8] == b'-', "{s}");
        assert_eq!(image_type(std::path::Path::new("a/Shot.PNG")), Some("image/png"));
        assert_eq!(image_type(std::path::Path::new("notes.pdf")), None);
    }
}

/// The conversation on screen, with a real raylithd behind it (see testkit).
#[cfg(test)]
mod view {
    use super::{AgentPane, Begin, Item};
    use gpui::{ScrollDelta, ScrollEvent, VisualTestContext, point, px};
    use gpui_kit::Entity;
    use serde_json::json;

    /// Claude writes `n` paragraphs of `kind` ("thinking" or "text").
    fn write(pane: &Entity<AgentPane>, cx: &mut VisualTestContext, kind: &str, n: usize) {
        let delta = if kind == "thinking" { "thinking_delta" } else { "text_delta" };
        for i in 0..n {
            let ev = json!({"type": "content_block_delta", "delta": {"type": delta, (kind): format!("line {i}\n\n")}});
            pane.update(cx, |p, cx| {
                p.apply("agent", json!({"m": {"type": "stream_event", "event": ev}}));
                cx.notify();
            });
        }
        cx.run_until_parked();
    }

    fn scroll(cx: &mut VisualTestContext, dy: f32) {
        let delta = ScrollDelta::Pixels(point(px(0.), px(dy)));
        cx.simulate_event(ScrollEvent { position: point(px(300.), px(200.)), delta, ..Default::default() });
        cx.run_until_parked();
    }

    #[test]
    #[ignore]
    fn codex_is_drawn_like_claude() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-codex");
        let (rpc, root) = (d.rpc.clone(), d.target.root.clone());
        let draft = super::Draft { agent: super::CODEX.into(), ..Default::default() };
        let handle = cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::This(Box::new(draft)), window, cx));
        let pane = handle.root(&mut cx).expect("agent window");
        let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
        pane.update(cx, |p, _| {
            assert_eq!((p.who(), p.mode_and_model()), ("Codex", (String::new(), String::new())), "Codex starts on its own defaults");
            p.apply("agent", json!({"m": {"type": "system", "subtype": "init", "agent": "Codex", "claude_code_version": "9.9", "model": "GPT-5"}}));
            p.apply("agent", json!({"m": {"type": "system", "subtype": "raylith_note", "text": "Sign in first."}}));
            let tool = |name: &str, input: serde_json::Value| json!({"m": {"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "c1", "name": name, "input": input}]}}});
            p.apply("agent", tool("Bash", json!({"command": "ls"})));
            p.apply("agent", tool("Edit", json!({"file_path": "/x/a.rs", "old_string": "a", "new_string": "b"})));
            let notes: Vec<_> = p.items.iter().filter_map(|i| if let Item::Note(n) = i { Some(n.as_str()) } else { None }).collect();
            assert_eq!(notes, ["Codex 9.9 · GPT-5", "Sign in first."]);
            let tools: Vec<_> = p.items.iter().filter_map(|i| if let Item::Tool { name, .. } = i { Some(name.as_str()) } else { None }).collect();
            assert_eq!(tools, ["Edit"], "a tool shown again is one row, updated");
        });
        pane.update(cx, |p, cx| p.set_agent("", cx));
        assert_eq!(pane.read_with(cx, |p, _| (p.who(), p.mode_and_model().0)), ("Claude", super::DEFAULT_MODE.to_string()));
    }

    #[test]
    #[ignore]
    fn the_status_bar_shows_the_limits_of_the_agent_on_screen() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-codex-limits");
        let (rpc, root) = (d.rpc.clone(), d.target.root.clone());
        let draft = super::Draft { agent: super::CODEX.into(), ..Default::default() };
        let handle = cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::This(Box::new(draft)), window, cx));
        let pane = handle.root(&mut cx).expect("agent window");
        let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
        let window = |label: &str, pct| super::LimitWindow { label: label.into(), pct, resets: String::new() };
        pane.update(cx, |p, _| {
            p.limits = None;
            p.probe = Some(super::Probe { windows: vec![window("Current session", 40)], ..Default::default() });
            p.codex_limits = Some(super::CodexLimits { windows: vec![window("5-hour limit", 6), window("Weekly limit", 1)], exhausted: false, at: chrono::Utc::now().timestamp_millis(), plan: "plus".into() });
            let sum = p.host_summary();
            assert!(sum.codex && sum.codex_line.is_some(), "Codex's line, not Claude's");
            assert_eq!(sum.windows.iter().map(|w| (w.label.as_str(), w.pct)).collect::<Vec<_>>(), [("5-hour limit", 6), ("Weekly limit", 1)]);
            assert_eq!(sum.usage_age, Some(0));
        });
        pane.update(cx, |p, cx| p.set_agent("", cx));
        let sum = pane.read_with(cx, |p, _| p.host_summary());
        assert!(!sum.codex && sum.codex_line.is_none() && sum.windows.len() == 1 && sum.windows[0].pct == 40, "Claude's again");

        // Refresh, with Codex never run on this host: it says so, and keeps what it had
        pane.update(cx, |p, cx| {
            p.set_agent(super::CODEX, cx);
            p.refresh_usage(cx);
        });
        let said = crate::testkit::settle(cx, |cx| pane.read_with(cx, |p, _| !p.codex_limits_error.is_empty()));
        assert!(said, "the refresh never answered");
        let sum = pane.read_with(cx, |p, _| p.host_summary());
        assert!(sum.usage_error.contains("hasn't run") && sum.windows.len() == 2, "{}", sum.usage_error);
    }

    #[test]
    #[ignore]
    fn codex_menus_list_what_codex_offers_before_it_starts() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-codex-offer");
        let (rpc, root) = (d.rpc.clone(), d.target.root.clone());
        let draft = super::Draft { agent: super::CODEX.into(), ..Default::default() };
        let handle = cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::This(Box::new(draft)), window, cx));
        let pane = handle.root(&mut cx).expect("agent window");
        let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
        let choice = |id: &str, name: &str| super::Choice { id: id.into(), name: name.into() };
        let offer = super::CodexOffer {
            modes: vec![choice("read-only", "Read-only"), choice("agent", "Auto review")],
            models: vec![choice("gpt-x", "X")],
            mode: "agent".into(),
            model: "gpt-x".into(),
        };
        pane.update(cx, |p, cx| {
            assert_eq!(p.choices().0, [(String::new(), "Default".to_string())], "nothing known yet");
            p.offered(offer.clone(), cx);
            assert_eq!(p.mode_and_model(), ("agent".to_string(), "gpt-x".to_string()), "Codex's own start");
            assert_eq!(p.choices().0.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(), ["Read-only", "Auto review"]);
            p.configure(json!({ "mode": "read-only" }), cx);
            p.offered(offer, cx);
            assert_eq!(p.mode_and_model().0, "read-only", "a later answer keeps what you picked");
            p.set_agent("", cx);
            p.set_agent(super::CODEX, cx);
            assert_eq!(p.mode_and_model(), ("agent".to_string(), "gpt-x".to_string()), "known already when picked again");
        });
    }

    #[test]
    #[ignore]
    fn one_model_menu_for_both_agents() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-models");
        let (rpc, root) = (d.rpc.clone(), d.target.root.clone());
        let handle = cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::This(Box::default()), window, cx));
        let pane = handle.root(&mut cx).expect("agent window");
        let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
        let names = |p: &AgentPane| p.model_sections().iter().map(|s| s.name).collect::<Vec<_>>();
        pane.update(cx, |p, cx| {
            assert_eq!(names(p), ["Claude"], "no Codex on this host: Claude's alone");
            let choice = |id: &str| super::Choice { id: id.into(), name: id.to_uppercase() };
            p.offered(super::CodexOffer { modes: vec![choice("agent")], models: vec![choice("gpt-x")], mode: "agent".into(), model: "gpt-x".into() }, cx);
            assert_eq!(names(p), ["Claude", "Codex"]);
            assert_eq!(p.mode_and_model(), (super::DEFAULT_MODE.to_string(), String::new()), "Codex's picks don't touch Claude's");
            // before the first message, a Codex model makes it a Codex conversation
            p.pick_model(super::CODEX, "gpt-x".into(), cx);
            assert_eq!((p.who(), p.mode_and_model()), ("Codex", ("agent".to_string(), "gpt-x".to_string())));
            p.pick_model("", "opus".into(), cx);
            assert_eq!((p.who(), p.mode_and_model()), ("Claude", (super::DEFAULT_MODE.to_string(), "opus".to_string())));
        });
    }

    #[test]
    #[ignore]
    fn codex_offers_to_install_itself() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-codex-install");
        let (rpc, root) = (d.rpc.clone(), d.target.root.clone());
        let draft = super::Draft { agent: super::CODEX.into(), ..Default::default() };
        let handle = cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::This(Box::new(draft)), window, cx));
        let pane = handle.root(&mut cx).expect("agent window");
        let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
        // Codex by choice: one that only starts with it goes to Claude where Claude is and Codex isn't
        pane.update(cx, |p, cx| p.set_agent(super::CODEX, cx));
        // the test daemon's home has no Codex: it says how to install it
        for _ in 0..100 {
            if pane.read_with(cx, |p, _| p.codex_status.is_some()) {
                break;
            }
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let status = pane.read_with(cx, |p, _| p.codex_status.clone()).expect("codex.status answered");
        let installed = format!("{status:?}").contains("installed: true"); // codex-acp on this machine's PATH
        assert!(installed || format!("{status:?}").contains("install-codex.sh"), "{status:?}");
        pane.update(cx, |p, cx| {
            assert_eq!(p.setup_notice(cx).is_some(), !installed, "the install card shows only while Codex is missing");
            let line = p.host_summary().codex_line;
            assert!(if installed { matches!(line, Some(super::CodexLine::Ready(_))) } else { matches!(line, Some(super::CodexLine::NotInstalled)) }, "the status bar says the same");
            p.set_agent("", cx);
            p.claude = None;
            assert!(p.setup_notice(cx).is_none(), "not for Claude");
        });
    }

    #[test]
    #[ignore]
    fn follows_the_text_until_you_scroll_up_and_keeps_thinking_open() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-view");
        let (rpc, root) = (d.rpc.clone(), d.target.root.clone());
        let handle = cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::Latest, window, cx));
        let pane = handle.root(&mut cx).expect("agent window");
        let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
        let following = |cx: &mut VisualTestContext| pane.read_with(cx, |p, _| p.follows());

        write(&pane, cx, "thinking", 60);
        pane.update(cx, |p, _| p.finish_thinking(Some("all of it".into())));
        assert!(pane.read_with(cx, |p, _| p.thoughts_open && matches!(p.items.last(), Some(Item::Thinking { live: false, .. }))));

        write(&pane, cx, "text", 60);
        assert!(following(cx), "follows while you leave it alone");
        while cx.update(|window, cx| window.simulate_next_frame(cx)) > 0 {
            cx.executor().advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
        }
        scroll(cx, 100.);
        let top = |cx: &mut VisualTestContext| pane.read_with(cx, |p, _| p.log.logical_scroll_top());
        let before = top(cx);
        write(&pane, cx, "text", 20);
        assert!(!following(cx), "scrolling up stops it");
        assert_eq!((before.item_ix, before.offset_in_item), (top(cx).item_ix, top(cx).offset_in_item));
        scroll(cx, -5000.);
        write(&pane, cx, "text", 5);
        assert!(following(cx), "back at the end, it follows again");
    }

    #[test]
    #[ignore]
    fn glides_to_the_end_as_messages_come_in() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-glide");
        let (rpc, root) = (d.rpc.clone(), d.target.root.clone());
        let handle = cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::Latest, window, cx));
        let pane = handle.root(&mut cx).expect("agent window");
        let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
        let left = |cx: &mut VisualTestContext| pane.read_with(cx, |p, _| crate::seam::list_left(&p.log));
        // frames until nothing asks for another: how much was left at each
        let frames = |cx: &mut VisualTestContext| {
            let mut seen = vec![left(cx)];
            while cx.update(|window, cx| window.simulate_next_frame(cx)) > 0 && seen.len() < 200 {
                cx.executor().advance_clock(std::time::Duration::from_millis(16));
                cx.run_until_parked();
                seen.push(left(cx));
            }
            seen
        };
        for _ in 0..12 {
            pane.update(cx, |p, cx| {
                p.pretend_ran("ls", &"line\n".repeat(6), true, cx);
            });
        }
        cx.run_until_parked();
        frames(cx);
        assert!(left(cx) <= px(1.), "not at the end");
        // more comes in: nothing jumps, and then it's brought down bit by bit
        pane.update(cx, |p, cx| {
            p.pretend_ran("ls", &"line\n".repeat(6), true, cx);
        });
        cx.run_until_parked();
        let way = frames(cx);
        assert!(way[0] > px(60.), "it jumped: {way:?}");
        assert!(way.windows(2).all(|w| w[1] <= w[0]) && way.len() > 8, "not smooth: {way:?}");
        assert!(way.windows(2).all(|w| w[0] - w[1] < way[0] / 2.), "a jump in it: {way:?}");
        assert!(way.last().is_some_and(|l| *l <= px(1.)), "never got there: {way:?}");
        // scrolling up on the way there stops it
        pane.update(cx, |p, cx| {
            p.pretend_ran("ls", &"line\n".repeat(6), true, cx);
        });
        cx.run_until_parked();
        scroll(cx, 100.);
        let way = frames(cx);
        assert!(way.last().is_some_and(|l| *l > px(100.)), "it went on by itself: {way:?}");
        assert!(!pane.read_with(cx, |p, _| p.follows()));
        // the button takes you back, and it follows again
        assert!(cx.debug_bounds("jump-to-end").is_some(), "no way back down");
        scroll(cx, 5000.);
        let at = cx.debug_bounds("jump-to-end").expect("the button").center();
        cx.simulate_click(at, Default::default());
        cx.run_until_parked();
        let way = frames(cx);
        assert!(way.last().is_some_and(|l| *l <= px(1.)) && pane.read_with(cx, |p, _| p.follows()), "not at the end: {way:?}");
        assert!(cx.debug_bounds("jump-to-end").is_none(), "the button's still there");
        // an answer is followed until it's at the top, and stays there while it's written
        let top = |cx: &mut VisualTestContext| {
            pane.read_with(cx, |p, _| {
                let row = p.items.iter().rposition(|i| matches!(i, Item::Assistant { .. })).expect("an answer") + 1;
                p.log.bounds_for_item(row).map(|b| f32::from(b.top() - p.log.viewport_bounds().top()))
            })
        };
        write(&pane, cx, "text", 2);
        frames(cx);
        assert!(left(cx) <= px(1.) && top(cx).is_some_and(|t| t > 50.), "a short one is followed: {:?}", top(cx));
        for _ in 0..3 {
            write(&pane, cx, "text", 30);
            let way = frames(cx);
            assert!(way.len() < 200, "frames go on with nowhere to go");
            assert!(top(cx).is_some_and(|t| (0. ..=9.).contains(&t)), "not at the top: {:?}", top(cx));
        }
        assert!(left(cx) > px(100.));
        // more work after it is followed again
        pane.update(cx, |p, cx| {
            p.live_text = None;
            p.pretend_ran("ls", "x", false, cx);
        });
        cx.run_until_parked();
        frames(cx);
        assert!(left(cx) <= px(1.), "it stayed behind");
        // and the button goes to the end of an answer that's still being written
        write(&pane, cx, "text", 60);
        frames(cx);
        let at = cx.debug_bounds("jump-to-end").expect("the button").center();
        cx.simulate_click(at, Default::default());
        cx.run_until_parked();
        frames(cx);
        write(&pane, cx, "text", 5);
        frames(cx);
        assert!(left(cx) <= px(1.), "it didn't keep to the end");
    }

    #[test]
    #[ignore]
    fn the_final_message_of_a_turn_is_outlined() {
        use serde_json::Value;
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-final");
        let (rpc, root) = (d.rpc.clone(), d.target.root.clone());
        let handle = cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::Latest, window, cx));
        let pane = handle.root(&mut cx).expect("agent window");
        let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
        let say = |text: &str, stop: Value| json!({ "m": { "type": "assistant", "message": { "content": [{ "type": "text", "text": text }], "stop_reason": stop } } });
        let run = json!({ "m": { "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "t", "name": "Bash", "input": { "command": "ls" } }] } } });
        let ends = |failed: bool| json!({ "m": { "type": "result", "subtype": "success", "is_error": failed, "result": if failed { "stopped" } else { "" } } });
        let you = |n: i64| json!({ "text": "go on", "n": n });
        let mut then = |events: &[(&str, Value)]| {
            pane.update(cx, |p, cx| {
                for (name, data) in events {
                    p.apply(name, data.clone());
                }
                cx.notify();
                let outlined = p.items.iter().filter_map(|i| if let Item::Assistant { text, last: true, .. } = i { Some(text.to_string()) } else { None });
                outlined.collect::<Vec<_>>()
            })
        };
        // live: only the end of the turn says which it was, though you've said more since
        assert!(then(&[("agent.user", you(1)), ("agent", say("I'll look.", Value::Null)), ("agent", run), ("agent", say("It's one.", Value::Null))]).is_empty(), "it isn't done yet");
        assert_eq!(then(&[("agent.user", you(2)), ("agent", ends(false))]), ["It's one."]);
        // stopped, it never got to one
        assert_eq!(then(&[("agent", say("Next,", Value::Null)), ("agent", ends(true))]), ["It's one."]);
        // stored: the messages say it themselves
        let stored = [("agent.user", you(3)), ("agent", say("Let me see.", json!("tool_use"))), ("agent", say("It's two.", json!("end_turn")))];
        assert_eq!(then(&stored), ["It's one.", "It's two."]);
        cx.run_until_parked();
        assert!(cx.debug_bounds("final-message").is_some());
    }

    #[test]
    #[ignore]
    fn goes_back_to_what_you_asked_and_drags_by_the_scrollbar() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-prompts");
        let (rpc, root) = (d.rpc.clone(), d.target.root.clone());
        let handle = cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::Latest, window, cx));
        let pane = handle.root(&mut cx).expect("agent window");
        let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
        let frames = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            for _ in 0..200 {
                if cx.update(|window, cx| window.simulate_next_frame(cx)) == 0 {
                    break;
                }
                cx.executor().advance_clock(std::time::Duration::from_millis(16));
                cx.run_until_parked();
            }
        };
        assert!(cx.debug_bounds("prompt-up").is_none(), "nothing to go back to yet");
        for n in 0..3 {
            pane.update(cx, |p, cx| {
                p.items.push(Item::User { text: format!("Prompt {n}"), context: vec![], uuid: None, images: 0, n: 0 });
                for _ in 0..8 {
                    p.pretend_ran("ls", &"line\n".repeat(6), true, cx);
                }
            });
        }
        frames(cx);
        // which of them is at the top of the view
        let at_top = |cx: &mut VisualTestContext| {
            pane.read_with(cx, |p, _| {
                let top = p.log.viewport_bounds().top();
                let is = |row: usize| p.log.bounds_for_item(row).is_some_and(|b| (0. ..=9.).contains(&f32::from(b.top() - top)));
                p.items.iter().enumerate().find_map(|(i, item)| match item {
                    Item::User { text, .. } if is(i + 1) => Some(text.clone()),
                    _ => None,
                })
            })
        };
        let press = |cx: &mut VisualTestContext, button: &'static str| {
            let at = cx.debug_bounds(button).unwrap_or_else(|| panic!("no {button}")).center();
            cx.simulate_click(at, Default::default());
            frames(cx);
        };
        let left = |cx: &mut VisualTestContext| pane.read_with(cx, |p, _| crate::seam::list_left(&p.log));
        assert!(left(cx) <= px(1.), "not at the end");
        for want in ["Prompt 2", "Prompt 1", "Prompt 0", "Prompt 0"] {
            press(cx, "prompt-up");
            assert_eq!(at_top(cx).as_deref(), Some(want));
        }
        for want in ["Prompt 1", "Prompt 2"] {
            press(cx, "prompt-down");
            assert_eq!(at_top(cx).as_deref(), Some(want));
        }
        // what comes in meanwhile doesn't take you away from it
        pane.update(cx, |p, cx| {
            p.pretend_ran("ls", "x", false, cx);
        });
        frames(cx);
        assert_eq!(at_top(cx).as_deref(), Some("Prompt 2"));
        press(cx, "prompt-down");
        assert!(left(cx) <= px(1.) && pane.read_with(cx, |p, _| p.follows()), "after the last it's the end");
        // the handle is at the bottom of the right edge: dragged to the top, it's the start
        let view = pane.read_with(cx, |p, _| p.log.viewport_bounds());
        let left_button = gpui_kit::MouseButton::Left;
        let (from, to) = (point(view.right() - px(7.), view.bottom() - px(20.)), point(view.right() - px(7.), view.top() + px(2.)));
        cx.simulate_mouse_down(from, left_button, Default::default());
        cx.simulate_mouse_move(point(from.x, view.center().y), left_button, Default::default());
        cx.run_until_parked();
        let half = left(cx);
        assert!(half > px(100.), "it didn't move: {half:?}");
        cx.simulate_mouse_move(to, left_button, Default::default());
        cx.simulate_mouse_up(to, left_button, Default::default());
        frames(cx);
        assert!(left(cx) > half && !pane.read_with(cx, |p, _| p.follows()), "it went back by itself");
        assert_eq!(pane.read_with(cx, |p, _| p.log.logical_scroll_top().item_ix), 0, "not at the start");
    }

    #[test]
    #[ignore]
    fn an_answer_that_comes_all_at_once_starts_below_the_top() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-at-once");
        let (rpc, root) = (d.rpc.clone(), d.target.root.clone());
        let handle = cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::Latest, window, cx));
        let pane = handle.root(&mut cx).expect("agent window");
        let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
        // how far the answer starts below the top of the view, frame by frame
        let frames = |cx: &mut VisualTestContext| {
            let mut seen = vec![];
            loop {
                cx.run_until_parked();
                seen.push(pane.read_with(cx, |p, _| {
                    let row = p.items.iter().rposition(|i| matches!(i, Item::Assistant { .. })).expect("an answer") + 1;
                    let drawn = p.log.bounds_for_item(row).map(|b| f32::from(b.top() - p.log.viewport_bounds().top()));
                    drawn.unwrap_or(if row < p.log.logical_scroll_top().item_ix { f32::MIN } else { f32::MAX })
                }));
                if cx.update(|window, cx| window.simulate_next_frame(cx)) == 0 || seen.len() > 200 {
                    return seen;
                }
                cx.executor().advance_clock(std::time::Duration::from_millis(16));
            }
        };
        let done = json!({"m": {"type": "result", "subtype": "success"}});
        for lines in [40, 60, 200] {
            // the work before it is long enough that the answer starts out of sight
            pane.update(cx, |p, cx| {
                p.live_text = None;
                for _ in 0..8 {
                    p.pretend_ran("ls", &"line\n".repeat(30), true, cx);
                }
            });
            write(&pane, cx, "text", lines);
            frames(cx);
            // the end of a turn adds a row while the answer's held
            pane.update(cx, |p, cx| {
                p.apply("agent", done.clone());
                cx.notify();
            });
            let seen = frames(cx);
            assert!(seen.iter().all(|t| *t >= 0.), "{lines} lines: it went past the top: {seen:?}");
            assert!(seen.last().is_some_and(|t| *t <= 9.), "{lines} lines: it isn't at the top: {seen:?}");
        }
    }

    #[test]
    #[ignore]
    fn tab_takes_what_claude_suggests() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-suggest");
        let (rpc, root) = (d.rpc.clone(), d.target.root.clone());
        let handle = cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::Latest, window, cx));
        let pane = handle.root(&mut cx).expect("agent window");
        let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
        let say = |cx: &mut VisualTestContext, name: &str, data: serde_json::Value| {
            pane.update(cx, |p, cx| {
                p.apply(name, data);
                cx.notify();
            });
            cx.run_until_parked();
        };
        let suggest = json!({"m": {"type": "prompt_suggestion", "suggestion": "run the\ntests"}});
        let shown = |cx: &mut VisualTestContext| pane.read_with(cx, |p, _| p.hint_for.1.clone().map(|s| s.to_string()));
        let typed = |cx: &mut VisualTestContext| pane.read_with(cx, |p, cx| p.typed(cx));
        pane.update_in(cx, |p, window, cx| p.focus(window, cx));
        say(cx, "agent", json!({"m": {"type": "result", "subtype": "success"}}));
        assert_eq!(shown(cx), None);
        say(cx, "agent", suggest.clone());
        assert_eq!(shown(cx).as_deref(), Some("run the tests"), "in the empty box, on one line");
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        cx.simulate_input(" twice"); // the cursor is after it
        assert_eq!(typed(cx), "run the tests twice");
        // not over what you're writing
        pane.update_in(cx, |p, window, cx| p.composer.update(cx, |c, cx| c.set_value("mine", window, cx)));
        cx.run_until_parked();
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        assert!(typed(cx).contains("mine") && !typed(cx).contains("tests"), "{:?}", typed(cx));
        // gone once you've said something
        say(cx, "agent.user", json!({"text": "hi", "n": 0}));
        assert_eq!(shown(cx), None);
    }

    #[test]
    #[ignore]
    fn a_message_that_didnt_arrive_isnt_lost() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        static UP: AtomicBool = AtomicBool::new(false);
        static GOT: AtomicUsize = AtomicUsize::new(0);
        let mut cx = crate::testkit::ui_app();
        let rpc = crate::testkit::stand_in(|method, _| match method {
            "agent.attach" => Ok(json!({ "sessions": [{ "sid": "s1" }] })),
            "agent.open" => Ok(json!({ "session": { "sid": "s1" }, "events": [] })),
            "agent.send" if !UP.load(Ordering::SeqCst) => Err("no room on the server".into()),
            "agent.send" => {
                GOT.fetch_add(1, Ordering::SeqCst);
                Ok(json!(null))
            }
            _ => Ok(json!({})),
        });
        let handle = cx.add_window(|window, cx| AgentPane::new(rpc, "/srv/app".into(), String::new(), Begin::Latest, window, cx));
        let pane = handle.root(&mut cx).expect("a pane");
        let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
        use crate::testkit::settle;
        pane.update(cx, |p, cx| p.pretend_turn(super::State::Idle, cx));
        let say = |cx: &mut VisualTestContext, text: &str| {
            pane.update_in(cx, |p, window, cx| {
                p.composer.update(cx, |c, cx| c.set_value(text.to_string(), window, cx));
                p.snippets.push(("terminal".into(), "make: ***".into()));
                p.submit(window, cx);
            });
            assert!(settle(cx, |cx| cx.debug_bounds("unsent").is_some()), "it went missing without a word");
        };
        say(cx, "fix the build");
        assert_eq!(pane.read_with(cx, |p, cx| p.typed(cx)), "");
        // back in the box, with what went along
        let id = pane.read_with(cx, |p, _| p.sent);
        pane.update_in(cx, |p, window, cx| p.put_back(id, window, cx));
        assert_eq!(pane.read_with(cx, |p, cx| (p.typed(cx), p.snippets.len(), p.outbox.len())), ("fix the build".into(), 1, 0));
        pane.update(cx, |p, _| p.snippets.clear());
        say(cx, "fix the build");
        UP.store(true, Ordering::SeqCst);
        let id = pane.read_with(cx, |p, _| p.sent);
        pane.update(cx, |p, cx| p.send_again(id, cx));
        assert!(settle(cx, |cx| pane.read_with(cx, |p, _| p.outbox.is_empty())), "still not sent");
        assert_eq!(GOT.load(Ordering::SeqCst), 1, "sent more than once");
        // Codex takes one at a time: the next stays in the box
        pane.update_in(cx, |p, window, cx| {
            p.agent = super::CODEX.into();
            p.sessions.values_mut().for_each(|s| (s.agent, s.busy) = (super::CODEX.into(), true));
            p.composer.update(cx, |c, cx| c.set_value("and then", window, cx));
            p.submit(window, cx);
        });
        assert_eq!(pane.read_with(cx, |p, cx| (p.typed(cx), p.outbox.len())), ("and then".into(), 0));
    }

    #[test]
    #[ignore]
    fn edits_show_what_changed_and_remember_when_folded() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-edits");
        let mut open = || {
            let (rpc, root) = (d.connected().rpc, d.target.root.clone());
            cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::Latest, window, cx))
        };
        let (one, two) = (open(), open());
        let (pane, other) = (one.root(&mut cx).expect("a pane"), two.root(&mut cx).expect("another"));
        let cx = &mut VisualTestContext::from_window(one.into(), &cx);
        let a = pane.update(cx, |p, cx| p.pretend_edit("a\nb\n", "a\nc\n", cx));
        let b = other.update(cx, |p, cx| p.pretend_edit("a\n", "b\n", cx));
        let command = pane.update(cx, |p, cx| p.pretend_ran("ls", "x", false, cx));
        let is_open = |p: &Entity<AgentPane>, cx: &mut VisualTestContext, i| p.read_with(cx, |p, _| p.is_open(i));
        cx.run_until_parked();
        assert!(is_open(&pane, cx, a) && is_open(&other, cx, b), "edits show at first");
        assert!(cx.debug_bounds("edit-lines").is_some());
        // folding one folds them all, and the next; commands go their own way
        pane.update(cx, |p, cx| p.fold_tool(a, cx));
        cx.run_until_parked();
        assert!(!is_open(&pane, cx, a) && !is_open(&other, cx, b), "not all folded");
        assert!(cx.update(|_, cx| crate::settings::get(cx).edits_folded), "not remembered");
        let next = pane.update(cx, |p, cx| p.pretend_edit("c\n", "d\n", cx));
        assert!(!is_open(&pane, cx, next));
        pane.update(cx, |p, cx| p.fold_tool(command, cx));
        cx.run_until_parked();
        assert!(is_open(&pane, cx, command) && !is_open(&pane, cx, next), "commands and edits aren't one");
        pane.update(cx, |p, cx| p.fold_tool(next, cx));
        cx.run_until_parked();
        assert!(is_open(&pane, cx, a) && is_open(&other, cx, b) && is_open(&pane, cx, next), "not all open again");
    }

    #[test]
    #[ignore]
    fn commands_remember_whether_what_they_said_shows() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-outputs");
        let mut open = || {
            let (rpc, root) = (d.connected().rpc, d.target.root.clone());
            cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::Latest, window, cx))
        };
        let (one, two) = (open(), open());
        let (pane, other) = (one.root(&mut cx).expect("a pane"), two.root(&mut cx).expect("another"));
        let cx = &mut VisualTestContext::from_window(one.into(), &cx);
        // only the commands: a note from the daemon can come in between
        let run = |p: &gpui::Entity<AgentPane>, cx: &mut VisualTestContext, failed| p.update(cx, |p, cx| p.pretend_ran("ls", "a\nb", failed, cx));
        let shown = |p: &gpui::Entity<AgentPane>, cx: &mut VisualTestContext| p.read_with(cx, |p, _| p.items.iter().filter_map(|i| if let Item::Tool { open, .. } = i { Some(*open) } else { None }).collect::<Vec<_>>());
        let fold = |cx: &mut VisualTestContext, i| {
            pane.update(cx, |p, cx| p.fold_tool(i, cx));
            cx.run_until_parked();
        };
        // folded at first, but for one that failed, which folds alone
        let (first, bad, last) = (run(&pane, cx, false), run(&pane, cx, true), run(&pane, cx, false));
        run(&other, cx, false);
        assert_eq!(shown(&pane, cx), [false, true, false]);
        fold(cx, bad);
        assert_eq!(shown(&pane, cx), [false; 3]);
        assert!(!cx.update(|_, cx| crate::settings::get(cx).outputs_shown));
        // one opened opens them all, in the other conversation too, and new ones come open
        fold(cx, first);
        assert_eq!((shown(&pane, cx), shown(&other, cx)), (vec![true; 3], vec![true]));
        assert!(cx.update(|_, cx| crate::settings::get(cx).outputs_shown), "not remembered");
        let ran = json!({ "m": { "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" } }] } } });
        pane.update(cx, |p, _| p.apply("agent", ran));
        assert_eq!(shown(&pane, cx), [true; 4]);
        // and one folded folds them all
        fold(cx, last);
        assert_eq!((shown(&pane, cx), shown(&other, cx)), (vec![false; 4], vec![false]));
        assert!(!cx.update(|_, cx| crate::settings::get(cx).outputs_shown));
        assert!(pane.read_with(cx, |p, _| p.thoughts_open), "the thinking isn't part of it");
    }

    #[test]
    #[ignore]
    fn folding_a_thought_folds_them_all_and_stays() {
        let mut cx = crate::testkit::ui_app();
        let d = crate::testkit::local_daemon("agent-thoughts");
        let mut open = || {
            let (rpc, root) = (d.connected().rpc, d.target.root.clone());
            cx.add_window(|window, cx| AgentPane::new(rpc, root, String::new(), Begin::Latest, window, cx))
        };
        let (one, two) = (open(), open());
        let (pane, other) = (one.root(&mut cx).expect("a pane"), two.root(&mut cx).expect("another"));
        let cx = &mut VisualTestContext::from_window(one.into(), &cx);
        // two thoughts with an aside between them, then the answer
        let long = "a line of it\n\n".repeat(4);
        pane.update(cx, |p, cx| {
            let say = |t: &str| Item::Assistant { text: t.to_string().into(), live: false, last: false };
            p.pretend_thinking(&long, cx);
            p.items.push(say("I'll look."));
            p.pretend_thinking(&long, cx);
            p.items.push(say("Here it is."));
        });
        // draws until it's done moving
        let settle = |cx: &mut VisualTestContext| {
            for _ in 0..30 {
                cx.executor().advance_clock(std::time::Duration::from_millis(20));
                pane.update(cx, |_, cx| cx.notify());
                cx.run_until_parked();
            }
        };
        settle(cx);
        let height = |cx: &mut VisualTestContext, i: usize| pane.read_with(cx, |p, _| p.log.bounds_for_item(i + 1).expect("on screen").size.height);
        let (was, header) = ([height(cx, 0), height(cx, 2)], cx.debug_bounds("think-2").expect("the second thought"));
        cx.simulate_click(header.center(), gpui::Modifiers::none());
        settle(cx);
        for (i, was) in [(0, was[0]), (2, was[1])] {
            assert!(height(cx, i) < was / 2., "thought {i} is still open: {:?}, was {was:?}, folded {:?}", height(cx, i), cx.update(|_, cx| crate::settings::get(cx).thoughts_folded));
        }
        assert!(other.read_with(cx, |p, _| !p.thoughts_open), "the other conversation's are still open");
        assert!(cx.update(|_, cx| crate::settings::get(cx).thoughts_folded), "not remembered");
        // new ones come folded, and one opened opens them all
        pane.update(cx, |p, cx| p.pretend_thinking(&long, cx));
        settle(cx);
        assert!(height(cx, 4) < was[0] / 2., "a new thought came open");
        let header = cx.debug_bounds("think-2").expect("the second thought");
        cx.simulate_click(header.center(), gpui::Modifiers::none());
        settle(cx);
        assert_eq!([height(cx, 0), height(cx, 2)], was);
        assert!(!cx.update(|_, cx| crate::settings::get(cx).thoughts_folded));
        assert!(other.read_with(cx, |p, _| p.thoughts_open));
        // in the middle of a long conversation, the one clicked doesn't move (near its end it
        // has to: folded, what's under it no longer fills the window)
        pane.update(cx, |p, cx| (0..40).for_each(|_| p.pretend_thinking("short\n\nthought", cx)));
        settle(cx);
        scroll(cx, 2000.);
        settle(cx);
        let seen: Vec<usize> = pane.read_with(cx, |p, _| (0..p.items.len()).filter(|i| p.log.bounds_for_item(i + 1).is_some_and(|b| b.top() > px(150.) && b.bottom() < px(500.))).collect());
        let i = *seen.last().expect("thoughts on screen");
        assert!(seen.len() > 2, "nothing above it to move it");
        let name: &'static str = Box::leak(format!("think-{i}").into_boxed_str());
        let at = cx.debug_bounds(name).expect("the thought");
        for _ in 0..2 {
            cx.simulate_click(at.center(), gpui::Modifiers::none());
            settle(cx);
            let now = cx.debug_bounds(name).expect("the thought, still there").top();
            assert!((now - at.top()).abs() < px(1.), "it moved from {:?} to {now:?}", at.top());
        }
    }
}

/// Against a real raylithd: `cargo test -- --ignored` (see testkit).
#[cfg(test)]
mod wire {
    use super::{ClaudeStatus, Limits, Probe};
    use serde_json::json;

    #[test]
    #[ignore]
    fn claude_status_probe_limits() {
        let d = crate::testkit::daemon("claude");
        smol::block_on(async {
            let st: ClaudeStatus = d.rpc.get("claude.status", json!({})).await.expect("claude.status");
            eprintln!("installed {} logged in {} version {:?} plan {:?} auth {:?}", st.installed, st.logged_in, st.version, st.subscription, st.auth_method);
            assert!(!st.install_cmd.is_empty());
            let _limits: Option<Limits> = d.rpc.get("claude.limits", json!({})).await.expect("claude.limits");
            if st.installed && st.logged_in {
                let p: Probe = d.rpc.get("claude.probe", json!({ "fresh": false })).await.expect("claude.probe");
                eprintln!("{} commands, windows {:?}", p.commands.len(), p.windows.iter().map(|w| (&w.label, w.pct)).collect::<Vec<_>>());
                assert!(!p.commands.is_empty());
                assert!(p.at > 0);
            }
        });
    }

    #[test]
    #[ignore]
    fn naming_conversations() {
        let d = crate::testkit::daemon("names");
        smol::block_on(async {
            // named before its first message: no claude process needed
            let s: super::SessionInfo = d.rpc.get("agent.new", json!({ "mode": "default", "model": "", "title": "  Plan  the\nrelease " })).await.expect("agent.new");
            assert_eq!(s.title, "Plan the release");
            let r: super::SessionInfo = d.rpc.get("agent.rename", json!({ "sid": s.sid, "title": "Ship it" })).await.expect("agent.rename");
            assert_eq!(r.title, "Ship it");
            assert!(d.rpc.call("agent.rename", json!({ "sid": s.sid, "title": "   " })).await.is_err(), "an empty name was taken");
            assert!(d.rpc.call("agent.rename", json!({ "sid": "nope", "title": "x" })).await.is_err(), "renamed a conversation that isn't there");
            d.rpc.call("agent.close", json!({ "sid": s.sid })).await.expect("agent.close");
        });
    }
    #[test]
    #[ignore]
    fn codex_conversations() {
        let d = crate::testkit::daemon("codex");
        smol::block_on(async {
            assert!(d.rpc.call("agent.new", json!({ "agent": "gpt" })).await.is_err(), "took an agent there isn't");
            // Codex names its modes and models once it starts: none yet
            let s: super::SessionInfo = d.rpc.get("agent.new", json!({ "agent": "codex", "mode": "", "model": "" })).await.expect("agent.new");
            assert_eq!((s.agent.as_str(), s.mode.as_str(), s.running), ("codex", "", false));
            d.rpc.call("agent.config", json!({ "sid": s.sid, "model": "gpt-5" })).await.expect("a model picked before it starts");
            let e = d.rpc.call("agent.rewind", json!({ "sid": s.sid, "uuid": "x", "dryRun": true })).await.expect_err("rewound Codex");
            assert!(e.contains("can't be rewound"), "{e}");
            d.rpc.call("agent.close", json!({ "sid": s.sid })).await.expect("agent.close");

            // a Claude conversation switches to Codex and back, between turns
            let s: super::SessionInfo = d.rpc.get("agent.new", json!({ "mode": "plan", "model": "opus" })).await.expect("agent.new");
            let c: super::SessionInfo = d.rpc.get("agent.config", json!({ "sid": s.sid, "agent": "codex", "model": "gpt-x" })).await.expect("to Codex");
            assert_eq!((c.agent.as_str(), c.model.as_str(), c.switched), ("codex", "gpt-x", true));
            let c: super::SessionInfo = d.rpc.get("agent.config", json!({ "sid": s.sid, "agent": "" })).await.expect("back to Claude");
            assert_eq!((c.agent.as_str(), c.mode.as_str(), c.model.as_str()), ("", "plan", "opus"), "Claude's own picks, kept");
            assert!(d.rpc.call("agent.config", json!({ "sid": s.sid, "agent": "gpt" })).await.is_err(), "switched to an agent there isn't");
            d.rpc.call("agent.close", json!({ "sid": s.sid })).await.expect("agent.close");
        });
    }
}
