//! What you sent and the agent hasn't picked up yet. With the setting for it on
//! (settings::waiting_shown) a message says so: from the moment you press Send it's only an
//! outline, until the agent has it. Off, only one that's slow to reach the host is. One that
//! didn't make it is above the box.

use super::*;
use std::time::Duration;

/// A message on its way this long may not get there: it's kept with what's in the box.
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
    /// the host has shown it to everyone: it's in the conversation
    landed: bool,
    /// why it didn't arrive
    failed: Option<String>,
}

impl Outgoing {
    /// It didn't arrive, or nobody can say yet.
    pub fn stuck(&self) -> bool {
        self.failed.is_some() || (self.slow && !self.landed)
    }

    /// Not in the conversation yet, and nothing's wrong.
    fn is_going(&self) -> bool {
        !self.landed && self.failed.is_none()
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

    /// The box has changed; Send comes and goes with it.
    pub(super) fn note_draft(&mut self, cx: &mut Context<Self>) {
        self.keep_draft(cx);
        let now = self.has_draft(cx);
        if std::mem::replace(&mut self.drafting, now) != now {
            cx.notify();
        }
    }

    /// The agent hasn't picked this one up (it's starting, or still on an earlier one), and
    /// you want to know.
    pub(super) fn is_unread(&self, n: i64, cx: &App) -> bool {
        let unread = self.landing == Some(n) || self.current_session().is_some_and(|s| s.unread.contains(&n));
        unread && crate::settings::get(cx).waiting_shown
    }

    /// `agent.user`: a message is in the conversation. One of ours isn't on its way any more.
    pub(super) fn has_landed(&mut self, data: &Value) {
        let text = data["text"].as_str().unwrap_or_default();
        let here = self.bound_for().map(str::to_string);
        let Some(m) = self.outbox.iter_mut().find(|m| m.is_going() && m.sid == here && m.text() == text) else { return };
        m.landed = true;
        self.landed = true;
        if !self.replaying {
            self.landing = data["n"].as_i64();
        }
    }

    pub(super) fn send(&mut self, out: Value, along: Along, cx: &mut Context<Self>) {
        self.sent += 1;
        let title = if self.current.is_none() { self.pending_title.take() } else { None };
        let msg = Outgoing { id: self.sent, sid: self.current.clone(), title, out, along, slow: false, landed: false, failed: None };
        self.deliver(msg, cx);
    }

    fn deliver(&mut self, mut msg: Outgoing, cx: &mut Context<Self>) {
        (msg.slow, msg.landed, msg.failed) = (false, false, None);
        let id = msg.id;
        self.follow();
        self.outbox.push(msg.clone());
        cx.notify();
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
                    // only the answer was lost
                    Err(why) if why.starts_with("disconnected") && this.outbox.iter().any(|m| m.id == id && m.landed) => {
                        this.outbox.retain(|m| m.id != id);
                    }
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

    /// What you say: filled in the server's color, or only an outline while the agent
    /// hasn't picked it up, as it isn't part of the conversation yet.
    pub(super) fn bubble(&self, id: impl Into<ElementId>, text: &str, context: &[&str], images: usize, unread: bool, cx: &App) -> Div {
        let color = crate::servers::color(&self.server, cx);
        let chip = if unread { alpha(color, 0.12) } else { alpha(theme::WHITE, 0.2) };
        let chip = |label: String| div().text_xs().px_1p5().round_sm().bg(chip).child(label);
        v_flex()
            .max_w(relative(0.88))
            .gap_1()
            .px_3()
            .py(px(10.))
            .round_lg()
            .border_2()
            .border_color(hex(color))
            .map(|d| if unread { d.border_dashed().bg(hex(theme::WHITE)).text_color(hex(theme::INK)) } else { d.bg(hex(color)).text_color(hex(theme::WHITE)) })
            .when(!context.is_empty() || images > 0, |d| {
                let pictures = (images > 0).then(|| chip(if images == 1 { "1 image".to_string() } else { format!("{images} images") }));
                d.child(h_flex().flex_wrap().gap_1().children(context.iter().map(|c| chip(c.to_string()))).children(pictures))
            })
            .when(!text.is_empty(), |d| d.child(TextView::markdown(id, text.to_string()).selectable(true)))
    }

    /// At the end of the conversation: what you've just sent, until the host has it.
    pub(super) fn on_its_way(&self, cx: &App) -> Vec<AnyElement> {
        let shown = crate::settings::get(cx).waiting_shown;
        let going = self.outbox.iter().filter(|m| m.is_going() && m.sid.as_deref() == self.bound_for());
        going
            .map(|m| {
                let context: Vec<&str> = m.out["context"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                let images = m.out["images"].as_array().map_or(0, Vec::len);
                let sign = (shown || m.slow).then(|| waiting_line(motion::spinner(hex(theme::WARNING_STRONG), px(12.)), "Sending…".into()).debug_selector(|| "sending-sign".into()));
                v_flex()
                    .debug_selector(|| "sending".into())
                    .items_end()
                    .gap_0p5()
                    .child(self.bubble(("sending", m.id), m.text(), &context, images, sign.is_some(), cx))
                    .children(sign)
                    .into_any_element()
            })
            .collect()
    }

    /// Above the box: messages that didn't arrive.
    pub(super) fn outbox_cards(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.outbox.iter().filter_map(|m| Some(self.outbox_card(m, m.failed.as_ref()?, cx))).collect()
    }

    fn outbox_card(&self, m: &Outgoing, why: &str, cx: &mut Context<Self>) -> AnyElement {
        let id = m.id;
        let text = m.out["text"].as_str().filter(|t| !t.is_empty()).unwrap_or("(what you attached)");
        let said = div().text_sm().text_color(hex(theme::INK)).child(theme::copyable(("unsent-text", id as usize), clip(text, 400)));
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
            .child(div().text_xs().text_color(hex(theme::DANGER)).child(theme::copyable(("unsent-why", id as usize), why.to_string())))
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
        self.outbox.push(Outgoing { id: self.sent, sid: None, title: None, out: json!({ "text": text }), along: Along::default(), slow: false, landed: false, failed: Some(why.into()) });
        cx.notify();
    }

    /// You pressed Send, and the host hasn't said a thing.
    #[cfg(test)]
    pub fn pretend_sending(&mut self, text: &str, cx: &mut Context<Self>) {
        self.sent += 1;
        self.outbox.push(Outgoing { id: self.sent, sid: self.current.clone(), title: None, out: json!({ "text": text }), along: Along::default(), slow: false, landed: false, failed: None });
        cx.notify();
    }

    /// And now it has it.
    #[cfg(test)]
    pub fn pretend_landed(&mut self, text: &str, n: i64, cx: &mut Context<Self>) {
        self.apply("agent.user", json!({ "text": text, "n": n }));
        cx.notify();
    }

    #[cfg(test)]
    pub fn pretend_typed(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |c, cx| c.set_value(text.to_string(), window, cx));
    }

    /// In the box's title, when what you wrote can't be sent yet.
    pub(super) fn hold_sign(&self, cx: &App) -> Option<AnyElement> {
        if !(self.must_wait() && self.has_draft(cx)) {
            return None;
        }
        let sign = div()
            .debug_selector(|| "hold-sign".into())
            .min_w_0()
            .truncate()
            .px_2()
            .round_sm()
            .bg(hex(theme::WARNING_SOFT))
            .text_color(hex(theme::WARNING_STRONG))
            .font_weight(FontWeight::BOLD)
            .child("Codex takes one message at a time");
        Some(motion::fade(sign, "hold-in").into_any_element())
    }

    /// Under a message the agent hasn't picked up.
    pub(super) fn unread_line(&self) -> AnyElement {
        let clock = crate::icons::extra(gpui_kit::assets::IconName::Clock).size(px(12.)).flex_none();
        waiting_line(clock, format!("Waiting for {} to pick this up", self.who())).debug_selector(|| "unread".into()).into_any_element()
    }
}

/// Where a message has got to, right under it.
fn waiting_line(icon: impl IntoElement, what: String) -> Div {
    h_flex().gap_1().px_1().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::WARNING_STRONG)).child(icon).child(what)
}
