//! What you can set, for all of Raylith and for each connection (a host, or this
//! computer). A connection's own setting goes first; where it has none, Raylith's
//! counts; where that has none either, Raylith's built-in choice. settings.json,
//! next to state.json. Colors stay in colors.json (servers.rs).

use crate::agent::{CODEX, DEFAULT_MODE, Draft};
use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// One thing a new conversation starts with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    /// "" for Claude, or "codex"
    Agent,
    ClaudeMode,
    ClaudeModel,
    /// "" leaves it to Codex
    CodexMode,
    CodexModel,
    /// how long the server's raylithd waits, nothing connected or running, before
    /// it exits: a duration ("24h"; "0s": as soon as that's so) or "never"
    IdleExit,
    /// what closing or disconnecting a window does to prompts still running:
    /// "leave" them, or "stop" them
    OnClose,
}

/// What a new conversation starts with.
pub const PICKS: [Pick; 5] = [Pick::Agent, Pick::ClaudeModel, Pick::ClaudeMode, Pick::CodexModel, Pick::CodexMode];
/// What happens when you leave a server.
pub const LEAVING: [Pick; 2] = [Pick::IdleExit, Pick::OnClose];

pub const STOP: &str = "stop";

impl Pick {
    /// What it starts as when nothing's set.
    pub fn built_in(self) -> &'static str {
        match self {
            Pick::ClaudeMode => DEFAULT_MODE,
            Pick::IdleExit => "24h",
            Pick::OnClose => "leave",
            _ => "",
        }
    }
}

/// A set of picks, each one set or not.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Picks {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle_exit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_close: Option<String>,
}

impl Picks {
    fn slot(&mut self, p: Pick) -> &mut Option<String> {
        match p {
            Pick::Agent => &mut self.agent,
            Pick::ClaudeMode => &mut self.claude_mode,
            Pick::ClaudeModel => &mut self.claude_model,
            Pick::CodexMode => &mut self.codex_mode,
            Pick::CodexModel => &mut self.codex_model,
            Pick::IdleExit => &mut self.idle_exit,
            Pick::OnClose => &mut self.on_close,
        }
    }

    pub fn get(&self, p: Pick) -> Option<&str> {
        let v = match p {
            Pick::Agent => &self.agent,
            Pick::ClaudeMode => &self.claude_mode,
            Pick::ClaudeModel => &self.claude_model,
            Pick::CodexMode => &self.codex_mode,
            Pick::CodexModel => &self.codex_model,
            Pick::IdleExit => &self.idle_exit,
            Pick::OnClose => &self.on_close,
        };
        v.as_deref()
    }

    pub fn set(&mut self, p: Pick, to: Option<String>) {
        *self.slot(p) = to;
    }

    fn is_empty(&self) -> bool {
        *self == Picks::default()
    }
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    /// for every connection
    pub raylith: Picks,
    /// the color a connection gets the first time, by name; none: the least used one
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_color: Option<String>,
    /// by connection: the ssh host as picked, "" for this computer
    pub connections: BTreeMap<String, Picks>,
    /// where you last dragged the panels to; new windows open that way
    #[serde(skip_serializing_if = "is_default")]
    pub panels: Panels,
    /// Claude's thinking is folded to a line, in every conversation: as you last left one
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub thoughts_folded: bool,
    /// commands show what they said, in every conversation: as you last left one
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub outputs_shown: bool,
    /// edits don't show what they changed, in any conversation: as you last left one
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub edits_folded: bool,
    /// what Publish to GitHub starts with
    #[serde(skip_serializing_if = "is_default")]
    pub github: GithubDefaults,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// Publish to GitHub's starting points, for every project.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct GithubDefaults {
    /// new repositories are private unless this says otherwise
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub public: bool,
    /// a folder that isn't a repository yet starts on this branch; None: main
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

impl GithubDefaults {
    pub const BRANCHES: [&str; 3] = ["main", "master", "trunk"];

    pub fn branch(&self) -> String {
        self.branch.clone().unwrap_or_else(|| "main".into())
    }
}

/// Panel sizes in pixels; None: as Raylith starts them.
#[derive(Serialize, Deserialize, Default, Clone, Copy, PartialEq, Debug)]
#[serde(default)]
pub struct Panels {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explorer: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal: Option<f32>,
}

impl Panels {
    pub const EXPLORER: f32 = 250.;
    pub const TERMINAL: f32 = 120.;

    pub fn explorer(&self) -> f32 {
        self.explorer.unwrap_or(Self::EXPLORER)
    }
    pub fn terminal(&self) -> f32 {
        self.terminal.unwrap_or(Self::TERMINAL)
    }
}

impl Global for Settings {}

fn path() -> PathBuf {
    crate::store::path().with_file_name("settings.json")
}

impl Settings {
    fn load() -> Settings {
        std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// What `p` is on `server`: its own, else Raylith's, else built in.
    pub fn value(&self, server: &str, p: Pick) -> String {
        let own = self.connections.get(server).and_then(|c| c.get(p));
        own.or_else(|| self.raylith.get(p)).unwrap_or(p.built_in()).to_string()
    }

    /// What `p` is for every connection that doesn't set its own.
    pub fn raylith_value(&self, p: Pick) -> String {
        self.raylith.get(p).unwrap_or(p.built_in()).to_string()
    }

    /// `server`'s own setting, if it has one.
    pub fn own(&self, server: &str, p: Pick) -> Option<&str> {
        self.connections.get(server).and_then(|c| c.get(p))
    }

    /// Sets `p` for `server`, or for Raylith with None; None clears a connection's own.
    pub fn set(&mut self, server: Option<&str>, p: Pick, to: Option<String>) {
        let Some(server) = server else {
            self.raylith.set(p, to);
            return;
        };
        let picks = self.connections.entry(server.to_string()).or_default();
        picks.set(p, to);
        if picks.is_empty() {
            self.connections.remove(server);
        }
    }

    /// A new conversation on `server` with `agent`, or the one it starts with.
    pub fn draft(&self, server: &str, agent: Option<&str>) -> Draft {
        let agent = agent.map_or_else(|| self.value(server, Pick::Agent), str::to_string);
        let agent = if agent == CODEX { agent } else { String::new() };
        let (mode, model) = if agent == CODEX { (Pick::CodexMode, Pick::CodexModel) } else { (Pick::ClaudeMode, Pick::ClaudeModel) };
        Draft::starting(agent, self.value(server, mode), self.value(server, model))
    }
}

pub fn init(cx: &mut App) {
    cx.set_global(Settings::load());
}

/// The settings as they are now.
pub fn get(cx: &App) -> Settings {
    cx.try_global::<Settings>().cloned().unwrap_or_default()
}

/// Changes them: on top of the file, which another Raylith may have changed since.
pub fn update(cx: &mut App, f: impl FnOnce(&mut Settings)) {
    let mut s = latest(cx);
    f(&mut s);
    #[cfg(not(test))]
    crate::store::write(&path(), &s);
    cx.set_global(s);
}

#[cfg(not(test))]
fn latest(_: &App) -> Settings {
    Settings::load()
}

/// Tests run side by side in one process: each app keeps its own, and no file.
#[cfg(test)]
fn latest(cx: &App) -> Settings {
    get(cx)
}

#[cfg(test)]
mod tests {
    use super::{Pick, Settings};
    use crate::agent::{CODEX, DEFAULT_MODE};

    #[test]
    fn a_connection_goes_first_then_raylith_then_built_in() {
        let mut s = Settings::default();
        assert_eq!((s.value("web", Pick::ClaudeMode), s.value("web", Pick::ClaudeModel)), (DEFAULT_MODE.into(), String::new()));
        s.set(None, Pick::ClaudeModel, Some("opus".into()));
        assert_eq!(s.value("web", Pick::ClaudeModel), "opus");
        s.set(Some("web"), Pick::ClaudeModel, Some("haiku".into()));
        assert_eq!((s.value("web", Pick::ClaudeModel), s.value("", Pick::ClaudeModel)), ("haiku".into(), "opus".into()));
        s.set(Some("web"), Pick::ClaudeModel, None);
        assert!(s.connections.is_empty(), "a connection with nothing of its own isn't kept");
        assert_eq!(s.value("web", Pick::ClaudeModel), "opus");
    }

    #[test]
    fn a_new_conversation_starts_with_its_agents_picks() {
        let mut s = Settings::default();
        s.set(None, Pick::CodexModel, Some("gpt-6.3-astra".into()));
        s.set(Some("web"), Pick::Agent, Some(CODEX.into()));
        assert_eq!(s.draft("web", None).picks(), (CODEX, "", "gpt-6.3-astra"));
        assert_eq!(s.draft("", None).picks(), ("", DEFAULT_MODE, ""));
        assert_eq!(s.draft("web", Some("")).picks(), ("", DEFAULT_MODE, ""), "New Claude is Claude wherever");
        s.set(None, Pick::Agent, Some("gpt".into()));
        assert_eq!(s.draft("", None).picks().0, "", "an agent Raylith doesn't know is Claude");
    }

    #[test]
    fn the_file_keeps_only_what_is_set() {
        let mut s = Settings::default();
        s.set(Some("web"), Pick::CodexMode, Some("read-only".into()));
        let json = serde_json::to_string(&s).unwrap_or_default();
        assert_eq!(json, r#"{"raylith":{},"connections":{"web":{"codex_mode":"read-only"}}}"#);
        assert_eq!(serde_json::from_str::<Settings>(&json).ok(), Some(s));
    }
}
