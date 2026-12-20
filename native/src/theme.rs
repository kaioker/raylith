//! Azule: layered greys with one teal accent (#008782), as in the web client's
//! styles.css. Dark grey chrome (title bar, sidebar), light page and cards.

use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::{Theme, ThemeMode};
use std::sync::Arc;
use gpui_kit::component::v_flex;
use gpui_kit::{AnimationExt as _, App, Div, ElementId, Hsla, ParentElement as _, Pixels, Rgba, SharedString, SpringAnimation, SpringConfig, Stateful, Styled, div, px, relative};

pub fn hex(v: u32) -> Hsla {
    Rgba { r: ((v >> 16) & 0xff) as f32 / 255., g: ((v >> 8) & 0xff) as f32 / 255., b: (v & 0xff) as f32 / 255., a: 1. }.into()
}

pub fn alpha(v: u32, a: f32) -> Hsla {
    let mut c = hex(v);
    c.a = a;
    c
}

pub const TEAL: u32 = 0x008782;
pub const TEAL_STRONG: u32 = 0x00706c;
pub const INK: u32 = 0x272727; // also the top bar
pub const CHROME: u32 = 0x414141;
pub const SIDEBAR: u32 = 0x696969;
pub const PAGE: u32 = 0xa1acb0;
pub const CARD: u32 = 0xe4e8eb;

/// The app's corners, in three sizes, so every pane curves the same way.
pub trait Corners: Styled + Sized {
    /// badges, chips and other small marks
    fn round_sm(self) -> Self {
        self.rounded(px(4.))
    }
    /// rows, tabs and controls, like the buttons and inputs (`Theme::radius`)
    fn round(self) -> Self {
        self.rounded(RADIUS)
    }
    /// cards, menus and panels: anything that holds the two above
    fn round_lg(self) -> Self {
        self.rounded(RADIUS_LG)
    }
}

impl<T: Styled> Corners for T {}

pub const RADIUS: Pixels = px(6.);
const RADIUS_LG: Pixels = px(10.);

/// A card outlined in `edge`, the colour that says what state it's in.
pub fn card(edge: Hsla) -> Div {
    v_flex().bg(hex(CARD)).border_1().border_color(edge).round_lg()
}

/// A floating menu: its rows sit inside the curve.
pub fn menu(d: Stateful<Div>) -> Stateful<Div> {
    d.p_1().bg(hex(CARD)).border_1().border_color(alpha(TEAL, 0.6)).round_lg().shadow_lg()
}

/// A meter: `frac` (0 to 1) of a `track` filled in `color`, sliding when that
/// changes. Size it yourself.
pub fn meter(id: impl Into<ElementId>, track: Hsla, frac: f32, color: Hsla) -> Div {
    let spring = SpringAnimation::new(SpringConfig::new(170., 26., 1.)).to(frac.clamp(0., 1.));
    let bar = div().h_full().rounded_full().bg(color).with_spring(id, spring, |d, at| d.w(relative(at.clamp(0., 1.))));
    div().rounded_full().bg(track).child(bar)
}

/// The editor's own colors: Monaco's light theme ("vs"), which sits well on Azule's cards.
pub mod editor {
    pub const BG: u32 = 0xffffff; // line numbers and the rest are in monaco_light's JSON
}

/// Monaco's light theme ("vs") for the code: its editor and token colors, in the
/// Zed theme format gpui-component reads.
fn monaco_light() -> Option<HighlightTheme> {
    let c = |hex: &str| serde_json::json!({ "color": hex });
    let theme = serde_json::json!({
        "name": "Monaco Light",
        "appearance": "light",
        "style": {
            "editor.background": "#ffffff",
            "editor.foreground": "#000000",
            "editor.active_line.background": "#0000000a",
            "editor.line_number": "#237893",
            "editor.active_line_number": "#0b216f",
            "editor.invisible": "#33333333",
            "editor.gutter.background": "#ffffff",
            "syntax": {
                "attribute": c("#e50000"),
                "boolean": c("#0000ff"),
                "comment": c("#008000"),
                "comment.doc": c("#008000"),
                "constant": c("#0070c1"),
                "constructor": c("#267f99"),
                "embedded": c("#000000"),
                "enum": c("#267f99"),
                "function": c("#795e26"),
                "keyword": c("#0000ff"),
                "label": c("#000000"),
                "link_text": c("#0000ff"),
                "link_uri": c("#0451a5"),
                "number": c("#098658"),
                "operator": c("#000000"),
                "preproc": c("#0000ff"),
                "property": c("#001080"),
                "punctuation": c("#000000"),
                "punctuation.bracket": c("#000000"),
                "punctuation.delimiter": c("#000000"),
                "punctuation.list_marker": c("#0451a5"),
                "punctuation.special": c("#0000ff"),
                "string": c("#a31515"),
                "string.escape": c("#ee0000"),
                "string.regex": c("#811f3f"),
                "string.special": c("#a31515"),
                "string.special.symbol": c("#0070c1"),
                "tag": c("#800000"),
                "tag.doctype": c("#800000"),
                "text.literal": c("#a31515"),
                "title": { "color": "#000080", "font_weight": 700 },
                "type": c("#267f99"),
                "variable": c("#001080"),
                "variable.special": c("#0000ff"),
                "variant": c("#0070c1")
            }
        }
    });
    match serde_json::from_value(theme) {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("Monaco theme: {e}");
            None
        }
    }
}

/// The flat dark top bar, as the web client had it: #272727, 48px, no gradient
/// and no bottom rule.
pub fn top_bar() -> gpui_kit::component::TitleBar {
    gpui_kit::component::TitleBar::new().bg(hex(INK)).border_b_0().h(px(TOP_BAR_H))
}

/// Code, diffs and the terminal, in pixels.
pub const CODE_SIZE: f32 = 12.;

/// DM Mono where it's installed, else what the system has.
fn code_font(installed: &[String]) -> &'static str {
    const FIRST: &str = "DM Mono";
    if installed.iter().any(|f| f == FIRST) {
        FIRST
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(windows) {
        "Consolas"
    } else {
        "DejaVu Sans Mono"
    }
}

/// How far down the window buttons go to sit in the middle of the top bar (they're 14 px tall).
pub const WINDOW_BUTTONS_TOP: f32 = (TOP_BAR_H - 14.) / 2.;
const TOP_BAR_H: f32 = 48.;

pub fn apply(cx: &mut App) {
    Theme::change(ThemeMode::Light, None, cx);
    let code = monaco_light();
    let mono = code_font(&cx.text_system().all_font_names());
    // Theme::update rebuilds the tokens components paint with, and the base theme
    Theme::update(cx, move |t| {
    if let Some(code) = code {
        t.highlight_theme = Arc::new(code);
    }
    t.radius = RADIUS;
    t.radius_lg = RADIUS_LG;
    t.font_size = px(14.);
    t.mono_font_family = mono.into();
    t.mono_font_size = px(CODE_SIZE);
    let c = &mut t.colors;
    c.background = hex(0xffffff); // inputs and fields; the page sets its own grey
    c.foreground = hex(INK);
    c.border = hex(PAGE);
    c.input = hex(0x8a9498); // the outline of fields: 3:1 on white, softer than the sidebar grey
    c.ring = alpha(TEAL, 0.45);
    c.caret = hex(INK);
    c.selection = alpha(TEAL, 0.25);
    c.accent = alpha(TEAL, 0.20);
    c.accent_foreground = hex(INK);
    c.primary = hex(TEAL);
    c.primary_hover = hex(TEAL_STRONG);
    c.primary_active = hex(TEAL_STRONG);
    c.primary_foreground = hex(0xffffff);
    c.button_primary = hex(TEAL);
    c.button_primary_hover = hex(TEAL_STRONG);
    c.button_primary_active = hex(TEAL_STRONG);
    c.button_primary_foreground = hex(0xffffff);
    c.secondary = hex(CARD);
    c.secondary_hover = alpha(TEAL, 0.20);
    c.secondary_active = alpha(TEAL, 0.30);
    c.secondary_foreground = hex(INK);
    c.muted = hex(CARD);
    c.muted_foreground = hex(CHROME);
    c.popover = hex(CARD);
    c.popover_foreground = hex(INK);
    c.list = hex(CARD);
    c.list_hover = alpha(TEAL, 0.20);
    c.list_active = alpha(TEAL, 0.10);
    c.list_active_border = hex(TEAL);
    c.sidebar = hex(SIDEBAR);
    c.sidebar_foreground = hex(CARD);
    c.sidebar_border = hex(CHROME);
    c.sidebar_accent = alpha(TEAL, 0.35);
    c.sidebar_accent_foreground = hex(CARD);
    c.title_bar = hex(INK);
    c.title_bar_border = hex(INK);
    c.tab_bar = hex(PAGE);
    c.tab = hex(PAGE);
    c.tab_foreground = hex(INK);
    c.tab_active = hex(editor::BG);
    c.tab_active_foreground = hex(INK);
    c.status_bar = hex(INK);
    c.status_bar_border = hex(INK);
    c.scrollbar = alpha(0, 0.0);
    c.scrollbar_thumb = alpha(0x696969, 0.45);
    c.scrollbar_thumb_hover = alpha(0x414141, 0.7);
    c.link = hex(TEAL_STRONG);
    c.danger = hex(0xc22a1f);
    c.warning = hex(0xb06d00);
    });
}

/// The monospace font the theme uses (code, paths, commit ids).
pub fn mono(cx: &App) -> SharedString {
    use gpui_kit::component::ActiveTheme as _;
    cx.theme().mono_font_family.clone()
}
