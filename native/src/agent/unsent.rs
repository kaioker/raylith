//! What the agent hasn't got yet, and says so: a message still in the box, one that's on
//! its way or didn't make it, and one that's waiting for the agent to finish the last.

use super::*;
use std::time::Duration;

/// A message on its way is only worth saying after this long.
const SLOW: Duration = Duration::from_secs(1);

/// What went along with a message, to have it back in the box.
#[derive(Clone, Default)]
pub(super) struct Along {
    pub images: Vec<Attachment>,
    pub snippets: Vec<(String, String)>,
    pub uploads: Vec<String>,
}

/// A message that has left the box and that the host hasn't said it has.
#[derive(Clone)]
pub(super) struct Outgoing {
    id: u64,
    /// the conversation it's for; None starts one
    pub sid: Option<String>,
    pub title: Option<String>,
    pub out: Value,
    pub along: Along,
    slow: bool,
    /// why it didn't arrive
    failed: Option<String>,
}

impl Outgoing {
    /// It didn't arrive, or nobody can say yet.
    pub fn stuck(&self) -> bool {
        self.slow || self.failed.is_some()
    }

    pub fn text(&self) -> &str {
        self.out["text"].as_str().unwrap_or_default()
    }
}

impl AgentPane {
    /// Something's in the box, or attached.
    pub fn has_draft(&self, cx: &App) -> bool {
        self.has_attached() || !self.composer.read(cx).value().trim().is_empty()
    }

    /// Codex takes one message at a time.
    pub(super) fn must_wait(&self) -> bool {
        self.is_codex() && self.state() != State::Idle
    }

    /// The window around shows it too, on the tab.
    pub(super) fn note_draft(&mut self, cx: &mut Context<Self>) {
        self.keep_draft(cx);
        let now = self.has_draft(cx);
        if std::mem::replace(&mut self.drafting, now) != now {
            cx.emit(AgentEvent::State);
            cx.notify();
        }
    }

    /// The agent is still on an earlier message, and hasn't read this one.
    pub(super) fn is_unread(&self, n: i64) -> bool {
        self.current_session().is_some_and(|s| s.unread.contains(&n))
    }

    pub(super) fn send(&mut self, out: Value, along: Along, cx: &mut Context<Self>) {
        self.sent += 1;
        let title = if self.current.is_none() { self.pending_title.take() } else { None };
        let msg = Outgoing { id: self.sent, sid: self.current.clone(), title, out, along, slow: false, failed: None };
        self.deliver(msg, cx);
    }

    fn deliver(&mut self, mut msg: Outgoing, cx: &mut Context<Self>) {
        (msg.slow, msg.failed) = (false, None);
        let id = msg.id;
        self.follow();
        self.outbox.push(msg.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLOW).await;
            // it, or its pane, may be long gone
            let _ = this.update(cx, |this, cx| {
                if let Some(m) = this.outbox.iter_mut().find(|m| m.id == id) {
                    m.slow = true;
                    this.keep_draft(cx);
                    cx.notify();
                }
            });
        })
        .detach();
        self._tasks.push(cx.spawn(async move |this, cx| {
            let sent = Self::hand_over(&this, msg, cx).await;
            // a pane that's closed shows nothing
            let _ = this.update(cx, |this, cx| {
                match sent {
                    Ok(()) => this.outbox.retain(|m| m.id != id),
                    Err(why) => {
                        if let Some(m) = this.outbox.iter_mut().find(|m| m.id == id) {
                            m.failed = Some(why);
                        }
                    }
                }
                this.keep_draft(cx);
                cx.notify();
            });
        }));
    }

    /// Gives the host `msg`, starting its conversation first if there's none.
    async fn hand_over(this: &WeakEntity<Self>, msg: Outgoing, cx: &mut AsyncApp) -> Result<(), String> {
        let gone = |_| "the conversation was closed".to_string();
        let (rpc, start) = this
            .read_with(cx, |this, _| (this.rpc.clone(), json!({ "agent": this.agent, "mode": this.mode, "model": this.model, "title": msg.title })))
            .map_err(gone)?;
        let sid = match msg.sid {
            Some(sid) => sid,
            None => {
                let s = rpc.get::<SessionInfo>("agent.new", start).await?;
                let sid = s.sid.clone();
                this.update(cx, |this, cx| {
                    // sent again, it goes to this one
                    if let Some(m) = this.outbox.iter_mut().find(|m| m.id == msg.id) {
                        m.sid = Some(s.sid.clone());
                    }
                    this.take_session(s);
                    this.open(sid.clone(), cx);
                })
                .map_err(gone)?;
                sid
            }
        };
        let mut params = msg.out;
        params["sid"] = json!(sid);
        rpc.call("agent.send", params).await.map(|_| ())
    }

    fn take_out(&mut self, id: u64) -> Option<Outgoing> {
        let i = self.outbox.iter().position(|m| m.id == id)?;
        Some(self.outbox.remove(i))
    }

    pub(super) fn send_again(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(m) = self.take_out(id) {
            self.deliver(m, cx);
        }
    }

    /// Back into the box, before what's there now.
    pub(super) fn put_back(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.take_out(id) else { return };
        let said = m.text();
        let now = self.composer.read(cx).value().to_string();
        let text = if now.trim().is_empty() { said.to_string() } else { format!("{said}\n\n{now}") };
        self.composer.update(cx, |c, cx| c.set_value(text, window, cx));
        self.images.splice(0..0, m.along.images);
        self.snippets.splice(0..0, m.along.snippets);
        self.uploads.splice(0..0, m.along.uploads);
        if self.current.is_none() && self.pending_title.is_none() {
            self.pending_title = m.title;
        }
        self.focus(window, cx);
        self.note_draft(cx);
        cx.notify();
    }

    /// Above the box: messages that didn't arrive, or are taking a while.
    pub(super) fn outbox_cards(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shown = self.outbox.iter().filter(|m| m.stuck());
        shown.map(|m| self.outbox_card(m, cx)).collect()
    }

    fn outbox_card(&self, m: &Outgoing, cx: &mut Context<Self>) -> AnyElement {
        let id = m.id;
        let text = m.out["text"].as_str().filter(|t| !t.is_empty()).unwrap_or("(what you attached)");
        let said = div().text_sm().text_color(hex(theme::INK)).child(theme::copyable(("unsent-text", id as usize), clip(text, 400)));
        let Some(why) = &m.failed else {
            return theme::card(hex(theme::CARD))
                .debug_selector(|| "sending".into())
                .gap_1()
                .px_3()
                .py_2()
                .child(h_flex().gap_1p5().text_xs().text_color(hex(theme::CHROME)).child(motion::spinner(hex(theme::CHROME), px(12.))).child("Sending…"))
                .child(said)
                .into_any_element();
        };
        // cut off while sending, nobody knows
        let what = if why.starts_with("disconnected") { "The connection dropped while sending this. Look above whether it arrived before sending it again." } else { "Not sent" };
        theme::card(alpha(theme::DANGER, 0.6))
            .debug_selector(|| "unsent".into())
            .gap_1p5()
            .bg(hex(theme::DANGER_SOFT))
            .px_3()
            .py(px(10.))
            .child(
                h_flex()
                    .items_start()
                    .gap_1p5()
                    .text_sm()
                    .text_color(hex(theme::DANGER))
                    .font_weight(FontWeight::BOLD)
                    .child(Icon::new(IconName::TriangleAlert).size(px(14.)).mt(px(3.)).flex_none())
                    .child(div().min_w_0().child(what)),
            )
            .child(said)
            .child(div().text_xs().text_color(hex(theme::DANGER)).child(theme::copyable(("unsent-why", id as usize), why.clone())))
            .child(
                h_flex()
                    .gap_2()
                    .child(buttons::main(("unsent-again", id)).label("Send again").on_click(cx.listener(move |this, _, _, cx| this.send_again(id, cx))))
                    .child(buttons::other(("unsent-edit", id), cx).label("Edit").on_click(cx.listener(move |this, _, window, cx| this.put_back(id, window, cx))))
                    .child(buttons::other(("unsent-drop", id), cx).label("Discard").on_click(cx.listener(move |this, _, _, cx| {
                        this.take_out(id);
                        this.keep_draft(cx);
                        cx.notify();
                    }))),
            )
            .into_any_element()
    }

    /// A message that didn't arrive.
    #[cfg(test)]
    pub fn pretend_unsent(&mut self, text: &str, why: &str, cx: &mut Context<Self>) {
        self.sent += 1;
        self.outbox.push(Outgoing { id: self.sent, sid: None, title: None, out: json!({ "text": text }), along: Along::default(), slow: false, failed: Some(why.into()) });
        cx.notify();
    }

    #[cfg(test)]
    pub fn pretend_typed(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |c, cx| c.set_value(text.to_string(), window, cx));
    }

    /// In the box's title: what's in it hasn't gone anywhere.
    pub(super) fn draft_sign(&self, cx: &App) -> Option<AnyElement> {
        if !self.has_draft(cx) {
            return None;
        }
        let what = if self.must_wait() { "Not sent: Codex is still working" } else { "Not sent" };
        let sign = h_flex()
            .debug_selector(|| "draft-sign".into())
            .min_w_0()
            .gap_1p5()
            .px_2()
            .round_sm()
            .bg(hex(theme::WARNING_SOFT))
            .text_color(hex(theme::WARNING_STRONG))
            .child(crate::icons::extra(gpui_kit::assets::IconName::Pencil).size(px(12.)).flex_none())
            .child(div().min_w_0().truncate().font_weight(FontWeight::BOLD).child(what));
        Some(motion::fade(sign, "draft-in").into_any_element())
    }

    /// Under a message the agent hasn't read.
    pub(super) fn unread_line(&self) -> AnyElement {
        h_flex()
            .debug_selector(|| "unread".into())
            .gap_1()
            .px_1()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hex(theme::WARNING_STRONG))
            .child(crate::icons::extra(gpui_kit::assets::IconName::Clock).size(px(12.)).flex_none())
            .child(format!("Waiting: {} hasn't read this yet", self.who()))
            .into_any_element()
    }
}
