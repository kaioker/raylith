//! Whether a menu Raylith draws itself is open. The toolkit's menus look after
//! themselves; these close on a press anywhere outside them, and stay closed
//! when that press was on the button that opens them.

use gpui_kit::{ClickEvent, MouseDownEvent, Pixels, Point};

#[derive(Default)]
pub struct Popup {
    open: bool,
    /// where the press that closed it was: its click, if that's on the menu's own button, mustn't open it again
    closed_by: Option<Point<Pixels>>,
}

impl Popup {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
        self.closed_by = None;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.closed_by = None;
    }

    /// A press outside it (`on_mouse_down_out`).
    pub fn pressed_outside(&mut self, ev: &MouseDownEvent) {
        self.open = false;
        self.closed_by = Some(ev.position);
    }

    /// A click on its button: opens it, unless this click's press just closed it.
    /// Whether it opened.
    pub fn clicked(&mut self, ev: &ClickEvent) -> bool {
        let pressed = if let ClickEvent::Mouse(m) = ev { Some(m.down.position) } else { None };
        let was_open = self.open || (pressed.is_some() && pressed == self.closed_by);
        if was_open { self.close() } else { self.open() }
        self.open
    }
}

#[cfg(test)]
mod tests {
    use super::Popup;
    use gpui_kit::{ClickEvent, MouseClickEvent, MouseDownEvent, point, px};

    fn press(x: f32) -> MouseDownEvent {
        MouseDownEvent { position: point(px(x), px(5.)), ..Default::default() }
    }

    fn click(x: f32) -> ClickEvent {
        ClickEvent::Mouse(MouseClickEvent { down: press(x), ..Default::default() })
    }

    #[test]
    fn its_button_opens_and_closes_it() {
        let mut p = Popup::default();
        assert!(p.clicked(&click(10.)));
        // the press reaches the menu first, then the button hears the click
        p.pressed_outside(&press(10.));
        assert!(!p.clicked(&click(10.)), "its own button opened it again");
        assert!(p.clicked(&click(10.)), "the next click opens it");
        p.pressed_outside(&press(300.));
        assert!(!p.is_open());
        assert!(p.clicked(&click(10.)), "closed from elsewhere, its button opens it");
    }

    #[test]
    fn the_keyboard_toggles_it() {
        let mut p = Popup::default();
        assert!(p.clicked(&ClickEvent::default()));
        assert!(!p.clicked(&ClickEvent::default()));
    }
}
