//! A color per server, so windows on different servers can't be mistaken for
//! each other: the top bar, the message box and Send, the terminal and the
//! status bar all carry the color of the server they talk to. A server gets
//! the least-used color the first time you connect and keeps it (colors.json,
//! next to state.json); click its name in the top bar to pick another.

use crate::theme::{self, hex};
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::h_flex;
use gpui_kit::{App, Global, ParentElement as _, SharedString, Styled as _, div, px};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Dark enough for white text, and apart from each other at a glance. In the order
/// servers get them; teal is this computer's, and Raylith's own accent.
pub const COLORS: [(&str, u32); 8] = [
    ("Teal", theme::TEAL),
    ("Purple", 0x7b3fc4),
    ("Orange", 0xb84a00),
    ("Blue", 0x1f63d1),
    ("Pink", 0xc2267a),
    ("Green", 0x3c7a1e),
    ("Red", 0xb3201f),
    ("Brown", 0x75503a),
];

/// Server (the ssh host as picked, "" for this computer) -> color name.
#[derive(Default, Clone)]
struct Colors(BTreeMap<String, String>);
impl Global for Colors {}

fn path() -> PathBuf {
    crate::store::path().with_file_name("colors.json")
}

impl Colors {
    fn load() -> Colors {
        Colors(std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default())
    }

    fn save(&self) {
        crate::store::write(&path(), &self.0);
    }

    fn get(&self, server: &str) -> Option<u32> {
        let name = self.0.get(server)?;
        COLORS.iter().find(|(n, _)| n == name).map(|(_, c)| *c)
    }

    /// The color fewest servers have, the first such in COLORS. This computer counts as having teal.
    fn next(&self) -> &'static str {
        let uses = |name: &str| self.0.values().filter(|v| *v == name).count() + usize::from(name == "Teal" && !self.0.contains_key(""));
        COLORS.iter().map(|(n, _)| *n).min_by_key(|n| uses(n)).unwrap_or("Teal")
    }

    /// Gives `server` a color if it has none, `chosen` if that's one; true if it got one now.
    fn assign(&mut self, server: &str, chosen: Option<&str>) -> bool {
        if self.get(server).is_some() {
            return false;
        }
        let chosen = chosen.and_then(|c| COLORS.iter().map(|(n, _)| *n).find(|n| *n == c));
        let name = chosen.unwrap_or_else(|| if server.is_empty() { "Teal" } else { self.next() });
        self.0.insert(server.to_string(), name.to_string());
        true
    }
}

pub fn init(cx: &mut App) {
    cx.set_global(Colors::load());
}

/// On connecting: the server keeps the color it has, or gets one.
pub fn assign(server: &str, cx: &mut App) {
    // the file, not what we have in memory: another Raylith may have added servers
    let mut c = Colors::load();
    if c.assign(server, crate::settings::get(cx).new_color.as_deref()) {
        c.save();
    }
    cx.set_global(c);
}

pub fn set(server: &str, name: &str, cx: &mut App) {
    let mut c = Colors::load();
    c.0.insert(server.to_string(), name.to_string());
    c.save();
    cx.set_global(c);
}

/// `old` goes by `new` now, which has its color unless it got one of its own. A window
/// still open under the old name keeps it too.
pub fn renamed(old: &str, new: &str, cx: &mut App) {
    let mut c = Colors::load();
    let Some(name) = c.0.get(old).cloned() else { return };
    if c.assign(new, Some(&name)) {
        c.save();
    }
    cx.set_global(c);
}

/// The server's color, if it has one yet.
pub fn known(server: &str, cx: &App) -> Option<u32> {
    cx.try_global::<Colors>()?.get(server)
}

pub fn color(server: &str, cx: &App) -> u32 {
    known(server, cx).unwrap_or(theme::TEAL)
}

/// Repaints `cx`'s view when a server's color changes, in every window.
pub fn watch<T: 'static>(cx: &mut gpui_kit::Context<T>) -> gpui_kit::Subscription {
    cx.observe_global::<Colors>(|_, cx| cx.notify())
}

/// A button filled with the server's color.
pub fn button(id: &'static str, label: impl Into<SharedString>, color: u32, cx: &App) -> Button {
    filled(id, color, cx).label(label)
}

/// A button filled with the server's color, for what's put in it.
pub fn filled(id: &'static str, color: u32, cx: &App) -> Button {
    let mut darker = hex(color);
    darker.l *= 0.85;
    let v = ButtonCustomVariant::new(cx).color(hex(color)).foreground(hex(crate::theme::WHITE)).hover(darker).active(darker);
    Button::new(id).custom(v).bg(hex(color))
}

/// The menu under the server's name: its colors.
pub fn color_menu(server: String, place: String, menu: PopupMenu, cx: &App) -> PopupMenu {
    let now = color(&server, cx);
    let mut menu = menu.label(format!("Color for {place}"));
    for (name, c) in COLORS {
        let server = server.clone();
        menu = menu.item(
            PopupMenuItem::element(move |_, _| h_flex().gap_2().child(div().size(px(14.)).rounded_full().bg(hex(c))).child(name))
                .accessibility_label(name)
                .checked(c == now)
                .on_click(move |_, _, cx| set(&server, name, cx)),
        );
    }
    menu
}

/// A host name short enough for a button.
pub fn short(name: &str) -> String {
    if name.chars().count() <= 24 { name.to_string() } else { format!("{}…", name.chars().take(23).collect::<String>()) }
}

#[cfg(test)]
mod tests {
    use super::{COLORS, Colors, short};

    #[test]
    fn every_server_gets_its_own_color_until_they_run_out() {
        let mut c = Colors::default();
        assert!(c.assign("web-1", None));
        assert!(c.get("web-1") != c.get("") && c.get("web-1") != Some(crate::theme::TEAL), "teal is this computer's");
        for s in ["", "web-2", "db", "gpu", "build", "mail", "pi"] {
            assert!(c.assign(s, None));
        }
        let mut seen: Vec<_> = c.0.keys().map(|s| c.get(s)).collect();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), COLORS.len());
        let web = c.get("web-1");
        assert!(!c.assign("web-1", None), "a server keeps its color");
        assert!(c.assign("a-ninth", None), "a ninth still gets one");
        assert_eq!(c.get("web-1"), web);
        assert!(c.assign("picked", Some("Red")) && c.get("picked") == Some(0xb3201f), "the color the settings say");
        assert!(c.assign("odd", Some("Mauve")) && c.get("odd").is_some(), "one Raylith doesn't know: the least used");
    }

    #[test]
    fn white_text_reads_on_every_color() {
        for (name, c) in COLORS {
            let lin = |v: u32| {
                let s = f64::from(v & 0xff) / 255.;
                if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
            };
            let contrast = 1.05 / (0.2126 * lin(c >> 16) + 0.7152 * lin(c >> 8) + 0.0722 * lin(c) + 0.05);
            assert!(contrast >= 4.3, "{name}: {contrast:.2}");
        }
        assert_eq!(short("a-very-long-host-name.example.com").chars().count(), 24);
    }
}
