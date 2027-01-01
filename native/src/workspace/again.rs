//! After the connection is lost: Reconnect, in the same window. The server kept what
//! was running there; the window brings what only it had: the changes not saved, and
//! which tabs and terminals were its own.

use super::carry::CarriedFile;
use super::layout::Layout;
use super::*;
use crate::connect::{ConnectView, Start};
use crate::store::Mode;
use gpui_kit::component::Disableable as _;

/// What a window takes along to its next connection.
pub struct Back {
    pub(super) layout: Layout,
    pub(super) unsaved: Vec<CarriedFile>,
    pub(super) shells: Vec<u64>,
    pub(super) untitled: usize,
    /// not one a tab was pulled out into
    pub(super) whole: bool,
}

/// The connection being made again, and the window following how it goes.
pub(super) struct Again {
    view: Entity<ConnectView>,
    _sub: Subscription,
}

impl Workspace {
    pub(super) fn back(&self, cx: &App) -> Back {
        let unsaved = (0..self.tabs.len())
            .filter(|i| self.tabs[*i].is_file() && self.tabs[*i].dirty)
            .filter_map(|i| match self.carry(i, cx) {
                Some(Carried::File(f)) => Some(*f),
                _ => None,
            })
            .collect();
        let shells = self.terms.iter().filter_map(|t| t.view.read(cx).shell()).collect();
        Back { layout: self.layout(cx), unsaved, shells, untitled: self.untitled_count, whole: self.whole }
    }

    /// What's in the message boxes is the next window's to take, without waiting for this one to go.
    fn hand_over_drafts(&self, cx: &mut Context<Self>) {
        for p in self.panes() {
            p.update(cx, |p, cx| p.hand_over_draft(cx));
        }
    }

    /// A folder on the computer this window is connected to, to connect to.
    pub(super) fn start_at(&self, root: String) -> Start {
        let mode = if self.server.is_empty() { Mode::Local } else { Mode::Ssh };
        Start { mode, host: self.server.clone(), root }
    }

    fn connecting(&self, cx: &App) -> bool {
        self.again.as_ref().is_some_and(|a| a.view.read(cx).is_busy())
    }

    /// Connects to the same folder again. Until that works this window stays as it is.
    pub(super) fn connect_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connecting(cx) {
            return;
        }
        let start = self.start_at(self.target.root.clone());
        let ws = cx.weak_entity();
        let done = Box::new(move |mut conn: Connected, window: &mut Window, cx: &mut App| {
            let leave = ws.update(cx, |ws, cx| {
                conn.back = Some(Box::new(ws.back(cx)));
                ws.leaving = true;
                let leave = ws.leave.take();
                if leave.is_some() {
                    ws.hand_over_drafts(cx);
                }
                leave
            });
            // the window may have gone back to the hosts meanwhile: the connection closes
            if let Ok(Some(leave)) = leave {
                leave(Some(conn), window, cx);
            }
        });
        let view = cx.new(|cx| ConnectView::again(window, cx, done, start));
        let sub = cx.observe(&view, |_, _, cx| cx.notify());
        self.again = Some(Again { view, _sub: sub });
        cx.notify();
    }

    /// Lets go of a connection being made.
    pub(super) fn stop_connecting(&mut self, cx: &mut Context<Self>) {
        if let Some(a) = self.again.take() {
            a.view.update(cx, |v, cx| v.give_up(cx));
        }
    }

    /// Over the window once its connection is lost: what happened, and the ways on.
    /// What's behind it can still be read, scrolled and copied.
    pub(super) fn lost_notice(&self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.connecting(cx);
        let (what, then) = self.what_was_lost();
        let card = v_flex()
            .occlude()
            .debug_selector(|| "lost".into())
            .w(px(440.))
            .max_w_full()
            .p_5()
            .gap_3()
            .lift()
            .bg(hex(theme::CARD))
            .text_color(hex(theme::INK))
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(what))
            .child(div().text_sm().child(theme::copyable("lost-why", then)))
            .children(self.again.as_ref().map(|a| a.view.clone()))
            .child(
                h_flex()
                    .pt_1()
                    .gap_2()
                    .justify_end()
                    .child(buttons::other("to-hosts", cx).debug_selector(|| "to-hosts".into()).label("Back to hosts").on_click(cx.listener(|this, _, window, cx| this.disconnect(window, cx))))
                    .child(buttons::main("reconnect").debug_selector(|| "reconnect".into()).label("Reconnect").loading(busy).disabled(busy).on_click(cx.listener(|this, _, window, cx| this.connect_again(window, cx)))),
            );
        let over = div().absolute().inset_0().p_5().bg(theme::alpha(theme::INK, 0.6)).flex().items_center().justify_center().child(card);
        motion::fade(over, "lost-in").into_any_element()
    }

    /// A Reconnect that didn't work, without trying a server.
    #[cfg(test)]
    pub(super) fn pretend_again(&mut self, error: &str, window: &mut Window, cx: &mut Context<Self>) {
        let start = Start { mode: Mode::Ssh, host: self.server.clone(), root: String::new() };
        let view = cx.new(|cx| ConnectView::again(window, cx, Box::new(|_, _, _| {}), start));
        let (failed, error) = (view.clone(), error.to_string());
        window.defer(cx, move |_, cx| failed.update(cx, |v, cx| v.pretend_failed(&error, cx))); // once it has picked its host
        let sub = cx.observe(&view, |_, _, cx| cx.notify());
        self.again = Some(Again { view, _sub: sub });
        cx.notify();
    }

    fn what_was_lost(&self) -> (&'static str, String) {
        if let Some(why) = self.rpc.stopped_by() {
            let mut c = why.chars();
            let first = c.next().map(|f| f.to_uppercase().to_string()).unwrap_or_default();
            return ("Raylith's helper stopped itself on the server", format!("{first}{}.", c.as_str()));
        }
        let kept = if self.tabs.iter().any(|t| t.dirty) { " Your unsaved changes are kept." } else { "" };
        if self.server.is_empty() {
            return ("Raylith's helper stopped", format!("Reconnect to start it again.{kept}"));
        }
        ("Connection lost", format!("Anything that was running on {} is still going. Reconnect to pick up where it is.{kept}", self.server))
    }
}
