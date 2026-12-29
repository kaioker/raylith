//! Holds the code to docs/design.md: names instead of numbers, text you can
//! read, and areas you can tell apart. How the window's seams fit together is
//! tested in workspace/ui_tests.rs.

use crate::theme::*;
use std::path::{Path, PathBuf};

const GUIDE: &str = include_str!("../../docs/design.md");
const THEME: &str = include_str!("theme.rs");

/// Comes before the reason on a line that has to do without a rule.
const EXCEPTION: &str = "// design: ";

/// Files with their own colours, and why.
const PALETTES: [(&str, &str); 3] = [("theme.rs", "where colours get their names"), ("icons.rs", "file types' colours"), ("servers.rs", "the colours a server can have")];

/// What not to write, the files that may, and what to write instead.
const RULES: [(&str, &[&str], &str); 11] = [
    (".shadow_", &["theme.rs"], "floating things use Corners::lift()"),
    (".rounded(px(", &["theme.rs"], "use round_sm(), round(), round_lg() or theme::inner_radius()"),
    ("_radii(px(", &["theme.rs"], "use theme::RADIUS and its sizes"),
    (".border_b_1(", &["seam.rs"], "areas have no lines between them (seam::shade); parts of a card have seam::hairline"),
    (".border_t_1(", &["seam.rs"], "areas have no lines between them (seam::shade); parts of a card have seam::hairline"),
    (".border_l_1(", &["seam.rs"], "areas have no lines between them (seam::shade)"),
    (".border_r_1(", &["seam.rs"], "areas have no lines between them (seam::shade)"),
    ("linear_gradient(", &["seam.rs"], "shades come from seam.rs"),
    (".with_animation(", &["motion.rs"], "movement comes from motion.rs"),
    ("Button::new(", &["buttons.rs"], "use buttons::main, or buttons::other for all but what you most likely want (dropdown and copy are there too)"),
    ("hsla(", &["theme.rs"], "use a colour from theme.rs, with theme::alpha to see through it"),
];

/// Every source file but this one, by its name.
fn sources() -> Vec<(String, String)> {
    let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    let mut files: Vec<PathBuf> = Vec::new();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("the source folder") {
            let path = entry.expect("an entry in it").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                files.push(path);
            }
        }
    }
    let name = |p: &PathBuf| p.file_name().expect("a file has a name").to_string_lossy().into_owned();
    files.iter().filter(|p| name(p) != "design_tests.rs").map(|p| (name(p), std::fs::read_to_string(p).expect("a source file"))).collect()
}

/// A colour written as a number: 0xrrggbb.
fn has_colour(line: &str) -> bool {
    line.match_indices("0x").any(|(i, _)| line[i + 2..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().len() == 6)
}

/// A size of text picked by hand.
fn has_text_size(line: &str) -> bool {
    line.split("text_size(px(").skip(1).any(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// An input outside theme::field(…).
fn has_bare_input(line: &str) -> bool {
    ["Input::new(", "Textarea::new("].iter().any(|input| line.match_indices(input).any(|(i, _)| !line[..i].ends_with("field(")))
}

/// What in a file goes around the rules, as "file:line: what to do".
fn broken(file: &str, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let code = line.trim_start();
        if code.starts_with("//") || line.split_once(EXCEPTION).is_some_and(|(_, why)| !why.trim().is_empty()) {
            continue;
        }
        let mut say = |what: &str| found.push(format!("{file}:{}: {what}\n    {code}", n + 1));
        if has_colour(line) && !PALETTES.iter().any(|(f, _)| *f == file) {
            say("give the colour a name in theme.rs");
        }
        if has_text_size(line) {
            say("use text_xs() to text_xl(), or a size from theme.rs");
        }
        if has_bare_input(line) {
            say("put it in theme::field(…), so that what it says while empty is faint");
        }
        for (pattern, allowed, instead) in RULES {
            if line.contains(pattern) && !allowed.contains(&file) {
                say(instead);
            }
        }
    }
    found
}

#[test]
fn the_code_follows_the_design_rules() {
    let sources = sources();
    assert!(sources.len() > 20, "only {} source files: is this looking in the right place?", sources.len());
    let found: Vec<String> = sources.iter().flat_map(|(file, text)| broken(file, text)).collect();
    assert!(found.is_empty(), "docs/design.md has the rules ({EXCEPTION}and a reason makes an exception):\n\n{}\n", found.join("\n"));
}

#[test]
fn the_rules_catch_what_they_are_for() {
    for bad in [".bg(hex(0xff00ff))", ".rounded(px(5.))", "d.shadow_lg()", "d.border_b_1()", ".text_size(px(13.))", "hsla(0., 0., 0., 1.)", "Button::new(id).ghost()", ".child(Input::new(&self.name))"] {
        assert_eq!(broken("files.rs", bad).len(), 1, "{bad}");
        assert!(broken("files.rs", &format!("{bad} // design: a good reason")).is_empty(), "{bad}, with a reason");
        assert_eq!(broken("files.rs", &format!("{bad} // design: ")).len(), 1, "{bad}, without one");
    }
    for good in [".bg(hex(theme::CARD))", ".round()", ".text_size(px(theme::CODE_SIZE))", "let mask = 0xff;", ".child(theme::field(Textarea::new(&self.message)))", "InputState::new(window, cx)", "// was 0xff00ff"] {
        assert!(broken("files.rs", good).is_empty(), "{good}");
    }
}

/// How light a colour is, as WCAG has it.
fn luminance(c: u32) -> f32 {
    let part = |shift: u32| {
        let v = ((c >> shift) & 0xff) as f32 / 255.;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
}

fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Text, and the least it has to stand out.
const TEXT: f32 = 4.5;
/// Quiet text, and white on the accent: where Azule's greys and teal sit.
const QUIET: f32 = 4.3;
/// What an empty field says: to be read when looked for, and never taken for typed.
const FAINT: f32 = 3.;

/// Every text colour with every ground it's on.
#[rustfmt::skip]
const PAIRS: [(&str, u32, u32, f32); 49] = [
    ("code", INK, WHITE, TEXT),
    ("a card", INK, CARD, TEXT),
    ("the page", INK, PAGE, TEXT),
    ("a tab behind", INK, TAB_NEAR, TEXT),
    ("a tab at the back", INK, TAB_FAR, TEXT),
    ("the top bar", CARD, INK, TEXT),
    ("the terminal", CARD, TERMINAL, TEXT),
    ("the footer", CARD, FOOTER, TEXT),
    ("a card in Changes", CARD, CHROME, TEXT),
    ("the explorer", CARD, SIDEBAR, QUIET),
    ("the explorer's other tab", CARD, SIDE_TAB, TEXT),
    ("quiet, in the top bar", PAGE, INK, TEXT),
    ("quiet, on a card in Changes", PAGE, CHROME, QUIET),
    ("quiet, on a card", CHROME, CARD, TEXT),
    ("quiet, on the page", CHROME, PAGE, QUIET),
    ("quiet, on a warning", CHROME, WARNING_SOFT, TEXT),
    ("quieter, on a card", SIDEBAR, CARD, QUIET),
    ("quieter, in a field", SIDEBAR, WHITE, TEXT),
    ("a hint in a field", HINT, WHITE, FAINT),
    ("a button", WHITE, TEAL, QUIET),
    ("a button under the pointer", WHITE, TEAL_STRONG, TEXT),
    ("a count", WHITE, SIDEBAR, TEXT),
    ("the accent on a card", TEAL_STRONG, CARD, TEXT),
    ("the accent on a warning", TEAL_STRONG, WARNING_SOFT, TEXT),
    ("a warning on a card", WARNING_STRONG, CARD, TEXT),
    ("a warning on its ground", WARNING_STRONG, WARNING_SOFT, TEXT),
    ("a review's tab", WARNING_STRONG, WHITE, TEXT),
    ("how many are waiting", WHITE, WARNING_STRONG, TEXT),
    ("a warning in the footer", WARNING_LIGHT, FOOTER, TEXT),
    ("an error on a card", DANGER, CARD, TEXT),
    ("an error in a field", DANGER, WHITE, TEXT),
    ("an error on its ground", DANGER, DANGER_SOFT, TEXT),
    ("lines removed, in a review", DANGER, WARNING_SOFT, TEXT),
    ("an error in the footer", DANGER_LIGHT, FOOTER, TEXT),
    ("a message in the footer", DANGER_SOFT, FOOTER, TEXT),
    ("quiet, in the footer", PAGE, FOOTER, TEXT),
    ("quiet, on a tool's card", CHROME, TOOL, TEXT),
    ("lines added, on a card", ADDED, CARD, TEXT),
    ("lines added, on a tool's card", ADDED, TOOL, TEXT),
    ("lines added, in a review", ADDED, WARNING_SOFT, TEXT),
    ("a file added", WHITE, ADDED, TEXT),
    ("a tool's name, failed", DANGER_DEEP, TOOL, TEXT),
    ("a command's program", shell::COMMAND, TERMINAL, TEXT),
    ("a command's flags", shell::FLAG, TERMINAL, TEXT),
    ("a command's strings", shell::STRING, TERMINAL, TEXT),
    ("a command's comments", shell::COMMENT, TERMINAL, TEXT),
    ("a command's variables", shell::VARIABLE, TERMINAL, TEXT),
    ("a command's pipes, and its $", shell::OPERATOR, TERMINAL, TEXT),
    ("a command that failed", DANGER_LIGHT, TERMINAL, TEXT),
];

#[test]
fn text_can_be_read() {
    let faint: Vec<String> = PAIRS.iter().map(|(what, text, ground, least)| (what, contrast(*text, *ground), least)).filter(|(_, c, least)| c < least).map(|(what, c, least)| format!("{what}: {c:.2}, needs {least}")).collect();
    assert!(faint.is_empty(), "too faint: {faint:#?}");
    for (name, color) in crate::servers::COLORS {
        // it's the accent in that server's windows
        for (what, text, ground, least) in [
            ("white on it", WHITE, color, QUIET),
            ("white on it, under the pointer", WHITE, strong(color), TEXT),
            ("text in it on a card", strong(color), CARD, TEXT),
            ("text in it on a warning", strong(color), WARNING_SOFT, TEXT),
            ("a tool's name", deep(color), TOOL, TEXT),
            ("a white button", strong(color), WHITE, TEXT),
            ("a white button under the pointer", strong(color), tint(color, HOVERED), TEXT),
            ("a white button, pressed", strong(color), tint(color, PRESSED), QUIET),
        ] {
            let c = contrast(text, ground);
            assert!(c >= least, "the server colour {name}, {what}: {c:.2}, needs {least}");
        }
    }
}

#[test]
fn a_hint_never_looks_typed() {
    let (typed, hint) = (contrast(INK, WHITE), contrast(HINT, WHITE));
    assert!(hint * 4. < typed, "{hint:.1} beside {typed:.1}");
}

/// Areas that touch, and the least their greys differ.
const NEIGHBOURS: [(&str, u32, u32); 8] = [
    ("explorer and code", SIDEBAR, WHITE),
    ("explorer and Claude", SIDEBAR, PAGE),
    ("explorer and terminal", SIDEBAR, TERMINAL),
    ("explorer and footer", SIDEBAR, FOOTER),
    ("code and terminal", WHITE, TERMINAL),
    ("Claude and terminal", PAGE, TERMINAL),
    ("a strip and what it's over", CARD, PAGE),
    ("terminal and footer", TERMINAL, FOOTER),
];

#[test]
fn areas_that_touch_can_be_told_apart() {
    for (what, a, b) in NEIGHBOURS {
        let c = contrast(a, b);
        assert!(c >= 1.15, "{what} look the same ({c:.2}); a line between them isn't the answer, another shade is");
    }
}

/// The colours with names, as theme.rs writes them.
fn named() -> Vec<(&'static str, &'static str)> {
    THEME.lines().filter_map(|l| l.strip_prefix("pub const ")?.split_once(": u32 = 0x")).map(|(name, rest)| (name, rest.trim_end_matches(';'))).collect()
}

#[test]
fn the_guide_lists_every_colour() {
    let named = named();
    assert!(named.len() >= 20, "found only {} colours in theme.rs", named.len());
    for (name, hex) in &named {
        let row = format!("| `{name}` | `#{hex}` |");
        assert!(GUIDE.contains(&row), "docs/design.md needs a row starting {row}");
    }
    let rows = GUIDE.lines().filter(|l| l.starts_with("| `") && l.contains("` | `#")).count();
    assert_eq!(rows, named.len(), "docs/design.md lists a colour theme.rs doesn't have");
}

#[test]
fn corners_grow_with_what_they_are_on() {
    assert!(RADIUS_SM < RADIUS && RADIUS < RADIUS_LG);
    assert!(inner_radius(1.) < RADIUS_LG);
    for px in [RADIUS_SM, RADIUS, RADIUS_LG] {
        let row = format!("| {} px |", f32::from(px));
        assert!(GUIDE.contains(&row), "docs/design.md doesn't have {row}");
    }
}
