//! Tabs between windows: pulled away from its bar, a tab opens in a window of
//! its own, on the same connection; let go over another window's bar, it joins
//! that one. GPUI's text boxes belong to the window they were made in, so the
//! tab is made anew there: with its unsaved text and your place in it, but
//! without its undo history.

use super::*;
use crate::motion::place_for;

/// A tab on its way to another window.
pub enum Carried {
    Claude(Box<Draft>),
    File(Box<CarriedFile>),
    /// HEAD against the working file
    Working(String),
    /// what a commit did
    Commit { path: String, label: String, before: String, after: String },
    /// a file that isn't text
    Preview(String),
}

pub struct CarriedFile {
    path: String,
    content: String,
    saved: String,
    dirty: bool,
    conflict: bool,
    untitled: Option<String>,
    selection: std::ops::Range<usize>,
}

/// Every window with a workspace, for letting go of a tab over one.
#[derive(Default)]
struct Windows(Vec<(AnyWindowHandle, WeakEntity<Workspace>)>);

impl Global for Windows {}

pub(super) fn register(window: &Window, cx: &mut Context<Workspace>) {
    let entry = (window.window_handle(), cx.weak_entity());
    let all = &mut cx.default_global::<Windows>().0;
    all.retain(|(_, ws)| ws.upgrade().is_some());
    all.push(entry);
}

pub(super) fn windows(cx: &App) -> Vec<(AnyWindowHandle, Entity<Workspace>)> {
    let Some(all) = cx.try_global::<Windows>() else { return Vec::new() };
    all.0.iter().filter_map(|(w, ws)| Some((*w, ws.upgrade()?))).collect()
}

/// Whether a window other than `me` is open on `server`'s `root`, and staying.
pub(super) fn others_on(me: EntityId, server: &str, root: &str, cx: &App) -> bool {
    let Some(all) = cx.try_global::<Windows>() else { return false };
    all.0.iter().filter(|(_, ws)| ws.entity_id() != me).filter_map(|(_, ws)| ws.upgrade()).any(|ws| {
        let o = ws.read(cx);
        o.server == server && o.target.root == root && !o.leaving && !o.lost
    })
}

#[cfg(test)]
pub(super) fn workspace_in(window: AnyWindowHandle, cx: &App) -> Option<Entity<Workspace>> {
    cx.try_global::<Windows>()?.0.iter().find(|(w, _)| *w == window)?.1.upgrade()
}

/// Where a tab would land in another window.
struct Landing {
    window: AnyWindowHandle,
    ws: Entity<Workspace>,
    place: usize,
}

impl Workspace {
    /// Tab `i` as it is now, for another window; None for a review, which stays with its conversation.
    pub(super) fn carry(&self, i: usize, cx: &App) -> Option<Carried> {
        let t = &self.tabs[i];
        if let Some(c) = &t.claude {
            return Some(Carried::Claude(Box::new(c.pane.read(cx).draft(cx))));
        }
        if t.review.is_some() {
            return None;
        }
        if t.preview.is_some() {
            return Some(Carried::Preview(t.path.clone()));
        }
        if let Some(d) = &t.diff {
            let d = d.read(cx);
            return Some(match d.fixed() {
                Some((before, after)) => Carried::Commit { path: d.path.clone(), label: d.label.clone(), before, after },
                None => Carried::Working(d.path.clone()),
            });
        }
        let ed = t.editor.read(cx);
        Some(Carried::File(Box::new(CarriedFile {
            path: t.path.clone(),
            content: ed.value().to_string(),
            saved: t.saved.clone(),
            dirty: t.dirty,
            conflict: t.conflict,
            untitled: t.untitled.clone(),
            selection: ed.selected_range(),
        })))
    }

    /// Opens a tab from another window at `place`. False when it can't be here:
    /// the same file is open with other unsaved changes.
    #[must_use]
    pub(super) fn adopt(&mut self, tab: Carried, place: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let before = self.tabs.len();
        match tab {
            Carried::Claude(draft) => self.open_claude(*draft, window, cx),
            Carried::File(f) => return self.adopt_file(*f, place, window, cx),
            Carried::Working(path) => self.open_diff(path, window, cx),
            Carried::Preview(path) => {
                let kind = crate::preview::kind_for(&path).unwrap_or(crate::preview::Kind::Other);
                self.open_preview(path, kind, window, cx);
            }
            Carried::Commit { path, label, before, after } => {
                let view = cx.new(|cx| DiffView::new(path, label, before, DiffSide::Fixed(after), cx));
                let editor = cx.new(|cx| EditorState::new(window, cx));
                self.add_diff_tab(view, editor, window, cx);
            }
        }
        // a working diff reads its file first, and then opens at the end
        if self.tabs.len() > before {
            self.move_tab(self.tabs.len() - 1, place.min(self.tabs.len() - 1));
        }
        true
    }

    fn adopt_file(&mut self, f: CarriedFile, place: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let i = match self.tabs.iter().position(|t| t.is_file() && t.path == f.path) {
            Some(i) if self.tabs[i].dirty && self.tabs[i].editor.read(cx).value().as_ref() != f.content => return false,
            Some(i) => i,
            None => {
                self.add_tab(f.path, f.saved.clone(), f.untitled, window, cx);
                let to = place.min(self.tabs.len() - 1);
                self.move_tab(self.tabs.len() - 1, to);
                to
            }
        };
        let t = &mut self.tabs[i];
        (t.saved, t.dirty, t.conflict) = (f.saved, f.dirty, f.conflict);
        t.editor.update(cx, |e, cx| {
            if e.value().as_ref() != f.content {
                e.replace_all(f.content, window, cx); // undo goes back to the saved text
            }
            e.set_selected_range(f.selection, cx);
        });
        self.activate(i, window, cx);
        true
    }

    /// Moves a tab to a window of its own, or into the one it's let go over:
    /// `at` in this window, held `grab` from the tab's left side.
    pub(super) fn pull_out(&mut self, id: u64, at: Option<(Point<Pixels>, Pixels)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.at(id).and_then(|i| self.carry(i, cx)) else { return };
        let bounds = window.bounds();
        if let Some((p, grab)) = at
            && let Some(to) = self.window_under(bounds.origin + p, grab, window, cx)
        {
            self.join(id, tab, to, window, cx);
            return;
        }
        let Some(link) = self.link.clone().filter(|_| self.tabs.len() > 1 && !self.lost) else { return };
        let conn = Connected { rpc: self.rpc.another(), target: self.target.clone(), link, server: self.server.clone(), open_file: None, tab: Some(tab), back: None, ssh_only: false };
        // its tab comes out under the pointer; from the menu, a step down and right
        let origin = match at {
            Some((p, grab)) => p - self.strip.borrow().origin - point(grab, px(TAB_BAR_H / 2.)),
            None => point(px(32.), px(32.)),
        };
        let opened = crate::open_workspace_window(conn, Bounds { origin: bounds.origin + origin, size: bounds.size }, cx);
        self._tasks.push(cx.spawn_in(window, async move |this, cx| {
            let opened = opened.await;
            // it leaves here only once it's there
            let _ = this.update_in(cx, |this, window, cx| match opened {
                Ok(_) => this.moved_away(id, window, cx),
                Err(e) => {
                    this.message = format!("Could not open a window: {e}").into();
                    cx.notify();
                }
            });
        }));
    }

    /// Puts a tab in another window's bar.
    fn join(&mut self, id: u64, tab: Carried, to: Landing, window: &mut Window, cx: &mut Context<Self>) {
        let joined = to.window.update(cx, |_, window, cx| {
            let ok = to.ws.update(cx, |ws, cx| ws.adopt(tab, to.place, window, cx));
            if ok {
                window.activate_window();
            }
            ok
        });
        if joined.unwrap_or(false) {
            self.moved_away(id, window, cx);
        } else {
            self.message = "That file has other unsaved changes in the window you dropped it on.".into();
            cx.notify();
        }
    }

    /// A tab is in another window now. The last one takes this window with it,
    /// unless a shell is running here.
    fn moved_away(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.at(id) else { return };
        if let Some(c) = &self.tabs[i].claude {
            c.pane.update(cx, |p, _| p.going(Gone::Moved));
        }
        if self.tabs.len() == 1 && !self.terms.iter().any(|t| t.view.read(cx).running()) {
            self.leaving = true;
            window.remove_window();
            return;
        }
        let only = self.tabs[i].claude.as_ref().is_some_and(|c| self.agent.pane == c.pane) && self.tabs.iter().filter(|t| t.claude.is_some()).count() == 1;
        if only {
            // not the same conversation in both windows
            let draft = self.agent.pane.read(cx).blank();
            self.agent = Self::new_pane(&self.rpc, &self.target.root, &self.server, Begin::This(Box::new(draft)), window, cx);
        }
        self.remove_tab(i, window, cx);
    }

    /// The other window whose tab bar is at `p` on the screen, if it's on the
    /// same folder and nothing of Raylith's covers it there.
    fn window_under(&self, p: Point<Pixels>, grab: Pixels, window: &Window, cx: &mut Context<Self>) -> Option<Landing> {
        if window.bounds().contains(&p) {
            return None;
        }
        let me = window.window_handle();
        let front_to_back = cx.window_stack().unwrap_or_else(|| cx.windows());
        let (window, at) = front_to_back.into_iter().filter(|w| *w != me).find_map(|w| {
            let b = w.update(cx, |_, window, _| window.bounds()).ok()?;
            b.contains(&p).then(|| (w, p - b.origin))
        })?;
        let ws = cx.try_global::<Windows>()?.0.iter().find(|(w, _)| *w == window)?.1.upgrade()?;
        let place = {
            let there = ws.read(cx);
            let strip = there.strip.borrow();
            let (x, y) = (at.x - strip.origin.x, at.y - strip.origin.y);
            let on_bar = x > -tabs::PULL && y > -tabs::PULL && y < px(TAB_BAR_H) + tabs::PULL;
            let same = there.server == self.server && there.target.root == self.target.root && !there.lost;
            (on_bar && same).then(|| place_for(x - grab, &strip.widths))?
        };
        Some(Landing { window, ws, place })
    }
}
