//! What the window had open, kept by the project's raylithd (layout.go) for as long
//! as it runs: connect again within its 24 hours, from either computer, and the
//! window opens as you left it. Its tabs in order (files, pictures and
//! conversations), the one in front, the terminal, Files or Changes, and the
//! folders open in the tree. Saved a moment after anything changes.

use super::*;
use crate::agent::Draft;
use serde::Serialize;

/// How often the window says what it has open, when that changed.
const EVERY: Duration = Duration::from_secs(2);

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub(super) struct Layout {
    pub(super) tabs: Vec<Kept>,
    /// in `tabs`
    active: Option<usize>,
    terminal: bool,
    changes: bool,
    /// the explorer put away
    side_hidden: bool,
    /// the tree's open folders, from the project's top
    folders: Vec<String>,
}

/// One tab worth bringing back: a file (or picture), or a conversation.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kept {
    File(String),
    Chat(String),
}

impl Workspace {
    /// What's open now. Unsaved documents, diffs and reviews aren't kept.
    pub(super) fn layout(&self, cx: &App) -> Layout {
        let mut tabs = Vec::new();
        let mut active = None;
        for (i, t) in self.tabs.iter().enumerate() {
            let kept = if let Some(c) = &t.claude {
                c.pane.read(cx).shown().map(|s| Kept::Chat(s.to_string()))
            } else if t.untitled.is_none() && (t.is_file() || t.preview.as_ref().is_some_and(|p| !p.read(cx).is_changes())) {
                Some(Kept::File(t.path.clone()))
            } else {
                None
            };
            if let Some(k) = kept {
                if self.active == Some(i) {
                    active = Some(tabs.len());
                }
                tabs.push(k);
            }
        }
        let mut folders = self.tree.read(cx).open_folders();
        folders.sort();
        Layout { tabs, active, terminal: self.terminal_open, changes: self.show_changes, side_hidden: !self.side_open, folders }
    }

    /// Asks the daemon what this project's window had open, opens it, then keeps
    /// it told. Only for a window that opens on its own (not a tab pulled out, which
    /// comes back to its own tabs and tells nobody). `had`: what this window had open
    /// when it lost its connection, which goes before what the daemon last heard.
    pub(super) fn keep_layout(&mut self, restore: bool, had: Option<Layout>, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        let rpc = self.rpc.clone();
        let first = self.agent.pane.clone();
        let whole = self.whole;
        if restore {
            first.update(cx, |p, cx| p.hold_drafts(true, cx));
        }
        cx.spawn_in(window, async move |this, cx| {
            let kept = match had {
                None if restore => rpc.call("layout.get", json!({})).await.ok().and_then(|v| serde_json::from_value::<Layout>(v["layout"].clone()).ok()),
                had => had,
            };
            if let Some(l) = kept.filter(|l| *l != Layout::default()) {
                restore_layout(&this, &rpc, l, cx).await;
            }
            if restore {
                restore_drafts(&this, first, cx).await;
            }
            if !whole {
                return;
            }
            let mut sent: Option<Layout> = None;
            loop {
                smol::Timer::after(EVERY).await;
                let Ok(now) = this.update(cx, |this, cx| this.layout(cx)) else { return };
                if sent.as_ref() == Some(&now) {
                    continue;
                }
                if rpc.is_closed() {
                    return;
                }
                if rpc.call("layout.set", json!({ "layout": now })).await.is_ok() {
                    sent = Some(now);
                }
            }
        })
    }
}

/// The messages that weren't sent: in their conversations' boxes, and the rest (of
/// conversations not started, or not open) in tabs of their own, behind the one in front.
async fn restore_drafts(this: &WeakEntity<Workspace>, first: Entity<AgentPane>, cx: &mut AsyncWindowContext) {
    // the first conversation is still being looked up; a host this slow gets its messages in tabs
    for _ in 0..100 {
        if first.read_with(cx, |p, _| p.has_settled()) {
            break;
        }
        smol::Timer::after(Duration::from_millis(50)).await;
    }
    // the window may be closed by now: they stay kept
    let _ = this.update_in(cx, |this, window, cx| {
        first.update(cx, |p, cx| p.hold_drafts(false, cx));
        let (front, keyboard) = (this.active.map(|i| this.tabs[i].id), window.focused(cx));
        let before = this.tabs.len();
        for (id, saved) in crate::drafts::waiting(&this.server, &this.target.root, cx) {
            let sid = first.read(cx).sid_of(&saved);
            let shown = sid.as_ref().is_some_and(|sid| this.panes().iter().any(|p| p.read(cx).is_for(sid)));
            if saved.closed || shown {
                continue; // with its conversation, when that opens
            }
            if saved.draft.sid().is_none() && first.read(cx).is_blank(cx) {
                first.update(cx, |p, cx| p.take_back(&id, saved.draft, window, cx));
                continue;
            }
            // not open on the host any more, Claude still has it
            let past = (sid.is_none() && !saved.claude_id.is_empty()).then_some(saved.claude_id);
            this.open_claude(saved.draft.for_sid(sid), window, cx);
            if let Some(c) = this.tabs.last().and_then(|t| t.claude.clone()) {
                c.pane.update(cx, |p, cx| {
                    p.took(&id, cx);
                    if let Some(past) = past {
                        p.resume_past(past, cx);
                    }
                });
            }
        }
        // you may be typing somewhere by now: only what these tabs took is given back
        if this.tabs.len() > before
            && let Some(i) = front.and_then(|id| this.at(id))
        {
            this.activate(i, window, cx);
            if let Some(k) = keyboard {
                k.focus(window, cx);
            }
        }
    });
}

/// Opens `l`'s tabs in its order (the files read one at a time, so they land in
/// place), the one that was in front, and the rest.
async fn restore_layout(this: &WeakEntity<Workspace>, rpc: &Rpc, l: Layout, cx: &mut AsyncWindowContext) {
    // the window's first conversation becomes the first one kept, so it isn't there twice
    let mut first_chat = true;
    // each tab's id, in the order kept
    let mut order: Vec<Option<u64>> = Vec::new();
    for k in &l.tabs {
        let id = match k {
            Kept::Chat(sid) => this
                .update_in(cx, |this, window, cx| {
                    if let Some(i) = this.tab_showing(sid, cx) {
                        return Some(this.tabs[i].id);
                    }
                    if std::mem::take(&mut first_chat)
                        && let Some(i) = this.tabs.iter().position(|t| t.claude.as_ref().is_some_and(|c| c.pane == this.agent.pane))
                    {
                        this.agent.pane.update(cx, |p, cx| p.begin_with(sid.clone(), cx));
                        return Some(this.tabs[i].id);
                    }
                    this.open_claude(Draft::of(sid.clone()), window, cx);
                    this.tabs.last().map(|t| t.id)
                })
                .ok()
                .flatten(),
            Kept::File(path) => {
                if let Some(kind) = crate::preview::kind_for(path) {
                    let path = path.clone();
                    this.update_in(cx, |this, window, cx| {
                        this.open_preview(path, kind, window, cx);
                        this.tabs.last().map(|t| t.id)
                    })
                    .ok()
                    .flatten()
                } else {
                    // a file deleted since is left out, quietly
                    let res = rpc.call("fs.read", json!({ "path": path })).await;
                    let path = path.clone();
                    this.update_in(cx, |this, window, cx| {
                        // brought along with changes not saved (again.rs): the file may have changed too
                        if let Some(t) = this.tabs.iter_mut().find(|t| t.is_file() && t.path == path) {
                            t.conflict |= res.is_ok_and(|v| v["content"].as_str().is_some_and(|now| now != t.saved));
                            return Some(t.id);
                        }
                        match res {
                        Ok(v) if v["binary"].as_bool() == Some(true) => {
                            this.open_preview(path, crate::preview::Kind::Other, window, cx);
                            this.tabs.last().map(|t| t.id)
                        }
                        Ok(v) => v["content"].as_str().map(|content| {
                            this.add_tab(path, content.to_string(), None, window, cx);
                            this.tabs.last().map_or(0, |t| t.id)
                        }),
                        Err(_) => None,
                        }
                    })
                    .ok()
                    .flatten()
                }
            }
        };
        order.push(id);
    }
    let _ = this.update_in(cx, |this, window, cx| {
        // into the order kept; anything else open (a new conversation) stays in front
        let rank = |id: u64| order.iter().position(|o| *o == Some(id)).map_or(0, |p| p + 1);
        this.tabs.sort_by_key(|t| rank(t.id));
        let front = l.active.and_then(|a| order.get(a).copied().flatten()).and_then(|id| this.tabs.iter().position(|t| t.id == id));
        if let Some(i) = front.or(this.tabs.len().checked_sub(1)) {
            this.activate(i, window, cx);
        }
        this.terminal_open = l.terminal;
        this.show_side(l.changes, cx);
        this.side_open = !l.side_hidden;
        let mut folders = l.folders.clone();
        folders.sort_by_key(|f| f.matches('/').count());
        this.tree.update(cx, |t, cx| {
            for f in &folders {
                t.expand(f, cx);
            }
        });
        cx.notify();
    });
}
