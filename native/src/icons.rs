//! Icons: file badges for the explorer (a coloured tag naming the type, as the
//! web client drew them), and the extra Lucide icons Raylith uses on top of the
//! ones gpui-kit's components ship.

use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::*;
use std::borrow::Cow;

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [GitBranch, GitCommitHorizontal, FilePlus, FolderPlus, Pencil, Trash, Image, Terminal, RotateCcw, Upload, Clipboard, MessageSquarePlus, SquarePen, Settings, Film, Music, FileText, FileQuestionMark, ExternalLink, Paperclip, House, AppWindow, Columns2, Clock, ArrowUpRight, X, Lock, Globe, Zap, Hand, ListChecks, LogOut, Power, Moon]
);

/// gpui-kit's component icons plus [`ExtraIcons`].
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// An extra icon (see [`ExtraIcons`]).
pub fn extra(name: gpui_kit::assets::IconName) -> Icon {
    Icon::new(name)
}

/// A badge: short label, colour.
fn kind(name: &str) -> Option<(&'static str, u32)> {
    let lower = name.to_lowercase();
    let by_name = match lower.as_str() {
        "dockerfile" => Some(("DKR", 0x2496ed)),
        "makefile" | "gnumakefile" => Some(("MK", 0x427819)),
        "package.json" => Some(("NPM", 0xcb3837)),
        "package-lock.json" => Some(("NPM", 0x8a9296)),
        "cargo.toml" | "cargo.lock" => Some(("RS", 0xc4562b)),
        "go.mod" | "go.sum" => Some(("GO", 0x00a3cc)),
        "license" | "license.md" | "license.txt" => Some(("©", 0x696969)),
        "claude.md" => Some(("AI", 0x008782)),
        _ if lower.starts_with("dockerfile") => Some(("DKR", 0x2496ed)),
        _ => None,
    };
    if by_name.is_some() {
        return by_name;
    }
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    Some(match ext {
        "ts" | "mts" | "cts" => ("TS", 0x3178c6),
        "tsx" => ("TSX", 0x3178c6),
        "js" | "mjs" | "cjs" => ("JS", 0xb8960a),
        "jsx" => ("JSX", 0xb8960a),
        "json" | "jsonc" | "json5" => ("{}", 0xa1752c),
        "md" => ("MD", 0x4a6b8a),
        "mdx" => ("MDX", 0x4a6b8a),
        "txt" | "rst" => ("TXT", 0x696969),
        "py" | "pyi" => ("PY", 0x3572a5),
        "ipynb" => ("NB", 0xe37933),
        "go" => ("GO", 0x00a3cc),
        "rs" => ("RS", 0xc4562b),
        "c" => ("C", 0x555c99),
        "h" => ("H", 0x555c99),
        "cpp" | "cc" | "cxx" => ("C++", 0xd6336c),
        "hpp" | "hh" => ("H++", 0xd6336c),
        "java" => ("JV", 0xb07219),
        "kt" | "kts" => ("KT", 0x8a5cf6),
        "swift" => ("SW", 0xf05138),
        "cs" => ("C#", 0x178600),
        "php" => ("PHP", 0x4f5d95),
        "rb" => ("RB", 0xa91e22),
        "lua" => ("LUA", 0x000080),
        "dart" => ("DT", 0x0175c2),
        "html" | "htm" => ("<>", 0xe34c26),
        "vue" => ("VUE", 0x41b883),
        "svelte" => ("SV", 0xff3e00),
        "css" => ("#", 0x563d7c),
        "scss" => ("#", 0xc6538c),
        "less" => ("#", 0x1d365d),
        "sh" | "bash" | "zsh" | "fish" => ("$", 0x3f7f13),
        "ps1" => ("PS", 0x012456),
        "bat" | "cmd" => ("BAT", 0x3f7f13),
        "yml" | "yaml" => ("YML", 0xcb171e),
        "toml" => ("TML", 0x9c4221),
        "ini" => ("INI", 0x696969),
        "conf" | "cfg" => ("CFG", 0x696969),
        "xml" => ("XML", 0x0060ac),
        "csv" => ("CSV", 0x237346),
        "tsv" => ("TSV", 0x237346),
        "sql" => ("SQL", 0xe38c00),
        "db" | "sqlite" => ("DB", 0xe38c00),
        "lock" => ("LCK", 0x8a9296),
        "log" => ("LOG", 0x8a9296),
        "pdf" => ("PDF", 0xc22a1f),
        "zip" => ("ZIP", 0x8a6d3b),
        "gz" | "tgz" => ("GZ", 0x8a6d3b),
        "tar" => ("TAR", 0x8a6d3b),
        "wav" | "mp3" | "ogg" | "flac" => ("♪", 0xa2569b),
        "mp4" | "mov" | "webm" => ("▶", 0xa2569b),
        "ttf" | "otf" | "woff" | "woff2" => ("Aa", 0x696969),
        _ if lower.starts_with('.') => ("•••", 0x8a9296),
        _ => return None,
    })
}

fn is_image(name: &str) -> bool {
    let lower = name.to_lowercase();
    matches!(
        lower.rsplit_once('.').map(|(_, e)| e).unwrap_or(""),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" | "tif" | "tiff" | "avif" | "heic"
    )
}

/// The explorer's icon for a file: a small coloured badge with its type, a
/// picture for images, a plain page otherwise. 16px square.
pub fn file_icon(name: &str) -> AnyElement {
    if is_image(name) {
        return extra(gpui_kit::assets::IconName::Image).small().text_color(theme_color(0xc9a6e0)).into_any_element();
    }
    match kind(name) {
        Some((label, color)) => div()
            .flex_none()
            .w(px(16.))
            .h(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .px(px(1.5))
                    .min_w(px(14.))
                    .h(px(11.))
                    .rounded(px(2.)) // design: the badge is 11 px tall
                    .bg(theme_color(color))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme_color(0xffffff))
                    .text_size(px(if label.chars().count() >= 3 { 6.5 } else { 7.5 }))
                    .line_height(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .child(label),
            )
            .into_any_element(),
        None => Icon::new(IconName::File).small().text_color(theme_color(0xd0d6da)).into_any_element(),
    }
}

/// `icon` for the symlink at `path`: with an arrow in its corner, as the Finder marks an
/// alias, or a red cross when what it leads to isn't there.
pub fn linked(icon: AnyElement, path: &str, to: &str, broken: bool) -> AnyElement {
    use crate::theme::{self, hex};
    let (sign, color, tip) = if broken {
        (gpui_kit::assets::IconName::X, theme::DANGER, format!("Broken link: there's no {to}"))
    } else {
        (gpui_kit::assets::IconName::ArrowUpRight, theme::INK, format!("Link to {to}"))
    };
    let badge = div()
        .absolute()
        .right(px(-6.)) // in the gap before the name, clear of the type's letters
        .bottom(px(-3.))
        .size(px(11.))
        .rounded_full()
        .bg(hex(theme::WHITE))
        .flex()
        .items_center()
        .justify_center()
        .child(extra(sign).size(px(9.)).text_color(hex(color)));
    div()
        .id(ElementId::Name(format!("link-{path}").into()))
        .debug_selector(|| format!("link-{path}"))
        .relative()
        .flex_none()
        .child(icon)
        .child(badge)
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .into_any_element()
}

pub fn folder_icon(open: bool) -> AnyElement {
    Icon::new(if open { IconName::FolderOpen } else { IconName::Folder }).small().text_color(crate::theme::hex(crate::theme::accent_light())).into_any_element()
}

fn theme_color(v: u32) -> Hsla {
    crate::theme::hex(v)
}

#[cfg(test)]
mod tests {
    use super::kind;

    #[test]
    fn badges() {
        assert_eq!(kind("main.rs").map(|k| k.0), Some("RS"));
        assert_eq!(kind("Cargo.toml").map(|k| k.0), Some("RS"));
        assert_eq!(kind("Dockerfile.dev").map(|k| k.0), Some("DKR"));
        assert_eq!(kind(".gitignore").map(|k| k.0), Some("•••"));
        assert_eq!(kind("README").map(|k| k.0), None);
    }
}
