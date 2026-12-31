//! The settings sheet. Its tabs are what the settings are about: the agents, what happens
//! when you leave, how it looks, git. On the first two a switch says whose they are:
//! everywhere, or only this server's, which go first where it has its own (settings.rs has
//! the rules). Beside them all a window in small (miniature.rs) acts out what you pick.
//! Opens over the window from the gear in the top bar, or ⌘, (Ctrl+,).

use super::miniature::{self, How, Scene};
use super::*;
use crate::agent::{AGENTS, CODEX, MODELS, MODES};
use crate::choices;
use crate::icons::extra;
use crate::servers::COLORS;
use crate::settings::{self, Pick, Settings};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;

/// Which page of the settings is showing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Page {
    Agents,
    Leaving,
    Look,
    Git,
}

/// The sheet, open or not.
pub(super) struct Sheet {
    /// the page showing, while it's open
    pub(super) page: Option<Page>,
    /// the one it showed last, to open on again
    last: Page,
    /// the settings shown are this server's own, not everywhere's
    own: bool,
    /// the agent you don't start with is unfolded
    other: bool,
    /// has the keys while it's open, so Tab goes through it
    focus: FocusHandle,
    /// what had them before
    back: Option<FocusHandle>,
}

impl Sheet {
    pub(super) fn new(cx: &mut App) -> Self {
        Self { page: None, last: Page::Agents, own: false, other: false, focus: cx.focus_handle(), back: None }
    }
}

/// How tall the pages' tabs stand.
const TABS_H: f32 = 34.;
/// The sheet keeps its size whichever page is up. The smallest window is 900 by 560.
const WIDTH: f32 = 820.;
const HEIGHT: f32 = 650.;
const MINIATURE_W: f32 = 250.;

/// How long a server's raylithd waits before it exits (settings::Pick::IdleExit).
const IDLE_EXITS: [(&str, &str); 9] = [
    ("0s", "No time"),
    ("15m", "15 minutes"),
    ("1h", "1 hour"),
    ("4h", "4 hours"),
    ("12h", "12 hours"),
    ("24h", "24 hours"),
    ("72h", "3 days"),
    ("168h", "1 week"),
    ("never", "Always"),
];

/// Values and what they're called.
type Options = Vec<(String, String)>;

fn options(list: &[(&str, &str)]) -> Options {
    list.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()
}

/// Claude's models; none picked leaves it to Claude Code.
fn claude_models() -> Options {
    MODELS.iter().map(|(v, l)| (v.to_string(), if v.is_empty() { "Claude's default".into() } else { l.to_string() })).collect()
}

/// What `value` is called, or the value itself if it isn't one of them.
fn label_of(options: &Options, value: &str) -> String {
    options.iter().find(|(v, _)| v == value).map_or_else(|| value.to_string(), |(_, l)| l.clone())
}

/// What Claude's permission modes let it do.
fn mode_card(mode: &str) -> (Lucide, &'static str) {
    match mode {
        "acceptEdits" => (Lucide::Pencil, "Edits files by itself, asks before it runs anything else."),
        "plan" => (Lucide::ListChecks, "Looks around and proposes. Changes nothing until you agree."),
        "auto" => (Lucide::Zap, "Works by itself, with a safety check on what it does."),
        _ => (Lucide::Hand, "Asks before it edits a file or runs a command."),
    }
}

/// The name a choice goes by in tests: its setting's, then its own.
fn id_of(setting: &str, value: &str) -> String {
    format!("{setting}-{}", if value.is_empty() { "default" } else { value })
}

fn agent_name(agent: &str) -> &'static str {
    if agent == CODEX { "Codex" } else { "Claude" }
}

impl Workspace {
    pub(super) fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.page.is_none() {
            self.settings.back = window.focused(cx);
        }
        self.settings.page = Some(self.settings.last);
        self.settings.focus.focus(window, cx);
        cx.notify();
    }

    /// Opens it on `page`, on this server's own side or everywhere's.
    pub(super) fn open_settings_at(&mut self, page: Page, own: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.last = page;
        self.settings.own = own;
        self.open_settings(&OpenSettings, window, cx);
    }

    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.page = None;
        if let Some(back) = self.settings.back.take() {
            back.focus(window, cx);
        }
        cx.notify();
    }

    /// Escape closes it, once whatever has the keys (an open menu) has passed it on.
    pub(super) fn settings_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.page.is_some() && ev.keystroke.key == "escape" {
            self.close_settings(window, cx);
        }
    }

    pub(super) fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.settings.page = Some(page);
        self.settings.last = page;
        cx.notify();
    }

    /// Shows everywhere's settings, or this server's own.
    pub(super) fn show_own(&mut self, own: bool, cx: &mut Context<Self>) {
        self.settings.own = own;
        cx.notify();
    }

    // ---- what's picked -----------------------------------------------------

    /// Whether this server has each agent; not known yet: it may.
    fn has_agent(&self, agent: &str, cx: &App) -> bool {
        let (claude, codex) = self.agent.pane.read(cx).agents_here();
        (if agent == CODEX { codex } else { claude }) != Some(false)
    }

    /// What `p` is on the side showing: what counts there, whoever set it.
    fn picked(&self, p: Pick, s: &Settings, cx: &App) -> String {
        if !self.settings.own {
            return s.raylith_value(p);
        }
        let v = s.value(&self.server, p);
        // an agent the server doesn't have gives way to the one it does
        let other = if v == CODEX { "" } else { CODEX };
        if p == Pick::Agent && !self.has_agent(&v, cx) && self.has_agent(other, cx) { other.to_string() } else { v }
    }

    /// Sets `p` on the side showing.
    fn sets(&self, p: Pick, to: Option<String>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let server = self.settings.own.then(|| self.server.clone());
        move |_, _, cx| settings::update(cx, |s| s.set(server.as_deref(), p, to.clone()))
    }

    /// Beside a setting's name: whether this server goes its own way, and the way back.
    fn origin(&self, id: &'static str, p: Pick, s: &Settings, cx: &mut Context<Self>) -> Option<AnyElement> {
        let differs = s.own(&self.server, p).is_some();
        let quiet = |text: String| div().flex_none().text_xs().text_color(hex(theme::CHROME)).child(text);
        if !self.settings.own {
            let to = format!("{} has its own", self.place());
            return differs.then(|| buttons::quiet(id).debug_selector(move || id.into()).label(to).icon(IconName::ArrowRight).on_click(cx.listener(|this, _, _, cx| this.show_own(true, cx))).into_any_element());
        }
        if !differs {
            return Some(quiet("Same as everywhere".into()).into_any_element());
        }
        let back = buttons::quiet(id).debug_selector(move || id.into()).label("Reset").tooltip("Back to what it is everywhere").on_click(self.sets(p, None));
        Some(h_flex().gap_1().child(quiet(format!("Only on {}", self.place()))).child(back).into_any_element())
    }

    /// Chips for one setting, with the one that counts picked, offered or not.
    fn chips(&self, setting: &str, p: Pick, mut from: Options, s: &Settings, cx: &App) -> Div {
        let now = self.picked(p, s, cx);
        if !from.iter().any(|(v, _)| *v == now) {
            from.push((now.clone(), now.clone()));
        }
        choices::chips(from.into_iter().map(|(v, l)| choices::chip(id_of(setting, &v), l, v == now).on_click(self.sets(p, Some(v)))).collect())
    }

    // ---- the pages ---------------------------------------------------------

    /// Everywhere, or only on this server.
    fn sides(&self, cx: &mut Context<Self>) -> Div {
        let own = self.settings.own;
        let color = crate::servers::color(&self.server, cx);
        let bar = h_flex()
            .flex_none()
            .h(px(28.))
            .p(px(2.))
            .round()
            .bg(hex(theme::TOOL))
            .child(choices::side("settings-everywhere", "Everywhere", None, !own).on_click(cx.listener(|this, _, _, cx| this.show_own(false, cx))))
            .child(choices::side("settings-here", format!("Only on {}", self.place()), Some(color), own).on_click(cx.listener(|this, _, _, cx| this.show_own(true, cx))));
        let says = if own { "What you pick here goes first on this server." } else { "For every server that hasn't got its own." };
        h_flex().gap_3().child(bar).child(div().min_w_0().text_xs().text_color(hex(theme::CHROME)).child(says))
    }

    /// Claude's or Codex's model and mode.
    fn agent_rows(&self, agent: &str, s: &Settings, cx: &mut Context<Self>) -> Vec<Div> {
        if agent == CODEX {
            let (modes, models) = self.codex_options(cx);
            if modes.len() < 2 && models.len() < 2 {
                let hint = format!("As Codex is set up. Its models and modes show here once {} has Codex.", self.place());
                return vec![choices::section("Codex's model and mode", hint, None)];
            }
            let model = choices::section("Codex's model", "", self.origin("own-codex-model", Pick::CodexModel, s, cx)).child(self.chips("set-codex-model", Pick::CodexModel, models, s, cx));
            let mode = choices::section("What Codex may do without asking", "", self.origin("own-codex-mode", Pick::CodexMode, s, cx)).child(self.chips("set-codex-mode", Pick::CodexMode, modes, s, cx));
            return vec![model, mode];
        }
        let now = self.picked(Pick::ClaudeMode, s, cx);
        let modes = MODES.iter().map(|(v, name)| {
            let (icon, does) = mode_card(v);
            choices::card(id_of("set-claude-mode", v), extra(icon), *name, does, *v == now).on_click(self.sets(Pick::ClaudeMode, Some(v.to_string())))
        });
        let modes = choices::cards(modes.collect());
        let model = choices::section("Claude's model", "", self.origin("own-claude-model", Pick::ClaudeModel, s, cx)).child(self.chips("set-claude-model", Pick::ClaudeModel, claude_models(), s, cx));
        let mode = choices::section("What Claude may do without asking", "", self.origin("own-claude-mode", Pick::ClaudeMode, s, cx)).child(modes);
        vec![model, mode]
    }

    /// What Codex offers here, its modes and its models, its own default first.
    fn codex_options(&self, cx: &App) -> (Options, Options) {
        let (modes, models) = self.agent.pane.read(cx).codex_offered();
        let with_default = |list: Options| {
            let own = (String::new(), "Codex's default".to_string());
            std::iter::once(own).chain(list.into_iter().filter(|(v, _)| !v.is_empty())).collect()
        };
        (with_default(modes), with_default(models))
    }

    fn agents_page(&self, s: &Settings, cx: &mut Context<Self>) -> Vec<Div> {
        let first = self.picked(Pick::Agent, s, cx);
        let who = AGENTS.iter().map(|(v, name)| {
            let here = !self.settings.own || self.has_agent(v, cx);
            let hint = match (here, *v == first) {
                (false, _) => format!("Not installed on {}.", self.place()),
                (true, true) => "New conversations start with it.".into(),
                (true, false) => "A click away in the Agent menu.".into(),
            };
            let card = choices::card(id_of("set-agent", v), Icon::new(IconName::Bot), *name, hint, *v == first);
            if here { card.on_click(self.sets(Pick::Agent, Some(v.to_string()))) } else { choices::missing(card) }
        });
        let who = choices::cards(who.collect());
        let mut page = vec![choices::section("Start with", "Who a new conversation talks to.", self.origin("own-agent", Pick::Agent, s, cx)).child(who)];
        page.extend(self.agent_rows(&first, s, cx));
        // the other one's, folded: it's there for when you switch
        let other = if first == CODEX { "" } else { CODEX };
        if !self.settings.own || self.has_agent(other, cx) {
            let open = self.settings.other;
            let name = agent_name(other);
            let fold = h_flex()
                .id("settings-other")
                .debug_selector(|| "settings-other".into())
                .gap_1p5()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .tab_index(0)
                .child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).small())
                .child(format!("When you switch to {name}"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings.other = !this.settings.other;
                    cx.notify();
                }));
            page.push(div().child(fold));
            if open {
                page.extend(self.agent_rows(other, s, cx));
            }
        }
        page
    }

    fn leaving_page(&self, s: &Settings, cx: &mut Context<Self>) -> Vec<Div> {
        if self.settings.own && self.server.is_empty() {
            return vec![choices::section("Nothing to choose here", "On this computer, agents and terminals end with their window. These are for servers, where they can go on without you.", None)];
        }
        let stops = self.picked(Pick::OnClose, s, cx) == settings::STOP;
        let running = choices::cards(vec![
            choices::card("set-on-close-leave".into(), extra(Lucide::Zap), "Keep going", "It finishes without you. Connect again to see how it went.", !stops).on_click(self.sets(Pick::OnClose, Some("leave".into()))),
            choices::card("set-on-close-stop".into(), extra(Lucide::Power), "Stop", "The agent stops where it is, and commands end.", stops).on_click(self.sets(Pick::OnClose, Some(settings::STOP.into()))),
        ]);
        vec![
            choices::section("Work that's still running", "When you close the last window on a project, or disconnect.", self.origin("own-on-close", Pick::OnClose, s, cx)).child(running),
            choices::section("Keep the server ready for", "Once nothing is running. Be back within that time, and your terminals are still there too.", self.origin("own-idle-exit", Pick::IdleExit, s, cx))
                .child(self.chips("set-idle-exit", Pick::IdleExit, options(&IDLE_EXITS), s, cx)),
        ]
    }

    fn look_page(&self, s: &Settings, cx: &mut Context<Self>) -> Vec<Div> {
        let mine = crate::servers::color(&self.server, cx);
        let swatches = |setting: &'static str, on: &dyn Fn(&str, u32) -> bool| -> Vec<Stateful<Div>> {
            COLORS.iter().map(|(name, c)| choices::swatch(format!("{setting}-{}", name.to_lowercase()), name, *c, on(name, *c))).collect()
        };
        let here = swatches("set-color", &|_, c| c == mine).into_iter().zip(COLORS).map(|(swatch, (name, _))| {
            let server = self.server.clone();
            swatch.on_click(move |_, _, cx| crate::servers::set(&server, name, cx))
        });
        let fresh = swatches("set-new-color", &|name, _| s.new_color.as_deref() == Some(name)).into_iter().zip(COLORS).map(|(swatch, (name, _))| {
            swatch.on_click(move |_, _, cx| settings::update(cx, |s| s.new_color = Some(name.to_string())))
        });
        let least = choices::chip("set-new-color-least".into(), "Whichever is used least", s.new_color.is_none()).on_click(|_, _, cx| settings::update(cx, |s| s.new_color = None));
        let waiting = Switch::new("set-waiting")
            .checked(s.waiting_shown)
            .accessibility_label("Show when a message is waiting")
            .on_change(|on, _, cx| {
                let on = *on;
                settings::update(cx, |s| s.waiting_shown = on);
            });
        vec![
            choices::section(format!("{}'s color", self.place()), "So you always know which server a window is on.", None).child(h_flex().gap_1p5().children(here)),
            choices::section("New servers get", "The first time you connect. Each keeps its color after that.", None).child(h_flex().flex_wrap().gap_1p5().child(least).children(fresh)),
            choices::section(
                "Show when a message is waiting",
                "What you send is only an outline until the agent has picked it up.",
                Some(div().debug_selector(|| "set-waiting".into()).child(waiting).into_any_element()),
            ),
        ]
    }

    /// This project's repository, and what Publish starts a new one with.
    fn git_page(&self, s: &Settings, cx: &mut Context<Self>) -> Vec<Div> {
        let private = !s.github.public;
        let sees = |public: bool| move |_: &ClickEvent, _: &mut Window, cx: &mut App| settings::update(cx, |s| s.github.public = public);
        let who = choices::cards(vec![
            choices::card("set-gh-private".into(), extra(Lucide::Lock), "Private", "Only you, and who you invite.", private).on_click(sees(false)),
            choices::card("set-gh-public".into(), extra(Lucide::Globe), "Public", "Anyone can see the code.", !private).on_click(sees(true)),
        ]);
        let now = s.github.branch();
        let mut names = settings::GithubDefaults::BRANCHES.map(String::from).to_vec();
        if !names.contains(&now) {
            names.push(now.clone());
        }
        let branches = names.into_iter().map(|b| {
            let to = Some(b.clone()).filter(|b| b != "main");
            choices::chip(id_of("set-gh-branch", &b), b.clone(), b == now).on_click(move |_, _, cx| settings::update(cx, |s| s.github.branch = to.clone()))
        });
        let project = self.git.update(cx, |g, cx| g.repo_page(cx));
        vec![
            choices::section("This project", self.target.root.clone(), None).child(project),
            choices::section("New repositories start", "On GitHub or GitLab. You can still change it as you publish.", None).child(who),
            choices::section("Their first branch", "", None).child(choices::chips(branches.collect())),
        ]
    }

    /// What the window in small acts out for `page`.
    fn scene(&self, page: Page, s: &Settings, cx: &App) -> Scene {
        let agent = self.picked(Pick::Agent, s, cx);
        let who = agent_name(&agent);
        match page {
            Page::Agents => {
                let codex = agent == CODEX;
                let (modes, models) = if codex { self.codex_options(cx) } else { (options(&MODES), claude_models()) };
                let (mode, model) = if codex { (Pick::CodexMode, Pick::CodexModel) } else { (Pick::ClaudeMode, Pick::ClaudeModel) };
                let mode = self.picked(mode, s, cx);
                // one left to the agent has nothing to say in the corner
                let picks = [(self.picked(model, s, cx), &models), (mode.clone(), &modes)];
                let said: Vec<String> = picks.iter().filter(|(v, _)| !v.is_empty()).map(|(v, of)| label_of(of, v)).collect();
                Scene::Asked { who, how: How::of(&mode), corner: said.join(" · ") }
            }
            Page::Leaving if self.settings.own && self.server.is_empty() => Scene::LeftHere,
            Page::Leaving => {
                let ready = self.picked(Pick::IdleExit, s, cx);
                let ready = if ["0s", "never"].contains(&ready.as_str()) { ready } else { label_of(&options(&IDLE_EXITS), &ready) };
                Scene::Left { who, stops: self.picked(Pick::OnClose, s, cx) == settings::STOP, ready }
            }
            Page::Look => Scene::Colored { who, waiting: s.waiting_shown },
            Page::Git => Scene::Repository { public: s.github.public, branch: s.github.branch() },
        }
    }

    // ---- the sheet ---------------------------------------------------------

    /// The pages' tabs, standing up from the sheet.
    fn page_tabs(&self, page: Page, cx: &mut Context<Self>) -> Div {
        let colors = motion::TabColors { pane: hex(theme::CARD), near: hex(theme::SIDEBAR), far: hex(theme::CHROME) };
        let pages = [("settings-agents", "Agents", Page::Agents), ("settings-leaving", "When you leave", Page::Leaving), ("settings-look", "Look", Page::Look), ("settings-git", "Git", Page::Git)];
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
                .on_click(cx.listener(|this, _, window, cx| this.close_settings(window, cx))),
        )
    }

    /// Along the bottom: the app's version, and the helper's on this server.
    fn versions(&self, cx: &App) -> Div {
        // this computer's runs from inside the app, and has no tag; a server's is tagged by its build
        let helper = if self.server.is_empty() {
            "helper built in".to_string()
        } else if self.info.build.is_empty() {
            format!("helper on {}: protocol {}", self.place(), self.info.version)
        } else {
            format!("helper on {}: {}, protocol {}", self.place(), &self.info.build[..self.info.build.len().min(12)], self.info.version)
        };
        h_flex().flex_none().pt_2().justify_between().text_xs().text_color(hex(theme::CHROME)).child(format!("Raylith {}", crate::VERSION)).child(div().font_family(theme::mono(cx)).child(helper))
    }

    /// The sheet over the window.
    pub(super) fn settings_sheet(&self, page: Page, cx: &mut Context<Self>) -> Div {
        let s = settings::get(cx);
        let rows = match page {
            Page::Agents => self.agents_page(&s, cx),
            Page::Leaving => self.leaving_page(&s, cx),
            Page::Look => self.look_page(&s, cx),
            Page::Git => self.git_page(&s, cx),
        };
        let sided = matches!(page, Page::Agents | Page::Leaving).then(|| self.sides(cx).pb_3());
        // out into the gap beside it, so the scrollbar is clear of the choices
        let rows = v_flex().id(("settings-rows", page as usize)).flex_1().min_h_0().pr(px(16.)).overflow_y_scrollbar().child(choices::sections(rows).pb_2());
        let small = miniature::window(self.scene(page, &s, cx), self.place(), crate::servers::color(&self.server, cx));
        let preview = v_flex().flex_none().w(px(MINIATURE_W)).min_h_0().gap_2().child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::CHROME)).child("Preview")).child(small);
        let sheet = v_flex()
            .id("settings")
            .debug_selector(|| "settings".into())
            .track_focus(&self.settings.focus)
            .tab_group()
            .flex_1()
            .min_h_0()
            .bg(hex(theme::CARD))
            .lift()
            // round at the top, where the first tab and Done reach down to fill its corners
            .px_5()
            .pt_4()
            .pb_3()
            .text_color(hex(theme::INK))
            .children(sided)
            .child(h_flex().flex_1().min_h_0().items_stretch().gap_3().child(rows.min_w_0()).child(preview))
            .child(self.versions(cx));
        // the tabs go on after the sheet, so they stand over its shadow, and the
        // card hangs from a fixed top, so they stay put whichever page is up
        let card = v_flex()
            .id("settings-card")
            .relative()
            .w(px(WIDTH))
            .h(px(HEIGHT + TABS_H))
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
            .pt(px(32.))
            .pb(px(24.))
            .bg(theme::alpha(theme::INK, 0.35))
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_settings(window, cx)))
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::{IDLE_EXITS, id_of, label_of, options};

    #[test]
    fn a_choice_goes_by_its_name() {
        let from = options(&IDLE_EXITS);
        assert_eq!(label_of(&from, "24h"), "24 hours");
        assert_eq!(label_of(&from, "90m"), "90m", "one it doesn't know is shown as it is");
        assert_eq!((id_of("set-agent", ""), id_of("set-agent", "codex")), ("set-agent-default".into(), "set-agent-codex".into()));
    }
}
