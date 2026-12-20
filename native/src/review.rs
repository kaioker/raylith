//! Reviewing an edit Claude asks to make, as the VS Code extension does: the
//! change as a diff, and Claude's version open to change before you accept it.

use crate::theme::{self, Corners as _, hex};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffFile, DiffMode, DiffState};
use gpui_kit::component::input::{Editor, EditorState, InputEvent, TabSize};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;

/// The file as Claude's edit would leave it; None when the edit can't be
/// reproduced here (the text it replaces isn't in the file any more).
pub fn apply_edit(tool: &str, input: &Value, original: &str) -> Option<String> {
    fn one(text: &str, e: &Value) -> Option<String> {
        let old = e["old_string"].as_str().unwrap_or_default();
        let new = e["new_string"].as_str().unwrap_or_default();
        if old.is_empty() {
            return text.is_empty().then(|| new.to_string());
        }
        let i = text.find(old)?;
        if e["replace_all"].as_bool() == Some(true) {
            return Some(text.replace(old, new));
        }
        Some(format!("{}{new}{}", &text[..i], &text[i + old.len()..]))
    }
    match tool {
        "Write" => Some(input["content"].as_str().unwrap_or_default().to_string()),
        "Edit" => one(original, input),
        "MultiEdit" => input["edits"].as_array()?.iter().try_fold(original.to_string(), |text, e| one(&text, e)),
        _ => None,
    }
}

/// A unified patch of one file, in the form the diff view reads.
pub fn patch(path: &str, original: &str, proposed: &str) -> String {
    let diff = similar::TextDiff::from_lines(original, proposed);
    let new_file = original.is_empty();
    let from = if new_file { "/dev/null".to_string() } else { format!("a/{path}") };
    let mut out = format!("diff --git a/{path} b/{path}\n");
    if new_file {
        out.push_str("new file mode 100644\n");
    }
    out.push_str(&diff.unified_diff().context_radius(3).header(&from, &format!("b/{path}")).to_string());
    out
}

pub fn diff_files(path: &str, original: &str, proposed: &str) -> Vec<DiffFile> {
    DiffFile::parse(&patch(path, original, proposed)).unwrap_or_default()
}

/// (added, removed) lines
pub fn counts(original: &str, proposed: &str) -> (usize, usize) {
    let diff = similar::TextDiff::from_lines(original, proposed);
    let (mut add, mut del) = (0, 0);
    for c in diff.iter_all_changes() {
        match c.tag() {
            similar::ChangeTag::Insert => add += 1,
            similar::ChangeTag::Delete => del += 1,
            similar::ChangeTag::Equal => {}
        }
    }
    (add, del)
}

pub enum ReviewEvent {
    /// accept with this content (Claude's version, or yours)
    Accept(String),
    Reject,
}

/// One pending edit: the diff, or Claude's version to change before accepting.
pub struct ReviewView {
    pub id: String,
    pub path: String,
    original: String,
    proposed: String,
    pub editor: Entity<EditorState>,
    diff: Entity<DiffState>,
    editing: bool,
    _sub: Subscription,
}

impl EventEmitter<ReviewEvent> for ReviewView {}

impl ReviewView {
    pub fn new(id: String, path: String, original: String, proposed: String, language: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language.to_string())
                .line_number(true)
                .indent_guides(true)
                .tab_size(TabSize { tab_size: 4, hard_tabs: false })
                .soft_wrap(false)
                .default_value(proposed.clone())
        });
        let diff = cx.new(|cx| DiffState::new(diff_files(&path, &original, &proposed), cx).with_mode(DiffMode::Split));
        // the diff follows your changes to Claude's version
        let _sub = cx.subscribe(&editor, |this, editor, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let now = editor.read(cx).value().to_string();
                let files = diff_files(&this.path, &this.original, &now);
                this.diff.update(cx, |d, cx| d.set_files(files, cx));
                cx.notify();
            }
        });
        Self { id, path, original, proposed, editor, diff, editing: false, _sub }
    }

    fn content(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    pub fn changed_by_you(&self, cx: &App) -> bool {
        self.content(cx) != self.proposed
    }
}

impl Render for ReviewView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mine = self.changed_by_you(cx);
        let (add, del) = counts(&self.original, &self.content(cx));
        let tab = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .px_2()
                .py_0p5()
                .round()
                .text_xs()
                .cursor_pointer()
                .border_1()
                .border_color(if on { hex(theme::TEAL) } else { hex(theme::PAGE) })
                .bg(if on { hex(theme::TEAL) } else { hex(0xffffff) })
                .text_color(if on { hex(0xffffff) } else { hex(theme::CHROME) })
                .child(label)
        };
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .h(px(40.))
                    .flex_none()
                    .px_3()
                    .gap_3()
                    .bg(hex(0xfbe7b8))
                    .border_b_1()
                    .border_color(hex(0xb06d00))
                    .text_sm()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Claude wants to change"))
                    .child(div().font_family(cx.theme_mono()).truncate().child(self.path.clone()))
                    .child(div().text_xs().text_color(hex(theme::TEAL_STRONG)).child(format!("+{add}")))
                    .child(div().text_xs().text_color(hex(0xc22a1f)).child(format!("−{del}")))
                    .when(mine, |d| d.child(div().text_xs().italic().text_color(hex(theme::CHROME)).child("with your changes")))
                    .child(div().flex_1())
                    .child(
                        h_flex()
                            .gap_1()
                            .child(tab("rv-diff", "Diff", !self.editing).on_click(cx.listener(|this, _, _, cx| {
                                this.editing = false;
                                cx.notify();
                            })))
                            .child(tab("rv-edit", "Edit Claude's version", self.editing).on_click(cx.listener(|this, _, window, cx| {
                                this.editing = true;
                                this.editor.read(cx).focus_handle(cx).focus(window, cx);
                                cx.notify();
                            }))),
                    )
                    .child(Button::new("rv-accept").primary().small().label(if mine { "Accept with my changes" } else { "Accept" }).on_click(cx.listener(|this, _, _, cx| {
                        let content = this.content(cx);
                        cx.emit(ReviewEvent::Accept(content));
                    })))
                    .child(Button::new("rv-reject").small().label("Reject").on_click(cx.listener(|_, _, _, cx| cx.emit(ReviewEvent::Reject)))),
            )
            .child(div().flex_1().min_h_0().bg(hex(theme::editor::BG)).map(|d| {
                if self.editing {
                    d.child(Editor::new(&self.editor).appearance(false).size_full())
                } else {
                    d.child(Diff::new(&self.diff).border_0().line_number(true).syntax_highlight(true).size_full())
                }
            }))
    }
}

trait MonoFont {
    fn theme_mono(&self) -> SharedString;
}

impl MonoFont for App {
    fn theme_mono(&self) -> SharedString {
        use gpui_kit::component::ActiveTheme as _;
        self.theme().mono_font_family.clone()
    }
}

#[cfg(test)]
mod tests {
    // not super::*: gpui's own `test` macro would shadow the standard one
    use super::{apply_edit, counts, diff_files};
    use serde_json::json;

    #[test]
    fn edits_apply_like_claude_code() {
        let f = "a\nb\nc\n";
        assert_eq!(apply_edit("Edit", &json!({"old_string": "b", "new_string": "B"}), f).as_deref(), Some("a\nB\nc\n"));
        assert_eq!(apply_edit("Edit", &json!({"old_string": "x", "new_string": "B"}), f), None);
        assert_eq!(apply_edit("Edit", &json!({"old_string": "", "new_string": "new"}), "").as_deref(), Some("new"));
        let multi = json!({"edits": [{"old_string": "a", "new_string": "A"}, {"old_string": "c", "new_string": "C"}]});
        assert_eq!(apply_edit("MultiEdit", &multi, f).as_deref(), Some("A\nb\nC\n"));
        assert_eq!(apply_edit("Edit", &json!({"old_string": "b", "new_string": "x", "replace_all": true}), "b b").as_deref(), Some("x x"));
        assert_eq!(apply_edit("Write", &json!({"content": "z"}), f).as_deref(), Some("z"));
    }

    #[test]
    fn patches_parse() {
        let files = diff_files("src/x.rs", "a\nb\nc\n", "a\nB\nc\nd\n");
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].additions(), files[0].deletions()), (2, 1));
        let new = diff_files("n.txt", "", "hello\n");
        assert_eq!((new[0].additions(), new[0].deletions()), (1, 0));
        assert_eq!(counts("a\nb\n", "a\nc\n"), (1, 1));
    }
}
