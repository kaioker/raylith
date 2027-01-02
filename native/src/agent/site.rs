//! The conversations in the website's pictures (workspace/site.rs). All made up.

use super::{AgentPane, CODEX, Choice, ClaudeStatus, CodexLimits, ContextUsage, Item, LimitWindow, Past, Probe, Rewind, RewindState, SessionInfo, State};
use gpui_kit::Context;
use serde_json::json;
use std::time::{Duration, Instant};

impl AgentPane {
    /// Signed in, in a conversation that's only here.
    pub(crate) fn site_start(&mut self, cx: &mut Context<Self>) {
        self.pretend_turn(State::Idle, cx);
        self.claude = Some(ClaudeStatus { installed: true, logged_in: true, version: "2.1.0".into(), subscription: "max".into(), ..Default::default() });
        self.probe = Some(Probe { windows: vec![LimitWindow { label: "Current session".into(), pct: 23, ..Default::default() }], ..Default::default() });
    }

    /// Its name, its state and how much of its context is used. The host hasn't got the
    /// conversation and has said so by now: that goes.
    pub(crate) fn site_call(&mut self, title: &str, pct: u32, mode: &str, state: State, cx: &mut Context<Self>) {
        self.items.clear();
        self.pretend_turn(state, cx);
        let s = self.sessions.get_mut("pretend").expect("site_start made it");
        (s.title, s.mode, s.model) = (title.into(), mode.into(), "opus".into());
        s.context = Some(ContextUsage { pct, ..Default::default() });
        (self.mode, self.model) = (mode.into(), "opus".into());
        cx.notify();
    }

    /// It's Codex's conversation, not Claude's.
    pub(crate) fn site_codex(&mut self, cx: &mut Context<Self>) {
        self.codex_status = Some(super::codex::CodexStatus { installed: true, ..Default::default() });
        self.codex_limits = Some(CodexLimits { windows: vec![LimitWindow { label: "Current session".into(), pct: 12, ..Default::default() }], plan: "plus".into(), ..Default::default() });
        let s = self.sessions.get_mut("pretend").expect("site_start made it");
        s.agent = CODEX.into();
        s.modes = vec![Choice { id: "auto".into(), name: "Agent".into() }];
        s.models = vec![Choice { id: "default".into(), name: "Default".into() }];
        (s.model, self.model) = ("default".into(), "default".into());
        cx.notify();
    }

    /// Codex takes the conversation over, as switch.go says it in the conversation.
    pub(crate) fn site_switched(&mut self, cx: &mut Context<Self>) {
        self.site_codex(cx);
        self.apply("agent", json!({ "m": { "type": "system", "subtype": "raylith_note", "agent": "Codex", "text": "Switched to Codex." } }));
        cx.notify();
    }

    /// The turn has been going for `ran`.
    pub(crate) fn site_ran(&mut self, ran: Duration) {
        self.began.insert("pretend".into(), Instant::now().checked_sub(ran).expect("the computer has been on that long"));
    }

    pub(crate) fn site_asked(&mut self, text: &str, cx: &mut Context<Self>) {
        self.apply("agent.user", json!({ "text": text, "n": self.items.len() }));
        cx.notify();
    }

    pub(crate) fn site_thought(&mut self, text: &str, secs: f32, cx: &mut Context<Self>) {
        self.items.push(Item::Thinking { text: text.to_string().into(), secs: Some(secs), start: Instant::now(), live: false, hidden: false });
        cx.notify();
    }

    /// The last message of a turn.
    pub(crate) fn site_answer(&mut self, text: &str, cx: &mut Context<Self>) {
        self.items.push(Item::Assistant { text: text.to_string().into(), live: false, last: true });
        cx.notify();
    }

    pub(crate) fn site_edit(&mut self, path: &str, old: &str, new: &str, cx: &mut Context<Self>) {
        let id = format!("edit-{}", self.items.len());
        let input = json!({ "file_path": format!("{}/{path}", self.root), "old_string": old, "new_string": new });
        self.tool_use(&json!({ "id": id, "name": "Edit", "input": input }));
        self.tool_result(&json!({ "tool_use_id": id, "content": "The file has been updated." }));
        cx.notify();
    }

    pub(crate) fn site_ask(&mut self, why: &str, cmd: &str, cx: &mut Context<Self>) {
        self.permission("ask".into(), &json!({ "tool_name": "Bash", "input": { "command": cmd }, "description": why }));
        cx.notify();
    }

    /// The list under the title: two more conversations open, and some from before.
    pub(crate) fn site_conversations(&mut self, cx: &mut Context<Self>) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("after 1970").as_millis() as i64;
        for (sid, title, busy, waiting) in [("b", "Rebuild the index", true, false), ("c", "Ship the new rates", true, true)] {
            self.sessions.insert(sid.into(), SessionInfo { sid: sid.into(), title: title.into(), busy, waiting, updated: now, agent: if sid == "b" { CODEX.into() } else { String::new() }, ..Default::default() });
        }
        if let Some(s) = self.sessions.get_mut("pretend") {
            s.updated = now - 4 * 60_000;
        }
        self.menu_open.open();
        let past = [("Add a cart", "", 1), ("Why are the pictures slow?", CODEX, 3), ("Tidy the styles", "", 9)];
        self.past = Some(Ok(past.iter().map(|(title, agent, days)| Past { claude_id: title.to_string(), agent: agent.to_string(), title: title.to_string(), updated: now - days * 86_400_000 }).collect()));
        cx.notify();
    }

    pub(crate) fn site_conversations_done(&mut self, cx: &mut Context<Self>) {
        self.menu_open.close();
        for sid in ["b", "c"] {
            self.sessions.remove(sid);
        }
        cx.notify();
    }

    /// Rewind, clicked on the first thing asked.
    pub(crate) fn site_rewind(&mut self, files: Option<&[&str]>, cx: &mut Context<Self>) {
        self.rewind = files.map(|files| {
            let could = json!({ "files": { "canRewind": true, "filesChanged": files, "insertions": 5, "deletions": 1 } });
            Rewind { at: 0, sid: "pretend".into(), uuid: "u".into(), text: "".into(), state: RewindState::Ready(could) }
        });
        cx.notify();
    }
}
