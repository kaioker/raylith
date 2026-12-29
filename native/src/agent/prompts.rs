//! Back to what you asked: the arrows over the conversation go from one of your
//! messages to the next, however much was said in between.

use super::*;

/// Between the top of the view and the message it's gone to.
const ABOVE: Pixels = px(8.);

impl AgentPane {
    /// The rows your messages are in, first to last. Row 0 isn't an item.
    fn prompts(&self) -> impl DoubleEndedIterator<Item = usize> {
        self.items.iter().enumerate().filter(|(_, item)| matches!(item, Item::User { .. })).map(|(i, _)| i + 1)
    }

    /// How far below the top of the view row `row` starts, if it's drawn there.
    fn below_top(&self, row: usize) -> Option<Pixels> {
        self.log.bounds_for_item(row).map(|b| b.top() - self.log.viewport_bounds().top())
    }

    /// Your closest message that starts further up than what you see.
    fn prompt_above(&self) -> Option<usize> {
        let first = self.log.logical_scroll_top().item_ix;
        self.prompts().rev().find(|row| self.below_top(*row).map_or(*row < first, |y| y < px(0.)))
    }

    /// Your next message after the one at the top.
    fn prompt_below(&self) -> Option<usize> {
        let first = self.log.logical_scroll_top().item_ix;
        self.prompts().find(|row| self.below_top(*row).map_or(*row > first, |y| y > ABOVE + px(1.)))
    }

    /// Puts your previous message at the top.
    pub fn previous_prompt(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.prompt_above() {
            self.show_prompt(row, cx);
        }
    }

    /// Puts your next message at the top; after the last, it's back to the end.
    pub fn next_prompt(&mut self, cx: &mut Context<Self>) {
        match self.prompt_below() {
            Some(row) => self.show_prompt(row, cx),
            None => self.jump_to_end(cx),
        }
    }

    fn show_prompt(&mut self, row: usize, cx: &mut Context<Self>) {
        self.glide = None; // or it would go on down to what's new
        self.log.scroll_to(ListOffset { item_ix: row, offset_in_item: px(0.) });
        self.log.scroll_by(-ABOVE);
        cx.notify();
    }

    /// In the strip over the conversation, once you've said something in it.
    pub(super) fn prompt_arrows(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.prompts().next()?;
        let (up, down) = if cfg!(target_os = "macos") { ("⌥↑", "⌥↓") } else { ("Alt+Up", "Alt+Down") };
        let back = buttons::quiet("prompt-up")
            .debug_selector(|| "prompt-up".into())
            .icon(IconName::ArrowUp)
            .label("Your prompt")
            .tooltip(format!("Back to what you asked; again for the one before ({up})"))
            .disabled(self.prompt_above().is_none())
            .on_click(cx.listener(|this, _, _, cx| this.previous_prompt(cx)));
        let on = buttons::quiet("prompt-down")
            .debug_selector(|| "prompt-down".into())
            .icon(IconName::ArrowDown)
            .tooltip(format!("Your next prompt, then the end ({down})"))
            .disabled(self.prompt_below().is_none() && seam::list_left(&self.log) <= px(1.))
            .on_click(cx.listener(|this, _, _, cx| this.next_prompt(cx)));
        Some(h_flex().flex_none().child(back).child(on))
    }
}
