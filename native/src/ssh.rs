//! A host marked `# raylith-exempt` in the ssh config: one that can't have raylithd (a
//! firewall, a switch), so its window is a terminal with ssh to it and nothing else. The
//! ssh runs under this computer's raylithd and asks what it asks in the terminal.

use crate::connect::{Connected, Link};
use crate::rpc::Rpc;
use crate::terminal::TerminalView;
use crate::theme::{self, hex};
use crate::workspace::{bar_button, server_corner};
use crate::{menus, seam};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use std::rc::Rc;

type OnLeave = Box<dyn Fn(&mut Window, &mut App)>;

pub struct SshView {
    server: String,
    term: Entity<TerminalView>,
    menus: Option<Entity<menus::Strip>>,
    on_leave: OnLeave,
    rpc: Rpc,
    /// closes this computer's raylithd, and the ssh with it
    _link: Rc<Link>,
    _color: Subscription,
}

impl SshView {
    pub fn new(conn: Connected, window: &mut Window, cx: &mut Context<Self>, on_leave: OnLeave) -> Self {
        let Connected { rpc, link, server, .. } = conn;
        crate::servers::assign(&server, cx);
        window.set_window_title(&format!("{server} - Raylith"));
        let term = cx.new(|cx| TerminalView::ssh(rpc.clone(), server.clone(), cx));
        term.read(cx).focus_handle(cx).focus(window, cx);
        Self { server, term, menus: menus::Strip::new(cx), on_leave, rpc, _link: link, _color: crate::servers::watch(cx) }
    }

    /// The keyboard has nowhere else to be.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.term.read(cx).focus_handle(cx).focus(window, cx);
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let new_window = if cfg!(target_os = "macos") { "New window (⌘⇧N)" } else { "New window (Ctrl+Shift+N)" };
        theme::top_bar().child(
            h_flex()
                .w_full()
                .gap(px(14.))
                .pr(theme::TOP_BAR_END)
                .text_color(hex(theme::CARD))
                .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("Raylith Editor"))
                .children(self.menus.clone())
                .child(div().flex_1())
                .child(
                    bar_button("disconnect", crate::icons::extra(gpui_kit::assets::IconName::House), "Disconnect: back to the hosts and folders")
                        .debug_selector(|| "disconnect".into())
                        .on_click(cx.listener(|this, _, window, cx| (this.on_leave)(window, cx))),
                )
                .child(bar_button("new-window", crate::icons::extra(gpui_kit::assets::IconName::AppWindow), new_window).on_click(|_, _, cx| crate::open_raylith_window(cx))),
        )
        .child(crate::window_buttons::WindowButtons)
    }
}

impl Drop for SshView {
    fn drop(&mut self) {
        self.rpc.close();
    }
}

impl Render for SshView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = crate::servers::color(&self.server, cx);
        theme::use_accent(color, cx);
        v_flex()
            .size_full()
            .bg(hex(theme::TERMINAL))
            .child(self.top_bar(cx))
            .child(seam::accent(color))
            .child(div().debug_selector(|| "ssh-terminal".into()).relative().flex_1().min_h_0().child(self.term.clone()).child(seam::shade(seam::From::Above)))
            .child(seam::accent(color))
            .child(
                h_flex()
                    .flex_none()
                    .h(px(26.))
                    .bg(hex(theme::FOOTER))
                    .text_xs()
                    .text_color(hex(theme::PAGE))
                    .child(server_corner(self.server.clone(), self.server.clone(), self.server.clone(), "Click to change this server's color.", cx))
                    .child(div().px_1p5().child("ssh only")),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Connected, Link, SshView};
    use crate::testkit;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    #[test]
    #[ignore]
    fn its_window_is_a_terminal_with_ssh_to_it() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let rpc = testkit::stand_in(move |method, params| {
            log.lock().unwrap().push((method.to_string(), params.clone()));
            Ok(if method == "term.open" { serde_json::json!({ "id": 1 }) } else { serde_json::json!({}) })
        });
        let mut cx = testkit::ui_app();
        let left = Rc::new(std::cell::Cell::new(false));
        let gone = left.clone();
        let target = raylith_connect::Target { url: String::new(), token: String::new(), root: String::new() };
        let link = Rc::new(Link(Arc::new(raylith_connect::Session::default())));
        let conn = Connected { rpc, target, link, server: "firewall".into(), open_file: None, tab: None, back: None, ssh_only: true };
        let w = cx.add_window(|window, cx| SshView::new(conn, window, cx, Box::new(move |_, _| gone.set(true))));
        let cx = gpui::VisualTestContext::from_window(w.into(), &cx).into_mut();
        let asked_for = |m: &str| asked.lock().unwrap().iter().find(|(method, _)| method == m).map(|(_, p)| p.clone());
        assert!(testkit::settle(cx, |_| asked_for("term.open").is_some()), "no terminal");
        assert_eq!(asked_for("term.open").unwrap()["ssh"], "firewall");
        // it has the keyboard from the start
        let typed = testkit::settle(cx, |cx| {
            cx.simulate_keystrokes("a"); // lost until it's up
            asked_for("term.input").is_some()
        });
        assert!(typed, "typing went nowhere");
        let house = cx.debug_bounds("disconnect").expect("the house").center();
        cx.simulate_click(house, gpui::Modifiers::none());
        assert!(left.get(), "no way back to the hosts");
    }
}
