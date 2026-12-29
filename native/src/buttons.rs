//! Every button with words on it, in one of two looks: `main` for what you most likely
//! want, `other` for the rest (Cancel and dropdowns too). Both are in the accent, so in a
//! server's window they're its colour. docs/design.md has the rules.

use crate::theme::{self, hex};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::{App, ClipboardItem, ElementId, SharedString, Styled as _};

/// What you most likely want here: filled in the accent. One in a group, at most.
pub fn main(id: impl Into<ElementId>) -> Button {
    Button::new(id).primary().small()
}

/// Everything else you can do here: white, with its outline and words in the accent.
pub fn other(id: impl Into<ElementId>, cx: &App) -> Button {
    let accent = theme::accent();
    let look = ButtonCustomVariant::new(cx)
        .color(hex(accent))
        .foreground(hex(theme::accent_strong()))
        .hover(hex(theme::tint(accent, theme::HOVERED)))
        .active(hex(theme::tint(accent, theme::PRESSED)));
    // the toolkit would fill it with a fifth of the colour, and draw no outline
    Button::new(id).custom(look).bg(hex(theme::WHITE)).border_1().small()
}

/// Opens a list to choose from.
pub fn dropdown(id: impl Into<ElementId>, cx: &App) -> Button {
    other(id, cx).dropdown_caret(true)
}

/// A small one with nothing around it, for the strips over areas.
pub fn quiet(id: impl Into<ElementId>) -> Button {
    Button::new(id).xsmall().ghost()
}

/// Copies all of `text`: quicker than selecting something long.
pub fn copy(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Button {
    let text = text.into();
    Button::new(id).xsmall().ghost().icon(gpui_kit::component::IconName::Copy).tooltip("Copy").on_click(move |_, _, cx| {
        cx.stop_propagation(); // the row it's on opens and closes
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    })
}
