//! The conversation follows its end as messages come in, and glides there rather
//! than jumping: the list is held where it is while it grows, then brought down over
//! the next frames. Scrolling up stops it; scrolling back to the end starts it again.
//!
//! An answer is followed until its first line is at the top, and then left there to be
//! read while the rest is written. Should it turn out to be a remark on the way, the
//! next thing Claude does is followed again.

use super::*;
use std::time::Duration;

/// How quickly it gets there: 63% after this long, 95% after three times it.
const EASE: Duration = Duration::from_millis(90);

/// Between the top of the view and an answer that's held there.
const ABOVE: Pixels = px(8.);
/// How far up you have to be for the button back down.
const AWAY: Pixels = px(80.);

/// It's following; where the last frame left it, and when.
pub(super) struct Glide {
    at: ListOffset,
    last: Instant,
}

/// How far there is to go: to the end, or until the `answer` is at the top.
fn way(log: &ListState, answer: Option<usize>) -> Pixels {
    let left = seam::list_left(log);
    let Some(row) = answer else { return left };
    if is_above(log, row) {
        return px(0.);
    }
    // a row that's only just come, or is far below, hasn't been measured: it's no higher
    // than the end of the last one that has, and going there gets more of them measured
    let first = log.logical_scroll_top().item_ix;
    let top = log.bounds_for_item(row).map(|b| b.top()).or_else(|| (first..row).rev().find_map(|i| log.bounds_for_item(i)).map(|b| b.bottom()));
    top.map_or(left, |top| left.min((top - log.viewport_bounds().top() - ABOVE).max(px(0.))))
}

/// Row `row` starts above the view.
fn is_above(log: &ListState, row: usize) -> bool {
    row < log.logical_scroll_top().item_ix || log.bounds_for_item(row).is_some_and(|b| b.top() < log.viewport_bounds().top())
}

impl AgentPane {
    /// The view keeps to the end, or is on its way there.
    pub(super) fn follows(&self) -> bool {
        self.glide.is_some() || self.log.is_following_tail()
    }

    /// To the end from wherever it is: at once, unless it's following already.
    pub(super) fn follow(&mut self) {
        if self.glide.is_none() {
            self.log.set_follow_mode(FollowMode::Tail);
        }
    }

    /// The row of the answer Claude is giving or has given, if it's the last thing here
    /// and you haven't gone past it.
    fn answer_row(&self) -> Option<usize> {
        let mut first = None;
        for (i, item) in self.items.iter().enumerate().rev() {
            match item {
                Item::Assistant { .. } => first = Some(i + 1), // row 0 isn't an item
                Item::TurnEnd(_) | Item::Note(_) if first.is_none() => {}
                _ => break,
            }
        }
        first.filter(|row| self.past_answer != Some(*row))
    }

    /// Back to the end, wherever you've scrolled to: the last stretch of it glides.
    pub(super) fn jump_to_end(&mut self, cx: &mut Context<Self>) {
        self.past_answer = self.answer_row().or(self.past_answer);
        if cx.reduce_motion() {
            self.follow();
        } else {
            let (left, view) = (seam::list_left(&self.log), self.log.viewport_bounds().size.height);
            self.log.scroll_by((left - view * 0.5).max(px(0.)));
            self.glide = Some(Glide { at: self.log.logical_scroll_top(), last: cx.background_executor().now() });
        }
        cx.notify();
    }

    /// Over the bottom of the conversation while you're further up in it.
    pub(super) fn jump_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let on_the_way = self.log.is_following_tail() || self.glide.is_some() && way(&self.log, self.answer_row()) > px(0.5);
        if on_the_way || seam::list_left(&self.log) < AWAY {
            return None;
        }
        let color = crate::servers::color(&self.server, cx);
        let button = h_flex()
            .id("jump-to-end")
            .debug_selector(|| "jump-to-end".into())
            .occlude()
            .h_6()
            .gap_1()
            .px_2()
            .lift()
            .round() // the main button's shape, floating
            .bg(hex(color))
            .text_color(hex(theme::WHITE))
            .text_sm()
            .cursor_pointer()
            .child(motion::glow(alpha(theme::BLACK, 0.15), theme::RADIUS))
            .child(Icon::new(IconName::ArrowDown).size(px(14.)))
            .child("Jump to current")
            .on_click(cx.listener(|this, _, _, cx| this.jump_to_end(cx)));
        // the row it's in lets clicks through on either side of it
        let row = div().absolute().bottom(px(10.)).left_0().right_0().flex().justify_center().child(button);
        Some(motion::fade(row, "jump-in").into_any_element())
    }

    /// Before each frame: one step closer to the end.
    pub(super) fn glide_on(&mut self, window: &Window, cx: &App) {
        if self.replaying || cx.reduce_motion() {
            if self.glide.take().is_some() {
                self.log.set_follow_mode(FollowMode::Tail);
            }
            return;
        }
        let now = cx.background_executor().now();
        let left = seam::list_left(&self.log);
        let answer = self.answer_row();
        if self.log.is_following_tail() {
            // there: held, so that what comes next doesn't make it jump. The list
            // goes back to following by itself when nothing does.
            self.log.scroll_by(left);
            self.log.pause_following_tail();
            if let Some(row) = self.answer_row()
                && is_above(&self.log, row)
            {
                self.past_answer = Some(row); // you're at the end of a long one: keep to that
            }
            self.glide = Some(Glide { at: self.log.logical_scroll_top(), last: now });
            return;
        }
        let Some(glide) = &mut self.glide else { return };
        let top = self.log.logical_scroll_top();
        if top.item_ix < glide.at.item_ix || (top.item_ix == glide.at.item_ix && top.offset_in_item < glide.at.offset_in_item - px(0.5)) {
            self.glide = None; // you scrolled up
            return;
        }
        let mut way = way(&self.log, answer);
        let view = self.log.viewport_bounds().size.height;
        if way > view {
            // more than a screenful isn't worth watching: only the last of it glides
            self.log.scroll_by(way - view);
            way = view;
        }
        let share = 1. - (-now.saturating_duration_since(glide.last).as_secs_f32() / EASE.as_secs_f32()).exp();
        self.log.scroll_by(crate::wheel::portion(way, share, window.scale_factor()));
        *glide = Glide { at: self.log.logical_scroll_top(), last: now };
    }

    /// Has the next frame come while there's still some way to go. After the list, so
    /// it knows how tall that is now.
    pub(super) fn keep_gliding(&self) -> impl IntoElement + use<> {
        let (gliding, log, answer) = (self.glide.is_some(), self.log.clone(), self.answer_row());
        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                if gliding && !log.is_following_tail() && way(&log, answer) > px(0.) {
                    window.request_animation_frame();
                }
            },
        )
        .absolute()
        .size_0()
    }
}
