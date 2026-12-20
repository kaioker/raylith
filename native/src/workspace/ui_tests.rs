//! The workspace driven headlessly (GPUI's test platform) against a real
//! raylithd in a temporary repository: `cargo test -- --ignored` (see testkit).

use super::Workspace;
use gpui::{ExternalPaths, FileDropEvent, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, VisualTestContext};
use gpui_kit::{Entity, Focusable as _};

use crate::testkit::settle;

/// A workspace window on a fresh test repository.
fn open(name: &str) -> (crate::testkit::Daemon, Entity<Workspace>, &'static mut VisualTestContext) {
    let mut cx = crate::testkit::ui_app();
    let d = crate::testkit::local_daemon(name);
    let conn = d.connected();
    let handle = cx.add_window(|window, cx| Workspace::new(conn, window, cx, Box::new(|_, _| {})));
    let ws = handle.root(&mut cx).expect("workspace window");
    let vcx = VisualTestContext::from_window(handle.into(), &cx).into_mut();
    // the test context lives as long as the test process; leaking it keeps the window alive
    std::mem::forget(cx);
    (d, ws, vcx)
}

/// Clicks the middle of the element marked `selector` (debug_selector).
fn click(cx: &mut VisualTestContext, selector: &'static str, modifiers: Modifiers) {
    cx.run_until_parked();
    let b = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), modifiers);
    cx.run_until_parked();
}

/// The open tab for `path` (a file tab, not a diff or review).
fn tab_of(ws: &Entity<Workspace>, cx: &mut VisualTestContext, path: &str) -> Option<usize> {
    ws.read_with(cx, |w, _| w.tabs.iter().position(|t| t.path == path && t.is_file()))
}

/// The text in tab `i`'s editor.
fn text_of(ws: &Entity<Workspace>, cx: &mut VisualTestContext, i: usize) -> String {
    ws.read_with(cx, |w, cx| w.tabs[i].editor.read(cx).value().to_string())
}

/// Opens `path` as the tree's Enter would, and waits for its tab.
fn open_file(ws: &Entity<Workspace>, cx: &mut VisualTestContext, path: &str) -> usize {
    let p = path.to_string();
    ws.update_in(cx, |w, window, cx| w.open(p, window, cx));
    assert!(settle(cx, |cx| tab_of(ws, cx, path).is_some()), "{path} never opened");
    tab_of(ws, cx, path).unwrap_or_default()
}

#[test]
#[ignore]
fn opens_and_toggles_the_terminal() {
    let (_d, ws, cx) = open("ui-open");
    assert!(settle(cx, |cx| ws.read_with(cx, |w, cx| w.git.read(cx).branch().as_deref() == Some("main"))), "branch never showed");
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.changes == 2)), "changed count");
    assert!(ws.read_with(cx, |w, _| w.terminal_open));
    cx.simulate_keystrokes("ctrl-`");
    assert!(!ws.read_with(cx, |w, _| w.terminal_open));
}

#[test]
#[ignore]
fn new_document_saves_where_you_name_it() {
    let (d, ws, cx) = open("ui-new");
    let repo = d.repo().expect("local").to_path_buf();
    ws.update_in(cx, |w, window, cx| w.new_document(window, cx));
    let i = ws.read_with(cx, |w, _| w.tabs.len() - 1);
    assert_eq!(ws.read_with(cx, |w, _| super::tab_name(&w.tabs[i])), "Untitled-1");
    let editor = ws.read_with(cx, |w, _| w.tabs[i].editor.clone());
    editor.update_in(cx, |e, window, cx| e.replace_all("hello\n", window, cx));
    settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].dirty));
    cx.simulate_keystrokes("cmd-s");
    assert!(ws.read_with(cx, |w, _| w.tabs[i].naming.is_some()), "no name box after Cmd+S");
    let input = ws.read_with(cx, |w, _| w.tabs[i].naming.as_ref().map(|(n, _)| n.clone())).expect("name box");
    input.update_in(cx, |n, window, cx| n.set_value("notes/first.txt", window, cx));
    ws.update_in(cx, |w, window, cx| w.finish_naming(&editor, Some("notes/first.txt".into()), window, cx));
    assert!(settle(cx, |_| repo.join("notes/first.txt").exists()), "not written");
    assert_eq!(std::fs::read_to_string(repo.join("notes/first.txt")).ok().as_deref(), Some("hello\n"));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].path == "notes/first.txt" && w.tabs[i].untitled.is_none() && !w.tabs[i].dirty)));
}

#[test]
#[ignore]
fn closing_with_unsaved_changes_asks() {
    let (_d, ws, cx) = open("ui-close");
    let i = open_file(&ws, cx, "a.txt");
    let editor = ws.read_with(cx, |w, _| w.tabs[i].editor.clone());
    editor.update_in(cx, |e, window, cx| e.replace_all("changed\n", window, cx));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].dirty)));
    assert!(!cx.simulate_close(), "closed without asking");
    cx.run_until_parked();
    let (msg, _) = cx.cx.pending_prompt().expect("a prompt");
    assert!(msg.contains("unsaved"), "{msg}");
    cx.cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |w, _| w.leaving), "Cancel still closed");
}

#[test]
#[ignore]
fn disk_changes_reload_or_mark_a_conflict() {
    let (d, ws, cx) = open("ui-disk");
    let repo = d.repo().expect("local").to_path_buf();
    let i = open_file(&ws, cx, "a.txt");
    assert!(settle(cx, |cx| text_of(&ws, cx, i) == "a\n"));
    // clean tab: takes the new text
    std::fs::write(repo.join("a.txt"), "from disk\n").expect("write");
    assert!(settle(cx, |cx| text_of(&ws, cx, i) == "from disk\n"), "clean tab didn't reload: {:?}", text_of(&ws, cx, i));
    // edited tab: marked, and saving asks
    let editor = ws.read_with(cx, |w, _| w.tabs[i].editor.clone());
    editor.update_in(cx, |e, window, cx| e.replace_all("mine\n", window, cx));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].dirty)));
    std::fs::write(repo.join("a.txt"), "theirs\n").expect("write");
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].conflict)), "no conflict mark");
    assert_eq!(text_of(&ws, cx, i), "mine\n");
    cx.simulate_keystrokes("cmd-s");
    let (msg, _) = cx.cx.pending_prompt().expect("overwrite prompt");
    assert!(msg.contains("changed on disk"), "{msg}");
    cx.cx.simulate_prompt_answer("Overwrite");
    assert!(settle(cx, |_| std::fs::read_to_string(repo.join("a.txt")).ok().as_deref() == Some("mine\n")), "not overwritten");
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| !w.tabs[i].dirty && !w.tabs[i].conflict)));
}

/// Drops `paths` from outside the window at the middle of `selector`.
fn drop_on(cx: &mut VisualTestContext, selector: &'static str, paths: Vec<std::path::PathBuf>) {
    cx.run_until_parked();
    let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't on screen")).center();
    cx.simulate_event(FileDropEvent::Entered { position: at, paths: ExternalPaths(paths.into_iter().collect()) });
    cx.simulate_event(FileDropEvent::Pending { position: at });
    cx.simulate_event(FileDropEvent::Submit { position: at });
    cx.run_until_parked();
}

#[test]
#[ignore]
fn dropping_files_on_the_tree_uploads_them() {
    let (d, ws, cx) = open("ui-drop");
    let repo = d.repo().expect("local").to_path_buf();
    let here = std::env::temp_dir().join(format!("raylith-ui-drop-src-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&here); // left from an earlier run, or not there
    std::fs::create_dir_all(here.join("pics")).expect("dir");
    std::fs::write(here.join("pics/one.txt"), "1").expect("write");
    std::fs::write(here.join("a.txt"), "dropped").expect("write");
    assert!(settle(cx, |cx| cx.debug_bounds("file-tree").is_some()));
    drop_on(cx, "file-tree", vec![here.join("pics")]);
    assert!(settle(cx, |_| repo.join("pics/one.txt").exists()), "folder not uploaded");
    // a.txt is in the project already: asks, and Keep Them leaves it alone
    drop_on(cx, "file-tree", vec![here.join("a.txt")]);
    assert!(settle(cx, |cx| cx.cx.has_pending_prompt()), "didn't ask before replacing");
    let (msg, detail) = cx.cx.pending_prompt().unwrap_or_default();
    assert!(msg.contains("already in the project") && detail.contains("a.txt"), "{msg} / {detail}");
    cx.cx.simulate_prompt_answer("Keep Them");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).ok().as_deref(), Some("a\n"));
    // and Replace replaces
    drop_on(cx, "file-tree", vec![here.join("a.txt")]);
    assert!(settle(cx, |cx| cx.cx.has_pending_prompt()));
    cx.cx.simulate_prompt_answer("Replace");
    assert!(settle(cx, |_| std::fs::read_to_string(repo.join("a.txt")).ok().as_deref() == Some("dropped")), "not replaced");
    // the file is on disk a moment before the app hears so and selects it
    assert!(settle(cx, |cx| ws.read_with(cx, |w, cx| w.tree.read(cx).selection() == ["a.txt"])), "the dropped file isn't selected");
    std::fs::remove_dir_all(&here).expect("clean up");
}

#[test]
#[ignore]
fn status_bar_shows_usage_and_links_the_plan() {
    let (_d, ws, cx) = open("ui-status");
    assert!(settle(cx, |cx| cx.debug_bounds("sb-git").is_some()), "no branch item");
    // Claude on this computer: installed and logged in here, so the usage meter shows
    assert!(settle(cx, |cx| ws.read_with(cx, |w, cx| w.agent.read(cx).claude_ready().is_some())));
    if ws.read_with(cx, |w, cx| w.agent.read(cx).claude_ready()) != Some(true) {
        eprintln!("Claude isn't set up here: skipping the usage part");
        return;
    }
    assert!(settle(cx, |cx| cx.debug_bounds("sb-usage").is_some()), "no usage meter");
    click(cx, "sb-usage", Modifiers::none());
    assert!(ws.read_with(cx, |w, _| w.usage_open));
    assert!(settle(cx, |cx| cx.debug_bounds("usage-pop").is_some()), "no popover");
    click(cx, "sb-claude", Modifiers::none());
    let url = cx.cx.opened_url().unwrap_or_default();
    assert!(url.ends_with("/settings/billing"), "{url}");
    click(cx, "sb-git", Modifiers::none());
    assert!(ws.read_with(cx, |w, _| w.show_changes), "branch click didn't show Changes");
}

#[test]
#[ignore]
fn tab_bar_double_click_and_close_menus() {
    let (_d, ws, cx) = open("ui-tabs");
    for p in ["a.txt", "README.md"] {
        open_file(&ws, cx, p);
    }
    ws.update_in(cx, |w, window, cx| w.new_document(window, cx));
    assert_eq!(ws.read_with(cx, |w, _| w.tabs.len()), 3);
    // double-click the empty bar: a new Claude conversation, shown
    let at = cx.debug_bounds("tabs-rest").expect("empty bar").center();
    for n in 1..=2 {
        cx.simulate_event(MouseDownEvent { position: at, modifiers: Modifiers::none(), button: MouseButton::Left, click_count: n, first_mouse: false });
        cx.simulate_event(MouseUpEvent { position: at, modifiers: Modifiers::none(), button: MouseButton::Left, click_count: n });
    }
    cx.run_until_parked();
    assert!(ws.read_with(cx, |w, _| w.claude_active), "double-click didn't show Claude");
    assert_eq!(ws.read_with(cx, |w, _| w.tabs.len()), 3, "a double-click opened a tab");
    // Close Others keeps tab 0; the untitled one is clean, so nothing asks
    ws.update_in(cx, |w, window, cx| w.close_many(Some(0), window, cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |w, _| w.tabs.iter().map(|t| t.path.clone()).collect::<Vec<_>>()), ["a.txt"]);
    ws.update_in(cx, |w, window, cx| w.close_many(None, window, cx));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |w, _| w.tabs.is_empty()));
}

#[test]
#[ignore]
fn changes_open_a_live_diff() {
    let (_d, ws, cx) = open("ui-diff");
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.changes == 2)));
    ws.update(cx, |w, cx| w.show_side(true, cx));
    ws.update_in(cx, |w, window, cx| w.open_diff("README.md".into(), window, cx));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs.iter().any(|t| t.path == "README.md" && t.diff.is_some()))), "no diff tab");
    let label = ws.read_with(cx, |w, cx| {
        let i = w.active.unwrap_or_default();
        w.tabs[i].diff.as_ref().map(|d| d.read(cx).is_working())
    });
    assert_eq!(label, Some(true), "the active tab is the working-copy diff");
    assert!(tab_of(&ws, cx, "README.md").is_some(), "the file opened behind its diff");
}

#[test]
#[ignore]
fn the_terminal_runs_commands_and_takes_typing() {
    let (_d, ws, cx) = open("ui-term");
    let term = ws.read_with(cx, |w, _| w.terminal.clone());
    // what the setup card and gh do: type a command into the shell
    ws.update(cx, |w, cx| w.run_in_terminal("echo raylith-$((40+2))", cx));
    assert!(settle(cx, |cx| term.read_with(cx, |t, _| t.screen_text().contains("raylith-42"))), "command didn't run:\n{}", term.read_with(cx, |t, _| t.screen_text()));
    // typing goes through the input handler, as a keyboard or an input method does
    term.update_in(cx, |t, window, cx| t.focus_handle(cx).focus(window, cx));
    cx.simulate_input("echo typed-$((6*7))");
    cx.simulate_keystrokes("enter");
    assert!(settle(cx, |cx| term.read_with(cx, |t, _| t.screen_text().contains("typed-42"))), "typing didn't reach the shell:\n{}", term.read_with(cx, |t, _| t.screen_text()));
}

#[test]
#[ignore]
fn tree_rename_with_f2_then_enter_opens() {
    let (d, ws, cx) = open("ui-rename");
    let repo = d.repo().expect("local").to_path_buf();
    open_file(&ws, cx, "a.txt");
    let tree = ws.read_with(cx, |w, _| w.tree.clone());
    assert!(settle(cx, |cx| cx.debug_bounds("file-tree").is_some()));
    tree.update(cx, |t, cx| t.reveal("a.txt", cx));
    tree.update_in(cx, |t, window, cx| t.focus_handle(cx).focus(window, cx));
    cx.simulate_keystrokes("f2");
    cx.run_until_parked();
    // the box selects the stem: typing replaces "a", keeping ".txt"
    cx.simulate_input("renamed");
    cx.simulate_keystrokes("enter");
    assert!(settle(cx, |_| repo.join("renamed.txt").exists() && !repo.join("a.txt").exists()), "not renamed on disk");
    // as the Tauri client did: the clean tab closes and, being the one shown, reopens under the new name
    assert!(settle(cx, |cx| tab_of(&ws, cx, "renamed.txt").is_some() && tab_of(&ws, cx, "a.txt").is_none()), "the open tab didn't follow the rename");
    let i = tab_of(&ws, cx, "renamed.txt").unwrap_or_default();
    assert!(settle(cx, |cx| tree.read_with(cx, |t, _| t.selection() == ["renamed.txt"])), "the new name isn't selected");
    // Enter in the tree opens (here: shows the tab that's already open)
    ws.update_in(cx, |w, window, cx| w.show_claude(window, cx));
    tree.update_in(cx, |t, window, cx| t.focus_handle(cx).focus(window, cx));
    cx.simulate_keystrokes("enter");
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| !w.claude_active && w.active == Some(i))), "Enter didn't open the file");
}

#[test]
#[ignore]
fn explorer_selection_goes_with_the_message() {
    let (_d, ws, cx) = open("ui-chip");
    let (tree, agent) = ws.read_with(cx, |w, _| (w.tree.clone(), w.agent.clone()));
    assert!(settle(cx, |cx| cx.debug_bounds("file-tree").is_some()));
    tree.update(cx, |t, cx| t.reveal("README.md", cx));
    assert!(settle(cx, |cx| agent.read_with(cx, |a, cx| a.tree_files(cx) == ["README.md"])), "the agent didn't get the tree's selection");
    // the same file open in the editor: said once, as the open file, not twice
    open_file(&ws, cx, "README.md");
    assert!(settle(cx, |cx| agent.read_with(cx, |a, cx| a.tree_files(cx).is_empty())), "selected and open counted twice");
}

/// A double-click at the middle of `selector` (two clicks, the second counted as such).
fn double_click(cx: &mut VisualTestContext, selector: &'static str) {
    cx.run_until_parked();
    let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't on screen")).center();
    for n in 1..=2 {
        cx.simulate_event(MouseDownEvent { position: at, modifiers: Modifiers::none(), button: MouseButton::Left, click_count: n, first_mouse: false });
        cx.simulate_event(MouseUpEvent { position: at, modifiers: Modifiers::none(), button: MouseButton::Left, click_count: n });
    }
    cx.run_until_parked();
}

#[test]
#[ignore]
fn tree_click_attaches_and_double_click_opens() {
    let (_d, ws, cx) = open("ui-clicks");
    let agent = ws.read_with(cx, |w, _| w.agent.clone());
    assert!(settle(cx, |cx| cx.debug_bounds("row-a.txt").is_some()), "no row for a.txt");
    // one click: selected, and it goes with the next message; nothing opens
    click(cx, "row-a.txt", Modifiers::none());
    assert!(settle(cx, |cx| agent.read_with(cx, |a, cx| a.tree_files(cx) == ["a.txt"])), "a click didn't attach the file");
    assert!(tab_of(&ws, cx, "a.txt").is_none(), "a single click opened the file");
    // Cmd/Ctrl-click adds one: both go along
    let add = if cfg!(target_os = "macos") { Modifiers::command() } else { Modifiers::control() };
    click(cx, "row-README.md", add);
    assert!(settle(cx, |cx| agent.read_with(cx, |a, cx| a.tree_files(cx).len() == 2)), "multi-select didn't attach both");
    // a double-click opens it in the editor, and doesn't start a rename
    double_click(cx, "row-a.txt");
    assert!(settle(cx, |cx| tab_of(&ws, cx, "a.txt").is_some()), "double-click didn't open the file");
    assert!(ws.read_with(cx, |w, _| !w.claude_active), "the file isn't the tab shown");
    assert!(cx.debug_bounds("row-a.txt").is_some(), "the row turned into a rename box");
}

#[test]
#[ignore]
fn double_click_a_file_tab_renames_the_file() {
    let (d, ws, cx) = open("ui-tab-rename");
    let repo = d.repo().expect("local").to_path_buf();
    let i = open_file(&ws, cx, "a.txt");
    // an unsaved edit survives the rename
    let editor = ws.read_with(cx, |w, _| w.tabs[i].editor.clone());
    editor.update_in(cx, |e, window, cx| e.replace_all("edited\n", window, cx));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].dirty)));
    double_click(cx, "tab-0");
    assert!(ws.read_with(cx, |w, _| w.tabs[i].naming.is_some()), "no name box in the tab");
    // the name part is selected: typing replaces it and keeps .txt
    cx.simulate_input("notes");
    cx.simulate_keystrokes("enter");
    assert!(settle(cx, |_| repo.join("notes.txt").exists() && !repo.join("a.txt").exists()), "not renamed on disk");
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].path == "notes.txt")), "the tab didn't follow");
    assert!(ws.read_with(cx, |w, _| w.tabs[i].dirty), "the unsaved edit was lost");
    assert_eq!(text_of(&ws, cx, i), "edited\n");
    let tree = ws.read_with(cx, |w, _| w.tree.clone());
    assert!(settle(cx, |cx| tree.read_with(cx, |t, _| t.selection() == ["notes.txt"])), "the tree didn't follow");
    // a name that's taken: refused, nothing moves
    double_click(cx, "tab-0");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("README.md");
    cx.simulate_keystrokes("enter");
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.message.contains("already exists"))), "no message for a taken name");
    assert!(repo.join("notes.txt").exists());
}

#[test]
#[ignore]
fn naming_an_untitled_tab_saves_it() {
    let (d, ws, cx) = open("ui-untitled-name");
    let repo = d.repo().expect("local").to_path_buf();
    ws.update_in(cx, |w, window, cx| w.new_document(window, cx));
    let i = ws.read_with(cx, |w, _| w.tabs.len() - 1);
    let editor = ws.read_with(cx, |w, _| w.tabs[i].editor.clone());
    editor.update_in(cx, |e, window, cx| e.replace_all("draft\n", window, cx));
    double_click(cx, "tab-0");
    assert!(ws.read_with(cx, |w, _| w.tabs[i].naming.is_some()), "no name box");
    cx.simulate_input("drafts/one.md");
    cx.simulate_keystrokes("enter");
    assert!(settle(cx, |_| std::fs::read_to_string(repo.join("drafts/one.md")).ok().as_deref() == Some("draft\n")), "not saved");
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].untitled.is_none() && w.tabs[i].path == "drafts/one.md" && !w.tabs[i].dirty)));
}

#[test]
#[ignore]
fn double_click_the_claude_tab_names_the_conversation() {
    let (_d, ws, cx) = open("ui-claude-name");
    let agent = ws.read_with(cx, |w, _| w.agent.clone());
    double_click(cx, "tab-claude");
    assert!(ws.read_with(cx, |w, _| w.claude_naming.is_some() && w.claude_active), "no name box on the Claude tab");
    cx.simulate_input("Fix the build");
    cx.simulate_keystrokes("enter");
    assert!(ws.read_with(cx, |w, _| w.claude_naming.is_none()));
    assert_eq!(agent.read_with(cx, |a, _| a.conversation_title()), "Fix the build");
    // Escape keeps the name
    double_click(cx, "tab-claude");
    cx.simulate_input("Something else");
    cx.simulate_keystrokes("escape");
    assert_eq!(agent.read_with(cx, |a, _| a.conversation_title()), "Fix the build");
    // the empty bar's double-click still starts a new (unnamed) conversation
    double_click(cx, "tabs-rest");
    assert_eq!(agent.read_with(cx, |a, _| a.conversation_title()), "");
}

/// Opens the dropdown at `selector`, moves down `steps` items and picks that one.
fn pick_from(cx: &mut VisualTestContext, selector: &'static str, steps: usize) {
    click(cx, selector, Modifiers::none());
    for _ in 0..steps {
        cx.simulate_keystrokes("down");
    }
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

#[test]
#[ignore]
fn mode_and_model_are_dropdowns() {
    let (_d, ws, cx) = open("ui-pickers");
    let agent = ws.read_with(cx, |w, _| w.agent.clone());
    assert!(settle(cx, |cx| cx.debug_bounds("mode-picker").is_some() && cx.debug_bounds("model-picker").is_some()), "no pickers under the message box");
    let (mode, model) = agent.read_with(cx, |a, _| a.mode_and_model());
    assert_eq!((mode.as_str(), model.as_str()), ("auto", ""), "unexpected starting choices");
    // the second mode, Edit automatically; the fourth model, Haiku
    pick_from(cx, "mode-picker", 2);
    assert_eq!(agent.read_with(cx, |a, _| a.mode_and_model().0), "acceptEdits");
    pick_from(cx, "model-picker", 4);
    assert_eq!(agent.read_with(cx, |a, _| a.mode_and_model().1), "haiku");
    // Escape closes a menu without changing anything
    click(cx, "mode-picker", Modifiers::none());
    cx.simulate_keystrokes("down escape");
    cx.run_until_parked();
    assert_eq!(agent.read_with(cx, |a, _| a.mode_and_model()), ("acceptEdits".to_string(), "haiku".to_string()));
}

#[test]
#[ignore]
fn servers_have_their_own_colors() {
    use crate::servers;
    let mut cx = crate::testkit::ui_app();
    let d = crate::testkit::local_daemon("ui-servers");
    let mut open = |server: &str| {
        let conn = crate::connect::Connected { server: server.to_string(), ..d.connected() };
        cx.add_window(|window, cx| Workspace::new(conn, window, cx, Box::new(|_, _| {})))
    };
    let (a, b) = (open("color-a"), open("color-b"));
    let colors = |cx: &gpui::TestAppContext| cx.read(|cx| (servers::color("color-a", cx), servers::color("color-b", cx)));
    let (was_a, was_b) = colors(&cx);
    assert_ne!(was_a, was_b, "two servers look the same");
    for w in [a, b] {
        let vcx = VisualTestContext::from_window(w.into(), &cx).into_mut();
        vcx.run_until_parked();
        for part in ["server", "composer-server", "sb-conn"] {
            assert!(vcx.debug_bounds(part).is_some(), "{part} isn't on screen");
        }
    }
    // the name in the top bar opens the colors; picking one sticks, and only for that server
    let vcx = VisualTestContext::from_window(a.into(), &cx).into_mut();
    click(vcx, "server", Modifiers::none());
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    let (now_a, now_b) = colors(&cx);
    assert_ne!(now_a, was_a, "the menu didn't change the color");
    assert_eq!(now_b, was_b);
    cx.update(servers::init); // as after a restart
    assert_eq!(colors(&cx), (now_a, now_b), "not remembered");
    std::mem::forget(cx);
}

#[test]
#[ignore]
fn stacked_tabs_take_their_own_clicks() {
    let (_d, ws, cx) = open("ui-stack");
    for path in ["README.md", "a.txt", "new.txt"] {
        open_file(&ws, cx, path);
    }
    let active = |cx: &mut VisualTestContext| ws.read_with(cx, |w, _| w.active);
    // once the tabs have slid to their places, each overlaps the next by this much
    let overlap = |cx: &mut VisualTestContext| {
        ws.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        let (a, b) = (cx.debug_bounds("tab-0").expect("tab 0"), cx.debug_bounds("tab-1").expect("tab 1"));
        (a.right() - b.left(), gpui::point(b.left() + super::px(super::OVERLAP / 2.), b.center().y))
    };
    assert!(settle(cx, |cx| overlap(cx).0 == super::px(super::OVERLAP)), "{:?}", overlap(cx).0);

    // where tabs 0 and 1 overlap, the one nearer the front is on top
    let shared = overlap(cx).1;
    cx.simulate_click(shared, Modifiers::default());
    assert_eq!(active(cx), Some(1), "tab 2 was in front, so 1 covers 0");
    click(cx, "tab-claude", Modifiers::default());
    assert!(ws.read_with(cx, |w, _| w.claude_active));
    cx.simulate_click(shared, Modifiers::default());
    assert_eq!(active(cx), Some(0), "Claude was in front, so 0 covers 1");

    // closed with their ×, tabs keep their widths until the pointer leaves the bar
    ws.update_in(cx, |w, window, cx| w.close_from_x(0, window, cx));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |w, _| w.frozen.is_some()));
    let bar = cx.debug_bounds("tab-claude").expect("claude tab").center();
    cx.simulate_mouse_move(bar, None, Modifiers::default());
    assert!(ws.read_with(cx, |w, _| w.frozen.is_some()), "still over the bar");
    cx.simulate_mouse_move(bar + gpui::point(super::px(0.), super::px(200.)), None, Modifiers::default());
    assert!(ws.read_with(cx, |w, _| w.frozen.is_none()), "left the bar");
}
