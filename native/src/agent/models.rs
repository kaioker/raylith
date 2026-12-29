//! One Model menu for every agent: Claude's models, then Codex's. Picking one of
//! the other agent's switches the conversation to it, history and all; the
//! daemon tells the agent taking over what happened (switch.go).

use super::{AgentEvent, AgentPane, CODEX, MODELS};
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::Sizable as _;
use gpui_kit::*;
use serde_json::json;

/// One agent's part of the menu: its name, and its models as (id, label).
pub(super) struct Section {
    pub(super) agent: &'static str,
    pub(super) name: &'static str,
    pub(super) models: Vec<(String, String)>,
}

impl AgentPane {
    /// Claude's models, and Codex's once the host has said what they are.
    pub(super) fn model_sections(&self) -> Vec<Section> {
        let claude = MODELS.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect();
        let mut out = vec![Section { agent: "", name: "Claude", models: claude }];
        let own = self.current_session().filter(|s| s.agent == CODEX).map(|s| &s.models).filter(|m| !m.is_empty());
        let codex = own.or(self.codex_offer.as_ref().map(|o| &o.models)).filter(|m| !m.is_empty());
        if let Some(models) = codex {
            out.push(Section { agent: CODEX, name: "Codex", models: models.iter().map(|c| (c.id.clone(), c.name.clone())).collect() });
        } else if self.is_codex() {
            out.push(Section { agent: CODEX, name: "Codex", models: vec![(String::new(), "Default".into())] });
        }
        out
    }

    /// The Model menu: the agent talking now and its model are ticked.
    pub(super) fn model_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let sections = self.model_sections();
        let (agent, model) = (self.agent().to_string(), self.model.clone());
        let label = sections
            .iter()
            .filter(|s| s.agent == agent)
            .flat_map(|s| s.models.iter())
            .find(|(id, _)| *id == model)
            .map_or_else(|| if model.is_empty() { "Default model".to_string() } else { model.clone() }, |(_, l)| l.clone());
        let view = cx.entity().downgrade();
        // just the model it's on: the menu says the rest
        crate::theme::dropdown(Button::new("model-picker"), cx)
            .debug_selector(|| "model-picker".into())
            .xsmall()
            .tooltip("Model")
            .label(label)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                for (n, s) in sections.iter().enumerate() {
                    if n > 0 {
                        menu = menu.separator();
                    }
                    menu = menu.label(s.name);
                    for (id, l) in &s.models {
                        let (view, id, to) = (view.clone(), id.clone(), s.agent);
                        let ticked = to == agent && *id == model;
                        let item = PopupMenuItem::new(l.clone()).checked(ticked).on_click(move |_, _, cx| {
                            // the pane may have closed while the menu was open: nothing to change then
                            let _ = view.update(cx, |this, cx| this.pick_model(to, id.clone(), cx));
                        });
                        menu = menu.item(item);
                    }
                }
                menu
            })
    }

    /// A model of this agent's is a model change; another's switches agents.
    pub(super) fn pick_model(&mut self, agent: &str, model: String, cx: &mut Context<Self>) {
        if agent == self.agent() {
            self.configure(json!({ "model": model }), cx);
        } else if self.current.is_none() {
            self.set_agent(agent, cx);
            self.configure(json!({ "model": model }), cx);
        } else {
            self.switch_agent(agent, Some(model), cx);
        }
    }

    /// Hands the open conversation to another agent; its history stays.
    pub(super) fn switch_agent(&mut self, agent: &str, model: Option<String>, cx: &mut Context<Self>) {
        let Some(sid) = self.current.clone() else { return };
        let mut params = json!({ "sid": sid, "agent": agent });
        if let Some(m) = model {
            params["model"] = json!(m);
        }
        if agent == CODEX {
            self.ask_codex(cx); // is it installed? its modes, for the Mode menu
        }
        let rpc = self.rpc.clone();
        self._tasks.push(cx.spawn(async move |this, cx| {
            if let Err(e) = rpc.call("agent.config", params).await {
                let _ = this.update(cx, |this, cx| {
                    this.error(format!("Couldn't switch: {e}"));
                    cx.notify();
                });
            }
        }));
        cx.emit(AgentEvent::State);
        cx.notify();
    }
}
