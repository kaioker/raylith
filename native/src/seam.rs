//! Where two areas of the window meet. One rule for all of them: areas touch,
//! and the one on top casts a shade on the one below. docs/design.md says why.
//!
//! From the bottom up: the terminal, the sheet (the open tab), the explorer,
//! and whatever floats (menus, cards being dragged: `theme::Corners::lift`).

use crate::motion::{self, FLARE, Strip};
use crate::theme::{BLACK, PAGE, alpha, hex};
use gpui_kit::base::{ResizeHandleRenderer, ResizeHandleState};
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::rc::Rc;

/// The lines in the server's colour under the top bar and over the footer.
pub const ACCENT: Pixels = px(2.);
/// How far a shade reaches.
pub const SHADE: Pixels = px(8.);
/// How dark it is right at the edge that casts it.
const DARK: f32 = 0.24;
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

/// How many steps a shade fades out in under a front tab's foot.
const FOOT_STEPS: usize = 8;

/// The shade a strip casts on what scrolls under it: none at the top, all of it
/// once it's `SHADE` further. The last child of a `relative` area.
pub fn scrolled(by: impl Fn(&App) -> Pixels + 'static) -> impl IntoElement {
    scroll_shade(by, None)
}

/// The same under a row of tabs. The front tab is one with the sheet under it, so
/// the shade passes it by, fading out under its feet.
pub fn scrolled_under(by: impl Fn(&App) -> Pixels + 'static, tabs: Rc<RefCell<Strip>>) -> impl IntoElement {
    scroll_shade(by, Some(tabs))
}

fn scroll_shade(by: impl Fn(&App) -> Pixels + 'static, tabs: Option<Rc<RefCell<Strip>>>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let strength = (by(cx) / SHADE).clamp(0., 1.);
            if strength <= 0. {
                return;
            }
            let gap = tabs.as_ref().and_then(|t| t.borrow().front);
            for (left, right, s) in shade_pieces(bounds.left(), bounds.right(), gap) {
                let piece = Bounds::from_corners(point(left, bounds.top()), point(right, bounds.bottom()));
                window.paint_quad(fill(piece, gradient(From::Above, strength * s)));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .w_full()
    .h(SHADE)
}

/// A shade from `left` to `right` as pieces (left, right, strength 0 to 1), around
/// the front tab between `gap`'s sides: none under its body, less and less under its feet.
fn shade_pieces(left: Pixels, right: Pixels, gap: Option<(Pixels, Pixels)>) -> Vec<(Pixels, Pixels, f32)> {
    let Some((l, r)) = gap else { return vec![(left, right, 1.)] };
    let step = px(FLARE) / FOOT_STEPS as f32;
    let mut pieces = vec![(left, l, 1.), (r, right, 1.)];
    for k in 0..FOOT_STEPS {
        let s = 1. - (k + 1) as f32 / (FOOT_STEPS + 1) as f32;
        pieces.push((l + step * k as f32, l + step * (k + 1) as f32, s));
        pieces.push((r - step * (k + 1) as f32, r - step * k as f32, s));
    }
    pieces.into_iter().map(|(a, b, s)| (a.max(left), b.min(right), s)).filter(|(a, b, _)| b > a).collect()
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

/// A line between two parts of one card. Between areas there are no lines.
pub fn hairline(d: Div) -> Div {
    d.border_b_1().border_color(hex(PAGE))
}

#[cfg(test)]
mod tests {
    use super::{FOOT_STEPS, shade_pieces};
    use crate::motion::FLARE;
    use gpui_kit::px;

    #[test]
    fn the_shade_passes_the_front_tab_by() {
        assert_eq!(shade_pieces(px(0.), px(500.), None), vec![(px(0.), px(500.), 1.)]);
        let pieces = shade_pieces(px(0.), px(500.), Some((px(100.), px(260.))));
        let full: Vec<_> = pieces.iter().filter(|p| p.2 == 1.).map(|p| (p.0, p.1)).collect();
        assert_eq!(full, [(px(0.), px(100.)), (px(260.), px(500.))]);
        assert_eq!(pieces.len(), 2 + 2 * FOOT_STEPS, "a fading foot each side");
        assert!(pieces.iter().all(|p| p.0 < px(100. + FLARE) || p.1 > px(260. - FLARE)), "nothing under the tab's body");
        // a tab standing on the area's edge has no foot inside it there
        let edge = shade_pieces(px(0.), px(250.), Some((px(-8.), px(133.))));
        assert!(edge.iter().all(|p| p.0 >= px(0.)) && edge.iter().any(|p| p.0 == px(133.)), "{edge:?}");
    }
}
