//! Keeps what's in the message box (drafts.rs) while you write, and puts it back when
//! the conversation opens again.

use super::*;
use crate::drafts::{self, Saved};
use std::time::Duration;

/// Written this long after you stop typing; closing doesn't wait for it.
const PAUSE: Duration = Duration::from_millis(400);

/// Why a box goes away, when it isn't with its window.
#[derive(Clone, Copy, PartialEq)]
pub enum Gone {
    /// its tab was closed
    Closed,
    /// it's in another window now, with what was in it
    Moved,
}

impl AgentPane {
    /// The box has changed. An empty one is forgotten at once: what's sent never comes back.
    pub(super) fn keep_draft(&mut self, cx: &mut Context<Self>) {
        if self.unsent(cx).is_none() {
            self.keeping = None;
            self.save_draft(cx);
            return;
        }
        self.keeping = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            // a pane that's gone has saved it as it went
            let _ = this.update(cx, |this, cx| this.save_draft(cx));
        }));
    }

    /// All that would be lost: the box, after what left it and didn't arrive.
    fn unsent(&self, cx: &App) -> Option<Draft> {
        let mut d = self.draft(cx);
        d.sid = self.bound_for().map(str::to_string);
        let mut texts = Vec::new();
        for m in self.outbox.iter().filter(|m| m.stuck()) {
            texts.push(m.text().to_string());
            d.images.extend(m.along.images.iter().cloned());
            d.snippets.extend(m.along.snippets.iter().cloned());
            d.uploads.extend(m.along.uploads.iter().cloned());
        }
        texts.push(std::mem::take(&mut d.text));
        texts.retain(|t| !t.trim().is_empty());
        d.text = texts.join("\n\n");
        let nothing = d.text.is_empty() && d.images.is_empty() && d.snippets.is_empty() && d.uploads.is_empty();
        (!nothing).then_some(d)
    }

    pub(super) fn save_draft(&mut self, cx: &mut App) {
        let kept = self.unsent(cx).filter(|d| match self.gone {
            None => true,
            Some(Gone::Moved) => false,
            // there's no way back to a conversation that never began
            Some(Gone::Closed) => d.sid.is_some(),
        });
        match kept {
            Some(draft) => {
                let claude_id = draft.sid().and_then(|sid| self.sessions.get(sid)).map(|s| s.claude_id.clone()).unwrap_or_default();
                let saved = Saved { claude_id, server: self.server.clone(), root: self.root.clone(), closed: self.gone.is_some(), draft, at: 0 };
                if let Some(id) = drafts::keep(self.kept.as_deref(), saved, cx) {
                    self.kept = Some(id);
                }
            }
            None => {
                if let Some(id) = self.kept.take() {
                    drafts::drop_it(&id, cx);
                }
            }
        }
    }

    /// The pane goes, with its window or alone.
    pub(super) fn leave_draft(&mut self, cx: &mut App) {
        self.save_draft(cx);
        if let Some(id) = self.kept.take() {
            drafts::put_down(&id, cx);
        }
    }

    /// Its message stays kept, for another box to take: this one doesn't write it again.
    pub fn hand_over_draft(&mut self, cx: &mut App) {
        self.leave_draft(cx);
        self.going(Gone::Moved);
    }

    pub fn going(&mut self, why: Gone) {
        self.gone = self.gone.or(Some(why)); // moved, its tab closes too
    }

    /// While the window puts its tabs back, a conversation shown for a moment doesn't take its message.
    pub fn hold_drafts(&mut self, hold: bool, cx: &mut Context<Self>) {
        self.drafts_held = hold;
        if !hold && !self.opening {
            self.find_draft(cx);
        }
    }

    /// It has looked up what to show, and shows it.
    pub fn has_settled(&self) -> bool {
        self.begin.is_none() && !self.opening
    }

    /// Nothing is said or written here, and nothing's on its way.
    pub fn is_blank(&self, cx: &App) -> bool {
        self.begin.is_none() && self.current.is_none() && !self.opening && self.items.is_empty() && self.unsent(cx).is_none()
    }

    /// The conversation shown has a message waiting: it goes in the box, if that's empty.
    pub(super) fn find_draft(&mut self, cx: &mut Context<Self>) {
        // one that couldn't be opened gives up its message too: for a new conversation
        let Some(sid) = self.current.clone().or_else(|| self.aim.clone()) else { return };
        if self.drafts_held || self.unsent(cx).is_some() {
            return;
        }
        let claude_id = self.sessions.get(&sid).map(|s| s.claude_id.clone()).unwrap_or_default();
        let mine = |(_, s): &(String, Saved)| s.is_for(&sid, &claude_id);
        let Some((id, saved)) = drafts::waiting(&self.server, &self.root, cx).into_iter().rev().find(mine) else { return };
        let (window, pane, seq) = (self.window, cx.weak_entity(), self.open_seq);
        // the box needs its window, which may be busy with this
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                // closed since, it's still in its file
                let _ = pane.update(cx, |p, cx| {
                    if p.open_seq == seq && p.unsent(cx).is_none() {
                        p.take_back(&id, saved.draft, window, cx);
                    }
                });
            });
        });
    }

    /// What's in the box came from file `id`, which goes once the box has its own.
    pub fn took(&mut self, id: &str, cx: &mut Context<Self>) {
        self.save_draft(cx);
        if self.kept.is_some() {
            drafts::drop_it(id, cx);
        }
    }

    /// The conversation shown, or on its way to be.
    pub(super) fn bound_for(&self) -> Option<&str> {
        match &self.begin {
            Some(Begin::This(b)) if b.sid.is_some() => b.sid.as_deref(),
            _ if self.opening => self.aim.as_deref(),
            _ => self.current.as_deref(),
        }
    }

    /// The conversation `saved` was written in, as it's called now.
    pub fn sid_of(&self, saved: &Saved) -> Option<String> {
        self.sessions.values().find(|s| saved.is_for(&s.sid, &s.claude_id)).map(|s| s.sid.clone())
    }

    pub fn is_for(&self, sid: &str) -> bool {
        self.bound_for() == Some(sid)
    }

    #[cfg(test)]
    pub fn holds_drafts(&self) -> bool {
        self.drafts_held
    }

    #[cfg(test)]
    pub fn forget_outbox(&mut self, cx: &mut Context<Self>) {
        self.outbox.clear();
        self.keep_draft(cx);
    }

    /// Everything attached, the terminal's too.
    #[cfg(test)]
    pub fn attached_names_all(&self) -> Vec<String> {
        self.snippets.iter().map(|(l, _)| l.clone()).chain(self.attached_names()).collect()
    }

    /// It has a tab again.
    pub fn stays(&mut self) {
        self.gone = None;
    }

    /// Puts a kept message in the box. Its old file goes once it has its new one.
    pub fn take_back(&mut self, id: &str, d: Draft, window: &mut Window, cx: &mut Context<Self>) {
        if self.current.is_none() {
            self.pending_title = d.title;
            if !(d.agent.is_empty() && d.mode.is_empty() && d.model.is_empty()) {
                (self.agent, self.mode, self.model) = (d.agent, d.mode, d.model);
                self.picked_agent = true;
            }
        }
        (self.images, self.snippets, self.uploads) = (d.images, d.snippets, d.uploads);
        self.composer.update(cx, |c, cx| {
            let end = d.text.len();
            c.set_value(d.text, window, cx);
            c.set_selected_range(end..end, cx);
        });
        self.took(id, cx);
        self.note_draft(cx);
        cx.notify();
    }
}
