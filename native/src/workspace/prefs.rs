//! The settings sheet: Raylith's page, for every connection; this server's, which
//! goes first where it says something (settings.rs has the rules); and this
//! project's git (GitHub, GitLab or a server of its own). Each is a tab standing up from the sheet. Opens over the
//! window from the gear in the top bar, or ⌘, (Ctrl+,).

use crate::buttons;
use super::*;
use crate::agent::{AGENTS, MODELS, MODES};
use crate::servers::COLORS;
use crate::settings::{self, Pick, Settings};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::scroll::ScrollableElement as _;

/// Which page of the settings is showing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Page {
    Raylith,
    Here,
    Github,
}

/// How tall the pages' tabs stand.
const TABS_H: f32 = 34.;

/// How long a server's raylithd waits before it exits (settings::Pick::IdleExit).
const IDLE_EXITS: [(&str, &str); 9] = [
    ("0s", "Right away"),
    ("15m", "15 minutes"),
    ("1h", "1 hour"),
    ("4h", "4 hours"),
    ("12h", "12 hours"),
    ("24h", "24 hours"),
    ("72h", "3 days"),
    ("168h", "1 week"),
    ("never", "Never"),
];

/// What closing a window does to prompts still running (settings::Pick::OnClose).
const ON_CLOSE: [(&str, &str); 2] = [("leave", "Leave them running"), (settings::STOP, "Stop them")];

/// What one menu offers: (value, label); a value of None is the default: Raylith's.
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

    pub(super) fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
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
            Pick::IdleExit => set_to(&IDLE_EXITS),
            Pick::OnClose => set_to(&ON_CLOSE),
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
            Pick::IdleExit => ("set-idle-exit", "Close the server's helper", "How long raylithd waits once no window is connected and nothing's running or waiting for you. Within it, connecting again opens the window as you left it, its terminals too. A terminal at its prompt doesn't keep it open; a command running in one does."),
            Pick::OnClose => ("set-on-close", "Prompts and commands still running", "When you close or disconnect the last window on a project. Stopping turns down any question and ends the commands Claude is running, and those in the terminals."),
        };
        let mut choices = self.pick_choices(p, cx);
        let server = self.server.clone();
        let (now, apply): (Option<String>, Apply) = match page {
            Page::Here => {
                let mut now = s.own(&server, p).map(str::to_string);
                if p == Pick::Agent {
                    // what's on the server comes before any setting: an agent it doesn't have isn't offered,
                    // and a default it doesn't have shows as the one it does
                    let (claude, codex) = self.agent.pane.read(cx).agents_here();
                    let missing = match (claude, codex) {
                        (Some(true), Some(false)) => Some(crate::agent::CODEX),
                        (Some(false), Some(true)) => Some(""),
                        _ => None,
                    };
                    if let Some(gone) = missing {
                        choices.retain(|(v, _)| v.as_deref() != Some(gone));
                        if s.value(&server, p) == gone {
                            now = choices.first().and_then(|(v, _)| v.clone());
                        }
                    }
                }
                choices.insert(0, (None, "Default".to_string()));
                (now, Rc::new(move |v, cx| settings::update(cx, |s| s.set(Some(&server), p, v))))
            }
            _ => (Some(s.raylith_value(p)), Rc::new(move |v, cx| settings::update(cx, |s| s.set(None, p, v)))),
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
        Row { id: "set-color", name: "Color", hint: "The accent in its windows: their lines, buttons, your messages and what's selected.", choices: names, now, swatches: true, apply }
    }

    /// One row: its name and what it's for, and its menu.
    fn row(r: Row, cx: &App) -> impl IntoElement {
        let Row { id, name, hint, choices, now, swatches, apply } = r;
        let label = label_of(&choices, &now);
        let menu = buttons::dropdown(id, cx).debug_selector(move || id.into()).label(label).dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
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

    /// The pages' tabs, standing up from the sheet: Raylith, this server, GitHub.
    fn page_tabs(&self, page: Page, cx: &mut Context<Self>) -> Div {
        let colors = motion::TabColors { pane: hex(theme::CARD), near: hex(theme::SIDEBAR), far: hex(theme::CHROME) };
        let pages = [("settings-raylith", "Raylith".to_string(), Page::Raylith), ("settings-here", self.place(), Page::Here), ("settings-github", "Git".to_string(), Page::Github)];
        let front = pages.iter().position(|(_, _, p)| *p == page).unwrap_or(0);
        // the page showing stands on top of the others, as the editor's tab in front does
        let mut stack = motion::Stack::new("settings-stack", front);
        for (k, (id, label, p)) in pages.into_iter().enumerate() {
            let shown = k == front;
            // the first stands straight up from the sheet's left edge
            let ends = (if k == 0 { End::Edge } else { End::Foot }, End::Foot);
            stack = stack.tab(
                k as u64,
                h_flex()
                    .id(id)
                    .debug_selector(move || id.into())
                    .relative()
                    .h_full()
                    // only their feet overlap
                    .when(k > 0, |d| d.ml(px(-2. * motion::FLARE)))
                    .px(px(motion::FLARE + 16.))
                    .pt_0p5()
                    .items_center()
                    .text_sm()
                    .when(shown, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .text_color(hex(if shown { theme::INK } else { theme::CARD }))
                    .cursor_pointer()
                    .child(motion::sheet_tab(usize::from(!shown), colors, ends, theme::RADIUS_LG))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.show_page(p, cx))),
            );
        }
        let bar = h_flex().h(px(TABS_H)).items_end().child(div().h_full().ml(px(-motion::FLARE)).child(stack));
        // Done: a teal tab standing up from the sheet's right edge
        let teal = motion::TabColors { pane: hex(theme::TEAL), near: hex(theme::TEAL), far: hex(theme::TEAL) };
        bar.child(div().flex_1()).child(
            h_flex()
                .id("settings-close")
                .debug_selector(|| "settings-close".into())
                .relative()
                .h_full()
                .mr(px(-motion::FLARE))
                .px(px(motion::FLARE + 18.))
                .pt_0p5()
                .items_center()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hex(theme::WHITE))
                .cursor_pointer()
                .child(motion::sheet_tab(0, teal, (End::Foot, End::Edge), theme::RADIUS_LG))
                .child("Done")
                .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
        )
    }

    /// What's running: Raylith itself, or the server's raylithd.
    fn version_row(&self, page: Page, cx: &App) -> impl IntoElement {
        let (name, value) = match page {
            Page::Here => {
                // this computer's runs from inside the app, and has no tag; a server's is tagged by its build
                let build = if self.server.is_empty() {
                    format!("the one in Raylith {}", crate::VERSION)
                } else if self.info.build.is_empty() {
                    "build not known".to_string()
                } else {
                    format!("build {}", &self.info.build[..self.info.build.len().min(12)])
                };
                ("raylithd on this server", format!("{build} · protocol {}", self.info.version))
            }
            _ => ("Raylith", crate::VERSION.to_string()),
        };
        h_flex()
            .py_2()
            .justify_between()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(name))
            .child(div().text_xs().font_family(theme::mono(cx)).text_color(hex(theme::CHROME)).child(value))
    }

    /// Publish's starting points (GitHub and GitLab), on Raylith's page.
    fn github_rows(&self, s: &Settings) -> Vec<Row> {
        let visibility = Row {
            id: "set-gh-public",
            name: "New repositories",
            hint: "What Publish to GitHub or GitLab starts with. You can still change it in the form.",
            choices: vec![(Some("private".into()), "Private".into()), (Some("public".into()), "Public".into())],
            now: Some(if s.github.public { "public" } else { "private" }.into()),
            swatches: false,
            apply: Rc::new(|v, cx| settings::update(cx, |s| s.github.public = v.as_deref() == Some("public"))),
        };
        let mut branches: Choices = settings::GithubDefaults::BRANCHES.iter().map(|b| (Some(b.to_string()), b.to_string())).collect();
        let now = s.github.branch();
        if !branches.iter().any(|(v, _)| v.as_deref() == Some(&now)) {
            branches.push((Some(now.clone()), now.clone()));
        }
        let branch = Row {
            id: "set-gh-branch",
            name: "First branch",
            hint: "For a folder that isn't a git repository yet, when it's published or given a remote.",
            choices: branches,
            now: Some(now),
            swatches: false,
            apply: Rc::new(|v, cx| settings::update(cx, |s| s.github.branch = v.filter(|b| b != "main"))),
        };
        vec![visibility, branch]
    }

    /// The sheet over the window.
    pub(super) fn settings_sheet(&self, page: Page, cx: &mut Context<Self>) -> Div {
        let s = settings::get(cx);
        let about = match page {
            Page::Raylith => "For every connection, unless it says otherwise on its own page.".to_string(),
            Page::Here => format!("Only for {}. What it doesn't set comes from the Raylith page.", self.place()),
            Page::Github => format!("This project on {}: {}", self.place(), self.target.root),
        };
        let mut rows = v_flex().id("settings-rows").flex_1().min_h_0().pr(px(14.)).overflow_y_scrollbar();
        if page == Page::Github {
            rows = rows.child(Self::heading("This project")).child(self.git.update(cx, |g, cx| g.repo_page(cx)));
        } else {
            let (claude, codex) = if page == Page::Here { self.agent.pane.read(cx).agents_here() } else { (None, None) };
            // a server that hasn't got an agent has no use for its rows
            let shown = |p: &Pick| match p {
                Pick::ClaudeMode | Pick::ClaudeModel => claude != Some(false),
                Pick::CodexMode | Pick::CodexModel => codex != Some(false),
                _ => true,
            };
            let picks: Vec<Row> = settings::PICKS.iter().filter(|p| shown(p)).map(|p| self.pick_row(page, *p, &s, cx)).collect();
            let color = self.color_row(page, &s, cx);
            let leaving: Vec<Row> = settings::LEAVING.iter().map(|p| self.pick_row(page, *p, &s, cx)).collect();
            rows = rows
                .child(Self::heading("New conversations"))
                .children(picks.into_iter().map(|r| Self::row(r, cx)))
                .child(Self::heading("When you leave"))
                .children(leaving.into_iter().map(|r| Self::row(r, cx)))
                .child(Self::heading("Colors"))
                .child(Self::row(color, cx));
            if page == Page::Raylith {
                rows = rows.child(Self::heading("Publishing")).children(self.github_rows(&s).into_iter().map(|r| Self::row(r, cx)));
            }
            rows = rows.child(Self::heading("Version")).child(self.version_row(page, cx));
        }
        let sheet = v_flex()
            .id("settings")
            .debug_selector(|| "settings".into())
            .flex_1()
            .min_h_0()
            .bg(hex(theme::CARD))
            .lift()
            // round at the top, where the Raylith and Done tabs reach down to fill its corners
            .p_4()
            .gap_1()
            .text_color(hex(theme::INK))
            .child(div().text_xs().text_color(hex(theme::CHROME)).child(about))
            // out into the sheet's own padding, so the scrollbar is beside the rows
            .child(v_flex().flex_1().min_h_0().mr(px(-14.)).child(rows));
        // the tabs go on after the sheet, so they stand over its shadow, and the
        // card hangs from a fixed top, so they stay put whichever page is up
        let card = v_flex()
            .id("settings-card")
            .relative()
            .w(px(560.))
            .max_h_full()
            .pt(px(TABS_H))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(sheet)
            .child(self.page_tabs(page, cx).absolute().top_0().left_0().right_0());
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_start()
            .justify_center()
            .pt(px(48.))
            .pb(px(24.))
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
