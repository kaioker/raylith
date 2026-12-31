//! Leaving a server, as the settings say (Pick::IdleExit, Pick::OnClose): the daemon's idle
//! exit, sent when the window connects and again whenever it changes; and the
//! prompts (and the terminals' commands) still running, stopped when the last window on the project closes or
//! disconnects, if that's the setting.

use super::*;
use crate::settings::{self, Pick, Settings};

/// The longest leaving waits for the server to stop them, so one that doesn't
/// answer can't hold the window.
const STOP_WAIT: Duration = Duration::from_secs(3);

impl Workspace {
    /// The setting is to stop them, and there's something to stop.
    pub(super) fn stops_prompts(&self, cx: &App) -> bool {
        settings::get(cx).value(&self.server, Pick::OnClose) == settings::STOP && (self.agent.pane.read(cx).wanting().is_some() || self.terms.iter().any(|t| t.view.read(cx).busy()))
    }

    /// Keeps the daemon told how long to wait, idle, before it exits.
    pub(super) fn keep_idle_exit(cx: &mut Context<Self>) -> Subscription {
        cx.observe_global::<Settings>(|this, cx| this.send_idle_exit(cx))
    }

    pub(super) fn send_idle_exit(&mut self, cx: &mut Context<Self>) {
        let v = settings::get(cx).value(&self.server, Pick::IdleExit);
        if self.idle_sent.as_deref() == Some(v.as_str()) {
            return;
        }
        self.idle_sent = Some(v.clone());
        let rpc = self.rpc.clone();
        // a daemon from before this setting doesn't know it, and keeps its own
        cx.spawn(async move |_, _| {
            let _ = rpc.call("daemon.idle", json!({ "idleExit": v })).await;
        })
        .detach();
    }

    /// Whether leaving stops the prompts still running: the setting says so,
    /// something's running or waiting for you, and no other window shows the project.
    pub(super) fn stops_on_leave(&self, cx: &Context<Self>) -> bool {
        self.stops_prompts(cx) && !carry::others_on(cx.entity_id(), &self.server, &self.target.root, cx)
    }
}

/// Stops every turn on the daemon: questions turned down, commands ended, in the terminals too.
pub(super) async fn stop_running(rpc: Rpc) {
    let call = async {
        let _ = rpc.call("agent.stop_running", json!({})).await;
    };
    smol::future::or(call, async {
        smol::Timer::after(STOP_WAIT).await;
    })
    .await;
}
