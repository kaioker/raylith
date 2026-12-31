//! The terminals under the tabs: one, or several side by side. Their shells are the
//! project's raylithd's (term.go), so they outlive this window: the next one on the
//! project takes them over as they were. A shell at its prompt doesn't keep the
//! daemon up, and ends with it; a command running in one does.

use super::*;
use crate::terminal::Exited;

/// The narrowest a terminal gets by splitting.
const NARROWEST: f32 = 220.;

/// A terminal, and this window listening to it.
pub(super) struct Shell {
    pub(super) view: Entity<TerminalView>,
    _subs: [Subscription; 2],
}

impl Workspace {
    /// The terminal used last.
    pub(super) fn terminal(&self) -> &Entity<TerminalView> {
        &self.terms[self.term_last].view
    }

    /// One more, on the right. `held`: it waits to be told which shell is its own.
    pub(super) fn add_terminal(&mut self, held: bool, window: &mut Window, cx: &mut Context<Self>) -> Entity<TerminalView> {
        let view = cx.new(|cx| TerminalView::new(self.rpc.clone(), held, cx));
        let id = view.entity_id();
        let place = move |this: &Self| this.terms.iter().position(|t| t.view.entity_id() == id);
        let used = cx.on_focus(&view.read(cx).focus_handle(cx), window, move |this, _, cx| {
            if let Some(i) = place(this) {
                this.term_last = i;
                cx.notify();
            }
        });
        let ended = cx.subscribe_in(&view, window, move |this, _, _: &Exited, window, cx| {
            // the only one stays, and says so
            if this.terms.len() > 1
                && let Some(i) = place(this)
            {
                this.close_terminal(i, window, cx);
            }
        });
        self.terms.push(Shell { view: view.clone(), _subs: [used, ended] });
        cx.notify();
        view
    }

    /// Takes over the shells no window shows any more, oldest first, each in a
    /// terminal; with none (or a raylithd that ends them with their window), the
    /// first terminal starts its own. After a lost connection it's `own` only: another
    /// window that lost it too comes back for the rest.
    pub(super) fn take_shells(&mut self, own: Option<Vec<u64>>, window: &mut Window, cx: &mut Context<Self>) {
        let first = self.terminal().clone();
        let rpc = self.rpc.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let left = rpc.call("term.list", json!({})).await.unwrap_or_default();
            let ids: Vec<u64> = left["terminals"].as_array().into_iter().flatten().filter_map(|t| t["id"].as_u64()).filter(|id| own.as_ref().is_none_or(|o| o.contains(id))).collect();
            // a window that closed meanwhile takes none
            let _ = this.update_in(cx, |this, window, cx| {
                let Some((id, more)) = ids.split_first() else {
                    first.update(cx, |t, cx| t.release(cx));
                    return;
                };
                first.update(cx, |t, cx| t.attach(*id, cx));
                for id in more {
                    this.add_terminal(true, window, cx).update(cx, |t, cx| t.attach(*id, cx));
                }
            });
        });
        self._tasks.push(task);
    }

    /// Another terminal beside the others, if there's room for one.
    pub(super) fn split_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.terminal_open {
            // shown first: the one there is may be all that's wanted
            self.terminal_open = true;
            self.terminal().read(cx).focus_handle(cx).focus(window, cx);
            cx.notify();
            return;
        }
        let side = if self.side_open { crate::settings::get(cx).panels.explorer() } else { 0. };
        let room = f32::from(window.viewport_size().width) - side;
        if room / (self.terms.len() + 1) as f32 <= NARROWEST {
            self.message = "No room for another terminal: make the window wider or close one.".into();
            cx.notify();
            return;
        }
        let new = self.add_terminal(false, window, cx);
        self.term_last = self.terms.len() - 1;
        new.read(cx).focus_handle(cx).focus(window, cx);
    }

    /// Puts `cmd` at a terminal's prompt, for you to run: the one used last, or another
    /// if a command is running in it.
    pub(super) fn fill_terminal(&mut self, cmd: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.terminal_open = true;
        if self.terminal().read(cx).busy() {
            match self.terms.iter().position(|t| !t.view.read(cx).busy()) {
                Some(i) => self.term_last = i,
                None => {
                    let had = self.terms.len();
                    self.split_terminal(window, cx);
                    if self.terms.len() == had {
                        self.message = "Every terminal is busy, and there's no room for another.".into();
                        return;
                    }
                }
            }
        }
        let view = self.terminal().clone();
        view.update(cx, |t, cx| t.fill(cmd, cx));
        view.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Closes terminal `i` and ends its shell. The last one takes the panel with it.
    pub(super) fn close_terminal(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.terms.len() {
            return;
        }
        let had_keys = self.terms[i].view.read(cx).focus_handle(cx).contains_focused(window, cx);
        let gone = self.terms.remove(i);
        gone.view.update(cx, |t, _| t.close());
        if self.term_last > i || self.term_last == self.terms.len() {
            self.term_last = self.term_last.saturating_sub(1);
        }
        if self.terms.is_empty() {
            self.add_terminal(false, window, cx); // starts its shell when it's shown
            self.terminal_open = false;
            if had_keys {
                self.focus.focus(window, cx);
            }
        } else if had_keys {
            self.terminal().read(cx).focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn terminal_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.terms.len();
        let color = crate::servers::color(&self.server, cx);
        // shared out evenly again when there's one more or less
        let mut side_by_side = h_resizable(("terminals", count)).with_handle_appearance(seam::handle(color));
        for i in 0..count {
            side_by_side = side_by_side.child(resizable_panel().size_range(px(NARROWEST / 2.)..Pixels::MAX).child(self.terminal_pane(i, cx)));
        }
        div().debug_selector(|| "terminal".into()).relative().size_full().bg(hex(theme::TERMINAL)).child(side_by_side).child(seam::shade(seam::From::Above))
    }

    /// One terminal under its title: the first says what they all are, the last has
    /// the button for another.
    fn terminal_pane(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let (several, last) = (self.terms.len() > 1, i + 1 == self.terms.len());
        let view = &self.terms[i].view;
        let id = view.entity_id();
        let name = view.read(cx).title().map_or_else(|| format!("Terminal {}", i + 1), str::to_string);
        let used = several && i == self.term_last;
        let title = h_flex()
            .h(px(34.))
            .flex_none()
            .pl(px(12.))
            .pr(px(5.))
            .gap_2()
            .text_xs()
            .text_color(hex(theme::PAGE))
            .when(i == 0, |d| d.child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child("TERMINAL")))
            // no width of its own: a long name is cut short rather than pushing the buttons out
            .child(div().w(px(0.)).flex_grow(1.).truncate().when(used, |d| d.text_color(hex(theme::CARD))).children(several.then_some(name)))
            .when(last, |d| {
                let keys = if cfg!(target_os = "macos") { "Another terminal beside this (⌘\\ in the terminal)" } else { "Another terminal beside this (Ctrl+Shift+D in the terminal)" };
                let split = bar_button("terminal-split", crate::icons::extra(gpui_kit::assets::IconName::Columns2), keys);
                d.child(split.debug_selector(|| "terminal-split".into()).on_click(cx.listener(|this, _, window, cx| this.split_terminal(window, cx))))
            })
            .when(several, |d| {
                let close = bar_button(("terminal-close", id), IconName::Close, "Close: ends the shell and what runs in it");
                d.child(close.debug_selector(move || format!("terminal-close-{i}")).on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(i) = this.terms.iter().position(|t| t.view.entity_id() == id) {
                        this.close_terminal(i, window, cx);
                    }
                })))
            });
        v_flex()
            .debug_selector(move || format!("terminal-{i}"))
            .relative()
            .size_full()
            .min_w_0()
            .child(title)
            .child(div().flex_1().min_h_0().child(view.clone()))
            .when(i > 0, |d| d.child(seam::between()))
    }
}
