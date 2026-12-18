//! Naming from a tab's title, in a box in the tab: double-click a file tab to
//! rename the file on disk (fs.rename), name an untitled document to save it,
//! and double-click the Claude tab to name the conversation.

use super::*;

/// The editable part of a file name: before its extension (`dir/name.ext` -> `name`).
fn stem_range(path: &str) -> std::ops::Range<usize> {
    let base = path.rfind('/').map_or(0, |k| k + 1);
    let end = path[base..].rfind('.').filter(|&d| d > 0).map_or(path.len(), |d| base + d);
    base..end
}

/// What was typed as a project path: no leading `./` or `/`, None when empty.
fn typed_path(to: Option<String>) -> Option<String> {
    to.map(|t| t.trim().trim_start_matches("./").trim_start_matches('/').to_string()).filter(|t| !t.is_empty())
}

/// The box in a tab: Enter finishes with its text, Escape with None (`done`).
pub(super) fn name_box(id: ElementId, input: &Entity<InputState>, v: WeakEntity<Workspace>, done: impl Fn(&mut Workspace, Option<String>, &mut Window, &mut Context<Workspace>) + 'static) -> AnyElement {
    let value = input.clone();
    div()
        .id(id)
        .w(px(220.))
        .capture_key_down(move |ev: &KeyDownEvent, window, cx| {
            if !matches!(ev.keystroke.key.as_str(), "escape" | "enter") {
                return;
            }
            cx.stop_propagation();
            let to = (ev.keystroke.key == "enter").then(|| value.read(cx).value().to_string());
            // the workspace outlives its tabs' boxes; if not, there's nothing to name
            let _ = v.update(cx, |this, cx| done(this, to, window, cx));
        })
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(Input::new(input).xsmall())
        .into_any_element()
}

impl Workspace {
    /// A box in tab `i` for its path: an untitled document's first save, or
    /// renaming a file (the name part selected, so typing replaces it).
    pub(super) fn start_naming(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get(i).filter(|t| t.is_file()) else { return };
        let (initial, select) = match t.untitled {
            Some(_) => {
                let dir = self.near_dir();
                let n = dir.len();
                (dir, n..n)
            }
            None => (t.path.clone(), stem_range(&t.path)),
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("path/in/project.ext").default_value(initial));
        input.update(cx, |s, cx| s.set_selected_range(select, cx));
        let editor = t.editor.clone();
        let sub = cx.subscribe_in(&input, window, move |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Blur) {
                this.finish_naming(&editor, None, window, cx);
            }
        });
        let focus = input.read(cx).focus_handle(cx);
        self.tabs[i].naming = Some((input, sub));
        self.activate(i, window, cx);
        // activate focused the editor: the box wins
        window.defer(cx, move |window, cx| focus.focus(window, cx));
    }

    /// The folder of the file you last looked at, for a new document's name.
    fn near_dir(&self) -> String {
        self.tabs
            .iter()
            .rfind(|t| t.untitled.is_none() && t.is_file())
            .and_then(|t| t.path.rfind('/').map(|k| t.path[..=k].to_string()))
            .unwrap_or_default()
    }

    /// Enter in the naming box (`to`), or Escape / clicking away (None).
    pub(super) fn finish_naming(&mut self, editor: &Entity<EditorState>, to: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.tabs.iter().position(|t| t.is_file() && t.editor == *editor) else { return };
        if self.tabs[i].naming.take().is_none() {
            return;
        }
        editor.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
        let Some(to) = typed_path(to) else { return };
        if to.ends_with('/') {
            self.message = "Give the file a name, not just a folder.".into();
            return;
        }
        if to == self.tabs[i].path && self.tabs[i].untitled.is_none() {
            return; // unchanged
        }
        if self.tabs.iter().enumerate().any(|(j, t)| j != i && t.path == to && t.is_file()) {
            self.message = format!("{to} is already open in a tab.").into();
            return;
        }
        if self.tabs[i].untitled.is_some() {
            self.save_as(editor.clone(), to, window, cx);
        } else {
            self.rename_file(i, to, window, cx);
        }
    }

    /// Writes an untitled document to `to` (asking before replacing a file);
    /// the tab becomes that file's tab, keeping its undo history.
    fn save_as(&mut self, editor: Entity<EditorState>, to: String, window: &mut Window, cx: &mut Context<Self>) {
        let rpc = self.rpc.clone();
        let content = editor.read(cx).value().to_string();
        let task = cx.spawn_in(window, async move |this, cx| {
            if rpc.call("fs.stat", json!({ "path": to })).await.is_ok() {
                let Ok(answer) = this.update_in(cx, |_, window, cx| window.prompt(PromptLevel::Warning, &format!("{to} already exists."), Some("Replace it?"), &["Replace", "Cancel"], cx)) else { return };
                if answer.await != Ok(0) {
                    return;
                }
            }
            let res = rpc.call("fs.write", json!({ "path": to, "content": content })).await;
            let _ = this.update(cx, |this, cx| match res {
                Err(e) => {
                    this.message = format!("Could not save {to}: {e}").into();
                    cx.notify();
                }
                Ok(_) => {
                    let Some(t) = this.tabs.iter_mut().find(|t| t.is_file() && t.editor == editor) else { return };
                    t.untitled = None;
                    t.dirty = t.editor.read(cx).value().as_ref() != content;
                    t.saved = content;
                    this.follow(&editor, &to, cx);
                }
            });
        });
        self._tasks.push(task);
    }

    /// Renames tab `i`'s file on disk; the daemon refuses to replace one.
    fn rename_file(&mut self, i: usize, to: String, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.tabs[i].path.clone();
        let editor = self.tabs[i].editor.clone();
        let rpc = self.rpc.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let res = rpc.call("fs.rename", json!({ "from": from, "to": to })).await;
            let _ = this.update(cx, |this, cx| match res {
                Err(e) => {
                    this.message = format!("Could not rename {from}: {e}").into();
                    cx.notify();
                }
                Ok(_) => {
                    this.tree.update(cx, |tree, cx| tree.refresh(std::slice::from_ref(&from), cx));
                    this.follow(&editor, &to, cx);
                }
            });
        });
        self._tasks.push(task);
    }

    /// The tab of `editor` now shows the file at `to` (its unsaved edits and
    /// undo history kept), and the tree shows it selected.
    fn follow(&mut self, editor: &Entity<EditorState>, to: &str, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.iter_mut().find(|t| t.is_file() && t.editor == *editor) else { return };
        t.path = to.to_string();
        t.language = language_for(to);
        let lang = t.language;
        t.editor.update(cx, |e, cx| e.set_highlighter(lang, cx));
        self.message = "".into();
        self.tree.update(cx, |tree, cx| {
            tree.refresh(&[to.to_string()], cx);
            tree.reveal(to, cx);
        });
        cx.notify();
    }

    /// Double-click the Claude tab: a box for the conversation's name.
    pub(super) fn start_claude_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_claude(window, cx);
        let title = self.agent.read(cx).conversation_title();
        let n = title.len();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Name this conversation").default_value(title));
        input.update(cx, |s, cx| s.set_selected_range(0..n, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Blur) {
                this.finish_claude_naming(None, window, cx);
            }
        });
        let focus = input.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        self.claude_naming = Some((input, sub));
        cx.notify();
    }

    /// Enter in the Claude tab's box names the conversation; Escape keeps its name.
    pub(super) fn finish_claude_naming(&mut self, to: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.claude_naming.take().is_none() {
            return;
        }
        if let Some(t) = to {
            self.agent.update(cx, |a, cx| a.rename_conversation(&t, cx));
        }
        self.agent.read(cx).composer_focus(cx).focus(window, cx);
        cx.notify();
    }

    /// The Claude tab's title: the conversation's name, or its box while naming.
    pub(super) fn claude_label(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some((input, _)) = &self.claude_naming {
            return name_box("claude-name-box".into(), input, cx.entity().downgrade(), |this, to, window, cx| this.finish_claude_naming(to, window, cx));
        }
        let title = self.agent.read(cx).conversation_title();
        let name: SharedString = if title.is_empty() { "Claude".into() } else { title.into() };
        div().max_w(px(220.)).truncate().child(name).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{stem_range, typed_path};

    #[test]
    fn stems_and_paths() {
        assert_eq!(stem_range("src/main.rs"), 4..8);
        assert_eq!(stem_range("Makefile"), 0..8);
        assert_eq!(stem_range("a/.env"), 2..6);
        assert_eq!(typed_path(Some(" ./a/b.txt ".into())).as_deref(), Some("a/b.txt"));
        assert_eq!(typed_path(Some("  ".into())), None);
    }
}
