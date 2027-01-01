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

// Every colour the app paints with has its name here (docs/design.md lists them
// with what they're for), apart from the icons' and the servers' own.

/// Raylith's accent, and this computer's: fills, outlines and marks. In a server's window
/// its colour takes teal's place: paint with `accent()` there.
pub const TEAL: u32 = 0x008782;
/// the accent as text on a light ground
pub const TEAL_STRONG: u32 = 0x00706c;
/// text, and the top bar
pub const INK: u32 = 0x272727;
pub const TERMINAL: u32 = INK;
/// a shade off the terminal above it
pub const FOOTER: u32 = 0x333333;
/// behind the explorer's tabs; quiet text on a light ground
pub const CHROME: u32 = 0x414141;
pub const SIDEBAR: u32 = 0x696969;
pub const PAGE: u32 = 0xa1acb0;
/// cards and strips; text on a dark ground
pub const CARD: u32 = 0xe4e8eb;
/// a tool at work, other than a command: under Claude's messages, over its thinking
pub const TOOL: u32 = 0xd0d6d9;
/// fields, code, and text on a filled colour
pub const WHITE: u32 = 0xffffff;
/// only ever see-through: shades and tints
pub const BLACK: u32 = 0x000000;

// the tabs behind the front one, the nearest and the furthest
pub const TAB_NEAR: u32 = 0xc3cbcf;
pub const TAB_FAR: u32 = 0x98a4a9;
pub const SIDE_TAB: u32 = 0x525252;

/// waiting for you: dots, outlines
pub const WARNING: u32 = 0xb06d00;
/// the same as text
pub const WARNING_STRONG: u32 = 0x8a5500;
/// and as a ground for it
pub const WARNING_SOFT: u32 = 0xfbe7b8;
/// on a dark ground
pub const WARNING_LIGHT: u32 = 0xf2c94c;
/// lines and files that came, whatever the accent: next to DANGER for those that went
pub const ADDED: u32 = 0x256018;
pub const DANGER: u32 = 0xc22a1f;
/// as text on a tool's card
pub const DANGER_DEEP: u32 = 0xa3190f;
pub const DANGER_SOFT: u32 = 0xfde3e0;
pub const DANGER_LIGHT: u32 = 0xff8a7a;
/// a meter that's nearly full
pub const DANGER_FILL: u32 = 0xe0533f;

/// The outline of fields: 3:1 on white, softer than the sidebar grey.
const FIELD: u32 = 0x8a9498;
/// What an empty field says: fainter than any other text, so it never looks typed.
pub const HINT: u32 = 0x8a9498;

/// The terminal's 16 ANSI colours, the ones a shell's prompt and ls use.
pub const ANSI: [u32; 16] = [
    INK, 0xe0533f, 0x2f9e44, 0xd9a400, 0x3d8fd6, 0xb36bd6, 0x00a6a0, 0xc8cdd0, //
    SIDEBAR, 0xff7a66, 0x5cc46a, 0xf2c94c, 0x6fb0ec, 0xd29bf0, 0x2fd0c8, WHITE,
];
/// A shell command's parts (shell.rs), in the terminal's own colours.
pub mod shell {
    use super::{ANSI, PAGE};
    pub const COMMAND: u32 = ANSI[10];
    pub const FLAG: u32 = ANSI[12];
    pub const STRING: u32 = ANSI[11];
    pub const VARIABLE: u32 = ANSI[13];
    pub const OPERATOR: u32 = ANSI[14];
    pub const COMMENT: u32 = PAGE;
    /// the $ before it
    pub const PROMPT: u32 = ANSI[14];
}
/// The branches in the history's graph, after the first, which has the accent.
pub const LANES: [u32; 7] = [0xd97706, 0x7c5cff, 0xe0533f, 0x2f9e44, 0x1c7ed6, 0xc2255c, 0x9c6644];

/// The app's corners, in three sizes, so every pane curves the same way.
pub trait Corners: Styled + Sized {
    /// badges, chips and other small marks
    fn round_sm(self) -> Self {
        self.rounded(RADIUS_SM)
    }
    /// rows, tabs and controls, like the buttons and inputs (`Theme::radius`)
    fn round(self) -> Self {
        self.rounded(RADIUS)
    }
    /// cards, menus and panels: anything that holds the two above
    fn round_lg(self) -> Self {
        self.rounded(RADIUS_LG)
    }
    /// above everything else: menus, dialogs, what's being dragged
    fn lift(self) -> Self {
        // Tailwind's shadow-lg at half its strength: shadows stay quiet here
        let s = |y: f32, blur: f32, spread: f32| gpui_kit::BoxShadow::new(px(0.), px(y), alpha(BLACK, 0.05)).blur_radius(px(blur)).spread_radius(px(spread));
        self.round_lg().shadow(vec![s(10., 15., -3.), s(4., 6., -4.)])
    }
}

impl<T: Styled> Corners for T {}

pub const RADIUS_SM: Pixels = px(4.);
pub const RADIUS: Pixels = px(6.);
pub const RADIUS_LG: Pixels = px(10.);
/// The tabs' shoulders.
pub const TAB_RADIUS: f32 = 8.;

/// The corner of something that fills a card with an outline of `border`.
pub fn inner_radius(border: f32) -> Pixels {
    RADIUS_LG - px(border)
}

/// Text too small for a row: badges in the history.
pub const BADGE_SIZE: f32 = 10.5;

/// A card outlined in `edge`, the colour that says what state it's in.
pub fn card(edge: Hsla) -> Div {
    v_flex().bg(hex(CARD)).border_1().border_color(edge).round_lg()
}

/// A card for what Claude does on the way (thinking, tools): square, so the
/// messages, yours and Claude's, are what stands out.
pub fn plain_card(edge: Hsla) -> Div {
    v_flex().bg(hex(CARD)).border_1().border_color(edge)
}

/// Text to read that can be selected and copied: warnings, errors, what a command said.
pub fn copyable(id: impl Into<ElementId>, text: impl Into<SharedString>) -> gpui_kit::base::SelectableText {
    gpui_kit::base::SelectableText::new(id, text)
}

/// [`copyable`], told apart by what it says: for a card with each text in it once.
pub fn copyable_text(text: impl Into<SharedString>) -> gpui_kit::base::SelectableText {
    let text = text.into();
    copyable(ElementId::Name(text.clone()), text)
}

/// The terminal's look, for a command and what it said.
pub fn like_terminal(d: Div, mono: SharedString) -> Div {
    d.bg(hex(TERMINAL)).text_color(hex(CARD)).font_family(mono).text_size(px(CODE_SIZE))
}

/// Text in a [`like_terminal`] box, selected in the terminal's colour.
pub fn terminal_text(id: impl Into<ElementId>, text: impl Into<SharedString>) -> gpui_kit::base::SelectableText {
    copyable(id, text).selection_color(alpha(accent(), 0.45))
}

/// How much of the accent a white button takes under the pointer, and pressed.
pub const HOVERED: f32 = 0.12;
pub const PRESSED: f32 = 0.22;

/// White with `part` (0 to 1) of `v` in it: solid, so it's the same on any ground.
pub fn tint(v: u32, part: f32) -> u32 {
    let mix = |shift: u32| {
        let c = ((v >> shift) & 0xff) as f32;
        ((255. + (c - 255.) * part).round() as u32) << shift
    };
    mix(16) | mix(8) | mix(0)
}

/// A floating menu: its rows sit inside the curve.
pub fn menu(d: Stateful<Div>) -> Stateful<Div> {
    d.p_1().bg(hex(CARD)).border_1().border_color(alpha(accent(), 0.6)).lift()
}

/// A meter: `frac` (0 to 1) of a `track` filled in `color`, sliding when that
/// changes. Size it yourself.
pub fn meter(id: impl Into<ElementId>, track: Hsla, frac: f32, color: Hsla) -> Div {
    let spring = SpringAnimation::new(SpringConfig::new(170., 26., 1.)).to(frac.clamp(0., 1.));
    let bar = div().h_full().rounded_full().bg(color).with_spring(id, spring, |d, at| d.w(relative(at.clamp(0., 1.))));
    div().rounded_full().bg(track).child(bar)
}

/// The editor's own colors: Monaco's light theme ("vs"), which sits well on Azule's cards.
mod field;
mod teal;
pub use field::field;
pub use teal::teal;

pub mod editor {
    pub const BG: u32 = super::WHITE; // line numbers and the rest are in monaco_light's JSON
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

/// The terminal's colours for code in what Claude says, in any language.
pub fn terminal_code() -> Arc<HighlightTheme> {
    static THEME: std::sync::LazyLock<Arc<HighlightTheme>> = std::sync::LazyLock::new(|| {
        let mut syntax = serde_json::Map::new();
        let parts: [(u32, &[&str]); 7] = [
            (CARD, &["variable", "embedded", "label", "punctuation", "punctuation.bracket", "punctuation.delimiter"]),
            (shell::COMMENT, &["comment", "comment.doc"]),
            (shell::COMMAND, &["function", "constructor", "tag", "title"]),
            (shell::FLAG, &["constant", "boolean", "number", "attribute", "variant", "type", "enum"]),
            (shell::STRING, &["string", "string.escape", "string.regex", "string.special", "string.special.symbol", "text.literal", "link_uri"]),
            (shell::VARIABLE, &["property", "variable.special"]),
            (shell::OPERATOR, &["keyword", "operator", "preproc", "tag.doctype", "link_text", "punctuation.special", "punctuation.list_marker"]),
        ];
        for (color, names) in parts {
            for name in names {
                syntax.insert(name.to_string(), serde_json::json!({ "color": format!("#{color:06x}") }));
            }
        }
        let theme = serde_json::json!({ "name": "Terminal", "appearance": "dark", "style": { "syntax": syntax } });
        serde_json::from_value(theme).map_or_else(|_| HighlightTheme::default_dark(), Arc::new)
    });
    THEME.clone()
}

/// From the last button to the window's edge: as far as it is from the bar's top and bottom.
pub const TOP_BAR_END: Pixels = px((TOP_BAR_H - 24.) / 2.);

/// The flat dark top bar: only as tall as its buttons need, with no gradient
/// and no bottom rule. Its last child is `WindowButtons`.
pub fn top_bar() -> gpui_kit::component::TitleBar {
    let bar = gpui_kit::component::TitleBar::new().window_controls(false).bg(hex(INK)).border_b_0().h(px(TOP_BAR_H));
    // the window buttons moved in from gpui-kit's 9 px, so what follows them moves too
    if cfg!(target_os = "macos") { bar.pl(px(TOP_BAR_START)) } else { bar }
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
/// And as far in from the left, so they sit evenly in the window's corner.
pub const WINDOW_BUTTONS_LEFT: f32 = WINDOW_BUTTONS_TOP;
const TOP_BAR_H: f32 = 34.;
/// Where the top bar's content starts on macOS: gpui-kit leaves 80 px for buttons 9 px in.
const TOP_BAR_START: f32 = 80. + WINDOW_BUTTONS_LEFT - 9.;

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
    t.scrollbar_mode = gpui_kit::component::scroll::ScrollbarMode::Always; // whatever the system does with its own
    let c = &mut t.colors;
    accents(c, TEAL);
    c.background = hex(WHITE); // inputs and fields; the page sets its own grey
    c.foreground = hex(INK);
    c.border = hex(PAGE);
    c.input = hex(FIELD);
    c.caret = hex(INK);
    c.accent_foreground = hex(INK);
    c.primary_foreground = hex(WHITE);
    c.button_primary_foreground = hex(WHITE);
    c.secondary = hex(CARD);
    c.secondary_foreground = hex(INK);
    c.muted = hex(CARD);
    c.muted_foreground = hex(CHROME);
    c.popover = hex(CARD);
    c.popover_foreground = hex(INK);
    c.list = hex(CARD);
    c.sidebar = hex(SIDEBAR);
    c.sidebar_foreground = hex(CARD);
    c.sidebar_border = hex(CHROME);
    c.sidebar_accent_foreground = hex(CARD);
    c.title_bar = hex(INK);
    c.title_bar_border = hex(INK);
    c.tab_bar = hex(PAGE);
    c.tab = hex(PAGE);
    c.tab_foreground = hex(INK);
    c.tab_active = hex(editor::BG);
    c.tab_active_foreground = hex(INK);
    c.status_bar = hex(FOOTER);
    c.status_bar_border = hex(FOOTER);
    c.scrollbar = alpha(BLACK, 0.); // no track, just the handle
    c.scrollbar_thumb = alpha(SIDEBAR, 0.45);
    c.scrollbar_thumb_hover = alpha(CHROME, 0.7);
    c.danger = hex(DANGER);
    c.warning = hex(WARNING);
    });
    // the same in every server's colour, ready for the windows on it
    let mut looks = Vec::new();
    for (_, v) in crate::servers::COLORS {
        Theme::update(cx, |t| accents(&mut t.colors, v));
        looks.push((v, Theme::global(cx).clone()));
    }
    Theme::update(cx, |t| accents(&mut t.colors, TEAL));
    cx.set_global(Looks(looks));
    ACCENT.set(TEAL);
}

/// What the toolkit paints in the accent.
fn accents(c: &mut gpui_kit::component::ThemeColor, v: u32) {
    c.ring = alpha(v, 0.45);
    c.selection = alpha(v, 0.25);
    c.accent = alpha(v, 0.20);
    c.primary = hex(v);
    c.primary_hover = hex(strong(v));
    c.primary_active = hex(strong(v));
    c.button_primary = hex(v);
    c.button_primary_hover = hex(strong(v));
    c.button_primary_active = hex(strong(v));
    c.secondary_hover = alpha(v, 0.20);
    c.secondary_active = alpha(v, 0.30);
    c.list_hover = alpha(v, 0.20);
    c.list_active = alpha(v, 0.10);
    c.list_active_border = hex(v);
    c.sidebar_accent = alpha(v, 0.35);
    c.link = hex(strong(v));
}

/// The toolkit's theme for each accent.
struct Looks(Vec<(u32, Theme)>);
impl gpui_kit::Global for Looks {}

thread_local! {
    static ACCENT: std::cell::Cell<u32> = const { std::cell::Cell::new(TEAL) };
}

/// The accent where we're painting: a server's own colour in its windows, teal for what's
/// Raylith's (the hosts screen and settings). Fills, outlines and marks.
pub fn accent() -> u32 {
    ACCENT.get()
}

/// The accent as text on a light ground.
pub fn accent_strong() -> u32 {
    strong(accent())
}

/// And on a tool's card.
pub fn accent_deep() -> u32 {
    deep(accent())
}

pub fn strong(v: u32) -> u32 {
    darker(v, 0.83)
}

pub fn deep(v: u32) -> u32 {
    darker(v, 0.684)
}

fn darker(v: u32, by: f32) -> u32 {
    [16, 8, 0].into_iter().map(|at| (((v >> at & 0xff) as f32 * by).round() as u32) << at).sum()
}

/// What's painted from here on has `v` for its accent. Every window's outermost view
/// says so first, as windows on other servers are painted in between.
pub fn use_accent(v: u32, cx: &mut App) {
    if ACCENT.replace(v) == v {
        return;
    }
    let Some(look) = cx.try_global::<Looks>().and_then(|l| l.0.iter().find(|(c, _)| *c == v)) else { return };
    let (colors, tokens) = (look.1.colors, look.1.tokens);
    // not Theme::update: that repaints every window, and they'd take turns forever
    let t = Theme::global_mut(cx);
    (t.colors, t.tokens) = (colors, tokens);
    Theme::sync_base(cx);
}

/// Does `f` with another accent.
pub fn with_accent<R>(v: u32, cx: &mut App, f: impl FnOnce(&mut App) -> R) -> R {
    let was = accent();
    use_accent(v, cx);
    let r = f(cx);
    use_accent(was, cx);
    r
}

/// The accent as a mark on the explorer's grey.
pub fn accent_light() -> u32 {
    let v = accent();
    [16, 8, 0].into_iter().map(|at| (((v >> at & 0xff) as f32 * 0.34 + 255. * 0.66).round() as u32) << at).sum()
}

/// The monospace font the theme uses (code, paths, commit ids).
pub fn mono(cx: &App) -> SharedString {
    use gpui_kit::component::ActiveTheme as _;
    cx.theme().mono_font_family.clone()
}
