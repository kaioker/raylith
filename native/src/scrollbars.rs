//! Scrollbars: a round handle at the edge of whatever has more to it than fits, there
//! all the time and with no track behind it. Drag it, or click beside it to go there.
//!
//! The toolkit's own (menus, the editor, message boxes) look the same: theme.rs sets
//! their colours and that they stay. These are for the areas Raylith scrolls itself.

use crate::theme::{CARD, WHITE, alpha};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis, ScrollbarHandle};
use gpui_kit::*;

/// For a light area. The last child of a `relative` one, beside what scrolls and not in it.
pub fn light<H: ScrollbarHandle + Clone>(id: impl Into<ElementId>, handle: &H) -> Div {
    over(Scrollbar::vertical(handle).id(id))
}

/// For the dark ones: the explorer and terminals.
pub fn dark<H: ScrollbarHandle + Clone>(id: impl Into<ElementId>, handle: &H) -> Div {
    over(Scrollbar::vertical(handle).id(id).styles(|s| {
        let (rest, held) = (alpha(CARD, 0.4), alpha(WHITE, 0.7));
        s.thumb(|t| t.bg(rest)).thumb_hover(|t| t.bg(held)).thumb_active(|t| t.bg(held))
    }))
}

/// For a light area that scrolls both ways.
pub fn both<H: ScrollbarHandle + Clone>(id: impl Into<ElementId>, handle: &H) -> Div {
    over(Scrollbar::new(handle).id(id).axis(ScrollbarAxis::Both))
}

/// What's in a menu that can be longer than `max_h`: it scrolls, and the menu stays.
pub fn menu_rows(id: &'static str, max_h: Pixels, scroll: &ScrollHandle, rows: Div) -> Div {
    let rows = rows.id(id).max_h(max_h).overflow_y_scroll().track_scroll(scroll);
    div().relative().child(rows).child(light(SharedString::from(format!("{id}-bar")), scroll))
}

fn over(bar: Scrollbar) -> Div {
    div().absolute().inset_0().child(bar.viewport_from_layout())
}
