//! Where the window was when you last moved or sized it, so Raylith opens there again
//! (window.json, next to state.json). It always fits the monitor it opens on: a smaller
//! one, or another when the one it was on is gone.

use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// A window's place, on its monitor: GPUI's coordinates start at each monitor's own corner on macOS.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Place {
    /// the monitor, by an id that lasts across restarts
    #[serde(default)]
    display: Option<String>,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    #[serde(default)]
    maximized: bool,
    #[serde(default)]
    fullscreen: bool,
}

/// The first time, before there's a place to go back to.
const SIZE: Size<Pixels> = size(px(1440.), px(900.));
/// Each window opened over another is this much further down and right.
const STEP: f32 = 32.;

#[derive(Default)]
struct Last {
    place: Option<Place>,
    /// waits until you've stopped dragging
    _saving: Option<Task<()>>,
}
impl Global for Last {}

fn path() -> std::path::PathBuf {
    crate::store::path().with_file_name("window.json")
}

pub fn init(cx: &mut App) {
    let place = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok());
    cx.set_global(Last { place, _saving: None });
    // moved, then quit at once
    cx.on_app_quit(|cx| {
        save(cx);
        async {}
    })
    .detach();
}

fn save(cx: &App) {
    if let Some(p) = cx.try_global::<Last>().and_then(|l| l.place.as_ref()) {
        crate::store::write(&path(), p);
    }
}

/// Remembers where this window goes from now on. Where it opened isn't news: a window
/// made smaller to fit a small monitor is its old size again on the large one.
pub fn track<T: 'static>(window: &mut Window, cx: &mut Context<T>) -> Subscription {
    let mut was = window.window_bounds();
    cx.observe_window_bounds(window, move |_, window, cx| {
        let now = window.window_bounds();
        if now == was {
            return;
        }
        was = now;
        let b = now.get_bounds();
        let place = Place {
            display: window.display(cx).and_then(|d| d.uuid().ok()).map(|id| id.to_string()),
            x: b.origin.x.into(),
            y: b.origin.y.into(),
            width: b.size.width.into(),
            height: b.size.height.into(),
            maximized: matches!(now, WindowBounds::Maximized(_)),
            fullscreen: matches!(now, WindowBounds::Fullscreen(_)),
        };
        let saving = cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            cx.update(|cx| save(cx));
        });
        cx.set_global(Last { place: Some(place), _saving: Some(saving) });
    })
}

/// Where the next window opens, and on which monitor.
pub fn next(cx: &App) -> (WindowBounds, Option<DisplayId>) {
    let others = cx.windows().len();
    let place = cx.try_global::<Last>().and_then(|l| l.place.clone());
    let displays = cx.displays();
    let its = place.as_ref().and_then(|p| p.display.as_ref()).and_then(|id| displays.iter().find(|d| d.uuid().is_ok_and(|u| u.to_string() == *id)).cloned());
    let there = its.is_some();
    let Some(display) = its.or_else(|| cx.primary_display()) else {
        return (WindowBounds::centered(None, SIZE, cx), None); // a system that doesn't say
    };
    let room = display.visible_bounds();
    let step = px(STEP * others as f32);
    let bounds = match &place {
        Some(p) => {
            let size = size(px(p.width), px(p.height));
            fit(there.then(|| point(px(p.x) + step, px(p.y) + step)), size, room)
        }
        None => fit(None, SIZE, room),
    };
    let bounds = match place {
        // the second window of a full screen one is a window
        Some(p) if p.fullscreen && others == 0 => WindowBounds::Fullscreen(bounds),
        Some(p) if p.maximized && others == 0 => WindowBounds::Maximized(bounds),
        _ => WindowBounds::Windowed(bounds),
    };
    (bounds, Some(display.id()))
}

/// A window of `want` that's all inside `room` (a monitor without its menu bar and dock):
/// at `at`, or as near as it goes; in the middle without one.
fn fit(at: Option<Point<Pixels>>, want: Size<Pixels>, room: Bounds<Pixels>) -> Bounds<Pixels> {
    let size = want.min(&room.size);
    let end = room.bottom_right() - point(size.width, size.height);
    let at = at.map_or_else(|| room.center() - point(size.width / 2., size.height / 2.), |at| at.min(&end).max(&room.origin));
    Bounds { origin: at, size }
}

#[cfg(test)]
mod tests {
    use super::{Last, fit, init, next, track};
    use gpui_kit::{Bounds, IntoElement, Pixels, Render, Subscription, WindowBounds, div, point, px, size};

    fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
    }

    #[test]
    fn a_window_stays_on_the_monitor() {
        let room = b(0., 25., 1440., 800.); // under a menu bar, over a dock
        let at = |r: Bounds<Pixels>| fit(Some(r.origin), r.size, room);
        assert_eq!(at(b(100., 60., 1000., 700.)), b(100., 60., 1000., 700.), "it fits: just there");
        assert_eq!(at(b(900., 400., 1000., 700.)), b(440., 125., 1000., 700.), "off the edge: moved in");
        assert_eq!(at(b(-300., 0., 1000., 700.)), b(0., 25., 1000., 700.));
        assert_eq!(at(b(200., 200., 2560., 1400.)), room, "too large: all there is");
        assert_eq!(fit(None, size(px(1000.), px(600.)), room), b(220., 125., 1000., 600.), "the monitor's gone: in the middle");
    }

    struct Blank(#[allow(dead_code)] Subscription);
    impl Render for Blank {
        fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[test]
    #[ignore]
    fn a_window_opens_the_size_it_was() {
        let _ = std::fs::remove_file(super::path());
        let mut cx = crate::testkit::ui_app();
        cx.update(init);
        let first = cx.update(|cx| next(cx).0);
        let w = cx.add_window(|window, cx| Blank(track(window, cx)));
        let vcx = gpui::VisualTestContext::from_window(w.into(), &cx);
        vcx.simulate_resize(size(px(1100.), px(700.)));
        vcx.run_until_parked();
        assert!(!super::path().exists(), "written while it's still being dragged");
        vcx.executor().advance_clock(std::time::Duration::from_secs(1));
        vcx.run_until_parked();
        assert!(super::path().exists(), "never written");
        // as after a restart
        cx.update(|cx| {
            cx.set_global(Last::default());
            assert_eq!(cx.windows().len(), 1);
            init(cx);
            let (now, display) = next(cx);
            assert_ne!(now, first);
            assert!(matches!(now, WindowBounds::Windowed(b) if b.size == size(px(1100.), px(700.))), "{now:?}");
            assert!(display.is_some());
        });
    }
}
