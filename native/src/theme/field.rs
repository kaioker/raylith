//! A box to type in, whose hint can't be taken for something typed.

use super::{HINT, hex};
use gpui_kit::component::Theme;
use gpui_kit::*;

/// An input. The toolkit writes hints in the grey of its quiet text, which has to be
/// readable in menus and diffs too: here it's `HINT`, while the input says how it looks.
pub struct Field(AnyElement);

pub fn field(input: impl IntoElement) -> Field {
    Field(input.into_any_element())
}

impl Element for Field {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        // not Theme::update, which would repaint every window, forever
        let was = std::mem::replace(&mut Theme::global_mut(cx).colors.muted_foreground, hex(HINT));
        let id = self.0.request_layout(window, cx);
        Theme::global_mut(cx).colors.muted_foreground = was;
        (id, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.0.prepaint(window, cx);
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.0.paint(window, cx);
    }
}
