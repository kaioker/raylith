//! A tab for a file that isn't text. Pictures (PNG, JPEG, GIF, WebP, SVG, BMP,
//! TIFF, ICO) show in the tab, fitted to it or at their own size. Videos,
//! sound, PDFs and anything else binary say what they are, and open in the app
//! this computer uses for them: Raylith copies the file here first, into its
//! cache, since the file may be on another host.

use crate::buttons;
use crate::rpc::Rpc;
use crate::theme::{self, hex};
use base64::Engine as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

/// The largest picture read to show (bigger ones open in their own app).
const MAX_PICTURE: u64 = 64 << 20;
/// The largest file copied here to open (a few films' worth).
const MAX_OPEN: u64 = 8 << 30;
/// The largest picture shown in a conversation.
const MAX_SMALL: u64 = 16 << 20;
/// How much of a file each request carries.
const PIECE: u64 = 4 << 20;

/// What a file is, as far as showing it goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Picture(ImageFormat),
    Video,
    Audio,
    Pdf,
    /// binary, and nothing Raylith knows
    Other,
}

impl Kind {
    /// What it's called, for the tab's header: "PNG image", "MP4 video".
    fn describe(self, ext: &str) -> String {
        let ext = ext.to_uppercase();
        match self {
            Kind::Picture(ImageFormat::Svg) => "SVG image".into(),
            Kind::Picture(_) => format!("{ext} image"),
            Kind::Video => format!("{ext} video"),
            Kind::Audio => format!("{ext} audio"),
            Kind::Pdf => "PDF document".into(),
            Kind::Other if ext.is_empty() => "Binary file".into(),
            Kind::Other => format!("{ext} file"),
        }
    }

    fn icon(self) -> Icon {
        let name = match self {
            Kind::Picture(_) => gpui_kit::assets::IconName::Image,
            Kind::Video => gpui_kit::assets::IconName::Film,
            Kind::Audio => gpui_kit::assets::IconName::Music,
            Kind::Pdf => gpui_kit::assets::IconName::FileText,
            Kind::Other => gpui_kit::assets::IconName::FileQuestionMark,
        };
        crate::icons::extra(name)
    }
}

fn extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// What a file is from its name, or None for what may well be text.
pub fn kind_for(path: &str) -> Option<Kind> {
    let kind = match extension(path).as_str() {
        "png" | "apng" => Kind::Picture(ImageFormat::Png),
        "jpg" | "jpeg" | "jfif" => Kind::Picture(ImageFormat::Jpeg),
        "gif" => Kind::Picture(ImageFormat::Gif),
        "webp" => Kind::Picture(ImageFormat::Webp),
        "svg" => Kind::Picture(ImageFormat::Svg),
        "bmp" => Kind::Picture(ImageFormat::Bmp),
        "tif" | "tiff" => Kind::Picture(ImageFormat::Tiff),
        "ico" => Kind::Picture(ImageFormat::Ico),
        // not .ts: that's TypeScript far more often than a video stream
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" | "wmv" | "flv" | "mpg" | "mpeg" | "3gp" => Kind::Video,
        "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" | "oga" | "opus" | "aif" | "aiff" | "wma" => Kind::Audio,
        "pdf" => Kind::Pdf,
        _ => return None,
    };
    Some(kind)
}

/// What the tab shows while and after reading.
enum Shown {
    Reading,
    Picture { image: Arc<Image>, size: Option<(u32, u32)> },
    /// not shown here: what it is, and the way to open it
    Details,
    Failed(String),
}

/// Copying the file here to open it.
#[derive(Clone, PartialEq)]
enum Copying {
    Idle,
    /// bytes so far
    Busy(u64),
    Failed(String),
}

/// What the last commit had, for a tab that shows a change (from Changes).
enum Before {
    Reading,
    /// the file is new since the commit
    Missing,
    Picture { image: Arc<Image>, size: Option<(u32, u32)>, bytes: u64 },
    /// not shown (not a picture, or too large): how big it was
    Size(u64),
    Failed(String),
}

#[derive(Deserialize)]
struct Original {
    exists: bool,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    data: Option<String>,
}

#[derive(Deserialize)]
struct Piece {
    data: String,
    size: u64,
    eof: bool,
}

pub struct PreviewView {
    rpc: Rpc,
    pub path: String,
    kind: Kind,
    /// the whole file's, once known
    size: Option<u64>,
    shown: Shown,
    /// a picture at its own size instead of fitted to the tab
    actual: bool,
    copying: Copying,
    /// where it's copied to on this computer
    local: PathBuf,
    /// the copy there is the file as it is now
    copied: bool,
    scroll: ScrollHandle,
    /// Some: this tab shows what changed since the last commit
    before: Option<Before>,
    _task: Option<Task<()>>,
    _before: Option<Task<()>>,
    _copy: Option<Task<()>>,
}

impl PreviewView {
    /// `host` names the connection, so two hosts' files never share a copy here.
    pub fn new(rpc: Rpc, host: &str, path: String, kind: Kind, cx: &mut Context<Self>) -> Self {
        let local = local_copy(host, &path);
        let mut v = Self {
            rpc,
            path,
            kind,
            size: None,
            shown: Shown::Reading,
            actual: false,
            copying: Copying::Idle,
            local,
            copied: false,
            scroll: ScrollHandle::new(),
            before: None,
            _task: None,
            _before: None,
            _copy: None,
        };
        v.reload(cx);
        v
    }

    /// A tab for what changed in a file that isn't text: the last commit's
    /// version beside today's for a picture, the sizes for anything else.
    pub fn changes(rpc: Rpc, host: &str, path: String, kind: Kind, cx: &mut Context<Self>) -> Self {
        let mut v = Self::new(rpc, host, path, kind, cx);
        v.before = Some(Before::Reading);
        let (rpc, path) = (v.rpc.clone(), v.path.clone());
        v._before = Some(cx.spawn(async move |this, cx| {
            let before = match rpc.get::<Original>("git.originalBytes", json!({ "path": path })).await {
                Err(e) => Before::Failed(e),
                Ok(o) if !o.exists => Before::Missing,
                Ok(Original { size, data: Some(data), .. }) => match (kind, base64::engine::general_purpose::STANDARD.decode(&data)) {
                    (Kind::Picture(format), Ok(bytes)) => Before::Picture { size: picture_size(&bytes, format), image: Arc::new(Image::from_bytes(format, bytes)), bytes: size },
                    _ => Before::Size(size),
                },
                Ok(o) => Before::Size(o.size),
            };
            let _ = this.update(cx, |this, cx| {
                this.before = Some(before);
                cx.notify();
            });
        }));
        v
    }

    /// Whether this tab shows a change rather than the file.
    pub fn is_changes(&self) -> bool {
        self.before.is_some()
    }

    /// Where it's copied to on this computer.
    #[cfg(test)]
    pub fn local(&self) -> &std::path::Path {
        &self.local
    }

    /// Reads it again (it changed on disk).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.copied = false;
        let (rpc, path, kind) = (self.rpc.clone(), self.path.clone(), self.kind);
        self._task = Some(cx.spawn(async move |this, cx| {
            let res = match kind {
                Kind::Picture(format) => read_picture(&rpc, &path, format).await,
                _ => file_size(&rpc, &path).await.map(|size| (size, Shown::Details)),
            };
            // a closed tab has nothing to show it in
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok((size, shown)) => (this.size, this.shown) = (Some(size), shown),
                    Err(e) => this.shown = Shown::Failed(e),
                }
                cx.notify();
            });
        }));
    }

    /// Copies the file here (unless the copy is current) and opens it in this computer's app for it.
    fn open_outside(&mut self, cx: &mut Context<Self>) {
        if matches!(self.copying, Copying::Busy(_)) {
            return;
        }
        if self.copied && self.local.exists() {
            cx.open_with_system(&self.local);
            return;
        }
        self.copying = Copying::Busy(0);
        let (rpc, path, local) = (self.rpc.clone(), self.path.clone(), self.local.clone());
        let this = cx.entity().downgrade();
        self._copy = Some(cx.spawn(async move |_, cx| {
            let to = this.clone();
            let progress = move |got: u64, cx: &mut AsyncApp| {
                // the tab may have closed: the copy goes on, with nothing to tell
                let _ = to.update(cx, |this, cx| {
                    this.copying = Copying::Busy(got);
                    cx.notify();
                });
            };
            let res = copy_here(&rpc, &path, &local, progress, cx).await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(()) => {
                        (this.copying, this.copied) = (Copying::Idle, true);
                        cx.open_with_system(&this.local);
                    }
                    Err(e) => this.copying = Copying::Failed(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

/// Where the file goes on this computer: Raylith's cache, by host, then its own path.
fn local_copy(host: &str, path: &str) -> PathBuf {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    host.hash(&mut h);
    let dir = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("Raylith").join("open").join(format!("{:016x}", h.finish()));
    // only plain parts of the path: nothing that climbs out of the cache
    path.split('/').filter(|p| !p.is_empty() && *p != "." && *p != "..").fold(dir, |d, p| d.join(p))
}

/// Whether a path is a whole one: a file outside the project, whose own files go by
/// their place in it.
pub fn is_outside(path: &str) -> bool {
    path.starts_with('/') || path.as_bytes().get(1) == Some(&b':')
}

async fn piece(rpc: &Rpc, path: &str, offset: u64, length: u64) -> Result<(Vec<u8>, Piece), String> {
    let method = if is_outside(path) { "agent.picture" } else { "fs.bytes" };
    let p: Piece = rpc.get(method, json!({ "path": path, "offset": offset, "length": length })).await?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(&p.data).map_err(|e| e.to_string())?;
    Ok((bytes, p))
}

async fn file_size(rpc: &Rpc, path: &str) -> Result<u64, String> {
    piece(rpc, path, 0, 1).await.map(|(_, p)| p.size)
}

/// Reads every piece of a file, up to `max` bytes, telling `progress` as it goes.
async fn read_all(rpc: &Rpc, path: &str, max: u64, mut progress: impl FnMut(&[u8])) -> Result<u64, String> {
    let (mut offset, mut size) = (0u64, 0u64);
    // bounded: as many pieces as the largest file allowed holds, and one more
    for _ in 0..=(max / PIECE + 1) {
        let (bytes, p) = piece(rpc, path, offset, PIECE).await?;
        if p.size > max {
            return Err(format!("It's {}, too large to read here.", human_size(p.size)));
        }
        size = p.size;
        offset += bytes.len() as u64;
        progress(&bytes);
        if p.eof || bytes.is_empty() {
            return Ok(size);
        }
    }
    Err(format!("It kept growing past {} while being read.", human_size(size)))
}

async fn read_picture(rpc: &Rpc, path: &str, format: ImageFormat) -> Result<(u64, Shown), String> {
    let mut all = Vec::new();
    let size = match read_all(rpc, path, MAX_PICTURE, |b| all.extend_from_slice(b)).await {
        Ok(size) => size,
        // too large to show: say what it is, and offer its own app
        Err(_) => return file_size(rpc, path).await.map(|size| (size, Shown::Details)),
    };
    let dims = picture_size(&all, format);
    Ok((size, Shown::Picture { image: Arc::new(Image::from_bytes(format, all)), size: dims }))
}

/// A picture for the conversation, and its size.
pub async fn small_picture(rpc: &Rpc, path: &str, format: ImageFormat) -> Result<(Arc<Image>, Option<(u32, u32)>), String> {
    let mut all = Vec::new();
    read_all(rpc, path, MAX_SMALL, |b| all.extend_from_slice(b)).await?;
    let size = picture_size(&all, format);
    if size.is_none() && format != ImageFormat::Svg {
        return Err("it isn't a picture Raylith can read.".into());
    }
    Ok((Arc::new(Image::from_bytes(format, all)), size))
}

/// A picture's width and height, from its header (None for SVG, which has none fixed).
fn picture_size(bytes: &[u8], format: ImageFormat) -> Option<(u32, u32)> {
    if format == ImageFormat::Svg {
        return None;
    }
    image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()
}

/// Copies the file to `local`, a piece at a time, telling `progress` after each.
async fn copy_here(rpc: &Rpc, path: &str, local: &std::path::Path, progress: impl Fn(u64, &mut AsyncApp), cx: &mut AsyncApp) -> Result<(), String> {
    if let Some(dir) = local.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
    }
    let part = local.with_extension("raylith-part");
    let res = copy_pieces(rpc, path, &part, progress, cx).await;
    if res.is_err() {
        let _ = std::fs::remove_file(&part); // what was written is no use
    }
    res?;
    std::fs::rename(&part, local).map_err(|e| format!("Couldn't write {}: {e}", local.display()))
}

async fn copy_pieces(rpc: &Rpc, path: &str, part: &std::path::Path, progress: impl Fn(u64, &mut AsyncApp), cx: &mut AsyncApp) -> Result<(), String> {
    use std::io::Write as _;
    let mut out = std::fs::File::create(part).map_err(|e| format!("Couldn't write {}: {e}", part.display()))?;
    let mut offset = 0u64;
    // bounded: as many pieces as the largest file allowed holds, and one more
    for _ in 0..=(MAX_OPEN / PIECE + 1) {
        let (bytes, p) = piece(rpc, path, offset, PIECE).await?;
        if p.size > MAX_OPEN {
            return Err(format!("It's {}, too large to copy here.", human_size(p.size)));
        }
        out.write_all(&bytes).map_err(|e| format!("Couldn't write {}: {e}", part.display()))?;
        offset += bytes.len() as u64;
        progress(offset, cx);
        if p.eof || bytes.is_empty() {
            return Ok(());
        }
    }
    Err("It kept growing while being copied.".into())
}

/// "2.3 MB".
pub fn human_size(n: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let (mut v, mut i) = (n as f64, 0);
    while v >= 1000. && i < UNITS.len() - 1 {
        v /= 1000.;
        i += 1;
    }
    if i == 0 { format!("{n} bytes") } else { format!("{v:.1} {}", UNITS[i]) }
}

// ---- drawing ------------------------------------------------------------------

impl Render for PreviewView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match (&self.before, &self.shown) {
            (Some(before), now) => self.compare(before, now, cx),
            (None, shown) => match shown {
            Shown::Reading => self.middle(div().text_color(hex(theme::SIDEBAR)).child("Reading…")),
            Shown::Failed(e) => self.middle(div().text_color(hex(theme::DANGER)).child(theme::copyable("preview-error", format!("Couldn't read {}: {e}", self.path)))),
            Shown::Picture { image, .. } => self.picture(image.clone()),
            Shown::Details => self.details(cx),
            },
        };
        v_flex()
            .debug_selector(|| "preview".into())
            .size_full()
            .bg(hex(theme::editor::BG))
            .text_color(hex(theme::INK))
            .child(self.header(cx))
            // the body fills what's under the header, however big what's in it is
            .child(div().flex_1().min_h_0().relative().child(div().absolute().inset_0().child(body)))
    }
}

impl PreviewView {
    /// What it is, how big, and what can be done with it.
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut facts = vec![self.kind.describe(&extension(&self.path))];
        if self.before.is_some() {
            facts.push("changes since the last commit".into());
        }
        if let Shown::Picture { size: Some((w, h)), .. } = &self.shown {
            facts.push(format!("{w} × {h}"));
        }
        if let Some(n) = self.size {
            facts.push(human_size(n));
        }
        let picture = matches!(self.shown, Shown::Picture { .. }) && self.before.is_none();
        // the header and what it's about are one page: a hairline between them
        crate::seam::hairline(h_flex())
            .flex_none()
            .h(px(34.))
            .px_3()
            .gap_2()
            .text_sm()
            .child(self.kind.icon().small().text_color(hex(theme::SIDEBAR)))
            .child(div().text_color(hex(theme::CHROME)).child(facts.join(" · ")))
            .child(div().flex_1())
            .when(picture, |d| {
                let label = if self.actual { "Fit to tab" } else { "Actual size" };
                d.child(buttons::other("preview-size", cx).debug_selector(|| "preview-size".into()).label(label).on_click(cx.listener(|this, _, _, cx| {
                    this.actual = !this.actual;
                    cx.notify();
                })))
            })
            // what isn't shown here has the button in the middle instead
            .when(picture, |d| d.child(self.open_button("preview-open-top", cx)))
    }

    fn open_button(&self, id: &'static str, cx: &mut Context<Self>) -> Button {
        let label = match (&self.copying, self.kind) {
            (Copying::Busy(got), _) => match self.size {
                Some(n) if n > 0 => format!("Copying here… {}%", got * 100 / n),
                _ => "Copying here…".into(),
            },
            (_, Kind::Video | Kind::Audio) => "Play in its app".into(),
            _ => "Open in its app".into(),
        };
        let b = if id == "preview-open-top" { buttons::other(id, cx) } else { buttons::main(id) };
        b.debug_selector(move || id.into())
            .icon(crate::icons::extra(gpui_kit::assets::IconName::ExternalLink))
            .label(label)
            .on_click(cx.listener(|this, _, _, cx| this.open_outside(cx)))
    }

    fn middle(&self, inner: impl IntoElement) -> AnyElement {
        div().size_full().flex().items_center().justify_center().p_6().child(inner).into_any_element()
    }

    /// The picture: fitted to the tab (never enlarged, but for SVG), or at its own size to scroll around.
    fn picture(&self, image: Arc<Image>) -> AnyElement {
        if self.actual {
            let area = div().id("preview-scroll").size_full().overflow_scroll().track_scroll(&self.scroll).child(div().p_4().child(img(image)));
            return div().relative().size_full().child(area).child(crate::scrollbars::both("preview-bar", &self.scroll)).into_any_element();
        }
        let svg = self.kind == Kind::Picture(ImageFormat::Svg);
        let pic = img(image).max_w_full().max_h_full().object_fit(ObjectFit::Contain);
        // a drawing grows to the tab; a photo is never made bigger than it is
        let pic = if svg { pic.size_full() } else { pic };
        div().size_full().p_4().flex().items_center().justify_center().child(pic).into_any_element()
    }

    /// Before and now. Pictures side by side; anything else, what Raylith can
    /// say about it (that it changed, and its sizes) and that it can't show more.
    fn compare(&self, before: &Before, now: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let gone = matches!(now, Shown::Failed(_));
        if let Kind::Picture(_) = self.kind
            && !matches!(now, Shown::Details)
            && !matches!(before, Before::Size(_))
        {
            let side = |label: String, body: AnyElement| {
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(div().flex_none().px_3().py_1().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::CHROME)).child(label))
                    .child(div().flex_1().min_h_0().relative().child(div().absolute().inset_0().child(body)))
            };
            let note = |t: &str| self.middle(div().text_sm().text_color(hex(theme::SIDEBAR)).child(t.to_string()));
            let facts = |what: &str, dims: Option<(u32, u32)>, bytes: Option<u64>| {
                let mut f = vec![what.to_uppercase()];
                f.extend(dims.map(|(w, h)| format!("{w} × {h}")));
                f.extend(bytes.map(human_size));
                f.join(" · ")
            };
            let (left_label, left) = match before {
                Before::Reading => (facts("Before", None, None), note("Reading…")),
                Before::Missing => (facts("Before", None, None), note("Not there: the file is new")),
                Before::Failed(e) => (facts("Before", None, None), note(&format!("Couldn't read it: {e}"))),
                Before::Picture { image, size, bytes } => (facts("Before", *size, Some(*bytes)), self.picture(image.clone())),
                Before::Size(_) => unreachable!("handled below"),
            };
            let (right_label, right) = match now {
                Shown::Picture { image, size } => (facts("Now", *size, self.size), self.picture(image.clone())),
                Shown::Failed(_) => (facts("Now", None, None), note("Not there: the file was deleted")),
                _ => (facts("Now", None, None), note("Reading…")),
            };
            return h_flex()
                .size_full()
                .child(side(left_label, left))
                .child(div().flex_none().w(px(1.)).h_full().bg(hex(theme::CARD)))
                .child(side(right_label, right))
                .into_any_element();
        }
        // not a picture (or too large to show): say what can be said, and what can't
        let name = self.path.rsplit('/').next().unwrap_or(&self.path).to_string();
        let was = match before {
            Before::Reading => "…".to_string(),
            Before::Missing => "not there".to_string(),
            Before::Failed(e) => format!("unknown ({e})"),
            Before::Picture { bytes, .. } | Before::Size(bytes) => human_size(*bytes),
        };
        let is = if gone { "deleted".to_string() } else { self.size.map(human_size).unwrap_or_else(|| "…".into()) };
        let limit = match self.kind {
            Kind::Picture(_) => "It's too large to compare here.".to_string(),
            k => format!("Raylith compares text and pictures. For a {} it can only tell you that it changed, and its size.", k.describe(&extension(&self.path))),
        };
        self.middle(
            v_flex()
                .max_w(px(460.))
                .items_center()
                .gap_3()
                .child(self.kind.icon().size(px(48.)).text_color(hex(theme::SIDEBAR)))
                .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(name))
                .child(div().text_sm().child(format!("Before: {was}  →  Now: {is}")))
                .child(div().text_sm().text_color(hex(theme::CHROME)).text_center().child(limit))
                .when(!gone, |d| d.child(self.open_button("preview-open", cx).primary())),
        )
    }

    /// What it is, and the way to open it, for what isn't shown here.
    fn details(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = self.path.rsplit('/').next().unwrap_or(&self.path).to_string();
        let why = match self.kind {
            Kind::Video => "Raylith doesn't play videos itself: this copies it to this computer and plays it in the app you use for videos.",
            Kind::Audio => "Raylith doesn't play sound itself: this copies it to this computer and plays it in the app you use for audio.",
            Kind::Pdf => "Raylith doesn't show PDFs itself: this copies it to this computer and opens it in your PDF viewer.",
            Kind::Picture(_) => "It's too large to show here: this copies it to this computer and opens it in your image viewer.",
            Kind::Other => "It isn't text, so there's nothing to edit here: this copies it to this computer and opens it in the app your computer picks.",
        };
        let failed = if let Copying::Failed(e) = &self.copying { Some(e.clone()) } else { None };
        self.middle(
            v_flex()
                .max_w(px(460.))
                .items_center()
                .gap_3()
                .child(self.kind.icon().size(px(48.)).text_color(hex(theme::SIDEBAR)))
                .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(name))
                .child(div().text_sm().text_color(hex(theme::CHROME)).text_center().child(why))
                .child(self.open_button("preview-open", cx).primary())
                .children(failed.map(|e| div().text_sm().text_color(hex(theme::DANGER)).text_center().child(theme::copyable("play-error", e)))),
        )
    }
}

#[cfg(test)]
mod tests {
    // not super::*: that brings GPUI's own `test`, which #[test] would then mean
    use super::{Kind, human_size, kind_for, local_copy, picture_size};
    use base64::Engine as _;
    use gpui_kit::ImageFormat;

    #[test]
    fn names_say_what_a_file_is() {
        assert_eq!(kind_for("a/b/Photo.JPG"), Some(Kind::Picture(ImageFormat::Jpeg)));
        assert_eq!(kind_for("logo.svg"), Some(Kind::Picture(ImageFormat::Svg)));
        assert_eq!(kind_for("clip.mov"), Some(Kind::Video));
        assert_eq!(kind_for("song.flac"), Some(Kind::Audio));
        assert_eq!(kind_for("paper.pdf"), Some(Kind::Pdf));
        assert_eq!(kind_for("main.ts"), None, "TypeScript, not a video");
        assert_eq!(kind_for("types.d.ts"), None);
        assert_eq!(kind_for("Makefile"), None);
        assert_eq!(kind_for("notes.txt"), None);
    }

    #[test]
    fn copies_stay_in_the_cache() {
        let a = local_copy("host-a", "../../etc/passwd");
        assert!(a.ends_with("etc/passwd") && a.to_string_lossy().contains("Raylith/open/"), "{}", a.display());
        assert_ne!(local_copy("host-a", "x.mp4").parent(), local_copy("host-b", "x.mp4").parent(), "hosts don't share copies");
    }

    #[test]
    fn sizes_read_like_a_person_would_say_them() {
        assert_eq!(human_size(512), "512 bytes");
        assert_eq!(human_size(2_300_000), "2.3 MB");
        assert_eq!(human_size(4_000_000_000), "4.0 GB");
    }

    #[test]
    fn a_picture_says_its_size() {
        // the smallest PNG: 1 × 1, from its header
        let png = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
            .expect("png");
        assert_eq!(picture_size(&png, ImageFormat::Png), Some((1, 1)));
        assert_eq!(picture_size(b"<svg/>", ImageFormat::Svg), None);
    }
}
