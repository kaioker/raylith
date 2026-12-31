//! What the menu bar's items do in a connected window. Each is listened for only
//! while it can be done: that's what greys it (menus.rs).

use super::*;
use crate::files::Do;
use crate::menus::{self, Here};

type Ctx<'a> = Context<'a, Workspace>;

/// Listens for `A`, while `can`.
fn on<A: Action>(d: Stateful<Div>, can: bool, cx: &mut Ctx, f: impl Fn(&mut Workspace, &A, &mut Window, &mut Ctx) + 'static) -> Stateful<Div> {
    if can { d.on_action(cx.listener(f)) } else { d }
}

impl Workspace {
    /// What the menus say for this window.
    pub(super) fn here(&self, cx: &App) -> Here {
        let color = crate::servers::color(&self.server, cx);
        Here {
            explorer: self.side_open,
            terminal: self.terminal_open,
            changes: self.show_changes,
            color: crate::servers::COLORS.iter().find(|(_, c)| *c == color).map_or("", |(n, _)| n),
            tabs: (0..self.tabs.len()).map(|i| self.title(i, cx)).collect(),
            front: self.active,
            agent: self.agent.pane.read(cx).for_menus(),
        }
    }

    /// The file in front (its text, its picture or its diff), if it's in the project.
    fn front_path(&self, cx: &App) -> Option<String> {
        let t = self.tabs.get(self.active?)?;
        let here = t.is_file() || t.preview.is_some() || t.diff.as_ref().is_some_and(|d| d.read(cx).is_working());
        (here && t.untitled.is_none() && !t.path.is_empty()).then(|| t.path.clone())
    }

    fn full_path(&self, path: &str) -> String {
        format!("{}/{path}", self.target.root.trim_end_matches('/'))
    }

    pub(super) fn commands(&self, d: Stateful<Div>, cx: &mut Ctx) -> Stateful<Div> {
        let d = self.tab_commands(d, cx);
        let d = self.explorer_commands(d, cx);
        let d = self.view_commands(d, cx);
        let d = self.agent_commands(d, cx);
        self.git_commands(d, cx)
    }

    fn tab_commands(&self, d: Stateful<Div>, cx: &mut Ctx) -> Stateful<Div> {
        let front = self.active.and_then(|i| self.tabs.get(i));
        let (several, count) = (self.tabs.len() > 1, self.tabs.len());
        let saves = front.is_some_and(|t| t.is_file() || t.diff.as_ref().is_some_and(|d| d.read(cx).is_working()));
        let names = front.is_some_and(|t| t.is_file() || t.claude.is_some());
        let closes = front.is_some_and(|t| several || t.claude.is_none());
        let moves = several && front.is_some_and(|t| t.review.is_none());
        let path = self.front_path(cx).is_some();
        let d = on(d, true, cx, |this, _: &menus::NewAgent, window, cx| this.new_agent(window, cx));
        let d = on(d, true, cx, |this, _: &menus::NewClaude, window, cx| this.new_claude(window, cx));
        let d = on(d, true, cx, |this, _: &menus::NewCodex, window, cx| this.new_codex(window, cx));
        let d = on(d, true, cx, |this, _: &menus::NewDocument, window, cx| this.new_document(window, cx));
        let d = on(d, saves, cx, Self::save);
        let d = on(d, self.tabs.iter().any(|t| t.dirty), cx, |this, _: &menus::SaveAll, window, cx| this.save_all(window, cx));
        let d = on(d, names, cx, |this, _: &menus::RenameTab, window, cx| {
            if let Some(i) = this.active {
                this.start_naming(i, window, cx);
            }
        });
        let d = on(d, closes, cx, Self::close_tab_action);
        let d = on(d, several, cx, |this, _: &menus::CloseOthers, window, cx| {
            let keep = this.active.map(|i| this.tabs[i].id);
            this.close_many(keep, window, cx);
        });
        let d = on(d, several, cx, |this, _: &menus::CloseAll, window, cx| this.close_many(None, window, cx));
        let d = on(d, moves, cx, |this, _: &menus::MoveTabToWindow, window, cx| {
            if let Some(i) = this.active {
                this.pull_out(this.tabs[i].id, None, window, cx);
            }
        });
        let d = on(d, several, cx, |this, _: &NextTab, window, cx| this.cycle(1, window, cx));
        let d = on(d, several, cx, |this, _: &PrevTab, window, cx| this.cycle(-1, window, cx));
        let d = on(d, count > 0, cx, |this, to: &menus::GoTab, window, cx| {
            if to.place < this.tabs.len() {
                this.activate(to.place, window, cx);
            }
        });
        let d = on(d, path, cx, |this, _: &menus::CopyFilePath, _, cx| {
            if let Some(p) = this.front_path(cx) {
                cx.write_to_clipboard(ClipboardItem::new_string(this.full_path(&p)));
            }
        });
        let d = on(d, path, cx, |this, _: &menus::CopyRelativeFilePath, _, cx| {
            if let Some(p) = this.front_path(cx) {
                cx.write_to_clipboard(ClipboardItem::new_string(p));
            }
        });
        let d = on(d, true, cx, |this, _: &menus::Disconnect, window, cx| this.disconnect(window, cx));
        on(d, true, cx, |this, _: &menus::CloseWindow, window, cx| {
            if this.may_close(window, cx) {
                window.remove_window();
            }
        })
    }

    /// Every edited file. A new document has no name yet: the first one is shown, asking for it.
    fn save_all(&mut self, window: &mut Window, cx: &mut Ctx) {
        for i in 0..self.tabs.len() {
            if self.tabs[i].dirty && self.tabs[i].untitled.is_none() {
                self.save_tab(i, window, cx).detach();
            }
        }
        if let Some(i) = self.tabs.iter().position(|t| t.dirty && t.untitled.is_some()) {
            self.activate(i, window, cx);
            self.save_tab(i, window, cx).detach();
        }
    }

    fn explorer_commands(&self, d: Stateful<Div>, cx: &mut Ctx) -> Stateful<Div> {
        let tree = self.tree.read(cx);
        let n = tree.selection().len();
        let files = tree.selection().iter().any(|p| !p.ends_with('/'));
        let local = tree.local;
        let d = self.tree_command::<menus::NewFile>(d, true, Do::NewFile, cx);
        let d = self.tree_command::<menus::NewFolder>(d, true, Do::NewFolder, cx);
        let d = self.tree_command::<menus::OpenItems>(d, files, Do::Open, cx);
        let d = self.tree_command::<menus::InspectItem>(d, n == 1, Do::Inspect, cx);
        let d = self.tree_command::<menus::RenameItem>(d, n == 1, Do::Rename, cx);
        let d = self.tree_command::<menus::DuplicateItems>(d, n > 0, Do::Duplicate, cx);
        let d = self.tree_command::<menus::TrashItems>(d, n > 0, Do::Trash, cx);
        let d = self.tree_command::<menus::CopyPaths>(d, n > 0, Do::CopyPaths, cx);
        let d = self.tree_command::<menus::CopyRelativePaths>(d, n > 0, Do::CopyRelativePaths, cx);
        let d = self.tree_command::<menus::RevealItem>(d, local && n == 1, Do::Reveal, cx);
        on(d, true, cx, |_, _: &menus::UploadFiles, window, cx| {
            Self::choose_files("Upload", window, cx, |this, paths, window, cx| {
                this.show_side(false, cx);
                this.tree.update(cx, |t, cx| t.upload(paths, window, cx));
            });
        })
    }

    /// `what`, in the explorer; what has a name box there shows the files first.
    fn tree_command<A: Action>(&self, d: Stateful<Div>, can: bool, what: Do, cx: &mut Ctx) -> Stateful<Div> {
        on(d, can, cx, move |this, _: &A, window, cx| {
            if matches!(what, Do::NewFile | Do::NewFolder | Do::Rename) {
                this.show_side(false, cx);
            }
            this.tree.update(cx, |t, cx| t.run(what, window, cx));
        })
    }

    /// Asks for files on this computer, then runs `then` with them.
    fn choose_files(verb: &'static str, window: &mut Window, cx: &mut Ctx, then: impl FnOnce(&mut Self, Vec<std::path::PathBuf>, &mut Window, &mut Ctx) + 'static) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: cx.can_select_mixed_files_and_dirs(), multiple: true, prompt: Some(verb.into()) });
        cx.spawn_in(window, async move |this, cx| {
            // cancelled, or the window closed meanwhile: nothing to do
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update_in(cx, |this, window, cx| then(this, paths, window, cx));
            }
        })
        .detach();
    }

    fn view_commands(&self, d: Stateful<Div>, cx: &mut Ctx) -> Stateful<Div> {
        let usage = !self.agent.pane.read(cx).host_summary().windows.is_empty();
        let editor = self.at(self.looked_at.unwrap_or_default()).is_some();
        let d = on(d, true, cx, |this, _: &menus::ToggleExplorer, _, cx| this.toggle_explorer(cx));
        let d = on(d, true, cx, |this, _: &menus::ShowFiles, _, cx| this.show_side(false, cx));
        let d = on(d, true, cx, |this, _: &menus::ShowChanges, _, cx| this.show_side(true, cx));
        let d = on(d, true, cx, |this, _: &menus::FocusExplorer, window, cx| {
            this.show_side(false, cx);
            this.tree.read(cx).focus_handle(cx).focus(window, cx);
        });
        let d = on(d, true, cx, |this, _: &menus::FocusTerminal, window, cx| {
            this.terminal_open = true;
            this.terminal().read(cx).focus_handle(cx).focus(window, cx);
            cx.notify();
        });
        let d = on(d, editor, cx, |this, _: &menus::FocusEditor, window, cx| {
            if let Some(i) = this.looked_at.and_then(|id| this.at(id)) {
                this.activate(i, window, cx);
            }
        });
        let d = on(d, usage, cx, |this, _: &menus::ShowPlanUsage, _, cx| {
            this.usage_open.open();
            this.agent.pane.update(cx, |a, cx| a.refresh_usage(cx));
            cx.notify();
        });
        let d = on(d, true, cx, |this, c: &menus::SetColor, _, cx| crate::servers::set(&this.server.clone(), c.name, cx));
        let d = on(d, self.terminal().read(cx).running(), cx, |this, _: &menus::ClearTerminal, _, cx| this.terminal().clone().update(cx, |t, cx| t.wipe(cx)));
        let d = on(d, true, cx, |this, _: &menus::SplitTerminal, window, cx| this.split_terminal(window, cx));
        let d = on(d, self.terminal_open, cx, |this, _: &menus::CloseTerminal, window, cx| this.close_terminal(this.term_last, window, cx));
        let d = on(d, true, cx, |this, _: &menus::ServerSettings, window, cx| this.open_settings_at(prefs::Page::Agents, true, window, cx));
        on(d, true, cx, |this, _: &menus::GitSettings, window, cx| this.open_settings_at(prefs::Page::Git, false, window, cx))
    }

    /// Hides or shows the explorer.
    fn toggle_explorer(&mut self, cx: &mut Ctx) {
        self.side_open = !self.side_open;
        cx.notify();
    }

    fn agent_commands(&self, d: Stateful<Div>, cx: &mut Ctx) -> Stateful<Div> {
        let a = self.agent.pane.read(cx);
        let (busy, waits, claude) = (a.state() != State::Idle, a.wanting().is_some(), !a.is_codex());
        let selected = !self.tree.read(cx).selection().is_empty();
        let d = on(d, true, cx, |this, _: &menus::NewConversation, window, cx| {
            this.show_claude(window, cx);
            this.agent.pane.update(cx, |a, cx| a.new_conversation(window, cx));
        });
        let d = on(d, true, cx, |this, _: &menus::ShowConversations, window, cx| {
            this.show_claude(window, cx);
            this.agent.pane.update(cx, |a, cx| a.show_conversations(cx));
        });
        let d = on(d, waits, cx, |this, _: &menus::NextWaiting, window, cx| this.show_wanting(window, cx));
        let d = on(d, true, cx, |this, _: &menus::PreviousPrompt, _, cx| this.agent.pane.update(cx, |a, cx| a.previous_prompt(cx)));
        let d = on(d, true, cx, |this, _: &menus::NextPrompt, _, cx| this.agent.pane.update(cx, |a, cx| a.next_prompt(cx)));
        let d = on(d, busy, cx, |this, _: &menus::StopAgent, _, cx| this.agent.pane.update(cx, |a, cx| a.stop(cx)));
        let d = on(d, true, cx, |this, to: &menus::SetAgent, _, cx| this.agent.pane.update(cx, |a, cx| a.choose_agent(&to.agent, cx)));
        let d = on(d, true, cx, |this, to: &menus::SetMode, _, cx| this.agent.pane.update(cx, |a, cx| a.choose_mode(&to.mode, cx)));
        let d = on(d, true, cx, |this, to: &menus::SetModel, _, cx| this.agent.pane.update(cx, |a, cx| a.choose_model(&to.agent, to.model.clone(), cx)));
        let d = on(d, true, cx, |this, _: &menus::AttachFiles, window, cx| {
            this.show_claude(window, cx);
            this.agent.pane.update(cx, |a, cx| a.pick_files(window, cx));
        });
        let d = on(d, selected, cx, |this, _: &menus::MentionItems, window, cx| {
            let paths = this.tree.read(cx).selection();
            this.mention(paths, window, cx);
        });
        let d = on(d, true, cx, |this, _: &menus::ShareFile, _, cx| this.agent.pane.update(cx, |a, cx| a.toggle_share_file(cx)));
        let d = on(d, true, cx, |this, _: &menus::ShareItems, _, cx| this.agent.pane.update(cx, |a, cx| a.toggle_share_items(cx)));
        let d = on(d, true, cx, |this, _: &menus::RefreshUsage, _, cx| this.agent.pane.update(cx, |a, cx| a.refresh_usage(cx)));
        let d = on(d, claude, cx, |this, _: &menus::SignIn, window, cx| this.agent_command("login", window, cx));
        on(d, claude, cx, |this, _: &menus::CheckInstall, window, cx| this.agent_command("doctor", window, cx))
    }

    fn agent_command(&mut self, name: &str, window: &mut Window, cx: &mut Ctx) {
        self.show_claude(window, cx);
        self.agent.pane.update(cx, |a, cx| a.run_command(name, window, cx));
    }

    fn git_commands(&self, d: Stateful<Div>, cx: &mut Ctx) -> Stateful<Div> {
        let git = self.git.read(cx);
        let can = git.can();
        let changed = self.front_path(cx).is_some_and(|p| git.changed(&p));
        let d = on(d, can.commit, cx, |this, _: &menus::Commit, window, cx| {
            this.show_side(true, cx);
            this.git.update(cx, |g, cx| g.start_commit(window, cx));
        });
        let d = on(d, can.push, cx, |this, _: &menus::Push, _, cx| {
            this.show_side(true, cx);
            this.git.update(cx, |g, cx| g.push(cx));
        });
        // the steps are at the top of Changes
        let d = on(d, can.publish, cx, |this, _: &menus::Publish, _, cx| this.show_side(true, cx));
        let d = on(d, can.open, cx, |this, _: &menus::OpenRepository, _, cx| this.git.update(cx, |g, cx| g.open_page(cx)));
        let d = on(d, true, cx, |this, _: &menus::RefreshGit, _, cx| this.git.update(cx, |g, cx| g.refresh_all(cx)));
        let d = on(d, changed, cx, |this, _: &menus::ShowDiff, window, cx| {
            if let Some(p) = this.front_path(cx) {
                this.open_diff(p, window, cx);
            }
        });
        on(d, changed, cx, |this, _: &menus::DiscardChanges, window, cx| {
            if let Some(p) = this.front_path(cx) {
                this.git.update(cx, |g, cx| g.discard(&p, window, cx));
            }
        })
    }
}
