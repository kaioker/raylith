//! The settings sheet: Raylith's page, for every connection, and this connection's,
//! which goes first where it says something (settings.rs has the rules). Opens over
//! the window from the gear in the top bar, or ⌘, (Ctrl+,).

use super::*;
use crate::agent::{AGENTS, MODELS, MODES};
use crate::servers::COLORS;
use crate::settings::{self, Pick, Settings};
use gpui_kit::component::menu::PopupMenuItem;

/// Which page of the settings is showing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Page {
    Raylith,
    Here,
}

/// What one menu offers: (value, label); a value of None is "as Raylith says".
type Choices = Vec<(Option<String>, String)>;
/// What picking a value does.
type Apply = Rc<dyn Fn(Option<String>, &mut App)>;

/// One setting: its name, what it's for, its menu.
struct Row {
    id: &'static str,
    name: &'static str,
    hint: &'static str,
    choices: Choices,
    now: Option<String>,
    /// a dot of each choice's colour beside its name
    swatches: bool,
    apply: Apply,
}

/// A list of (value, label) as choices that each set something.
fn set_to(list: &[(&str, &str)]) -> Choices {
    list.iter().map(|(v, l)| (Some(v.to_string()), l.to_string())).collect()
}

/// The label for `value` among `choices`, or the value itself if it isn't one.
fn label_of(choices: &Choices, value: &Option<String>) -> String {
    choices.iter().find(|(v, _)| v == value).map(|(_, l)| l.clone()).unwrap_or_else(|| value.clone().unwrap_or_default())
}

impl Workspace {
    pub(super) fn open_settings(&mut self, _: &OpenSettings, _: &mut Window, cx: &mut Context<Self>) {
        self.settings_page = Some(self.settings_last);
        cx.notify();
    }

    pub(super) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_page = None;
        cx.notify();
    }

    /// Escape closes it, once whatever has the keys (an open menu) has passed it on.
    pub(super) fn settings_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.settings_page.is_some() && ev.keystroke.key == "escape" {
            self.close_settings(cx);
        }
    }

    fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.settings_page = Some(page);
        self.settings_last = page;
        cx.notify();
    }

    /// What Codex offers here, each with "Codex's default" first.
    fn codex_choices(&self, cx: &App) -> (Choices, Choices) {
        let (modes, models) = self.agent.pane.read(cx).codex_offered();
        let with_default = |list: Vec<(String, String)>| {
            let mut c: Choices = vec![(Some(String::new()), "Codex's default".into())];
            c.extend(list.into_iter().filter(|(v, _)| !v.is_empty()).map(|(v, l)| (Some(v), l)));
            c
        };
        (with_default(modes), with_default(models))
    }

    /// The choices for one pick, before any "as Raylith says".
    fn pick_choices(&self, p: Pick, cx: &App) -> Choices {
        match p {
            Pick::Agent => set_to(&AGENTS),
            Pick::ClaudeModel => set_to(&MODELS),
            Pick::ClaudeMode => set_to(&MODES),
            Pick::CodexMode => self.codex_choices(cx).0,
            Pick::CodexModel => self.codex_choices(cx).1,
        }
    }

    /// A pick's row on `page`.
    fn pick_row(&self, page: Page, p: Pick, s: &Settings, cx: &App) -> Row {
        let (id, name, hint) = match p {
            Pick::Agent => ("set-agent", "Agent", "Who a new conversation talks to. The Agent menu still switches any time."),
            Pick::ClaudeModel => ("set-claude-model", "Claude's model", ""),
            Pick::ClaudeMode => ("set-claude-mode", "Claude's permission mode", "What Claude may do without asking."),
            Pick::CodexModel => ("set-codex-model", "Codex's model", ""),
            Pick::CodexMode => ("set-codex-mode", "Codex's mode", ""),
        };
        let mut choices = self.pick_choices(p, cx);
        let server = self.server.clone();
        let (now, apply): (Option<String>, Apply) = match page {
            Page::Raylith => (Some(s.raylith_value(p)), Rc::new(move |v, cx| settings::update(cx, |s| s.set(None, p, v)))),
            Page::Here => {
                let raylith = label_of(&choices, &Some(s.raylith_value(p)));
                choices.insert(0, (None, format!("As Raylith says ({raylith})")));
                (s.own(&server, p).map(str::to_string), Rc::new(move |v, cx| settings::update(cx, |s| s.set(Some(&server), p, v))))
            }
        };
        Row { id, name, hint, choices, now, swatches: false, apply }
    }

    /// The colour row: what new connections get, or this one's.
    fn color_row(&self, page: Page, s: &Settings, cx: &App) -> Row {
        let names: Choices = COLORS.iter().map(|(n, _)| (Some(n.to_string()), n.to_string())).collect();
        if page == Page::Raylith {
            let mut choices = vec![(None, "The least used one".to_string())];
            choices.extend(names);
            let apply: Apply = Rc::new(|v, cx| settings::update(cx, |s| s.new_color = v));
            let hint = "The color a connection gets the first time. Each one keeps its own after that.";
            return Row { id: "set-new-color", name: "New connections' color", hint, choices, now: s.new_color.clone(), swatches: true, apply };
        }
        let mine = crate::servers::color(&self.server, cx);
        let now = COLORS.iter().find(|(_, c)| *c == mine).map(|(n, _)| n.to_string());
        let server = self.server.clone();
        let apply: Apply = Rc::new(move |v, cx| {
            if let Some(name) = v {
                crate::servers::set(&server, &name, cx);
            }
        });
        Row { id: "set-color", name: "Color", hint: "On the top bar, the message box, the terminal and the status bar.", choices: names, now, swatches: true, apply }
    }

    /// One row: its name and what it's for, and its menu.
    fn row(r: Row) -> impl IntoElement {
        let Row { id, name, hint, choices, now, swatches, apply } = r;
        let label = label_of(&choices, &now);
        let menu = Button::new(id).debug_selector(move || id.into()).small().outline().dropdown_caret(true).label(label).dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
            for (value, l) in &choices {
                let (apply, v) = (apply.clone(), value.clone());
                let swatch = swatches.then(|| COLORS.iter().find(|(n, _)| Some(n.to_string()) == *value).map(|(_, c)| *c)).flatten();
                let item = match swatch {
                    Some(c) => {
                        let shown = l.clone();
                        PopupMenuItem::element(move |_, _| h_flex().gap_2().child(div().size(px(12.)).rounded_full().bg(hex(c))).child(shown.clone())).accessibility_label(l.clone())
                    }
                    None => PopupMenuItem::new(l.clone()),
                };
                menu = menu.item(item.checked(*value == now).on_click(move |_, _, cx| apply(v.clone(), cx)));
            }
            menu
        });
        h_flex()
            .gap_4()
            .py_2()
            .justify_between()
            .child(v_flex().min_w_0().gap_0p5().child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(name)).when(!hint.is_empty(), |d| d.child(div().text_xs().text_color(hex(theme::CHROME)).child(hint))))
            .child(div().flex_none().child(menu))
    }

    fn heading(text: &'static str) -> impl IntoElement {
        div().pt_3().pb_1().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::TEAL_STRONG)).child(text.to_uppercase())
    }

    /// The page switch: Raylith, and this connection.
    fn page_switch(&self, page: Page, cx: &mut Context<Self>) -> impl IntoElement {
        let here = self.place();
        let button = |id: &'static str, label: String, p: Page, cx: &mut Context<Self>| {
            Button::new(id).debug_selector(move || id.into()).small().label(label).map(|b| if p == page { b.primary() } else { b.ghost() }).on_click(cx.listener(move |this, _, _, cx| this.show_page(p, cx)))
        };
        h_flex().gap_1().child(button("settings-raylith", "Raylith".into(), Page::Raylith, cx)).child(button("settings-here", here, Page::Here, cx))
    }

    /// The sheet over the window.
    pub(super) fn settings_sheet(&self, page: Page, cx: &mut Context<Self>) -> Div {
        let s = settings::get(cx);
        let about = match page {
            Page::Raylith => "For every connection, unless it says otherwise on its own page.".to_string(),
            Page::Here => format!("Only for {}. What it doesn't set comes from the Raylith page.", self.place()),
        };
        let picks: Vec<Row> = settings::PICKS.iter().map(|p| self.pick_row(page, *p, &s, cx)).collect();
        let color = self.color_row(page, &s, cx);
        let card = theme::menu(v_flex().id("settings"))
            .debug_selector(|| "settings".into())
            .w(px(560.))
            .max_h(relative(0.85))
            .p_4()
            .gap_1()
            .text_color(hex(theme::INK))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Settings"))
                    .child(Button::new("settings-close").debug_selector(|| "settings-close".into()).small().ghost().label("Done").on_click(cx.listener(|this, _, _, cx| this.close_settings(cx)))),
            )
            .child(self.page_switch(page, cx))
            .child(div().pt_1().text_xs().text_color(hex(theme::CHROME)).child(about))
            .child(
                v_flex()
                    .id("settings-rows")
                    .overflow_y_scroll()
                    .child(Self::heading("New conversations"))
                    .children(picks.into_iter().map(Self::row))
                    .child(Self::heading("Colors"))
                    .child(Self::row(color)),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::alpha(theme::INK, 0.35))
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_settings(cx)))
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::{label_of, set_to};

    #[test]
    fn a_menu_says_what_is_picked() {
        let choices = set_to(&[("", "Default"), ("opus", "Opus")]);
        assert_eq!(label_of(&choices, &Some("opus".into())), "Opus");
        assert_eq!(label_of(&choices, &Some(String::new())), "Default");
        assert_eq!(label_of(&choices, &Some("gpt-x".into())), "gpt-x", "one the menu doesn't know is shown as it is");
    }
}
