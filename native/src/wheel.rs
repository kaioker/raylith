//! Smooth mouse-wheel scrolling, everywhere at once. A wheel reports whole
//! notches and GPUI jumps the view by each; trackpads send pixels and are
//! smooth already. `layer` catches a window's notches before any pane sees
//! them and hands the same distance on as pixels, over the next few frames.
//! `ScrollBox` is for a scroll area inside another one, so that only one moves.

use gpui_kit::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How quickly a notch arrives: 63% after this long, 95% after three times it.
const EASE: Duration = Duration::from_millis(45);

/// One window's wheel movement that the panes haven't been given yet.
#[derive(Clone, Default)]
pub struct Wheel(Rc<RefCell<Glide>>);

#[derive(Default)]
struct Glide {
    left: Point<Pixels>,
    modifiers: Modifiers,
    /// when the last part went out; None while nothing is moving
    last: Option<Instant>,
}

impl Glide {
    /// Adds a notch. Turning the wheel back drops what was still to come.
    fn push(&mut self, delta: Point<Pixels>) {
        self.left.x = join(self.left.x, delta.x);
        self.left.y = join(self.left.y, delta.y);
    }

    /// The part to move now, `dt` after the last one, in whole screen pixels.
    fn take(&mut self, dt: Duration, scale: f32) -> Point<Pixels> {
        let share = 1. - (-dt.as_secs_f32() / EASE.as_secs_f32()).exp();
        let part = point(portion(self.left.x, share, scale), portion(self.left.y, share, scale));
        self.left -= part;
        part
    }

    fn done(&self) -> bool {
        self.left == Point::default()
    }
}

fn join(left: Pixels, delta: Pixels) -> Pixels {
    let turned = f32::from(left) * f32::from(delta) < 0.;
    if turned { delta } else { left + delta }
}

/// `share` of `left`, rounded to the screen's pixels: at least one, so a glide
/// always ends, and never more than there is.
pub fn portion(left: Pixels, share: f32, scale: f32) -> Pixels {
    let device = f32::from(left) * scale;
    if device.abs() <= 1. {
        return left;
    }
    let part = (device.abs() * share).round().clamp(1., device.abs());
    px(part.copysign(device) / scale)
}

/// Put this first in a window's root: it draws nothing and only listens.
pub fn layer(wheel: &Wheel) -> impl IntoElement + use<> {
    let wheel = wheel.clone();
    canvas(|_, _, _| {}, move |_, (), window, _| {
        window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && !ev.delta.precise() && !cx.reduce_motion() {
                cx.stop_propagation();
                wheel.notch(ev, window);
            }
        });
    })
    .absolute()
    .size_0()
}

impl Wheel {
    fn notch(&self, ev: &ScrollEvent, window: &mut Window) {
        let mut glide = self.0.borrow_mut();
        glide.push(ev.delta.pixel_delta(window.line_height()));
        glide.modifiers = ev.modifiers;
        if glide.last.is_none() && !glide.done() {
            glide.last = Some(Instant::now());
            self.next(window);
        }
    }

    fn next(&self, window: &Window) {
        let wheel = self.clone();
        window.on_next_frame(move |window, cx| wheel.step(window, cx));
    }

    /// One frame of the glide: scrolls whatever is under the pointer.
    fn step(&self, window: &mut Window, cx: &mut App) {
        let (part, modifiers) = {
            let mut glide = self.0.borrow_mut();
            let now = Instant::now();
            let dt = glide.last.map_or(Duration::ZERO, |t| now - t);
            let part = glide.take(dt, window.scale_factor());
            glide.last = (!glide.done()).then_some(now);
            (part, glide.modifiers)
        };
        // not borrowed here: the panes' own handlers run inside
        let ev = ScrollEvent { position: window.mouse_position(), delta: ScrollDelta::Pixels(part), modifiers, ..Default::default() };
        window.dispatch_event(PlatformInput::Scroll(ev), cx);
        if self.0.borrow().last.is_some() {
            self.next(window);
        }
    }
}

/// A box up to `max_h` tall that scrolls inside another scroll area. GPUI
/// scrolls both at once; here the outer one only moves when this one can't.
#[derive(IntoElement)]
pub struct ScrollBox {
    id: ElementId,
    max_h: Pixels,
    content: AnyElement,
}

impl ScrollBox {
    pub fn new(id: impl Into<ElementId>, max_h: Pixels, content: impl IntoElement) -> Self {
        Self { id: id.into(), max_h, content: content.into_any_element() }
    }
}

impl RenderOnce for ScrollBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = window.use_keyed_state(self.id.clone(), cx, |_, _| ScrollHandle::new()).read(cx).clone();
        let bar = crate::scrollbars::light((self.id.clone(), "bar"), &handle);
        let inner = div().id(self.id).max_h(self.max_h).overflow_y_scroll().track_scroll(&handle).pr(px(10.)).child(self.content);
        // this wrapper hears the event after `inner` has moved, and before what is around it
        div()
            .on_scroll(move |ev, window, cx| {
                let dy = ev.delta.pixel_delta(window.line_height()).y;
                if could_move(handle.offset().y - dy, handle.max_offset().y, dy) {
                    cx.stop_propagation();
                }
            })
            .relative()
            .child(inner)
            .child(bar)
    }
}

/// Whether something scrolled to `offset` (0 to -max) had room to move by `dy`.
fn could_move(offset: Pixels, max: Pixels, dy: Pixels) -> bool {
    if dy > px(0.) { offset < px(0.) } else { dy < px(0.) && -offset < max }
}

#[cfg(test)]
mod tests {
    // by name: gpui_kit::* would bring its own `test` macro
    use super::{Glide, could_move};
    use gpui_kit::{point, px};
    use std::time::Duration;

    const FRAME: Duration = Duration::from_millis(16);

    /// Every part of a glide, on a 2x screen.
    fn parts(glide: &mut Glide) -> Vec<f32> {
        let mut out = Vec::new();
        while !glide.done() {
            out.push(f32::from(glide.take(FRAME, 2.).y));
            assert!(out.len() < 100, "the glide never ends: {out:?}");
        }
        out
    }

    #[test]
    fn a_notch_arrives_whole_and_eased() {
        let mut glide = Glide::default();
        glide.push(point(px(0.), px(-78.)));
        let parts = parts(&mut glide);
        assert_eq!(parts.iter().sum::<f32>(), -78.);
        assert!(parts.len() > 5 && parts.len() < 25, "{parts:?}");
        assert!(parts.iter().all(|p| *p < 0. && *p > -30.), "{parts:?}");
        assert!(parts.windows(2).all(|w| w[0] <= w[1]), "slows down: {parts:?}");
    }

    #[test]
    fn an_inner_box_hands_on_what_it_cannot_scroll() {
        let (up, down) = (px(5.), px(-5.));
        assert!(!could_move(px(0.), px(100.), up) && could_move(px(0.), px(100.), down));
        assert!(could_move(px(-100.), px(100.), up) && !could_move(px(-100.), px(100.), down));
        assert!(!could_move(px(0.), px(0.), up) && !could_move(px(0.), px(0.), down));
    }

    #[test]
    fn notches_add_up_and_turning_back_is_immediate() {
        let mut glide = Glide::default();
        glide.push(point(px(0.), px(-50.)));
        glide.push(point(px(0.), px(-50.)));
        assert_eq!(glide.left.y, px(-100.));
        glide.push(point(px(0.), px(20.)));
        assert_eq!(glide.left.y, px(20.));
        // a frame with no time passed still moves, so it can't hang
        assert_eq!(glide.take(Duration::ZERO, 2.).y, px(0.5));
    }
}
