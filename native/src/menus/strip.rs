//! The menus in the window's top bar, where the system has no menu bar of its own
//! (Linux, Windows). A menu is made as it opens, so what it offers is what can be
//! done right then. The toolkit has a bar too, but it can't grey anything.

use super::{Here, Shown, bar};
use crate::theme::{self, Corners as _, hex};
use gpui_kit::base::actions::{SelectLeft, SelectRight};
use gpui_kit::component::h_flex;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub struct Strip {
    here: Option<Here>,
    /// the open menu: which, and itself
    open: Option<(usize, Entity<PopupMenu>, Subscription)>,
    /// what had the keyboard before: that's what the items act on
    back: Option<FocusHandle>,
}

impl Strip {
    /// None where the system shows the menus.
    pub fn new(cx: &mut App) -> Option<Entity<Self>> {
        (!cfg!(target_os = "macos")).then(|| Self::always(cx))
    }

    pub fn always(cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self { here: None, open: None, back: None })
    }

    /// What the window has the menus say, for the next one opened.
    pub fn tell(&mut self, here: Here) {
        self.here = Some(here);
    }

    fn menus(&self, cx: &App) -> Vec<OwnedMenu> {
        let recent = cx.try_global::<Shown>().map(|s| s.recent.as_slice()).unwrap_or_default();
        bar(self.here.as_ref(), recent).into_iter().map(Menu::owned).collect()
    }

    pub fn open(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menus(cx).into_iter().nth(at) else { return };
        if self.open.is_none() {
            self.back = window.focused(cx);
        }
        let back = self.back.clone();
        let popup = PopupMenu::build(window, cx, |popup, window, cx| {
            let popup = if let Some(b) = &back { popup.action_context(b.clone()) } else { popup };
            fill(popup, menu.items, back, window, cx)
        });
        popup.read(cx).focus_handle(cx).focus(window, cx);
        let sub = cx.subscribe_in(&popup, window, |this, gone, _: &DismissEvent, window, cx| {
            if this.open.as_ref().is_some_and(|(_, p, _)| p == gone) {
                this.close(window, cx);
            }
        });
        self.open = Some((at, popup, sub));
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = None;
        if let Some(b) = self.back.take() {
            b.focus(window, cx);
        }
        cx.notify();
    }

    /// The open menu's name.
    #[cfg(test)]
    pub fn showing(&self, cx: &App) -> Option<String> {
        let (at, ..) = self.open.as_ref()?;
        self.menus(cx).get(*at).map(|m| m.name.to_string())
    }

    /// The arrow keys: the menu beside this one.
    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.menus(cx).len() as isize;
        if let Some((at, ..)) = &self.open {
            let to = (*at as isize + by).rem_euclid(count);
            self.open(to as usize, window, cx);
        }
    }

    fn title(&self, at: usize, name: SharedString, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let popup = self.open.as_ref().filter(|(i, ..)| *i == at).map(|(_, p, _)| p.clone());
        div()
            .id(at)
            .debug_selector(|| format!("menu-{name}"))
            .relative()
            .px_2()
            .py_1()
            .round_sm()
            .text_sm()
            .text_color(hex(theme::CARD))
            .when(popup.is_some(), |d| d.bg(theme::alpha(theme::WHITE, 0.16)))
            .hover(|d| d.bg(theme::alpha(theme::WHITE, 0.12)))
            .child(name)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default(); // or the press drags the window
                    cx.stop_propagation();
                    if this.open.as_ref().is_some_and(|(i, ..)| *i == at) { this.close(window, cx) } else { this.open(at, window, cx) }
                }),
            )
            .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                // with one open, pointing at another opens that
                if *over && this.open.as_ref().is_some_and(|(i, ..)| *i != at) {
                    this.open(at, window, cx);
                }
            }))
            .children(popup.map(|p| {
                let hung = div().occlude().pt_1().child(p);
                deferred(anchored().snap_to_window_with_margin(px(8.)).child(hung))
            }))
    }
}

/// `items` in `menu`, greyed where nothing hears them from `back`.
fn fill(mut menu: PopupMenu, items: Vec<OwnedMenuItem>, back: Option<FocusHandle>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    for it in items {
        menu = match it {
            OwnedMenuItem::Separator => menu.separator(),
            OwnedMenuItem::SystemMenu(_) => menu, // only the Mac has those
            OwnedMenuItem::Submenu(m) if m.disabled => menu.item(PopupMenuItem::new(m.name).disabled(true)),
            OwnedMenuItem::Submenu(m) => {
                let back = back.clone();
                menu.submenu(m.name, window, cx, move |menu, window, cx| fill(menu, m.items.clone(), back.clone(), window, cx))
            }
            OwnedMenuItem::Action { name, action, checked, disabled, .. } => {
                let heard = match &back {
                    Some(b) => window.is_action_available_in(action.as_ref(), b, cx),
                    None => window.is_action_available(action.as_ref(), cx),
                };
                menu.item(PopupMenuItem::new(name).action(action).checked(checked).disabled(disabled || !heard))
            }
        };
    }
    menu
}

impl Render for Strip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let names: Vec<SharedString> = self.menus(cx).into_iter().map(|m| m.name).collect();
        h_flex()
            .id("menus")
            .flex_none()
            .on_action(cx.listener(|this, _: &SelectLeft, window, cx| this.step(-1, window, cx)))
            .on_action(cx.listener(|this, _: &SelectRight, window, cx| this.step(1, window, cx)))
            .children(names.into_iter().enumerate().map(|(i, n)| self.title(i, n, cx)))
    }
}
