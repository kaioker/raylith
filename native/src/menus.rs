//! The menu bar: everything Raylith does, by name, with its shortcut. macOS shows it
//! at the top of the screen, Linux and Windows in the window's top bar (strip.rs).
//!
//! An item is an action. It's greyed when nothing on the way from the focused element
//! to the window hears it, so a command is offered by listening for it, and only while
//! it can be done (workspace/commands.rs). Ticks and names are in the menu itself:
//! `show` puts up a new one when they change.

use crate::store::{Mode, Recent, Store};
use crate::workspace::{AskClaude, CloseTab, NextTab, OpenSettings, PrevTab, Save, ToggleTerminal};
use gpui_kit::component::input;
use gpui_kit::*;

mod strip;
pub use strip::Strip;

actions!(raylith, [NewWindow, CheckForUpdates, Quit, HideRaylith, HideOthers, ShowAll]);
actions!(raylith_window, [About, CloseWindow, Minimize, Zoom, ToggleFullScreen]);
actions!(
    raylith_menu,
    [
        // File
        NewAgent, NewClaude, NewCodex, NewDocument, NewFile, NewFolder, UploadFiles, SaveAll, RenameTab, CloseOthers, CloseAll, Disconnect,
        // the explorer's selection
        OpenItems, InspectItem, RenameItem, DuplicateItems, TrashItems, CopyPaths, CopyRelativePaths, RevealItem,
        // the file in front
        CopyFilePath, CopyRelativeFilePath, ShowDiff, DiscardChanges,
        // View and Go
        ToggleExplorer, ShowFiles, ShowChanges, ShowPlanUsage, FocusExplorer, FocusTerminal, FocusEditor,
        // Agent
        NewConversation, ShowConversations, NextWaiting, PreviousPrompt, NextPrompt, StopAgent, AttachFiles, MentionItems, ShareFile, ShareItems, RefreshUsage, SignIn, CheckInstall,
        // Git and Terminal
        Commit, Push, Publish, OpenRepository, RefreshGit, ClearTerminal, SplitTerminal, CloseTerminal,
        // Settings and Window
        ServerSettings, GitSettings, MoveTabToWindow,
    ]
);

/// Tab `place`, from 0.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = raylith_menu, no_json)]
pub struct GoTab {
    pub place: usize,
}

/// A folder used before, in a new window.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = raylith_menu, no_json)]
pub struct OpenRecent {
    pub local: bool,
    pub host: String,
    pub root: String,
}

/// Who the conversation talks to ("" is Claude).
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = raylith_menu, no_json)]
pub struct SetAgent {
    pub agent: String,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = raylith_menu, no_json)]
pub struct SetMode {
    pub mode: String,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = raylith_menu, no_json)]
pub struct SetModel {
    pub agent: String,
    pub model: String,
}

/// The color of the server this window is on.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = raylith_menu, no_json)]
pub struct SetColor {
    pub name: &'static str,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = raylith_menu, no_json)]
pub struct OpenPage {
    pub url: &'static str,
}

const CLAUDE_DOCS: &str = "https://code.claude.com/docs";
const CODEX_DOCS: &str = "https://developers.openai.com/codex";
const HOME_PAGE: &str = "https://github.com/kaioker/raylith";
/// The first nine tabs' keys.
const TAB_KEYS: [&str; 9] = if cfg!(target_os = "macos") {
    ["cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9"]
} else {
    ["alt-1", "alt-2", "alt-3", "alt-4", "alt-5", "alt-6", "alt-7", "alt-8", "alt-9"]
};
/// How many folders Open Recent has, and tabs the Window menu.
const RECENT: usize = 12;
const TABS: usize = 20;

/// What a connected window has the menus say.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Here {
    pub explorer: bool,
    pub terminal: bool,
    pub changes: bool,
    pub color: &'static str,
    /// the tabs' names, and the one in front
    pub tabs: Vec<String>,
    pub front: Option<usize>,
    pub agent: AgentHere,
}

/// What there is to pick from: (value, name).
type Choices = Vec<(String, String)>;

/// The conversation used last: what it can be set to, and is.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct AgentHere {
    pub agents: Choices,
    pub agent: String,
    pub modes: Choices,
    pub mode: String,
    /// by agent: its id, its name, its models
    pub models: Vec<(String, String, Choices)>,
    pub model: String,
    pub share_file: bool,
    pub share_items: bool,
}

/// What the menus say now.
#[derive(Default)]
struct Shown {
    here: Option<Here>,
    recent: Vec<Recent>,
}
impl Global for Shown {}

pub fn init(cx: &mut App) {
    use crate::key;
    cx.set_global(Shown { here: None, recent: Store::load().recent });
    cx.bind_keys([
        KeyBinding::new(key("cmd-shift-n", "ctrl-shift-n"), NewWindow, None),
        KeyBinding::new(key("cmd-q", "ctrl-q"), Quit, None),
        KeyBinding::new(key("cmd-shift-w", "ctrl-shift-w"), CloseWindow, None),
        KeyBinding::new(key("cmd-t", "ctrl-shift-t"), NewAgent, None),
        KeyBinding::new(key("cmd-n", "ctrl-alt-n"), NewDocument, None),
        KeyBinding::new(key("cmd-alt-s", "ctrl-alt-s"), SaveAll, None),
        KeyBinding::new(key("cmd-b", "ctrl-shift-b"), ToggleExplorer, None),
        KeyBinding::new(key("cmd-shift-e", "ctrl-shift-e"), ShowFiles, None),
        KeyBinding::new("ctrl-shift-g", ShowChanges, None),
        KeyBinding::new(key("cmd-shift-l", "ctrl-shift-l"), ShowConversations, None),
        KeyBinding::new(key("cmd-shift-a", "ctrl-shift-a"), NextWaiting, None),
    ]);
    for (place, k) in TAB_KEYS.iter().enumerate() {
        cx.bind_keys([KeyBinding::new(k, GoTab { place }, None)]);
    }
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("cmd-h", HideRaylith, None),
            KeyBinding::new("cmd-alt-h", HideOthers, None),
            KeyBinding::new("cmd-m", Minimize, None),
            KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
        ]);
    } else {
        cx.bind_keys([KeyBinding::new("f11", ToggleFullScreen, None)]);
    }
    cx.on_action(|_: &NewWindow, cx| crate::open_raylith_window(cx));
    cx.on_action(|_: &Quit, cx| crate::workspace::quit(cx));
    cx.on_action(|_: &CheckForUpdates, cx| crate::updates::check(true, cx));
    cx.on_action(|_: &HideRaylith, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|p: &OpenPage, cx| cx.open_url(p.url));
    cx.on_action(|r: &OpenRecent, cx| {
        let mode = if r.local { Mode::Local } else { Mode::Ssh };
        crate::open_window_at(Some(crate::connect::Start { mode, host: r.host.clone(), root: r.root.clone() }), cx);
    });
    cx.set_dock_menu(vec![MenuItem::action("New Window", NewWindow)]);
    put_up(cx);
}

/// What any window does, connected or not.
pub fn window_commands(d: Div) -> Div {
    d.on_action(|_: &CloseWindow, window, _| window.remove_window())
        .on_action(|_: &Minimize, window, _| window.minimize_window())
        .on_action(|_: &Zoom, window, _| window.zoom_window())
        .on_action(|_: &ToggleFullScreen, window, _| window.toggle_fullscreen())
        .on_action(|_: &About, window, cx| {
            let about = "Claude Code, Codex, a file tree and an editor, on any machine you can SSH to.";
            // there's only OK to answer
            drop(window.prompt(PromptLevel::Info, &format!("Raylith Editor {}", crate::VERSION), Some(about), &["OK"], cx));
        })
}

/// The front window's menus: `here` is None until it's connected.
pub fn show(here: Option<Here>, window: &Window, cx: &mut App) {
    if !window.is_window_active() || cx.try_global::<Shown>().is_none_or(|s| s.here == here) {
        return;
    }
    cx.global_mut::<Shown>().here = here;
    put_up(cx);
}

/// The folders used before changed.
pub fn show_recent(store: &Store, cx: &mut App) {
    if cx.has_global::<Shown>() {
        cx.global_mut::<Shown>().recent = store.recent.clone();
        put_up(cx);
    }
}

fn put_up(cx: &mut App) {
    // on the Mac it's the system's, so it's told; elsewhere strip.rs asks when one is opened
    if cfg!(target_os = "macos") {
        cx.defer(|cx| {
            let s = cx.global::<Shown>();
            cx.set_menus(bar(s.here.as_ref(), &s.recent));
        });
    }
}

fn sep() -> MenuItem {
    MenuItem::separator()
}

fn item(name: &str, action: impl Action) -> MenuItem {
    MenuItem::action(name.to_string(), action)
}

fn sub(name: &str, items: Vec<MenuItem>) -> MenuItem {
    let empty = items.is_empty();
    MenuItem::submenu(Menu::new(name.to_string()).items(items).disabled(empty))
}

/// Every menu, in order.
pub fn bar(here: Option<&Here>, recent: &[Recent]) -> Vec<Menu> {
    let mac = cfg!(target_os = "macos");
    let blank = Here::default();
    let on = here.unwrap_or(&blank);
    let mut menus = vec![file(recent), edit(), view(on), go(), agent(&on.agent), git(), terminal(on), window(on), help()];
    if mac {
        menus.insert(0, raylith());
    }
    menus
}

fn raylith() -> Menu {
    Menu::new("Raylith Editor").items([
        item("About Raylith Editor", About),
        item("Check for Updates…", CheckForUpdates),
        sep(),
        item("Settings…", OpenSettings),
        item("Server Settings…", ServerSettings),
        sep(),
        MenuItem::os_submenu("Services", SystemMenuType::Services),
        sep(),
        item("Hide Raylith Editor", HideRaylith),
        item("Hide Others", HideOthers),
        item("Show All", ShowAll),
        sep(),
        item("Quit Raylith Editor", Quit),
    ])
}

fn file(recent: &[Recent]) -> Menu {
    let folder = |r: &Recent| {
        let local = r.mode == Mode::Local;
        let host = if local { "this computer" } else { r.host.as_str() };
        item(&format!("{} — {host}", r.root), OpenRecent { local, host: r.host.clone(), root: r.root.clone() })
    };
    let mut items = vec![
        item("New Agent Tab", NewAgent),
        item("New Claude Tab", NewClaude),
        item("New Codex Tab", NewCodex),
        item("New Document", NewDocument),
        item("New Window", NewWindow),
        sub("Open Recent", recent.iter().take(RECENT).map(folder).collect()),
        sep(),
        item("New File…", NewFile),
        item("New Folder…", NewFolder),
        item("Upload Files…", UploadFiles),
        sub("Selected in Explorer", selected()),
        sep(),
        item("Save", Save),
        item("Save All", SaveAll),
        item("Rename Tab…", RenameTab),
        sep(),
        item("Close Tab", CloseTab),
        item("Close Other Tabs", CloseOthers),
        item("Close All Tabs", CloseAll),
        item("Close Window", CloseWindow),
        sep(),
        item("Disconnect", Disconnect),
    ];
    if !cfg!(target_os = "macos") {
        items.extend([sep(), item("Settings…", OpenSettings), item("Server Settings…", ServerSettings), sep(), item("Quit", Quit)]);
    }
    Menu::new("File").items(items)
}

/// What the explorer's right-click menu has, for what's selected there.
fn selected() -> Vec<MenuItem> {
    vec![
        item("Open", OpenItems),
        item("Inspect", InspectItem),
        sep(),
        item("Copy Path", CopyPaths),
        item("Copy Relative Path", CopyRelativePaths),
        item(crate::files::REVEAL, RevealItem),
        sep(),
        item("Rename…", RenameItem),
        item("Duplicate", DuplicateItems),
        item("Move to Trash…", TrashItems),
    ]
}

fn edit() -> Menu {
    Menu::new("Edit").items([
        MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
        MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
        sep(),
        MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
        MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
        MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
        MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
        sep(),
        item("Find…", input::Search),
        item("Find and Replace…", input::Replace),
        sep(),
        item("Indent", input::Indent),
        item("Outdent", input::Outdent),
        sep(),
        item("Copy File Path", CopyFilePath),
        item("Copy Relative File Path", CopyRelativeFilePath),
    ])
}

fn view(on: &Here) -> Menu {
    let color = |(name, _): &(&'static str, u32)| item(name, SetColor { name }).checked(*name == on.color);
    let mut items = vec![
        item("Explorer", ToggleExplorer).checked(on.explorer),
        item("Terminal", ToggleTerminal).checked(on.terminal),
        sep(),
        item("Files", ShowFiles).checked(on.explorer && !on.changes),
        item("Changes", ShowChanges).checked(on.explorer && on.changes),
        sep(),
        item("Conversations…", ShowConversations),
        item("Plan Usage", ShowPlanUsage),
        sep(),
        sub("Server Color", crate::servers::COLORS.iter().map(color).collect()),
    ];
    if !cfg!(target_os = "macos") {
        items.extend([sep(), item("Full Screen", ToggleFullScreen)]); // the Mac adds its own
    }
    Menu::new("View").items(items)
}

fn go() -> Menu {
    Menu::new("Go").items([
        item("Next Tab", NextTab),
        item("Previous Tab", PrevTab),
        item("Next Waiting Agent", NextWaiting),
        sep(),
        item("Previous Prompt", PreviousPrompt),
        item("Next Prompt", NextPrompt),
        sep(),
        item("Message Box", AskClaude),
        item("Editor", FocusEditor),
        item("Explorer", FocusExplorer),
        item("Terminal", FocusTerminal),
        sep(),
        item("Beginning of File", input::MoveToStart),
        item("End of File", input::MoveToEnd),
    ])
}

fn agent(a: &AgentHere) -> Menu {
    let agents = a.agents.iter().map(|(id, name)| item(name, SetAgent { agent: id.clone() }).checked(*id == a.agent)).collect();
    let modes = a.modes.iter().map(|(id, name)| item(name, SetMode { mode: id.clone() }).checked(*id == a.mode)).collect();
    let model = |of: &str, (id, name): &(String, String)| item(name, SetModel { agent: of.into(), model: id.clone() }).checked(of == a.agent && *id == a.model);
    let models = a.models.iter().map(|(id, name, list)| sub(name, list.iter().map(|m| model(id, m)).collect())).collect();
    Menu::new("Agent").items([
        item("New Conversation", NewConversation),
        item("Conversations…", ShowConversations),
        item("Stop", StopAgent),
        sep(),
        sub("Talk To", agents),
        sub("Model", models),
        sub("Permission Mode", modes),
        sep(),
        item("Attach Files…", AttachFiles),
        item("Mention Explorer Selection", MentionItems),
        item("Share the Open File", ShareFile).checked(a.share_file),
        item("Share Explorer Selection", ShareItems).checked(a.share_items),
        sep(),
        item("Refresh Plan Usage", RefreshUsage),
        item("Sign In to Claude…", SignIn),
        item("Check Claude Installation", CheckInstall),
    ])
}

fn git() -> Menu {
    Menu::new("Git").items([
        item("Commit…", Commit),
        item("Push", Push),
        sep(),
        item("Compare File with Last Commit", ShowDiff),
        item("Discard Changes to File…", DiscardChanges),
        sep(),
        item("Publish Project…", Publish),
        item("Open Repository in Browser", OpenRepository),
        sep(),
        item("Refresh", RefreshGit),
        item("Git Settings…", GitSettings),
    ])
}

fn terminal(on: &Here) -> Menu {
    Menu::new("Terminal").items([item("Show Terminal", ToggleTerminal).checked(on.terminal), item("Go to Terminal", FocusTerminal), sep(), item("Split Terminal", SplitTerminal), item("Close Terminal", CloseTerminal), sep(), item("Clear", ClearTerminal)])
}

fn window(on: &Here) -> Menu {
    let mut items = vec![item("Minimize", Minimize), item("Zoom", Zoom), sep(), item("Move Tab to New Window", MoveTabToWindow), sep()];
    items.extend(on.tabs.iter().take(TABS).enumerate().map(|(place, name)| item(name, GoTab { place }).checked(on.front == Some(place))));
    Menu::new("Window").items(items)
}

fn help() -> Menu {
    let mut items = vec![
        item("Claude Code Documentation", OpenPage { url: CLAUDE_DOCS }),
        item("Codex Documentation", OpenPage { url: CODEX_DOCS }),
        sep(),
        item("Raylith on GitHub", OpenPage { url: HOME_PAGE }),
    ];
    if !cfg!(target_os = "macos") {
        items.extend([sep(), item("Check for Updates…", CheckForUpdates), item("About Raylith Editor", About)]);
    }
    Menu::new("Help").items(items)
}
