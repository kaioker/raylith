//! The sign in the message box's title while the agent is at work: a spinner and for
//! how long; amber once it waits for you. What it's doing is in the pane's top bar. It's where you look
//! when you wonder, and it doesn't scroll away with the messages.

use super::*;
use std::time::Duration;

/// How a tool at work is put; one that isn't here goes by its own name.
const DOING: [(&str, &str); 13] = [
    ("Bash", "Running"),
    ("Read", "Reading"),
    ("Edit", "Editing"),
    ("MultiEdit", "Editing"),
    ("NotebookEdit", "Editing"),
    ("Write", "Writing"),
    ("Delete", "Deleting"),
    ("Image", "Drawing"),
    ("List", "Looking in"),
    ("Grep", "Searching for"),
    ("Glob", "Looking for"),
    ("WebFetch", "Reading"),
    ("WebSearch", "Searching the web for"),
];

/// 75 s as "1:15".
fn clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

impl AgentPane {
    /// A conversation's news.
    pub(super) fn take_session(&mut self, s: SessionInfo) {
        self.note_turn(&s);
        if self.current.as_ref() == Some(&s.sid) {
            self.landing = None; // it says which are unread
        }
        self.sessions.insert(s.sid.clone(), s);
    }

    /// When its turn began: the host says, so a window opened since has it too. (An older
    /// daemon doesn't, and then only a turn seen beginning has a clock: a wrong one is worse.)
    fn note_turn(&mut self, s: &SessionInfo) {
        let was_idle = self.sessions.get(&s.sid).is_some_and(|old| !old.busy);
        if !s.busy {
            self.began.remove(&s.sid);
        } else if s.busy_ms > 0 {
            let Some(began) = Instant::now().checked_sub(Duration::from_millis(s.busy_ms)) else { return };
            // the same turn keeps its clock: the news takes a different while each time
            let known = self.began.get(&s.sid).is_some_and(|t| t.max(&began).duration_since(*t.min(&began)) < Duration::from_secs(2));
            if !known {
                self.began.insert(s.sid.clone(), began);
            }
        } else if was_idle {
            self.began.insert(s.sid.clone(), Instant::now());
        }
    }

    /// What the agent is doing this moment, as far as the conversation says.
    pub fn doing(&self) -> String {
        if self.live_thinking.is_some() {
            return "Thinking".into();
        }
        if self.live_text.is_some() {
            return "Writing its answer".into();
        }
        let turn = self.items.iter().rev().take_while(|i| !matches!(i, Item::User { .. } | Item::TurnEnd(_)));
        let Some((name, summary)) = turn.into_iter().find_map(|i| if let Item::Tool { name, summary, result: None, .. } = i { Some((name, summary)) } else { None }) else {
            return String::new();
        };
        let verb = DOING.iter().find(|(tool, _)| tool == name).map_or(name.as_str(), |(_, verb)| verb);
        clip(&format!("{verb} {summary}"), 160)
    }

    /// Has the sign's clock go on: one more second, while there's a clock on screen.
    pub(super) fn keep_time(&mut self, cx: &mut Context<Self>) {
        let ticking = self.state() == State::Busy && self.current.as_ref().is_some_and(|sid| self.began.contains_key(sid));
        if !ticking || self.tick.is_some() {
            return;
        }
        self.tick = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            // a pane that's gone has no clock
            let _ = this.update(cx, |this, cx| {
                this.tick = None;
                cx.notify();
            });
        }));
    }

    /// A turn in a conversation that's only here: nothing reaches the host.
    #[cfg(test)]
    pub fn pretend_turn(&mut self, state: State, cx: &mut Context<Self>) {
        if self.current.is_none() {
            self.current = Some("pretend".into());
            self.sessions.insert("pretend".into(), SessionInfo { sid: "pretend".into(), ..Default::default() });
        }
        self.on_event("agent.status".into(), json!({ "sid": "pretend", "busy": state != State::Idle, "waiting": state == State::Waiting }), cx);
    }

    /// You said `texts`, and the agent has picked up the first `read` of them.
    #[cfg(test)]
    pub fn pretend_queue(&mut self, texts: &[&str], read: usize, ran: Duration, cx: &mut Context<Self>) {
        self.pretend_turn(State::Busy, cx);
        for (n, text) in texts.iter().enumerate() {
            self.apply("agent.user", json!({ "text": text, "n": n + 100 }));
        }
        let unread: Vec<usize> = (read..texts.len()).map(|n| n + 100).collect();
        self.on_event("agent.status".into(), json!({ "sid": self.current, "busy": true, "busyMs": ran.as_millis() as u64, "unread": unread }), cx);
        cx.notify();
    }

    /// For how long the turn's been going, as the box's title says.
    #[cfg(test)]
    pub fn ran(&self) -> Option<Duration> {
        self.began.get(self.current.as_ref()?).map(|t| t.elapsed())
    }

    /// A command of its that's running.
    #[cfg(test)]
    pub fn pretend_command(&mut self, command: &str, cx: &mut Context<Self>) {
        self.items.push(Item::Tool { name: "Bash".into(), summary: command.into(), detail: command.into(), result: None, open: false, file: None });
        cx.notify();
    }

    /// Scrolls the conversation, as the wheel would.
    #[cfg(test)]
    pub fn scroll_log(&mut self, by: f32, cx: &mut Context<Self>) {
        self.log.scroll_by(px(by));
        cx.notify();
    }

    /// On the right of the message box's title, over the server's color.
    pub(super) fn working_sign(&self) -> Option<AnyElement> {
        let state = self.state();
        let sign = h_flex().debug_selector(|| "working".into()).min_w_0().max_w(relative(0.65)).gap_1p5();
        let sign = match state {
            State::Idle => return None,
            // a ground of its own: this one wants you
            State::Waiting => sign
                .px_2()
                .round_sm()
                .bg(hex(theme::WARNING_SOFT))
                .text_color(hex(theme::WARNING_STRONG))
                .child(Icon::new(IconName::Bot).size(px(14.)).flex_none())
                .child(div().min_w_0().truncate().font_weight(FontWeight::BOLD).child(format!("{} is waiting for your answer", self.who()))),
            State::Busy => {
                let time = self.current.as_ref().and_then(|sid| self.began.get(sid)).map(|t| clock(t.elapsed().as_secs()));
                sign.child(motion::spinner(hex(theme::WHITE), px(14.)))
                    .children(time.map(|t| div().flex_none().text_xs().child(t)))
            }
        };
        Some(motion::fade(sign, if state == State::Busy { "working-in" } else { "waiting-in" }).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn a_clock_reads_like_one() {
        assert_eq!([clock(0), clock(9), clock(75), clock(3600 + 62)], ["0:00", "0:09", "1:15", "1:01:02"]);
    }
}
