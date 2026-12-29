//! What the menu bar does with a conversation (menus.rs).

use super::*;
use crate::menus::AgentHere;

impl AgentPane {
    /// What it can be set to, and is.
    pub fn for_menus(&self) -> AgentHere {
        let own = |l: &[(&str, &str)]| l.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect();
        AgentHere {
            agents: own(&AGENTS),
            agent: self.agent().to_string(),
            modes: self.choices().0,
            mode: self.mode.clone(),
            models: self.model_sections().into_iter().map(|s| (s.agent.to_string(), s.name.to_string(), s.models)).collect(),
            model: self.model.clone(),
            share_file: self.share_editor,
            share_items: self.share_tree,
        }
    }

    pub fn choose_agent(&mut self, agent: &str, cx: &mut Context<Self>) {
        self.set_agent(agent, cx);
        cx.notify();
    }

    pub fn choose_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        self.configure(json!({ "mode": mode }), cx);
    }

    pub fn choose_model(&mut self, agent: &str, model: String, cx: &mut Context<Self>) {
        self.pick_model(agent, model, cx);
    }

    /// Opens the list under the conversation's title.
    pub fn show_conversations(&mut self, cx: &mut Context<Self>) {
        if !self.menu_open.is_open() {
            self.menu_open.open();
            self.load_past(cx);
        }
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.interrupt(cx);
    }

    /// As the chips over the message box do.
    pub fn toggle_share_file(&mut self, cx: &mut Context<Self>) {
        self.share_editor = !self.share_editor;
        cx.notify();
    }

    pub fn toggle_share_items(&mut self, cx: &mut Context<Self>) {
        self.share_tree = !self.share_tree;
        cx.notify();
    }

    /// Files from this computer, as if dropped on the message box.
    pub fn attach(&mut self, paths: Vec<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_paths(paths, window, cx);
    }

    /// One of Raylith's own / commands.
    pub fn run_command(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ran = self.slash(name, "", window, cx);
        debug_assert!(ran, "/{name} isn't one Raylith runs");
    }
}
