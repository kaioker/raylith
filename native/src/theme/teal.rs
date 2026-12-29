//! Raylith's own accent inside a server's window.

use super::{TEAL, with_accent};
use gpui_kit::*;

/// Something of Raylith's own in a server's window: teal, menus it opens and all.
pub struct Teal(AnyElement);

pub fn teal(e: impl IntoElement) -> Teal {
    Teal(e.into_any_element())
}

impl Element for Teal {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (with_accent(TEAL, cx, |cx| self.0.request_layout(window, cx)), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        with_accent(TEAL, cx, |cx| self.0.prepaint(window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        with_accent(TEAL, cx, |cx| self.0.paint(window, cx));
    }
}
