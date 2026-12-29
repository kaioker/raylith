//! Codex on the host, for a Codex conversation: one click installs it (like
//! Claude Code), and its modes and models fill the menus before it starts.

use super::{AgentEvent, AgentPane, CODEX, Choice};
use crate::theme::{self, Corners as _, alpha, hex};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::*;
use serde::Deserialize;
use serde_json::json;
use std::time::{Duration, Instant};

/// What Codex offers on the host, for a new conversation's menus before Codex has
/// started for it (codex.options).
#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct CodexOffer {
    pub modes: Vec<Choice>,
    pub models: Vec<Choice>,
    pub mode: String,
    pub model: String,
}

/// Codex on the host (codex.status).
#[derive(Deserialize, Clone, Default, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct CodexStatus {
    pub(super) installed: bool,
    pub(super) install_cmd: String,
    /// why it can't run on this host, if it can't
    pub(super) unsupported: String,
}

/// How long an install may take before Raylith stops watching for it.
const INSTALL_WAIT: Duration = Duration::from_secs(15 * 60);

impl AgentPane {
    /// Codex on this host, for the status bar.
    pub(super) fn codex_line(&self) -> super::CodexLine {
        use super::CodexLine;
        let Some(s) = &self.codex_status else { return CodexLine::Checking };
        if !s.unsupported.is_empty() {
            return CodexLine::Unsupported(s.unsupported.clone());
        }
        if !s.installed {
            return CodexLine::NotInstalled;
        }
        let plan = self.codex_limits.as_ref().map(|l| l.plan.as_str()).filter(|p| !p.is_empty()).map(|p| {
            let mut c = p.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        });
        CodexLine::Ready(plan)
    }

    /// Asks the host about Codex: is it there, and what does it offer?
    pub(super) fn ask_codex(&mut self, cx: &mut Context<Self>) {
        if self.codex_status.as_ref().is_none_or(|s| !s.installed) {
            let rpc = self.rpc.clone();
            self._tasks.push(cx.spawn(async move |this, cx| {
                if let Ok(status) = rpc.get::<CodexStatus>("codex.status", json!({})).await {
                    let _ = this.update(cx, |this, cx| {
                        this.codex_status = Some(status);
                        this.fit_to_host(cx);
                        cx.notify();
                    });
                }
            }));
        }
        self.ask_codex_offer(cx);
    }

    /// Asks the host what Codex offers, once it has an answer to keep.
    pub(super) fn ask_codex_offer(&mut self, cx: &mut Context<Self>) {
        if let Some(offer) = self.codex_offer.clone() {
            self.offered(offer, cx);
            return;
        }
        let rpc = self.rpc.clone();
        self._tasks.push(cx.spawn(async move |this, cx| {
            // not installed, or not signed in yet: the menus say Default until Codex starts
            if let Ok(offer) = rpc.get::<CodexOffer>("codex.options", json!({})).await {
                let _ = this.update(cx, |this, cx| this.offered(offer, cx));
            }
        }));
    }

    /// Codex's own starting mode and model, for a new Codex conversation that has none picked.
    pub(super) fn offered(&mut self, offer: CodexOffer, cx: &mut Context<Self>) {
        if offer.modes.is_empty() && offer.models.is_empty() {
            return; // nothing to show yet: ask again next time
        }
        if self.current.is_none() && self.agent == CODEX {
            if self.mode.is_empty() {
                self.mode = offer.mode.clone();
            }
            if self.model.is_empty() {
                self.model = offer.model.clone();
            }
        }
        self.codex_offer = Some(offer);
        cx.emit(AgentEvent::State);
        cx.notify();
    }

    /// Runs the install in the terminal and watches codex.status every 3 s until
    /// Codex is there; then the menus fill in.
    fn install_codex(&mut self, cx: &mut Context<Self>) {
        let Some(cmd) = self.codex_status.as_ref().map(|s| s.install_cmd.clone()).filter(|c| !c.is_empty()) else { return };
        self.codex_installing = true;
        cx.emit(AgentEvent::RunInTerminal(cmd));
        cx.notify();
        let rpc = self.rpc.clone();
        self.codex_watch = Some(cx.spawn(async move |this, cx| {
            let started = Instant::now();
            while started.elapsed() < INSTALL_WAIT {
                smol::Timer::after(Duration::from_secs(3)).await;
                let Ok(status) = rpc.get::<CodexStatus>("codex.status", json!({})).await else { continue };
                let installed = status.installed;
                let gone = this
                    .update(cx, |this, cx| {
                        this.codex_status = Some(status);
                        if installed {
                            this.codex_installing = false;
                            this.ask_codex(cx);
                        }
                        cx.notify();
                    })
                    .is_err();
                if installed || gone {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.codex_installing = false; // the card offers the button again
                cx.notify();
            });
        }));
    }

    /// The card shown while this host has no Codex: one button installs it.
    pub(super) fn codex_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.codex_status.as_ref().filter(|s| !s.installed)?;
        let host = &self.host;
        let card = theme::card(alpha(theme::WARNING, 0.6)).bg(hex(theme::WARNING_SOFT)).gap_2().px_3().py(px(10.)).text_sm();
        let title = |t: String| div().font_weight(FontWeight::SEMIBOLD).child(theme::copyable_text(t));
        let body = |t: &str| div().text_xs().text_color(hex(theme::CHROME)).child(theme::copyable_text(t.to_string()));
        let card = if !s.unsupported.is_empty() {
            card.child(title(format!("Codex can't run on {host}"))).child(body(&s.unsupported))
        } else if self.codex_installing {
            card.child(title(format!("Installing Codex on {host}…")))
                .child(body("The install is running in the terminal below. The menus fill in when it's done; Codex signs in with your first message."))
        } else {
            card.child(title(format!("Codex isn't installed on {host}")))
                .child(body(
                    "One click installs it into your home folder, no sudo: OpenAI's Codex and codex-acp, which Raylith talks to it through (about 400 MB), \
                     with Node.js too if the host has no npm. It signs in with your first message.",
                ))
                .child(h_flex().child(Button::new("codex-install").primary().label("Install Codex").on_click(cx.listener(|this, _, _, cx| this.install_codex(cx)))))
                .child(command_box("codex-cmd", s.install_cmd.clone(), cx))
        };
        Some(card.into_any_element())
    }
}

/// The command an install button runs, to read before clicking.
pub(super) fn command_box(id: &'static str, cmd: String, cx: &App) -> impl IntoElement {
    div()
        .id(id)
        .px_2()
        .py_1()
        .round()
        .bg(hex(theme::WHITE))
        .font_family(cx.theme().mono_font_family.clone())
        .text_xs()
        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("What runs in the terminal").build(window, cx))
        .child(theme::copyable("cmd", cmd))
}
