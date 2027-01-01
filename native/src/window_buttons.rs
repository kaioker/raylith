//! Minimize, maximize and close, at the end of the top bar. On macOS they're the system's.
//! gpui-kit has some too, but theirs turn dark on the dark bar under the pointer, and on
//! Linux their close doesn't ask about files that aren't saved.

use crate::{menus::CloseWindow, theme};
use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

#[derive(Clone, Copy, PartialEq)]
enum What {
    Minimize,
    Maximize,
    Close,
}

#[derive(IntoElement)]
pub struct WindowButtons;

/// For tests and pictures on a Mac: as on Linux.
#[cfg(test)]
pub struct Always;
#[cfg(test)]
impl Global for Always {}

/// Whether the window draws them itself: always on Windows, on Linux unless the desktop
/// puts a title bar of its own above ours.
fn ours(window: &Window, _cx: &App) -> bool {
    #[cfg(test)]
    if _cx.has_global::<Always>() {
        return true;
    }
    match std::env::consts::OS {
        "macos" => false,
        "windows" => true,
        _ => matches!(window.window_decorations(), Decorations::Client { .. }),
    }
}

impl RenderOnce for WindowButtons {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let row = div().flex().flex_none().h_full();
        if !ours(window, cx) {
            return row;
        }
        let can = window.window_controls(); // a tiling desktop may do neither
        row.children(can.minimize.then(|| button(What::Minimize, window)))
            .children(can.maximize.then(|| button(What::Maximize, window)))
            .child(button(What::Close, window))
    }
}

fn button(what: What, window: &Window) -> impl IntoElement {
    let (id, icon, area) = match what {
        What::Minimize => ("minimize", IconName::WindowMinimize, WindowControlArea::Min),
        What::Maximize if window.is_maximized() => ("restore", IconName::WindowRestore, WindowControlArea::Max),
        What::Maximize => ("maximize", IconName::WindowMaximize, WindowControlArea::Max),
        What::Close => ("close", IconName::WindowClose, WindowControlArea::Close),
    };
    let under = if what == What::Close { theme::hex(theme::DANGER) } else { theme::alpha(theme::WHITE, 0.16) };
    div()
        .id(id)
        .debug_selector(move || format!("window-{id}"))
        .flex()
        .items_center()
        .justify_center()
        .w(px(42.))
        .h_full()
        .text_color(theme::hex(theme::WHITE))
        .hover(move |s| s.bg(under))
        // Windows does what the area is for by itself, snapping to a side included
        .when(cfg!(windows), |d| d.window_control_area(area))
        .when(!cfg!(windows), |d| {
            d.on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default(); // or the bar would start moving the window
                cx.stop_propagation();
            })
            .on_click(move |_, window, cx| match what {
                What::Minimize => window.minimize_window(),
                What::Maximize => window.zoom_window(),
                What::Close => window.dispatch_action(Box::new(CloseWindow), cx),
            })
        })
        .child(Icon::new(icon).small())
}
