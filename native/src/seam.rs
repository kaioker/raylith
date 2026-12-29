//! Where two areas of the window meet. One rule for all of them: areas touch,
//! and the one on top casts a shade on the one below. docs/design.md says why.
//!
//! From the bottom up: the terminal, the sheet (the open tab), the explorer,
//! and whatever floats (menus, cards being dragged: `theme::Corners::lift`).

use crate::motion;
use crate::theme::{BLACK, CHROME, PAGE, alpha, hex};
use gpui_kit::base::{ResizeHandleRenderer, ResizeHandleState};
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

/// The lines in the server's colour under the top bar and over the footer.
pub const ACCENT: Pixels = px(2.);
/// How far a shade reaches.
pub const SHADE: Pixels = px(8.);
/// How dark it is right at the edge that casts it.
const DARK: f32 = 0.12; // halved: shadows stay quiet
/// The strip under the tabs that says what the tab shows.
pub const STRIP_H: Pixels = px(36.);

/// One of the window's two accent lines.
pub fn accent(color: u32) -> Div {
    div().flex_none().w_full().h(ACCENT).bg(hex(color))
}

/// A strip's layout, in the colour of what it's about.
pub fn strip(ground: u32) -> Div {
    h_flex().h(STRIP_H).flex_none().px_3().gap_3().bg(hex(ground)).text_sm()
}

/// The side the area on top is on.
#[derive(Clone, Copy)]
pub enum From {
    Above,
    Left,
}

/// A shade's colours, `strength` 0 to 1.
fn gradient(from: From, strength: f32) -> Background {
    let angle = match from {
        From::Above => 180.,
        From::Left => 90.,
    };
    linear_gradient(angle, linear_color_stop(alpha(BLACK, DARK * strength), 0.), linear_color_stop(alpha(BLACK, 0.), 1.))
}

/// The shade on an area from the one on top of it. Make it the last child of
/// the lower one, which has to be `relative`.
pub fn shade(from: From) -> Div {
    let strip = div().absolute().top_0().left_0().bg(gradient(from, 1.));
    match from {
        From::Above => strip.right_0().h(SHADE),
        From::Left => strip.bottom_0().w(SHADE),
    }
}

/// The shade a strip casts on what scrolls under it: none at the top, all of it
/// once it's `SHADE` further. The last child of a `relative` area. Not under tabs:
/// the front one is one with its page, which stands over the others.
pub fn scrolled(by: impl Fn(&App) -> Pixels + 'static) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let strength = (by(cx) / SHADE).clamp(0., 1.);
            if strength > 0. {
                window.paint_quad(fill(bounds, gradient(From::Above, strength)));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .w_full()
    .h(SHADE)
}

/// How far up a list's end fades.
const FADE: Pixels = px(32.);

/// Fades what a list has further down into the `ground` below it, so it reads as going
/// on and not as cut off; nothing at the list's end. The last child of a `relative` area.
pub fn more_below(list: ListState, ground: u32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let strength = (list_left(&list) / FADE).clamp(0., 1.);
            if strength > 0. {
                let fade = linear_gradient(180., linear_color_stop(alpha(ground, 0.), 0.), linear_color_stop(alpha(ground, strength), 1.));
                window.paint_quad(fill(bounds, fade));
            }
        },
    )
    .absolute()
    .bottom_0()
    .left_0()
    .w_full()
    .h(FADE)
}

/// How much of a list is further down.
pub fn list_left(list: &ListState) -> Pixels {
    (list.max_offset_for_scrollbar().y + list.scroll_px_offset_for_scrollbar().y).max(px(0.))
}

/// How far a list is scrolled, as far as a shade cares.
pub fn list_scroll(list: &ListState) -> Pixels {
    let top = list.logical_scroll_top();
    if top.item_ix > 0 { SHADE } else { top.offset_in_item }
}

/// A divider you can drag: nothing to see until the pointer is on it, then a
/// line in the server's colour.
pub fn handle(color: u32) -> ResizeHandleRenderer {
    Rc::new(move |handle, window, cx| {
        let on = handle.state() != ResizeHandleState::Idle;
        let seen = motion::ease("seam-handle", on, window, cx);
        let line = div().flex_none().bg(hex(color)).opacity(seen);
        let across = handle.axis() == Axis::Horizontal;
        // the handle's own room is 1 px; the line lies over both sides of it
        let line = if across { line.w(ACCENT).h_full().ml(px(-1.)) } else { line.h(ACCENT).w_full().mt(px(-1.)) };
        let room = div().flex_none().flex().map(|d| if across { d.w(px(1.)).h_full() } else { d.h(px(1.)).w_full() });
        Some(room.child(line).into_any_element())
    })
}

/// Between two terminals side by side, parts of one dark area with nothing else to
/// tell them apart. The last child of the right one, which has to be `relative`.
pub fn between() -> Div {
    div().absolute().left_0().top_0().bottom_0().w(px(1.)).bg(hex(CHROME))
}

/// A line between two parts of one card. Between areas there are no lines.
pub fn hairline(d: Div) -> Div {
    d.border_b_1().border_color(hex(PAGE))
}
