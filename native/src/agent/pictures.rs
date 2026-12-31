//! Pictures in the conversation: one the agent drew, or looked at, is shown under its row,
//! and a click opens it in a tab. It's read from the host when it first comes on screen,
//! so it's the file as it is by then.

use super::*;
use crate::preview::{Kind, kind_for, small_picture};
use std::sync::Arc;

/// The most room one takes in the conversation.
const MOST: Size<f32> = Size { width: 760., height: 300. };
/// The room kept for one that's still being read.
const WAITING: Pixels = px(120.);

pub(super) struct Picture {
    shown: Shown,
    _task: Task<()>,
}

enum Shown {
    Reading,
    Ready { image: Arc<Image>, size: Option<(u32, u32)> },
    Failed(String),
}

impl Picture {
    fn new(rpc: Rpc, path: String, format: ImageFormat, cx: &mut Context<Self>) -> Self {
        // the toolkit keeps a drawn picture until it's told not to
        cx.on_release(|this, cx| {
            if let Shown::Ready { image, .. } = &this.shown {
                image.clone().remove_asset(cx);
            }
        })
        .detach();
        let task = cx.spawn(async move |this, cx| {
            let shown = match small_picture(&rpc, &path, format).await {
                Ok((image, size)) => Shown::Ready { image, size },
                Err(e) => Shown::Failed(e),
            };
            // the conversation may have closed
            let _ = this.update(cx, |this, cx| {
                this.shown = shown;
                cx.notify();
            });
        });
        Self { shown: Shown::Reading, _task: task }
    }

    #[cfg(test)]
    pub(super) fn size(&self) -> Option<(u32, u32)> {
        if let Shown::Ready { size, .. } = &self.shown { *size } else { None }
    }
}

/// How large to draw a picture: as it is, or as much smaller as it takes to fit.
fn fitted(width: u32, height: u32) -> Size<f32> {
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let by = (MOST.width / w).min(MOST.height / h).min(1.);
    Size { width: w * by, height: h * by }
}

impl Render for Picture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let words = |t: String| div().text_xs().text_color(hex(theme::CHROME)).child(t);
        match &self.shown {
            Shown::Reading => div().h(WAITING).child(words("Reading the picture…".into())),
            Shown::Failed(e) => words(format!("Couldn't show the picture: {e}")),
            Shown::Ready { image, size } => {
                // a drawing (SVG) has no size of its own
                let room = size.map_or(Size { width: MOST.height, height: MOST.height }, |(w, h)| fitted(w, h));
                let pic = img(image.clone()).object_fit(ObjectFit::Contain).size_full();
                div().w(px(room.width)).max_w_full().aspect_ratio(room.width / room.height).child(pic)
            }
        }
    }
}

/// What a tool's row shows a picture of, if it's one that has to do with a picture.
fn format_of(tool: &str, path: &str) -> Option<ImageFormat> {
    match kind_for(path) {
        Some(Kind::Picture(format)) if shows(tool) => Some(format),
        _ => None,
    }
}

/// The tools that end with a picture to see: drawing one, and looking at one.
pub(super) fn shows(tool: &str) -> bool {
    matches!(tool, "Image" | "Read")
}

/// Whether a file is a picture, by its name.
pub(super) fn is_picture(path: &str) -> bool {
    matches!(kind_for(path), Some(Kind::Picture(_)))
}

impl AgentPane {
    /// The picture under row `i`, once its tool is done.
    pub(super) fn picture(&self, i: usize, tool: &str, path: Option<&String>, done: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let path = path.filter(|_| done)?;
        let format = format_of(tool, path)?;
        let mut pictures = self.pictures.borrow_mut();
        let picture = pictures.entry(i).or_insert_with(|| {
            let picture = cx.new(|cx| Picture::new(self.rpc.clone(), path.clone(), format, cx));
            // the row grows once it's read
            cx.observe(&picture, |_, _, cx| cx.notify()).detach();
            picture
        });
        let (picture, path) = (picture.clone(), path.clone());
        let row = div()
            .id(("tool-picture", i))
            .debug_selector(|| "tool-picture".into())
            .px(px(10.))
            .pb(px(10.))
            .cursor_pointer()
            .child(picture)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(AgentEvent::OpenFile(path.clone(), None))));
        Some(row.into_any_element())
    }

    /// The sizes of the pictures read so far.
    #[cfg(test)]
    pub(crate) fn picture_sizes(&self, cx: &App) -> Vec<(u32, u32)> {
        self.pictures.borrow().values().filter_map(|p| p.read(cx).size()).collect()
    }

    /// Codex drew a picture, saved at `path`.
    #[cfg(test)]
    pub(crate) fn pretend_picture(&mut self, path: &str, cx: &mut Context<Self>) {
        let id = format!("picture-{}", self.items.len());
        self.tool_use(&json!({ "id": id, "name": "Image", "input": { "description": "a picture", "file_path": path, "prompt": "Three directions for an icon" } }));
        self.tool_result(&json!({ "tool_use_id": id, "content": format!("Saved to {path}") }));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{fitted, format_of};

    #[test]
    fn a_picture_fits_the_conversation_and_never_grows() {
        let size = |w, h| (fitted(w, h).width.round() as u32, fitted(w, h).height.round() as u32);
        assert_eq!(size(192, 192), (192, 192));
        assert_eq!(size(1520, 400), (760, 200));
        assert_eq!(size(1000, 3000), (100, 300));
        assert_eq!(size(0, 0), (1, 1));
    }

    #[test]
    fn only_tools_about_a_picture_show_one() {
        assert!(format_of("Image", "/home/ann/.codex/generated_images/a.png").is_some());
        assert!(format_of("Read", "logo.svg").is_some());
        assert!(format_of("Read", "src/main.rs").is_none());
        assert!(format_of("Write", "logo.svg").is_none(), "its text is what it wrote");
    }
}
