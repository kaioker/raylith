//! A file's changes in a tab: HEAD against your working copy (following your
//! edits in its tab as you type), or what one commit did (read-only).

use crate::review::{counts, diff_files};
use crate::theme::{self, hex};
use gpui_kit::component::button::Button;
use gpui_kit::component::diff::{Diff, DiffMode, DiffState};
use gpui_kit::component::input::{EditorState, InputEvent};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// The newer side of the diff.
pub enum Side {
    /// the file's tab: the diff follows what you type there
    Working(Entity<EditorState>),
    /// fixed text: a commit's version, or a deleted file's nothing
    Fixed(String),
}

pub enum DiffEvent {
    /// open the file to edit it
    Edit(String),
}

pub struct DiffView {
    pub path: String,
    /// "HEAD" or the commit's short id, for the tab and the header
    pub label: String,
    original: String,
    side: Side,
    diff: Entity<DiffState>,
    _sub: Option<Subscription>,
}

impl EventEmitter<DiffEvent> for DiffView {}

impl DiffView {
    pub fn new(path: String, label: String, original: String, side: Side, cx: &mut Context<Self>) -> Self {
        let now = match &side {
            Side::Working(e) => e.read(cx).value().to_string(),
            Side::Fixed(s) => s.clone(),
        };
        let diff = cx.new(|cx| DiffState::new(diff_files(&path, &original, &now), cx).with_mode(DiffMode::Split));
        let _sub = match &side {
            Side::Working(e) => Some(cx.subscribe(e, |this, editor, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let now = editor.read(cx).value().to_string();
                    let files = diff_files(&this.path, &this.original, &now);
                    this.diff.update(cx, |d, cx| d.set_files(files, cx));
                    cx.notify();
                }
            })),
            Side::Fixed(_) => None,
        };
        Self { path, label, original, side, diff, _sub }
    }

    pub fn is_working(&self) -> bool {
        matches!(self.side, Side::Working(_))
    }

    /// Both texts, when neither follows a tab.
    pub fn fixed(&self) -> Option<(String, String)> {
        match &self.side {
            Side::Working(_) => None,
            Side::Fixed(now) => Some((self.original.clone(), now.clone())),
        }
    }

    fn current(&self, cx: &App) -> String {
        match &self.side {
            Side::Working(e) => e.read(cx).value().to_string(),
            Side::Fixed(s) => s.clone(),
        }
    }
}

impl Render for DiffView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.current(cx);
        let (add, del) = counts(&self.original, &now);
        let working = self.is_working();
        let path = self.path.clone();
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .h(px(36.))
                    .flex_none()
                    .px_3()
                    .gap_3()
                    .bg(hex(theme::CARD))
                    .border_b_1()
                    .border_color(hex(theme::PAGE))
                    .text_sm()
                    .child(div().font_family(theme::mono(cx)).truncate().child(self.path.clone()))
                    .child(div().text_xs().text_color(hex(theme::CHROME)).child(if working { "HEAD ↔ working copy".to_string() } else { format!("commit {} (read-only)", self.label) }))
                    .child(div().text_xs().text_color(hex(theme::TEAL_STRONG)).child(format!("+{add}")))
                    .child(div().text_xs().text_color(hex(0xc22a1f)).child(format!("−{del}")))
                    .child(div().flex_1())
                    .when(working, |d| d.child(Button::new("diff-edit").small().label("Edit file").on_click(cx.listener(move |_, _, _, cx| cx.emit(DiffEvent::Edit(path.clone())))))),
            )
            .child(div().flex_1().min_h_0().bg(hex(theme::editor::BG)).child(Diff::new(&self.diff).border_0().line_number(true).syntax_highlight(true).size_full()))
    }
}
