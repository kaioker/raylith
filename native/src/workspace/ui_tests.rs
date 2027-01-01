//! The workspace driven headlessly (GPUI's test platform) against a real
//! raylithd in a temporary repository: `cargo test -- --ignored` (see testkit).

use super::Workspace;
use crate::agent::Draft;
use gpui::{ExternalPaths, FileDropEvent, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, VisualTestContext};
use gpui_kit::{AppContext as _, Entity, Focusable as _, point, px};

use crate::testkit::settle;

/// A workspace window on a fresh test repository.
fn open(name: &str) -> (crate::testkit::Daemon, Entity<Workspace>, &'static mut VisualTestContext) {
    let mut cx = crate::testkit::ui_app();
    let d = crate::testkit::local_daemon(name);
    let conn = d.connected();
    let handle = cx.add_window(|window, cx| Workspace::new(conn, window, cx, Box::new(|_, _, _| {})));
    let ws = handle.root(&mut cx).expect("workspace window");
    let vcx = VisualTestContext::from_window(handle.into(), &cx).into_mut();
    // the test context lives as long as the test process; leaking it keeps the window alive
    std::mem::forget(cx);
    (d, ws, vcx)
}

/// The same, inside the toolkit's root as the app's windows are: it does the copying.
fn open_rooted(name: &str) -> (crate::testkit::Daemon, Entity<Workspace>, &'static mut VisualTestContext) {
    let mut cx = crate::testkit::ui_app();
    let d = crate::testkit::local_daemon(name);
    let conn = d.connected();
    let mut ws = None;
    let handle = cx.add_window(|window, cx| {
        let view = cx.new(|cx| Workspace::new(conn, window, cx, Box::new(|_, _, _| {})));
        ws = Some(view.clone());
        gpui_kit::base::Root::new(view, window, cx)
    });
    let vcx = VisualTestContext::from_window(handle.into(), &cx).into_mut();
    std::mem::forget(cx); // as in open
    (d, ws.expect("made with the window"), vcx)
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

/// Whether a conversation is the tab in front.
fn claude_shown(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    ws.read_with(cx, |w, _| w.active.is_some_and(|i| w.tabs[i].claude.is_some()))
}

/// The tabs' names, in order.
fn titles(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |w, cx| (0..w.tabs.len()).map(|i| w.title(i, cx)).collect())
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
    ws.update_in(cx, |w, window, cx| w.finish_naming(w.tabs[i].id, Some("notes/first.txt".into()), window, cx));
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
    assert!(settle(cx, |cx| ws.read_with(cx, |w, cx| w.agent.pane.read(cx).claude_ready().is_some())));
    if ws.read_with(cx, |w, cx| w.agent.pane.read(cx).claude_ready()) != Some(true) {
        eprintln!("Claude isn't set up here: skipping the usage part");
        return;
    }
    assert!(settle(cx, |cx| cx.debug_bounds("sb-usage").is_some()), "no usage meter");
    click(cx, "sb-usage", Modifiers::none());
    assert!(ws.read_with(cx, |w, _| w.usage_open.is_open()));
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
    assert_eq!(titles(&ws, cx), ["Agent", "a.txt", "README.md", "Untitled-1"]);
    // double-click the empty bar: a new conversation, in a tab of its own, every time
    for n in 5..=6 {
        double_click(cx, "tabs-rest");
        assert_eq!(ws.read_with(cx, |w, _| (w.tabs.len(), w.active)), (n, Some(n - 1)), "no new tab in front");
        assert!(claude_shown(&ws, cx));
    }
    // closing it goes back to its neighbour
    ws.update_in(cx, |w, window, cx| w.close_from_x(5, window, cx));
    assert_eq!(titles(&ws, cx), ["Agent", "a.txt", "README.md", "Untitled-1", "Agent"]);
    // Close Others keeps a.txt; the untitled one is clean, so nothing asks
    ws.update_in(cx, |w, window, cx| w.close_many(Some(w.tabs[1].id), window, cx));
    assert_eq!(titles(&ws, cx), ["a.txt"]);
    // with everything closed there's Claude, and that one stays
    ws.update_in(cx, |w, window, cx| w.close_many(None, window, cx));
    assert_eq!(titles(&ws, cx), ["Agent"]);
    cx.simulate_keystrokes("cmd-w ctrl-w");
    assert_eq!(titles(&ws, cx), ["Agent"]);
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
    let term = ws.read_with(cx, |w, _| w.terminal().clone());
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
fn the_terminal_scrolls_by_its_handle() {
    let (_d, ws, cx) = open("ui-term-bar");
    let term = ws.read_with(cx, |w, _| w.terminal().clone());
    ws.update(cx, |w, cx| w.run_in_terminal("seq 1000 1400", cx));
    let shows = |cx: &mut VisualTestContext, what: &str| term.read_with(cx, |t, _| t.screen_text().contains(what));
    assert!(settle(cx, |cx| shows(cx, "1399")), "it never ran");
    let at = cx.debug_bounds("terminal").expect("the terminal");
    // by its end, at the bottom of the right edge, to the top and back
    let (x, bottom, top) = (at.right() - px(7.), at.bottom() - px(12.), at.top() + px(40.));
    let left = MouseButton::Left;
    // while it's dragged, frames are held to 60 a second or so
    let drawn = |cx: &mut VisualTestContext| {
        cx.executor().advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
    };
    cx.simulate_mouse_down(point(x, bottom), left, Modifiers::none());
    cx.simulate_mouse_move(point(x, top - px(200.)), left, Modifiers::none());
    drawn(cx);
    assert!(shows(cx, "seq 1000") && !shows(cx, "1399"), "not at the start:\n{}", term.read_with(cx, |t, _| t.screen_text()));
    cx.simulate_mouse_move(point(x, bottom + px(200.)), left, Modifiers::none());
    cx.simulate_mouse_up(point(x, bottom), left, Modifiers::none());
    drawn(cx);
    assert!(shows(cx, "1399") && !shows(cx, "seq 1000"), "not back at the end:\n{}", term.read_with(cx, |t, _| t.screen_text()));
}

#[test]
#[ignore]
fn alt_up_in_the_message_box_goes_to_what_you_asked() {
    let (_d, ws, cx) = open("ui-prompt-keys");
    let pane = ws.read_with(cx, |w, _| w.agent.pane.clone());
    pane.update(cx, |p, cx| p.pretend_asked("Where was I?", 30, cx));
    ws.update_in(cx, |w, window, cx| w.ask_claude(&super::AskClaude, window, cx));
    cx.run_until_parked();
    let far = |cx: &mut VisualTestContext| pane.read_with(cx, |p, _| p.left_below());
    let end = far(cx);
    cx.simulate_keystrokes("alt-up");
    cx.run_until_parked();
    let up = far(cx);
    assert!(up > end + px(300.), "it stayed: {end:?}, {up:?}");
    cx.simulate_keystrokes("alt-down");
    cx.run_until_parked();
    assert!(far(cx) < up, "it didn't go back down");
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
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.active == Some(i))), "Enter didn't open the file");
}

#[test]
#[ignore]
fn explorer_selection_goes_with_the_message() {
    let (_d, ws, cx) = open("ui-chip");
    let (tree, agent) = ws.read_with(cx, |w, _| (w.tree.clone(), w.agent.pane.clone()));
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
    let agent = ws.read_with(cx, |w, _| w.agent.pane.clone());
    assert!(settle(cx, |cx| cx.debug_bounds("row-a.txt").is_some()), "no row for a.txt");
    // one click: selected, and it goes with the next message; nothing opens
    click(cx, "row-a.txt", Modifiers::none());
    assert!(settle(cx, |cx| agent.read_with(cx, |a, cx| a.tree_files(cx) == ["a.txt"])), "a click didn't attach the file");
    assert!(tab_of(&ws, cx, "a.txt").is_none(), "a single click opened the file");
    // another click lets it go, and one more picks it again
    click(cx, "row-a.txt", Modifiers::none());
    assert!(settle(cx, |cx| agent.read_with(cx, |a, cx| a.tree_files(cx).is_empty())), "a second click didn't let the file go");
    click(cx, "row-a.txt", Modifiers::none());
    assert!(settle(cx, |cx| agent.read_with(cx, |a, cx| a.tree_files(cx) == ["a.txt"])));
    // Cmd/Ctrl-click adds one: both go along
    let add = if cfg!(target_os = "macos") { Modifiers::command() } else { Modifiers::control() };
    click(cx, "row-README.md", add);
    assert!(settle(cx, |cx| agent.read_with(cx, |a, cx| a.tree_files(cx).len() == 2)), "multi-select didn't attach both");
    // a double-click opens it in the editor, and doesn't start a rename
    double_click(cx, "row-a.txt");
    assert!(settle(cx, |cx| tab_of(&ws, cx, "a.txt").is_some()), "double-click didn't open the file");
    assert!(!claude_shown(&ws, cx), "the file isn't the tab shown");
    assert!(cx.debug_bounds("row-a.txt").is_some(), "the row turned into a rename box");
    // whether it was selected before or not, a double-click leaves it so
    assert_eq!(ws.read_with(cx, |w, cx| w.tree.read(cx).selection()), ["a.txt"]);
}

#[test]
#[ignore]
fn attached_files_are_chips_that_go_with_the_message() {
    let (d, ws, cx) = open("ui-attach");
    let repo = d.repo().expect("local").to_path_buf();
    let here = std::env::temp_dir().join(format!("raylith-ui-attach-src-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&here); // left from an earlier run, or not there
    std::fs::create_dir_all(&here).expect("dir");
    std::fs::write(here.join("my notes.txt"), "read me").expect("write");
    std::fs::write(here.join("shot.png"), [137u8, 80, 78, 71]).expect("write");
    let agent = ws.read_with(cx, |w, _| w.agent.pane.clone());
    let names = |cx: &mut VisualTestContext| agent.read_with(cx, |a, _| a.attached_names());
    assert!(settle(cx, |cx| cx.debug_bounds("attach").is_some()), "no Attach button");
    let paths = vec![here.join("my notes.txt"), here.join("shot.png")];
    agent.update_in(cx, |a, window, cx| a.attach(paths, window, cx));
    assert!(settle(cx, |cx| names(cx) == ["shot.png", "my-notes.txt"]), "{:?}", names(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("chip-image-0").is_some() && cx.debug_bounds("chip-upload-0").is_some(), "no chips");
    assert_eq!(agent.read_with(cx, |a, cx| a.typed(cx)), "", "the message box is yours");
    // on the host, where the agent is told it is
    let (told, labels) = agent.update(cx, |a, _| a.take_uploads()).expect("an upload");
    assert_eq!(labels, ["my-notes.txt"]);
    let path = told.lines().find_map(|l| l.strip_prefix("- ")).and_then(|l| l.split('<').next()).expect("a path").to_string();
    let real = |p: &std::path::Path| p.canonicalize().expect("it's there");
    assert!(real(path.as_ref()).starts_with(real(&repo)), "{path}");
    assert_eq!(std::fs::read_to_string(&path).ok().as_deref(), Some("read me"));
    // × takes one off
    click(cx, "chip-image-0-x", Modifiers::default());
    assert!(names(cx).is_empty());
    std::fs::remove_dir_all(&here).expect("clean up");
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
    double_click(cx, "tab-1");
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
    double_click(cx, "tab-1");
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
    double_click(cx, "tab-1");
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
    let agent = ws.read_with(cx, |w, _| w.agent.pane.clone());
    let naming = |cx: &mut VisualTestContext| ws.read_with(cx, |w, _| w.tabs[0].naming.is_some());
    double_click(cx, "tab-0");
    assert!(naming(cx) && claude_shown(&ws, cx), "no name box on the Claude tab");
    cx.simulate_input("Fix the build");
    cx.simulate_keystrokes("enter");
    assert!(!naming(cx));
    assert_eq!(agent.read_with(cx, |a, _| a.conversation_title()), "Fix the build");
    // Escape keeps the name
    double_click(cx, "tab-0");
    cx.simulate_input("Something else");
    cx.simulate_keystrokes("escape");
    assert_eq!(agent.read_with(cx, |a, _| a.conversation_title()), "Fix the build");
    // a new conversation beside it has none yet
    double_click(cx, "tabs-rest");
    assert_eq!(titles(&ws, cx), ["Fix the build", "Agent"]);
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

/// Has the host answer that Claude is on it and Codex isn't, whatever this computer has.
fn only_claude_here(pane: &Entity<crate::agent::AgentPane>, cx: &mut VisualTestContext) {
    let answered = |cx: &mut VisualTestContext| pane.read_with(cx, |a, _| matches!(a.agents_here(), (Some(_), Some(_))));
    assert!(settle(cx, answered), "the host never said which agents it has");
    pane.update(cx, |a, cx| a.pretend_agents(true, false, cx));
    cx.run_until_parked();
}

#[test]
#[ignore]
fn settings_say_what_new_conversations_start_with() {
    let (_d, ws, cx) = open("ui-settings");
    let blank = ws.read_with(cx, |w, _| w.agent.pane.clone());
    only_claude_here(&blank, cx); // a server without Claude has no rows for it
    let picks = |pane: &Entity<crate::agent::AgentPane>, cx: &mut VisualTestContext| pane.read_with(cx, |a, _| a.mode_and_model());
    cx.simulate_keystrokes("cmd-,");
    assert!(cx.debug_bounds("settings").is_some(), "no settings sheet");
    // everywhere: Opus; the conversation not started yet takes it
    click(cx, "set-claude-model-opus", Modifiers::none());
    assert_eq!(picks(&blank, cx), ("auto".into(), "opus".into()));
    // this connection's own: Haiku, and everywhere says that there is one
    click(cx, "settings-here", Modifiers::none());
    assert!(cx.debug_bounds("own-claude-model").is_none(), "nothing to reset yet");
    click(cx, "set-claude-model-haiku", Modifiers::none());
    assert_eq!(picks(&blank, cx).1, "haiku", "the connection's own goes first");
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("settings").is_none(), "Escape closes it");
    ws.update_in(cx, |w, window, cx| w.new_agent(window, cx));
    let fresh = ws.read_with(cx, |w, _| w.tabs.last().and_then(|t| t.claude.as_ref()).map(|c| c.pane.clone())).expect("a new conversation");
    only_claude_here(&fresh, cx);
    assert_eq!(picks(&fresh, cx).1, "haiku");
    // back to everywhere's: the page it was left on opens again
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-everywhere", Modifiers::none());
    click(cx, "own-claude-model", Modifiers::none()); // "has its own", which goes there
    click(cx, "own-claude-model", Modifiers::none()); // Reset
    assert_eq!(picks(&fresh, cx).1, "opus");
    click(cx, "settings-close", Modifiers::none());
    assert!(cx.debug_bounds("settings").is_none());
}

#[test]
#[ignore]
fn settings_show_what_you_pick() {
    use crate::settings::{self, Pick};
    let (_d, ws, cx) = open_rooted("ui-settings-keys");
    let agent = ws.read_with(cx, |w, _| w.agent.pane.clone());
    only_claude_here(&agent, cx);
    agent.update_in(cx, |a, window, cx| a.focus(window, cx));
    cx.simulate_keystrokes("cmd-,");
    let small = cx.debug_bounds("miniature").expect("the window in small");
    // everywhere, an agent this server hasn't got can be picked; on its own side it can't
    click(cx, "set-agent-codex", Modifiers::none());
    let picked = |cx: &mut VisualTestContext| cx.update(|_, cx| settings::get(cx).raylith_value(Pick::Agent));
    assert_eq!(picked(cx), "codex");
    click(cx, "set-agent-default", Modifiers::none());
    click(cx, "settings-here", Modifiers::none());
    click(cx, "set-agent-codex", Modifiers::none());
    let own = |cx: &mut VisualTestContext, p: Pick| cx.update(|_, cx| settings::get(cx).own("", p).map(str::to_string));
    assert_eq!((picked(cx).as_str(), own(cx, Pick::Agent)), ("", None), "it isn't on this server");
    // its own mode: from there it can be reset, and everywhere's is untouched
    click(cx, "set-claude-mode-plan", Modifiers::none());
    assert_eq!(own(cx, Pick::ClaudeMode).as_deref(), Some("plan"));
    assert_eq!(cx.update(|_, cx| settings::get(cx).raylith_value(Pick::ClaudeMode)), "auto");
    click(cx, "own-claude-mode", Modifiers::none());
    assert_eq!(own(cx, Pick::ClaudeMode), None);
    // the window in small stays where it is, page after page
    for page in ["settings-git", "settings-leaving", "settings-agents"] {
        click(cx, page, Modifiers::none());
        assert_eq!(cx.debug_bounds("miniature").map(|b| b.left()), Some(small.left()), "{page}");
    }
    // Tab goes through what you can pick, Enter picks it, and nothing typed gets behind the sheet
    cx.simulate_keystrokes("escape cmd-,");
    let mut steps = 0;
    while cx.update(|_, cx| settings::get(cx).own("", Pick::ClaudeModel).is_none()) && steps < 30 {
        cx.simulate_keystrokes("tab enter");
        // it's letting go of Enter that picks
        cx.simulate_event(gpui_kit::KeyUpEvent { keystroke: gpui_kit::Keystroke::parse("enter").expect("a key") });
        cx.run_until_parked();
        steps += 1;
    }
    assert!(steps < 30, "the keyboard never got to the models");
    // closed, you're back where you were typing
    if cx.debug_bounds("settings").is_some() {
        cx.simulate_keystrokes("escape");
    }
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings").is_none());
    cx.simulate_input("hello");
    assert_eq!(agent.read_with(cx, |a, cx| a.typed(cx)), "hello");
}

#[test]
#[ignore]
fn mode_and_model_are_dropdowns() {
    let (_d, ws, cx) = open("ui-pickers");
    let agent = ws.read_with(cx, |w, _| w.agent.pane.clone());
    only_claude_here(&agent, cx); // Claude's modes and models, not Codex's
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
        cx.add_window(|window, cx| Workspace::new(conn, window, cx, Box::new(|_, _, _| {})))
    };
    let (a, b) = (open("color-a"), open("color-b"));
    let colors = |cx: &gpui::TestAppContext| cx.read(|cx| (servers::color("color-a", cx), servers::color("color-b", cx)));
    let (was_a, was_b) = colors(&cx);
    assert_ne!(was_a, was_b, "two servers look the same");
    for w in [a, b] {
        let vcx = VisualTestContext::from_window(w.into(), &cx).into_mut();
        vcx.run_until_parked();
        for part in ["composer-server", "sb-conn"] {
            assert!(vcx.debug_bounds(part).is_some(), "{part} isn't on screen");
        }
    }
    // each window is painted in its own, however they take turns, and settings in teal
    for _ in 0..2 {
        for (w, color) in [(a, was_a), (b, was_b)] {
            let vcx = VisualTestContext::from_window(w.into(), &cx).into_mut();
            w.update(vcx, |ws, _, cx| {
                ws.settings.page = ws.settings.page.is_none().then_some(super::prefs::Page::Agents);
                cx.notify();
            })
            .expect("window");
            // as this one is drawn, before the other gets its turn
            vcx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                assert_eq!(crate::theme::accent(), color);
                assert_eq!(gpui_kit::component::ActiveTheme::theme(cx).primary, crate::theme::hex(color), "the toolkit's buttons");
            });
        }
    }
    // the name in the footer's corner opens the colors; picking one sticks, and only for that server
    let vcx = VisualTestContext::from_window(a.into(), &cx).into_mut();
    click(vcx, "sb-conn", Modifiers::none());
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
        let (a, b) = (cx.debug_bounds("tab-1").expect("tab 1"), cx.debug_bounds("tab-2").expect("tab 2"));
        (a.right() - b.left(), gpui::point(b.left() + super::px(super::OVERLAP / 2.), b.center().y))
    };
    assert!(settle(cx, |cx| overlap(cx).0 == super::px(super::OVERLAP)), "{:?}", overlap(cx).0);

    // where tabs 1 and 2 overlap, the one nearer the front is on top
    let shared = overlap(cx).1;
    cx.simulate_click(shared, Modifiers::default());
    assert_eq!(active(cx), Some(2), "tab 3 was in front, so 2 covers 1");
    click(cx, "tab-0", Modifiers::default());
    assert!(claude_shown(&ws, cx));
    cx.simulate_click(shared, Modifiers::default());
    assert_eq!(active(cx), Some(1), "Claude was in front, so 1 covers 2");

    // closed with their ×, tabs keep their widths until the pointer leaves the bar
    ws.update_in(cx, |w, window, cx| w.close_from_x(1, window, cx));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |w, _| w.frozen.is_some()));
    let bar = cx.debug_bounds("tab-0").expect("claude tab").center();
    cx.simulate_mouse_move(bar, None, Modifiers::default());
    assert!(ws.read_with(cx, |w, _| w.frozen.is_some()), "still over the bar");
    cx.simulate_mouse_move(bar + gpui::point(super::px(0.), super::px(200.)), None, Modifiers::default());
    assert!(ws.read_with(cx, |w, _| w.frozen.is_none()), "left the bar");
}

/// Takes hold of `selector` and moves the pointer to `to`, without letting go.
fn drag_to(cx: &mut VisualTestContext, selector: &'static str, to: gpui::Point<gpui::Pixels>) {
    cx.run_until_parked();
    let from = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't on screen")).center();
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    // the first move takes hold, the rest carry it there
    for step in [0.1, 0.5, 1.] {
        cx.simulate_mouse_move(from + (to - from) * step, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    }
}

#[test]
#[ignore]
fn dragging_a_tab_reorders_the_bar() {
    let (_d, ws, cx) = open("ui-drag");
    for path in ["README.md", "a.txt", "new.txt"] {
        open_file(&ws, cx, path);
    }
    let end = cx.debug_bounds("tabs-rest").expect("the rest of the bar").center();
    drag_to(cx, "tab-1", end);
    assert_eq!(titles(&ws, cx), ["Agent", "a.txt", "new.txt", "README.md"], "it goes along while dragged");
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    assert_eq!(ws.read_with(cx, |w, _| (w.active, w.drag.is_none())), (Some(3), true), "and stays in front");
    // to the very front, before Claude
    let start = cx.debug_bounds("tab-0").expect("tab 0");
    let start = gpui::point(start.left() - super::px(60.), start.center().y);
    drag_to(cx, "tab-2", start);
    cx.simulate_mouse_up(start, MouseButton::Left, Modifiers::none());
    assert_eq!(titles(&ws, cx), ["new.txt", "Agent", "a.txt", "README.md"]);
    // a little off the bar and back changes nothing but its place
    assert_eq!(cx.cx.windows().len(), 1);
}

#[test]
#[ignore]
fn a_tab_pulled_out_gets_its_own_window_and_can_come_back() {
    let (_d, ws, cx) = open("ui-pull");
    let i = open_file(&ws, cx, "a.txt");
    ws.read_with(cx, |w, _| w.tabs[i].editor.clone()).update_in(cx, |e, window, cx| e.replace_all("not saved\n", window, cx));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].dirty)));
    // let go well below the bar
    let below = cx.debug_bounds("tabs-rest").expect("the rest of the bar").center() + gpui::point(super::px(0.), super::px(300.));
    drag_to(cx, "tab-1", below);
    assert_eq!(titles(&ws, cx), ["Agent", "a.txt"], "still held");
    cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::none());
    assert!(settle(cx, |cx| cx.cx.windows().len() == 2), "no second window");
    assert!(settle(cx, |cx| titles(&ws, cx) == ["Agent"]), "it's still here too");

    // the new window has it, unsaved text and all, on a connection of its own
    let other = cx.cx.windows().into_iter().find(|w| *w != cx.update(|window, _| window.window_handle())).expect("the other window");
    let there = cx.update(|_, cx| super::carry::workspace_in(other, cx)).expect("a workspace in it");
    let ocx = VisualTestContext::from_window(other, &cx.cx).into_mut();
    assert_eq!(titles(&there, ocx), ["a.txt"]);
    assert_eq!(text_of(&there, ocx, 0), "not saved\n");
    assert!(there.read_with(ocx, |w, _| w.tabs[0].dirty && w.tabs[0].saved == "a\n" && !w.terminal_open));
    assert!(settle(ocx, |cx| cx.debug_bounds("row-a.txt").is_some()), "its connection doesn't answer");

    // dragged back over the first window's bar, it joins it there; its own window, left empty, closes
    let bar = cx.debug_bounds("tab-0").expect("Claude's tab").origin;
    let offset = cx.update(|window, _| window.bounds().origin) - ocx.update(|window, _| window.bounds().origin);
    drag_to(ocx, "tab-0", bar + offset + gpui::point(super::px(10.), super::px(15.)));
    assert!(there.read_with(ocx, |w, _| w.drag.as_ref().is_some()), "the tab came loose by itself");
    ocx.simulate_mouse_up(bar + offset + gpui::point(super::px(10.), super::px(15.)), MouseButton::Left, Modifiers::none());
    assert!(settle(cx, |cx| cx.cx.windows().len() == 1), "its window is still there");
    assert_eq!(titles(&ws, cx), ["a.txt", "Agent"]);
    assert_eq!(text_of(&ws, cx, 0), "not saved\n");
    assert!(ws.read_with(cx, |w, _| w.tabs[0].dirty && w.active == Some(0)));
    // the first window's connection is still up
    assert!(open_file(&ws, cx, "README.md") > 0);
}

#[test]
#[ignore]
fn a_conversation_moves_with_what_you_were_typing() {
    let (_d, ws, cx) = open("ui-pull-claude");
    let agent = ws.read_with(cx, |w, _| w.agent.pane.clone());
    agent.update_in(cx, |a, window, cx| {
        a.rename_conversation("Plans", cx);
        a.mention(&["a.txt".to_string()], window, cx);
    });
    // Claude is the window's only tab: there's nothing to pull it out of
    let id = ws.read_with(cx, |w, _| w.tabs[0].id);
    ws.update_in(cx, |w, window, cx| w.pull_out(id, None, window, cx));
    cx.run_until_parked();
    assert_eq!(cx.cx.windows().len(), 1);
    double_click(cx, "tabs-rest");
    ws.update_in(cx, |w, window, cx| w.pull_out(id, None, window, cx));
    assert!(settle(cx, |cx| titles(&ws, cx) == ["Agent"]), "it didn't leave");
    let other = cx.cx.windows().into_iter().find(|w| *w != cx.update(|window, _| window.window_handle())).expect("the other window");
    let there = cx.update(|_, cx| super::carry::workspace_in(other, cx)).expect("a workspace in it");
    let ocx = VisualTestContext::from_window(other, &cx.cx).into_mut();
    assert_eq!(titles(&there, ocx), ["Plans"]);
    assert_eq!(there.read_with(ocx, |w, cx| w.agent.pane.read(cx).typed(cx)), "@a.txt ");
    assert_ne!(ws.read_with(cx, |w, _| w.agent.pane.clone()), agent, "the old pane is still this window's");
}

/// docs/design.md: areas touch, and the accent lines match.
#[test]
#[ignore]
fn the_areas_meet_as_the_design_has_it() {
    let (_d, ws, cx) = open("ui-seams");
    let i = open_file(&ws, cx, "a.txt");
    for tab in [0, i] {
        ws.update_in(cx, |w, window, cx| w.activate(tab, window, cx));
        cx.run_until_parked();
        let at = |cx: &mut VisualTestContext, what: &'static str| cx.debug_bounds(what).unwrap_or_else(|| panic!("no {what}"));
        let (explorer, sheet, terminal) = (at(cx, "explorer"), at(cx, "sheet"), at(cx, "terminal"));
        assert_eq!(explorer.right(), sheet.left(), "explorer and sheet touch");
        assert_eq!(explorer.right(), terminal.left(), "explorer and terminal touch");
        assert_eq!(sheet.bottom(), terminal.top(), "sheet and terminal touch");
        let (top, bottom, footer) = (at(cx, "accent-top"), at(cx, "accent-bottom"), at(cx, "footer"));
        assert_eq!((top.size.height, bottom.size.height), (crate::seam::ACCENT, crate::seam::ACCENT));
        assert_eq!(top.size.width, bottom.size.width);
        assert_eq!((top.bottom(), terminal.bottom()), (explorer.top(), bottom.top()), "the lines touch what they frame");
        assert_eq!(bottom.bottom(), footer.top());
    }
    // without the terminal the sheet stands on the footer's line
    ws.update_in(cx, |w, window, cx| w.toggle_terminal(&super::ToggleTerminal, window, cx));
    cx.run_until_parked();
    let (sheet, line) = (cx.debug_bounds("sheet").expect("the sheet"), cx.debug_bounds("accent-bottom").expect("the line"));
    assert_eq!(sheet.bottom(), line.top());
}

#[test]
#[ignore]
fn every_tab_stays_in_sight() {
    let (d, ws, cx) = open("ui-fit");
    let repo = d.repo().expect("a local repository").to_path_buf();
    let names: Vec<String> = (0..16).map(|n| format!("a_rather_long_file_name_{n:02}.txt")).collect();
    for name in &names {
        std::fs::write(repo.join(name), "x\n").expect("write");
        open_file(&ws, cx, name);
    }
    let width = |cx: &mut VisualTestContext, i: usize| cx.debug_bounds(Box::leak(format!("tab-{i}").into_boxed_str())).expect("tab").size.width;
    let last = ws.read_with(cx, |w, _| w.tabs.len() - 1);
    let window = cx.update(|window, _| window.viewport_size().width);
    let fits = |cx: &mut VisualTestContext| {
        ws.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        let (tab, plus) = (cx.debug_bounds(Box::leak(format!("tab-{last}").into_boxed_str())), cx.debug_bounds("tab-new"));
        tab.zip(plus).is_some_and(|(t, p)| t.right() <= p.left() && p.right() <= window)
    };
    assert!(settle(cx, fits), "the front tab or the + is off the end of the bar");

    // a back tab says only part of its name until the pointer rests on it
    let (short, middle) = (width(cx, 3), cx.debug_bounds("tab-3").expect("tab 3").center());
    cx.simulate_mouse_move(middle, None, Modifiers::default());
    cx.executor().advance_clock(std::time::Duration::from_millis(400));
    assert!(settle(cx, |cx| width(cx, 3) > short), "the hovered tab never showed its whole name");
    assert!(settle(cx, fits), "showing one name pushed the front tab or the + off the bar");
}

#[test]
#[ignore]
fn an_agent_tab_says_its_name_where_theres_room() {
    let (d, ws, cx) = open("ui-names");
    let named = |cx: &mut VisualTestContext, want: bool| {
        settle(cx, |cx| {
            ws.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            cx.debug_bounds("tab-name-0").is_some() == want
        })
    };
    assert!(named(cx, true), "the only tab has no name");
    click(cx, "tab-new", Modifiers::none());
    assert!(named(cx, true), "behind another tab, with the bar nearly empty, it's just its bot");
    // squeezed it's just its bot, and with room again it has its name back
    let repo = d.repo().expect("a local repository").to_path_buf();
    for n in 0..16 {
        let name = format!("a_rather_long_file_name_{n:02}.txt");
        std::fs::write(repo.join(&name), "x\n").expect("write");
        open_file(&ws, cx, &name);
    }
    assert!(named(cx, false), "a scrap of a name in a squeezed tab");
    let front = ws.read_with(cx, |w, _| w.tabs.last().map(|t| t.id));
    ws.update_in(cx, |w, window, cx| {
        for id in w.tabs.iter().skip(1).map(|t| t.id).filter(|id| Some(*id) != front).collect::<Vec<_>>() {
            if let Some(i) = w.at(id) {
                w.close_tab(i, window, cx);
            }
        }
    });
    assert!(named(cx, true), "it never got its name back");
}

#[test]
#[ignore]
fn the_plus_opens_a_new_tab() {
    let (_d, ws, cx) = open("ui-plus");
    open_file(&ws, cx, "a.txt");
    let tabs = |cx: &mut VisualTestContext| ws.read_with(cx, |w, _| (w.tabs.len(), w.active, w.tabs.last().is_some_and(|t| t.claude.is_some())));
    let (before, ..) = tabs(cx);
    click(cx, "tab-new", Modifiers::none());
    assert_eq!(tabs(cx), (before + 1, Some(before), true), "one new conversation, last and in front");
    // a right-click has the bar's menu; its first item is New Agent
    let at = cx.debug_bounds("tab-new").expect("the +").center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
    assert_eq!(tabs(cx).0, before + 1, "a right-click only opens the menu");
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(tabs(cx).0, before + 2, "New Agent, from the menu");
}

#[test]
#[ignore]
fn files_that_arent_text_open_in_a_preview() {
    use base64::Engine as _;
    let (d, ws, cx) = open("ui-preview");
    let repo = d.repo().expect("a local repository").to_path_buf();
    let png = base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
        .expect("png");
    std::fs::write(repo.join("dot.png"), &png).expect("write");
    std::fs::write(repo.join("clip.mp4"), [0u8, 0, 0, 24, b'f', b't', b'y', b'p']).expect("write");
    std::fs::write(repo.join("blob.dat"), [0u8, 159, 146, 150]).expect("write");
    let previews = |cx: &mut VisualTestContext| ws.read_with(cx, |w, _| w.tabs.iter().filter(|t| t.preview.is_some()).map(|t| t.path.clone()).collect::<Vec<_>>());
    for path in ["dot.png", "clip.mp4", "blob.dat"] {
        let p = path.to_string();
        ws.update_in(cx, |w, window, cx| w.open(p, window, cx));
        assert!(settle(cx, |cx| previews(cx).iter().any(|t| t == path)), "{path} never opened in a preview");
    }
    assert!(tab_of(&ws, cx, "dot.png").is_none(), "no text tab for a picture");

    // the picture is read and shown, with its size
    ws.update_in(cx, |w, window, cx| w.open("dot.png".into(), window, cx));
    assert!(settle(cx, |cx| {
        ws.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        cx.debug_bounds("preview").is_some()
    }));
    assert_eq!(previews(cx).len(), 3, "opening it again goes back to its tab");

    // a video opens in this computer's player, from a copy made here
    ws.update_in(cx, |w, window, cx| w.open("clip.mp4".into(), window, cx));
    cx.run_until_parked();
    click(cx, "preview-open", Modifiers::default());
    let local = ws.read_with(cx, |w, cx| w.tabs.iter().find_map(|t| t.preview.as_ref().filter(|_| t.path == "clip.mp4").map(|p| p.read(cx).local().to_path_buf())));
    let local = local.expect("the video's tab");
    assert!(settle(cx, |_| std::fs::read(&local).is_ok_and(|b| b.len() == 8)), "never copied to {}", local.display());
    let _ = std::fs::remove_file(&local);
}

#[test]
#[ignore]
fn connecting_again_opens_what_was_open() {
    let mut cx = crate::testkit::ui_app();
    let d = crate::testkit::local_daemon("ui-layout");
    let repo = d.repo().expect("local").to_path_buf();
    std::fs::create_dir_all(repo.join("lib/deep")).expect("mkdir");
    std::fs::write(repo.join("lib/deep/x.rs"), "fn x() {}\n").expect("write");
    let mut open = || {
        let conn = d.connected();
        let w = cx.add_window(|window, cx| Workspace::new(conn, window, cx, Box::new(|_, _, _| {})));
        let ws = w.root(&mut cx).expect("workspace window");
        (ws, VisualTestContext::from_window(w.into(), &cx).into_mut())
    };
    // the first window: two files after the conversation, the first in front, the
    // terminal shut, Changes showing, a folder open
    let (ws, vcx) = open();
    let a = open_file(&ws, vcx, "a.txt");
    open_file(&ws, vcx, "lib/deep/x.rs");
    ws.update_in(vcx, |w, window, cx| {
        w.activate(a, window, cx);
        w.terminal_open = false;
        w.show_side(true, cx);
        w.tree.update(cx, |t, cx| t.expand("lib/deep", cx));
    });
    let want = ws.read_with(vcx, |w, cx| w.layout(cx));
    assert_eq!(want.tabs.len(), 2, "the conversation not started yet isn't kept: {want:?}");
    // the daemon has it once the window has said so
    assert!(
        settle(vcx, |_| {
            let got = smol::block_on(d.rpc.call("layout.get", serde_json::json!({}))).ok();
            got.and_then(|v| serde_json::from_value::<super::layout::Layout>(v["layout"].clone()).ok()).as_ref() == Some(&want)
        }),
        "the layout never reached the daemon"
    );
    // a new window on the project opens as that one was
    let (again, vcx2) = open();
    assert!(settle(vcx2, |cx| titles(&again, cx).iter().any(|t| t == "x.rs")), "the files never came back: {:?}", titles(&again, vcx2));
    let back = again.read_with(vcx2, |w, cx| w.layout(cx));
    assert_eq!(back, want);
    let shown = again.read_with(vcx2, |w, _| w.active.map(|i| w.tabs[i].path.clone()));
    assert_eq!(shown.as_deref(), Some("a.txt"), "the tab in front");
    // the new conversation the window starts with stays first, as it was
    assert!(again.read_with(vcx2, |w, _| w.tabs[0].claude.is_some()), "tabs: {:?}", titles(&again, vcx2));
    assert!(again.read_with(vcx2, |w, _| !w.terminal_open && w.show_changes), "the terminal and Changes");
    assert!(again.read_with(vcx2, |w, cx| w.tree.read(cx).open_folders().contains(&"lib/deep".to_string())), "the folder");
}

#[test]
#[ignore]
fn leaving_follows_the_settings() {
    use crate::settings::{self, Pick};
    let (_d, ws, cx) = open("ui-leave");
    let sent = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |w, _| w.idle_sent.clone());
    assert_eq!(sent(&ws, cx).as_deref(), Some("24h"), "the built-in idle exit goes to the daemon");
    // Raylith's, then this server's own, which goes first; each sent as it changes
    let server = ws.read_with(cx, |w, _| w.server.clone());
    cx.update(|_, cx| settings::update(cx, |s| s.set(None, Pick::IdleExit, Some("0s".into()))));
    cx.run_until_parked();
    assert_eq!(sent(&ws, cx).as_deref(), Some("0s"));
    cx.update(|_, cx| settings::update(cx, |s| s.set(Some(&server), Pick::IdleExit, Some("never".into()))));
    cx.run_until_parked();
    assert_eq!(sent(&ws, cx).as_deref(), Some("never"));
    // nothing running: closing doesn't wait to stop anything, whatever the setting
    cx.update(|_, cx| settings::update(cx, |s| s.set(None, Pick::OnClose, Some(settings::STOP.into()))));
    assert!(ws.update_in(cx, |w, window, cx| w.may_close(window, cx)), "held the window with nothing to stop");
}

#[test]
#[ignore]
fn quitting_asks_once_for_every_windows_files() {
    use super::quit::Quitting;
    let (_d, ws, cx) = open("ui-quit");
    let state = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_, cx| *cx.global::<Quitting>())
    };
    // an unsaved file in each of two windows
    let edit = |ws: &Entity<Workspace>, cx: &mut VisualTestContext, path: &str| {
        let i = open_file(ws, cx, path);
        let editor = ws.read_with(cx, |w, _| w.tabs[i].editor.clone());
        editor.update_in(cx, |e, window, cx| e.replace_all("changed\n", window, cx));
        assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].dirty)));
        ws.read_with(cx, |w, _| w.tabs[i].id)
    };
    let id = edit(&ws, cx, "a.txt");
    ws.update_in(cx, |w, window, cx| w.pull_out(id, None, window, cx));
    assert!(settle(cx, |cx| cx.cx.windows().len() == 2 && titles(&ws, cx) == ["Agent"]), "it didn't leave");
    edit(&ws, cx, "README.md");
    // ⌘Q asks about both, and again while asking is still the one question
    cx.simulate_keystrokes("cmd-q");
    assert_eq!(state(cx), Quitting::Asking);
    let (msg, detail) = cx.cx.pending_prompt().expect("a prompt");
    assert!(msg.starts_with("2 files") && detail.contains("a.txt") && detail.contains("README.md"), "{msg} {detail}");
    cx.dispatch_action(crate::menus::Quit);
    cx.run_until_parked();
    cx.cx.simulate_prompt_answer("Cancel");
    assert_eq!(state(cx), Quitting::No, "Cancel still quit");
    assert!(!cx.cx.has_pending_prompt(), "asked twice");
    cx.simulate_keystrokes("cmd-q");
    assert_eq!(state(cx), Quitting::Asking, "didn't ask again after Cancel");
    cx.cx.simulate_prompt_answer("Quit");
    assert_eq!(state(cx), Quitting::Going);
}

/// Linux and Windows have their window buttons in the top bar.
#[test]
#[ignore]
fn the_close_button_asks_about_unsaved_files() {
    let (_d, ws, cx) = open("ui-close-button");
    cx.update(|window, cx| {
        cx.set_global(crate::window_buttons::Always);
        window.refresh();
    });
    let i = open_file(&ws, cx, "a.txt");
    let editor = ws.read_with(cx, |w, _| w.tabs[i].editor.clone());
    editor.update_in(cx, |e, window, cx| e.replace_all("changed\n", window, cx));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].dirty)));
    click(cx, "window-close", Modifiers::default());
    cx.run_until_parked();
    assert!(cx.cx.has_pending_prompt(), "it didn't ask");
    cx.cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(cx.cx.windows().len(), 1, "Cancel still closed it");
}

#[test]
#[ignore]
fn quitting_with_nothing_unsaved_just_quits() {
    let (_d, ws, cx) = open("ui-quit-clean");
    open_file(&ws, cx, "a.txt");
    cx.simulate_keystrokes("cmd-q");
    cx.run_until_parked();
    assert!(!cx.cx.has_pending_prompt(), "asked for nothing");
    assert_eq!(cx.update(|_, cx| *cx.global::<super::quit::Quitting>()), super::quit::Quitting::Going);
}

#[test]
#[ignore]
fn restarting_asks_like_quitting_and_keeps_the_folder() {
    let (d, ws, cx) = open("ui-restart");
    let i = open_file(&ws, cx, "a.txt");
    let editor = ws.read_with(cx, |w, _| w.tabs[i].editor.clone());
    editor.update_in(cx, |e, window, cx| e.replace_all("changed\n", window, cx));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].dirty)));
    let restart = |cx: &mut VisualTestContext, answer: &str| {
        cx.update(|_, cx| super::restart(|cx| cx.restart(), cx));
        assert!(settle(cx, |cx| cx.cx.has_pending_prompt()), "didn't ask about a.txt");
        cx.cx.simulate_prompt_answer(answer);
        cx.run_until_parked();
    };
    restart(cx, "Cancel");
    assert!(crate::updates::take_open().is_empty(), "restarted anyway");
    restart(cx, "Quit");
    let open: Vec<_> = crate::updates::take_open().into_iter().map(|s| (s.host, s.root)).collect();
    assert_eq!(open, [(String::new(), d.target.root.clone())]);
}

#[test]
#[ignore]
fn duplicate_makes_a_copy_beside_it_and_selects_it() {
    let (d, ws, cx) = open("ui-duplicate");
    let repo = d.repo().expect("local").to_path_buf();
    let tree = ws.read_with(cx, |w, _| w.tree.clone());
    assert!(settle(cx, |cx| tree.read_with(cx, |t, _| t.order().iter().any(|(p, _)| p == "a.txt"))), "the tree never loaded");
    tree.update(cx, |t, cx| t.duplicate(vec!["a.txt".into()], cx));
    assert!(settle(cx, |cx| tree.read_with(cx, |t, _| t.selection() == vec!["a copy.txt".to_string()])), "the copy isn't selected: {:?}", tree.read_with(cx, |t, _| t.selection()));
    assert_eq!(std::fs::read_to_string(repo.join("a copy.txt")).ok().as_deref(), Some("a\n"));
}

/// Places off every menu: Claude's messages, the explorer and the terminal.
fn off_the_menus(cx: &mut VisualTestContext) -> [gpui::Point<gpui::Pixels>; 3] {
    let size = cx.update(|window, _| window.viewport_size());
    let at = |x: gpui::Pixels, y: gpui::Pixels| gpui::point(x, y);
    [at(size.width - super::px(60.), size.height * 0.4), at(super::px(100.), size.height * 0.7), at(size.width * 0.6, size.height - super::px(60.))]
}

#[test]
#[ignore]
fn a_click_outside_a_menu_closes_it() {
    let (_d, ws, cx) = open("ui-click-out");
    let agent = ws.read_with(cx, |w, _| w.agent.pane.clone());
    only_claude_here(&agent, cx);
    agent.update(cx, |a, cx| a.pretend_usage(cx));
    for button in ["session-btn", "sb-usage", "mode-picker"] {
        assert!(settle(cx, |cx| cx.debug_bounds(button).is_some()), "{button} isn't on screen");
    }
    let mut wrong = Vec::new();
    // Raylith's own menus: a press anywhere else closes them, and so does their own button
    for (button, menu) in [("session-btn", "session-menu"), ("sb-usage", "usage-pop")] {
        for at in off_the_menus(cx) {
            click(cx, button, Modifiers::none());
            assert!(cx.debug_bounds(menu).is_some(), "{menu} never opened");
            cx.simulate_click(at, Modifiers::none());
            cx.run_until_parked();
            if cx.debug_bounds(menu).is_some() {
                wrong.push(format!("{menu} stays open after a click at {at:?}"));
                click(cx, button, Modifiers::none());
            }
        }
        click(cx, button, Modifiers::none());
        click(cx, button, Modifiers::none());
        if cx.debug_bounds(menu).is_some() {
            wrong.push(format!("{menu} stays open after a click on its own button"));
        }
    }
    // the toolkit's: once closed, the keys that would pick from it do nothing (the explorer
    // and the terminal have a use for them)
    let mode = |cx: &mut VisualTestContext| agent.read_with(cx, |a, _| a.mode_and_model().0);
    let was = mode(cx);
    let button = cx.debug_bounds("mode-picker").expect("the mode menu's button").center();
    for at in [off_the_menus(cx)[0], button] {
        click(cx, "mode-picker", Modifiers::none());
        cx.simulate_click(at, Modifiers::none());
        cx.simulate_keystrokes("down down enter");
        cx.run_until_parked();
        if mode(cx) != was {
            wrong.push(format!("the mode menu stays open after a click at {at:?}"));
            break;
        }
    }
    // the @ suggestions over the message box
    let off = off_the_menus(cx)[0];
    agent.update_in(cx, |a, window, cx| a.focus(window, cx));
    cx.simulate_input("@a");
    if settle(cx, |cx| cx.debug_bounds("completion").is_some()) {
        cx.simulate_click(off, Modifiers::none());
        cx.run_until_parked();
        if cx.debug_bounds("completion").is_some() {
            wrong.push("the @ suggestions stay open".into());
        }
    } else {
        wrong.push("the @ suggestions never opened".into());
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
#[ignore]
fn a_working_agent_says_so_in_the_message_boxs_title() {
    use crate::agent::State;
    let (_d, ws, cx) = open("ui-working");
    let agent = ws.read_with(cx, |w, _| w.agent.pane.clone());
    let bar = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.debug_bounds("working")
    };
    assert!(settle(cx, |cx| cx.debug_bounds("composer-server").is_some()));
    assert!(bar(cx).is_none(), "nothing's at work yet");
    let idle = cx.debug_bounds("composer-server").expect("the message box");
    agent.update(cx, |a, cx| a.pretend_turn(State::Busy, cx));
    let at = bar(cx).expect("no sign that it's working");
    let title = cx.debug_bounds("composer-server").expect("the message box");
    assert!(at.top() >= title.top() && at.bottom() <= title.bottom(), "in the title: {at:?} {title:?}");
    assert!(title.right() - at.right() < super::px(16.) && at.left() > title.center().x, "on its right: {at:?} {title:?}");
    // what it's doing, until that's done
    agent.update(cx, |a, cx| a.pretend_command("cargo test", cx));
    assert_eq!(agent.read_with(cx, |a, _| a.doing()), "Running cargo test");
    // that's in the pane's top bar; the box keeps the spinner and the clock
    cx.run_until_parked();
    let doing = cx.debug_bounds("doing").expect("what it's doing");
    let chat = cx.debug_bounds("session-btn").expect("the conversation's title");
    assert!(doing.left() >= chat.right() && doing.top() < chat.bottom() && doing.size.width > super::px(20.), "beside the title: {doing:?} {chat:?}");
    assert!(cx.debug_bounds("working").expect("the sign").size.width < super::px(80.), "more than a spinner and a clock");
    // a long command is cut short, and the title keeps its height
    agent.update(cx, |a, cx| a.pretend_command(&"cargo test --workspace ".repeat(20), cx));
    let at = bar(cx).expect("the sign");
    let now = cx.debug_bounds("composer-server").expect("the message box");
    assert_eq!((now.size, idle.size), (idle.size, title.size), "the title moved");
    assert!(at.right() <= now.right() && at.size.width < now.size.width * 0.7, "{at:?} {now:?}");
    agent.update(cx, |a, cx| a.pretend_turn(State::Waiting, cx));
    assert!(bar(cx).is_some(), "waiting for you shows there too");
    assert_eq!(cx.debug_bounds("composer-server").map(|b| b.size), Some(idle.size), "the title moved");
    agent.update(cx, |a, cx| a.pretend_turn(State::Idle, cx));
    assert!(bar(cx).is_none(), "it's done, and the sign still says otherwise");
}

#[test]
#[ignore]
fn whats_sent_is_an_outline_until_its_picked_up() {
    use crate::agent::State;
    let (_d, ws, cx) = open("ui-unsent");
    let agent = ws.read_with(cx, |w, _| w.agent.pane.clone());
    assert!(settle(cx, |cx| cx.debug_bounds("composer-server").is_some()));
    let shows = |cx: &mut VisualTestContext, what: &'static str| {
        cx.run_until_parked();
        cx.debug_bounds(what).is_some()
    };
    agent.update_in(cx, |a, window, cx| a.focus(window, cx));
    cx.simulate_input("make it quicker");
    assert!(!["sending", "unread", "hold-sign"].into_iter().any(|s| shows(cx, s)), "it isn't sent yet");
    // off, as it starts, it's a message like any other
    agent.update(cx, |a, cx| a.pretend_turn(State::Idle, cx));
    agent.update(cx, |a, cx| a.pretend_sending("first", cx));
    assert!(shows(cx, "sending") && !shows(cx, "sending-sign"), "it's there, and says nothing");
    agent.update(cx, |a, cx| a.pretend_landed("first", 9, cx));
    assert!(!shows(cx, "sending") && !shows(cx, "unread"));
    // turned on in the settings, it's there at once, on what's waiting already too
    cx.simulate_keystrokes("cmd-,");
    click(cx, "settings-look", Modifiers::none());
    click(cx, "set-waiting", Modifiers::none());
    cx.simulate_keystrokes("escape");
    assert!(shows(cx, "unread"), "turned on, and nothing says so");
    // from Send until the agent has it, whatever the host has said so far
    agent.update(cx, |a, cx| a.pretend_turn(State::Idle, cx));
    agent.update(cx, |a, cx| a.pretend_sending("make it quicker", cx));
    assert!(shows(cx, "sending-sign") && !shows(cx, "unread"), "sent, and nothing shows it");
    let at = cx.debug_bounds("sending").expect("on its way");
    agent.update(cx, |a, cx| a.pretend_landed("make it quicker", 1, cx));
    assert!(!shows(cx, "sending") && shows(cx, "unread"), "the host has it, the agent doesn't");
    let line = cx.debug_bounds("unread").expect("its sign");
    assert!((line.bottom() - at.bottom()).abs() < super::px(3.), "it jumped: {at:?} {line:?}");
    agent.update(cx, |a, cx| a.pretend_turn(State::Busy, cx));
    assert!(!shows(cx, "unread"), "it's been picked up");
    let (stop, box_) = (cx.debug_bounds("stop2").expect("Stop"), cx.debug_bounds("composer-server").expect("the box"));
    assert!(stop.right() <= box_.right() + super::px(3.), "Stop sticks out: {stop:?} {box_:?}");
    // a window opened now has the turn's clock from the host, and keeps it
    agent.update(cx, |a, cx| a.pretend_queue(&["one", "two"], 1, std::time::Duration::from_secs(75), cx));
    assert!(shows(cx, "unread"), "the second isn't read yet");
    let ran = |cx: &mut VisualTestContext| agent.read_with(cx, |a, _| a.ran()).map(|d| d.as_secs());
    assert!(ran(cx).is_some_and(|s| (75..80).contains(&s)), "{:?}", ran(cx));
    agent.update(cx, |a, cx| a.pretend_turn(State::Busy, cx));
    assert!(ran(cx).is_some_and(|s| s >= 75), "news without a clock took it away");
    assert!(!shows(cx, "unread"), "it's been read");
    agent.update(cx, |a, cx| a.pretend_turn(State::Idle, cx));
    assert_eq!(ran(cx), None);
}

#[test]
#[ignore]
fn whats_not_sent_is_there_when_the_window_opens_again() {
    let mut cx = crate::testkit::ui_app();
    let d = crate::testkit::local_daemon("ui-kept");
    let started = |title: &str| {
        let s = smol::block_on(d.rpc.call("agent.new", serde_json::json!({ "title": title }))).expect("a conversation");
        s["sid"].as_str().expect("its sid").to_string()
    };
    let (a, b) = (started("one"), started("two"));
    let up = d.connected().link; // the helper stays up between the windows
    let mut open = || {
        // its own, as in the app: a window closes its connection as it goes
        let conn = crate::connect::Connected { rpc: d.rpc.another(), target: d.target.clone(), link: up.clone(), server: String::new(), open_file: None, tab: None, back: None, ssh_only: false };
        let w = cx.add_window(|window, cx| Workspace::new(conn, window, cx, Box::new(|_, _, _| {})));
        let ws = w.root(&mut cx).expect("workspace window");
        (ws, VisualTestContext::from_window(w.into(), &cx).into_mut())
    };
    let close = |ws: Entity<Workspace>, cx: &mut VisualTestContext| {
        drop(ws);
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
    };
    // each conversation and what's in its box
    let boxes = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |w, cx| {
            let mut all: Vec<_> = w.panes().iter().map(|p| (p.read(cx).shown().unwrap_or("new").to_string(), p.read(cx).typed(cx))).filter(|(_, t)| !t.is_empty()).collect();
            all.sort();
            all
        })
    };
    let kept = |list: &[(&str, &str)]| {
        let mut all: Vec<_> = list.iter().map(|(s, t)| (s.to_string(), t.to_string())).collect();
        all.sort();
        all
    };
    let write = |ws: &Entity<Workspace>, cx: &mut VisualTestContext, sid: Option<&str>, text: &str| {
        ws.update_in(cx, |w, window, cx| w.open_claude(sid.map_or_else(Default::default, |s| Draft::of(s.into())), window, cx));
        let pane = ws.read_with(cx, |w, _| w.tabs.last().and_then(|t| t.claude.clone()).expect("a conversation").pane);
        assert!(settle(cx, |cx| pane.read_with(cx, |p, _| p.has_settled() && p.shown() == sid)));
        pane.update_in(cx, |p, window, cx| p.pretend_typed(text, window, cx));
        pane
    };

    let (ws, vcx) = open();
    let first = ws.read_with(vcx, |w, _| w.agent.pane.clone());
    assert!(settle(vcx, |cx| first.read_with(cx, |p, _| p.has_settled())));
    drop(first);
    // closed the moment it's typed
    let one = write(&ws, vcx, Some(&a), "fix the login");
    one.update_in(vcx, |p, window, cx| p.add_snippet("terminal", "make: ***".into(), window, cx));
    let new = write(&ws, vcx, None, "a new idea");
    new.update(vcx, |p, cx| p.pretend_unsent("and this didn't arrive", "disconnected", cx));
    drop((one, new));
    let want = kept(&[(&a, "fix the login"), ("new", "and this didn't arrive\n\na new idea")]);
    close(ws, vcx);

    let (ws, vcx) = open();
    assert!(settle(vcx, |cx| boxes(&ws, cx) == want), "{:?}", boxes(&ws, vcx));
    let pane = |ws: &Entity<Workspace>, cx: &mut VisualTestContext, sid: &str| ws.read_with(cx, |w, cx| w.panes().into_iter().find(|p| p.read(cx).shown().unwrap_or("new") == sid)).expect("its tab");
    let one = pane(&ws, vcx, &a);
    assert_eq!(one.read_with(vcx, |p, _| p.attached_names_all()), ["terminal"], "what went along");
    // a second window on the project doesn't show them twice
    let (other, vcx2) = open();
    let settled = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |w, cx| w.panes().iter().all(|p| p.read(cx).has_settled() && !p.read(cx).holds_drafts()));
    assert!(settle(vcx2, |cx| settled(&other, cx)));
    assert_eq!(boxes(&other, vcx2), [], "in both windows");
    close(other, vcx2);

    // emptied (or sent), it doesn't come back; a tab closed with something in it gives it
    // back when its conversation is opened again
    pane(&ws, vcx, "new").update_in(vcx, |p, window, cx| p.pretend_typed("", window, cx));
    pane(&ws, vcx, "new").update(vcx, |p, cx| p.forget_outbox(cx));
    let i = ws.read_with(vcx, |w, cx| w.tab_showing(&a, cx)).expect("its tab");
    drop(one);
    ws.update_in(vcx, |w, window, cx| w.remove_tab(i, window, cx));
    vcx.run_until_parked();
    close(ws, vcx);
    let (ws, vcx) = open();
    assert!(settle(vcx, |cx| settled(&ws, cx)));
    let seen = boxes(&ws, vcx);
    assert!(!seen.iter().any(|(s, _)| s == "new"), "what was cleared came back: {seen:?}");
    if ws.read_with(vcx, |w, cx| w.tab_showing(&a, cx)).is_none() {
        assert_eq!(seen, [], "a closed tab came back");
        ws.update_in(vcx, |w, window, cx| w.open_claude(Draft::of(a.clone()), window, cx));
    }
    assert!(settle(vcx, |cx| boxes(&ws, cx) == kept(&[(&a, "fix the login")])), "{:?}", boxes(&ws, vcx));
    // and it's never in the other's box
    ws.update_in(vcx, |w, window, cx| w.open_claude(Draft::of(b.clone()), window, cx));
    assert!(settle(vcx, |cx| settled(&ws, cx)));
    assert_eq!(boxes(&ws, vcx), kept(&[(&a, "fix the login")]));
}

#[test]
#[ignore]
fn quitting_right_after_typing_loses_nothing() {
    let mut cx = crate::testkit::ui_app();
    let d = crate::testkit::local_daemon("ui-quit-typed");
    let conn = d.connected();
    let w = cx.add_window(|window, cx| Workspace::new(conn, window, cx, Box::new(|_, _, _| {})));
    let pane = w.root(&mut cx).expect("workspace window").read_with(&cx, |w, _| w.agent.pane.clone());
    let kept = |cx: &gpui::TestAppContext| cx.read(|cx| crate::drafts::waiting("", &d.target.root, cx).len());
    w.update(&mut cx, |_, window, cx| pane.update(cx, |p, cx| p.pretend_typed("half a thought", window, cx))).expect("window");
    assert_eq!(kept(&cx), 0, "in its box");
    cx.quit();
    assert_eq!(kept(&crate::testkit::ui_app()), 1, "gone with the app");
}

#[test]
#[ignore]
fn links_open_and_look_like_links() {
    let mut cx = crate::testkit::ui_app();
    let d = crate::testkit::local_daemon("ui-links");
    let repo = d.repo().expect("local").to_path_buf();
    let out = repo.parent().expect("a folder").join("ui-links-shared.txt");
    std::fs::write(&out, "shared\n").expect("write");
    for (name, to) in [("elsewhere.txt", out.as_path()), ("gone.txt", std::path::Path::new("nowhere"))] {
        std::os::unix::fs::symlink(to, repo.join(name)).expect("link");
    }
    let conn = d.connected();
    let handle = cx.add_window(|window, cx| Workspace::new(conn, window, cx, Box::new(|_, _, _| {})));
    let ws = handle.root(&mut cx).expect("workspace window");
    let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
    assert!(settle(cx, |cx| cx.debug_bounds("link-elsewhere.txt").is_some() && cx.debug_bounds("link-gone.txt").is_some()), "links look like files");
    assert!(cx.debug_bounds("row-a.txt").is_some() && cx.debug_bounds("link-a.txt").is_none(), "a file looks like a link");
    ws.update_in(cx, |w, window, cx| w.open("elsewhere.txt".into(), window, cx));
    let text = |cx: &mut VisualTestContext| ws.read_with(cx, |w, cx| w.tabs.iter().find(|t| t.path == "elsewhere.txt").map(|t| t.editor.read(cx).value().to_string()));
    assert!(settle(cx, |cx| text(cx).as_deref() == Some("shared\n")), "{:?}", text(cx));
    let _ = std::fs::remove_file(&out); // the test's folder goes by itself
}

#[test]
#[ignore]
fn new_is_in_the_conversation_titles_menu() {
    let (_d, ws, cx) = open("ui-title-new");
    let agent = ws.read_with(cx, |w, _| w.agent.pane.clone());
    agent.update(cx, |a, cx| a.pretend_turn(crate::agent::State::Busy, cx));
    assert!(settle(cx, |cx| cx.debug_bounds("working").is_some()));
    click(cx, "session-btn", Modifiers::default());
    click(cx, "menu-new", Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("session-menu").is_none(), "the menu's still open");
    assert!(cx.debug_bounds("working").is_none(), "still the old conversation");
}

/// Every item in `items` and its submenus: its name, its action.
fn flat(items: Vec<gpui::MenuItem>, into: &mut Vec<(String, Box<dyn gpui::Action>)>) {
    for it in items {
        match it {
            gpui::MenuItem::Action { name, action, .. } => into.push((name.to_string(), action)),
            gpui::MenuItem::Submenu(m) => flat(m.items, into),
            _ => {}
        }
    }
}

/// The names of the menu bar's items that nothing hears now.
fn greyed(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.run_until_parked();
    let here = ws.read_with(cx, |w, cx| w.here(cx));
    let mut all = Vec::new();
    for m in crate::menus::bar(Some(&here), &[]) {
        flat(m.items, &mut all);
    }
    assert!(all.len() > 90, "only {} items", all.len());
    cx.update(|window, cx| all.iter().filter(|(_, a)| !window.is_action_available(a.as_ref(), cx)).map(|(n, _)| n.clone()).collect())
}

/// What belongs to the window rather than the workspace (Shell): these tests have none.
const WINDOWS: [&str; 3] = ["About Raylith Editor", "Minimize", "Zoom"];

#[test]
#[ignore]
fn every_menu_item_can_be_done() {
    use crate::agent::State;
    let (_d, ws, cx) = open("ui-menus");
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.changes == 2)));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, cx| w.terminal().read(cx).running())));
    // with only a new conversation, what needs a file, a selection or a turn is greyed
    let off = greyed(&ws, cx);
    for name in ["Save", "Stop", "Rename…", "Copy File Path", "Compare File with Last Commit", "Close Tab", "Next Tab", "Editor"] {
        assert!(off.iter().any(|n| n == name), "{name} is offered with nothing to do it to");
    }
    // a changed file in front, edited and selected in the explorer, beside a working agent
    let i = open_file(&ws, cx, "README.md");
    let (agent, editor) = ws.read_with(cx, |w, _| (w.agent.pane.clone(), w.tabs[i].editor.clone()));
    agent.update(cx, |a, cx| {
        a.pretend_agents(true, true, cx);
        a.pretend_usage(cx);
        a.pretend_turn(State::Waiting, cx);
    });
    editor.update_in(cx, |e, window, cx| e.replace_all("edited\n", window, cx));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, cx| w.tabs[i].dirty && w.tree.read(cx).selection() == ["README.md"])), "not edited and selected");
    // (the test repository has no remote to push to or open)
    let mut left = greyed(&ws, cx);
    left.retain(|n| !WINDOWS.contains(&n.as_str()));
    assert_eq!(left, ["Push", "Open Repository in Browser"]);
}

#[test]
#[ignore]
fn the_menus_do_what_they_say() {
    use crate::menus::{self, GoTab, SetColor, SetMode};
    let (d, ws, cx) = open("ui-menu-do");
    let i = open_file(&ws, cx, "a.txt");
    let clip = |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    cx.dispatch_action(menus::CopyRelativeFilePath);
    assert_eq!(clip(cx), "a.txt");
    cx.dispatch_action(menus::CopyFilePath);
    let full = clip(cx);
    assert!(full.ends_with("/a.txt") && std::path::Path::new(&full).exists(), "{full}");
    // the explorer goes and comes back, and Files or Changes brings it
    let shown = |cx: &mut VisualTestContext| ws.read_with(cx, |w, cx| (w.side_open, w.here(cx).explorer));
    cx.dispatch_action(menus::ToggleExplorer);
    cx.run_until_parked();
    assert_eq!(shown(cx), (false, false));
    cx.dispatch_action(menus::ShowChanges);
    cx.run_until_parked();
    assert_eq!(shown(cx), (true, true));
    assert!(ws.read_with(cx, |w, _| w.show_changes));
    // tabs by number
    cx.simulate_keystrokes("cmd-1");
    assert!(claude_shown(&ws, cx), "⌘1 is the first tab");
    cx.dispatch_action(GoTab { place: i });
    assert_eq!(ws.read_with(cx, |w, _| w.active), Some(i));
    // ticks follow what's picked
    cx.dispatch_action(SetColor { name: "Pink" });
    cx.dispatch_action(SetMode { mode: "plan".into() });
    cx.run_until_parked();
    let here = ws.read_with(cx, |w, cx| w.here(cx));
    assert_eq!((here.color, here.agent.mode.as_str(), here.front), ("Pink", "plan", Some(i)));
    // Save All writes every edited file, and asks a new one's name
    let editor = ws.read_with(cx, |w, _| w.tabs[i].editor.clone());
    editor.update_in(cx, |e, window, cx| e.replace_all("saved by the menu\n", window, cx));
    cx.simulate_keystrokes("cmd-n");
    let new = ws.read_with(cx, |w, _| w.tabs.len() - 1);
    let editor = ws.read_with(cx, |w, _| w.tabs[new].editor.clone());
    editor.update_in(cx, |e, window, cx| e.replace_all("new\n", window, cx));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].dirty && w.tabs[new].dirty)));
    cx.dispatch_action(menus::SaveAll);
    let file = d.repo().expect("local").join("a.txt");
    assert!(settle(cx, |_| std::fs::read_to_string(&file).is_ok_and(|t| t == "saved by the menu\n")), "not saved");
    assert!(ws.read_with(cx, |w, _| w.tabs[new].naming.is_some()), "the new document isn't asked for a name");
}

#[test]
#[ignore]
fn no_two_menu_items_share_a_shortcut() {
    let (_d, ws, cx) = open("ui-menu-keys");
    let here = ws.read_with(cx, |w, cx| w.here(cx));
    let mut all = Vec::new();
    for m in crate::menus::bar(Some(&here), &[]) {
        flat(m.items, &mut all);
    }
    let mut keys: Vec<(String, Box<dyn gpui::Action>)> = Vec::new();
    for (_, a) in all {
        let bound = cx.update(|_, cx| cx.key_bindings().borrow().bindings_for_action(a.as_ref()).next().map(|b| b.keystrokes().iter().map(|k| format!("{k:?}")).collect::<String>()));
        let Some(k) = bound else { continue };
        if let Some((_, other)) = keys.iter().find(|(have, other)| *have == k && !other.partial_eq(a.as_ref())) {
            panic!("{k} is both {} and {}", other.name(), a.name());
        }
        keys.push((k, a));
    }
    assert!(keys.len() > 30, "only {} shortcuts", keys.len());
}

/// The menus as Linux and Windows have them, in the top bar.
#[test]
#[ignore]
fn the_top_bars_menus_open_grey_and_act() {
    let (_d, ws, cx) = open("ui-strip");
    ws.update(cx, |w, cx| {
        w.menus = Some(crate::menus::Strip::always(cx));
        cx.notify();
    });
    open_file(&ws, cx, "a.txt");
    click(cx, "menu-View", Modifiers::default());
    let at = cx.debug_bounds("menu-Git").expect("Git").center();
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.run_until_parked();
    let menu = |cx: &mut VisualTestContext| ws.read_with(cx, |w, cx| w.menus.as_ref().and_then(|m| m.read(cx).showing(cx)));
    assert_eq!(menu(cx).as_deref(), Some("Git"), "pointing at another menu opens it");
    // back to View; its first item puts the explorer away
    let at = cx.debug_bounds("menu-View").expect("View").center();
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.run_until_parked();
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(menu(cx), None, "still open after picking");
    assert!(!ws.read_with(cx, |w, _| w.side_open), "Explorer did nothing");
    // and a click elsewhere closes one
    click(cx, "menu-File", Modifiers::default());
    assert_eq!(menu(cx).as_deref(), Some("File"));
    cx.simulate_click(gpui::point(super::px(900.), super::px(500.)), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(menu(cx), None, "a click outside left it open");
}

/// Drags across `selector`'s text and presses the copy keys.
fn drag_copy(cx: &mut VisualTestContext, selector: &'static str) -> String {
    cx.run_until_parked();
    let b = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't on screen"));
    use gpui_kit::{point, px};
    let (from, to) = (b.origin + point(px(1.), px(3.)), b.bottom_right() - point(px(1.), px(3.)));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(b.center(), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" });
    cx.run_until_parked();
    cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text())).unwrap_or_default()
}

#[test]
#[ignore]
fn warnings_and_thinking_can_be_copied() {
    let (_d, ws, cx) = open_rooted("ui-copy");
    let agent = ws.read_with(cx, |w, _| w.agent.pane.clone());
    assert!(settle(cx, |cx| agent.read_with(cx, |a, _| a.has_attached_to_host())));
    // you were typing when it went wrong
    agent.update_in(cx, |a, window, cx| a.focus(window, cx));
    agent.update(cx, |a, cx| a.pretend_error("Could not open the conversation: disconnected", cx));
    assert_eq!(drag_copy(cx, "error-text"), "Could not open the conversation: disconnected");
    agent.update(cx, |a, cx| a.pretend_thinking("Look at the timings first.", cx));
    assert_eq!(drag_copy(cx, "thinking-text"), "Look at the timings first.");
}

#[test]
#[ignore]
fn a_command_opens_with_a_click_and_only_its_caret_folds_it() {
    let (_d, ws, cx) = open("ui-command");
    let agent = ws.read_with(cx, |w, _| w.agent.pane.clone());
    let i = agent.update(cx, |a, cx| a.pretend_ran("echo one\necho two", &"a line\n".repeat(60), false, cx));
    let row: &'static str = Box::leak(format!("command-{i}").into_boxed_str());
    let is_open = |cx: &mut VisualTestContext| agent.read_with(cx, |a, _| a.is_open(i));
    assert!(settle(cx, |cx| cx.debug_bounds(row).is_some()), "the command isn't there");
    let folded = cx.debug_bounds(row).expect("row").size.height;
    click(cx, row, Modifiers::default());
    assert!(is_open(cx), "a click didn't open it");
    assert!(settle(cx, |cx| cx.debug_bounds(row).is_some_and(|b| b.size.height > folded)), "its second line doesn't show");
    // all it said is there, with nothing to scroll inside it
    let tall = |cx: &mut VisualTestContext| cx.debug_bounds("command-output").is_some_and(|b| b.size.height > gpui::px(60. * 12.));
    assert!(settle(cx, tall), "the output is cut short");
    // it's text to read now: a click on it does nothing, and its caret folds it
    click(cx, row, Modifiers::default());
    assert!(is_open(cx), "a click on the command folded it");
    let caret: &'static str = Box::leak(format!("caret-{i}").into_boxed_str());
    click(cx, caret, Modifiers::default());
    assert!(!is_open(cx), "the caret didn't fold it");
}

fn screen(t: &Entity<super::TerminalView>, cx: &mut VisualTestContext) -> String {
    t.read_with(cx, |t, _| t.screen_text())
}

#[test]
#[ignore]
fn terminals_split_and_close() {
    let (_d, ws, cx) = open("ui-split");
    let views = |cx: &mut VisualTestContext| ws.read_with(cx, |w, _| w.terms.iter().map(|t| t.view.clone()).collect::<Vec<_>>());
    assert!(settle(cx, |cx| cx.debug_bounds("terminal-0").is_some()));
    assert!(cx.debug_bounds("terminal-close-0").is_none(), "the only one has a ×");
    click(cx, "terminal-split", Modifiers::none());
    click(cx, "terminal-split", Modifiers::none());
    cx.run_until_parked();
    let at: Vec<_> = ["terminal-0", "terminal-1", "terminal-2"].map(|t| cx.debug_bounds(t).expect("a terminal")).to_vec();
    for w in at.windows(2) {
        assert!((w[0].right() - w[1].left()).abs() <= super::px(1.), "not side by side: {at:?}");
        assert!((w[0].size.width - w[1].size.width).abs() <= super::px(2.), "not shared out evenly: {at:?}");
    }
    // each has a shell of its own, and commands go to the one used last
    let all = views(cx);
    assert_eq!(ws.read_with(cx, |w, _| w.terminal().clone()), all[2], "the new one is the one to type in");
    cx.update(|window, _| window.activate_window()); // focus is told to a window in front
    cx.run_until_parked();
    all[1].update_in(cx, |t, window, cx| t.focus_handle(cx).focus(window, cx));
    cx.run_until_parked();
    ws.update(cx, |w, cx| w.run_in_terminal("echo middle-$((40+2))", cx));
    assert!(settle(cx, |cx| screen(&all[1], cx).contains("middle-42")), "{}", screen(&all[1], cx));
    assert!(!screen(&all[0], cx).contains("middle") && !screen(&all[2], cx).contains("middle"));
    // the × takes just that one; a shell that ends takes its own
    click(cx, "terminal-close-0", Modifiers::none());
    assert_eq!(views(cx), all[1..], "the wrong one closed");
    assert_eq!(ws.read_with(cx, |w, _| w.terminal().clone()), all[1], "the one used last is another now");
    ws.update(cx, |w, cx| w.run_in_terminal("exit", cx));
    assert!(settle(cx, |cx| views(cx) == all[2..]), "its shell ended and it's still there");
    // closing the last one puts the panel away, and showing it again starts a shell
    ws.update_in(cx, |w, window, cx| w.close_terminal(0, window, cx));
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |w, _| w.terminal_open) && cx.debug_bounds("terminal").is_none());
    ws.update(cx, |w, cx| w.run_in_terminal("echo again-$((40+2))", cx));
    let new = views(cx);
    assert!(new.len() == 1 && new[0] != all[2]);
    assert!(settle(cx, |cx| screen(&new[0], cx).contains("again-42")), "{}", screen(&new[0], cx));
}

#[test]
#[ignore]
fn code_goes_to_the_clipboard_or_the_prompt() {
    let (_d, ws, cx) = open("ui-code");
    let say = |cx: &mut VisualTestContext, text: &str| {
        ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.pretend_said(text, cx)));
        cx.run_until_parked();
    };
    let term = |cx: &mut VisualTestContext| ws.read_with(cx, |w, _| w.terminal().clone());
    say(cx, "```rust\nfn main() {}\n```");
    assert!(cx.debug_bounds("code-copy").is_some());
    assert!(cx.debug_bounds("code-fill").is_none(), "that's no command");
    say(cx, "```bash\necho one-$((40+2))\necho two-$((40+3))\n```");
    click(cx, "code-copy", Modifiers::none());
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("echo one-$((40+2))\necho two-$((40+3))"));
    // both lines are at the prompt, and neither has run
    let first = term(cx);
    let says = |cx: &mut VisualTestContext, t: &Entity<super::TerminalView>, text: &str| {
        let said = settle(cx, |cx| {
            cx.executor().advance_clock(std::time::Duration::from_millis(100)); // it waits for the shell
            screen(t, cx).contains(text)
        });
        assert!(said, "no {text}: {}", screen(t, cx));
    };
    click(cx, "code-fill", Modifiers::none());
    says(cx, &first, "two-$((40+3))");
    assert!(screen(&first, cx).contains("one-$((40+2))"));
    std::thread::sleep(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert!(!screen(&first, cx).contains("one-42"), "it ran by itself: {}", screen(&first, cx));
    // Enter runs them
    ws.update(cx, |w, cx| w.run_in_terminal("", cx));
    says(cx, &first, "two-43");
    // with a command running there, it goes in another
    ws.update(cx, |w, cx| w.run_in_terminal("sleep 300", cx));
    assert!(settle(cx, |cx| first.read_with(cx, |t, _| t.busy())), "it isn't busy");
    click(cx, "code-fill", Modifiers::none());
    let second = term(cx);
    assert_ne!(first, second);
    says(cx, &second, "two-$((40+3))");
}

#[test]
#[ignore]
fn terminals_come_back_with_the_next_window() {
    let mut cx = crate::testkit::ui_app();
    let d = crate::testkit::local_daemon("ui-shells");
    let mut open = || {
        // each with a connection of its own, as separate windows have
        let conn = crate::connect::Connected { rpc: d.rpc.another(), ..d.connected() };
        let rpc = conn.rpc.clone();
        let w = cx.add_window(|window, cx| Workspace::new(conn, window, cx, Box::new(|_, _, _| {})));
        let ws = w.root(&mut cx).expect("workspace window");
        (ws, rpc, VisualTestContext::from_window(w.into(), &cx).into_mut())
    };
    let views = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |w, _| w.terms.iter().map(|t| t.view.clone()).collect::<Vec<_>>());
    let (ws, rpc, vcx) = open();
    ws.update(vcx, |w, cx| w.run_in_terminal("mark=left; echo $mark-$((40+2))", cx));
    let one = views(&ws, vcx)[0].clone();
    assert!(settle(vcx, |cx| screen(&one, cx).contains("left-42")), "{}", screen(&one, vcx));
    ws.update_in(vcx, |w, window, cx| w.split_terminal(window, cx));
    // a command that goes on without a window; the daemon says it's running
    ws.update(vcx, |w, cx| w.run_in_terminal("echo right-$((40+2)); sleep 300", cx));
    let two = views(&ws, vcx)[1].clone();
    assert!(settle(vcx, |cx| screen(&two, cx).contains("right-42") && two.read_with(cx, |t, _| t.busy())), "{}", screen(&two, vcx));
    assert!(!one.read_with(vcx, |t, _| t.busy()), "a shell at its prompt counts as running");
    rpc.close(); // the window's gone
    let free = |n: usize| {
        for _ in 0..200 {
            let v = smol::block_on(d.rpc.call("term.list", serde_json::json!({}))).expect("term.list");
            if v["terminals"].as_array().is_some_and(|t| t.len() == n) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        false
    };
    assert!(free(2), "the shells went with their window");
    // the next window has both, in their order, with what they said, still going
    let (again, _rpc, vcx2) = open();
    assert!(settle(vcx2, |cx| views(&again, cx).len() == 2), "not both came back");
    let back = views(&again, vcx2);
    assert!(settle(vcx2, |cx| screen(&back[0], cx).contains("left-42") && screen(&back[1], cx).contains("right-42")), "{}\n---\n{}", screen(&back[0], vcx2), screen(&back[1], vcx2));
    assert!(settle(vcx2, |cx| back[1].read_with(cx, |t, _| t.busy())), "the command in it isn't running any more");
    back[0].update(vcx2, |t, cx| t.run("echo $mark-still", cx));
    assert!(settle(vcx2, |cx| screen(&back[0], cx).contains("left-still")), "it's another shell:\n{}", screen(&back[0], vcx2));
    // a third window finds none free, and starts its own
    let (third, _rpc3, vcx3) = open();
    third.update(vcx3, |w, cx| w.run_in_terminal("echo own-$((40+2))", cx));
    let own = views(&third, vcx3);
    assert!(own.len() == 1 && settle(vcx3, |cx| screen(&own[0], cx).contains("own-42")));
}

/// The workspace a whole window (main.rs) shows.
fn shown_in(shell: &Entity<crate::Shell>, cx: &mut VisualTestContext) -> Entity<Workspace> {
    shell.read_with(cx, |s, _| match &s.screen {
        crate::Screen::Workspace(w) => w.clone(),
        _ => panic!("no workspace in the window"),
    })
}

#[test]
#[ignore]
fn reconnect_brings_the_window_back_as_it_was() {
    let mut cx = crate::testkit::ui_app();
    let d = crate::testkit::local_daemon("ui-again");
    let repo = d.repo().expect("local").to_path_buf();
    let conn = crate::connect::Connected { rpc: d.rpc.another(), ..d.connected() };
    let handle = cx.add_window(|window, cx| crate::Shell::connected(conn, window, cx));
    let shell = handle.root(&mut cx).expect("the window");
    let cx = &mut VisualTestContext::from_window(handle.into(), &cx);
    let ws = shown_in(&shell, cx);
    let pane = ws.read_with(cx, |w, _| w.agent.pane.clone());
    assert!(settle(cx, |cx| pane.read_with(cx, |p, _| p.has_settled())));
    pane.update_in(cx, |p, window, cx| p.pretend_typed("half a thought", window, cx));
    open_file(&ws, cx, "README.md");
    let i = open_file(&ws, cx, "a.txt");
    let write = |cx: &mut VisualTestContext, i: usize, text: &'static str| {
        let editor = ws.read_with(cx, |w, _| w.tabs[i].editor.clone());
        editor.update_in(cx, |e, window, cx| e.replace_all(text, window, cx));
        assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.tabs[i].dirty)));
    };
    write(cx, i, "mine\n");
    ws.update_in(cx, |w, window, cx| w.new_document(window, cx));
    let new = ws.read_with(cx, |w, _| w.active.expect("the new document"));
    write(cx, new, "nowhere else\n");

    ws.read_with(cx, |w, _| w.rpc.clone()).close();
    assert!(settle(cx, |cx| cx.debug_bounds("reconnect").is_some()), "nothing says it's lost");
    assert!(cx.debug_bounds("to-hosts").is_some());
    // it can't, the folder's away: it says why, and the window keeps everything
    let away = repo.with_extension("away");
    std::fs::rename(&repo, &away).expect("rename");
    click(cx, "reconnect", Modifiers::none());
    assert!(settle(cx, |cx| cx.debug_bounds("connect-error").is_some()), "it doesn't say it didn't work");
    assert_eq!(shown_in(&shell, cx), ws);
    assert_eq!(text_of(&ws, cx, i), "mine\n");
    std::fs::rename(&away, &repo).expect("rename");

    // meanwhile the agent went on
    std::fs::write(repo.join("a.txt"), "theirs\n").expect("write");
    std::fs::write(repo.join("README.md"), "newer\n").expect("write");
    click(cx, "reconnect", Modifiers::none());
    assert!(settle(cx, |cx| shown_in(&shell, cx) != ws), "it didn't connect");
    let last = (ws, pane); // still about while the new one fills, which mustn't matter
    let ws = shown_in(&shell, cx);
    let done = |cx: &mut VisualTestContext| {
        let at = |cx: &mut VisualTestContext, path: &str| tab_of(&ws, cx, path);
        let (Some(a), Some(r)) = (at(cx, "a.txt"), at(cx, "README.md")) else { return false };
        ws.read_with(cx, |w, _| w.tabs[a].dirty && w.tabs[a].conflict && !w.tabs[r].dirty) && text_of(&ws, cx, a) == "mine\n" && text_of(&ws, cx, r) == "newer\n"
    };
    assert!(settle(cx, done), "{:?}", titles(&ws, cx));
    let new = ws.read_with(cx, |w, _| w.tabs.iter().position(|t| t.untitled.is_some())).expect("the new document is gone");
    assert_eq!(text_of(&ws, cx, new), "nowhere else\n");
    assert_eq!(ws.read_with(cx, |w, _| w.tabs.iter().filter(|t| t.is_file()).count()), 3, "a file is there twice");
    let typed = |cx: &mut VisualTestContext| ws.read_with(cx, |w, cx| w.panes().iter().any(|p| p.read(cx).typed(cx) == "half a thought"));
    assert!(settle(cx, typed), "the message is gone");
    let old = last.0.downgrade();
    drop(last);
    cx.run_until_parked();
    assert!(cx.debug_bounds("lost").is_none() && old.upgrade().is_none(), "the old one is still about");
    assert!(cx.update(|_, cx| crate::drafts::waiting("", &d.target.root, cx)).is_empty(), "the message is kept twice");
}

#[test]
#[ignore]
fn reconnect_takes_back_only_its_own_shells() {
    let mut cx = crate::testkit::ui_app();
    let d = crate::testkit::local_daemon("ui-again-shells");
    let mut open = |back: Option<super::Back>| {
        let conn = crate::connect::Connected { rpc: d.rpc.another(), back: back.map(Box::new), ..d.connected() };
        let w = cx.add_window(|window, cx| Workspace::new(conn, window, cx, Box::new(|_, _, _| {})));
        (w.root(&mut cx).expect("workspace window"), VisualTestContext::from_window(w.into(), &cx).into_mut())
    };
    let view = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |w, _| w.terms[0].view.clone());
    let mut backs = Vec::new();
    for mark in ["one", "two"] {
        let (ws, vcx) = open(None);
        ws.update(vcx, |w, cx| w.run_in_terminal(&format!("mark={mark}; echo $mark-$((40+2))"), cx));
        let t = view(&ws, vcx);
        assert!(settle(vcx, |cx| screen(&t, cx).contains(&format!("{mark}-42"))), "{}", screen(&t, vcx));
        backs.push((mark, ws, vcx));
    }
    let backs: Vec<_> = backs
        .into_iter()
        .map(|(mark, ws, vcx)| {
            ws.read_with(vcx, |w, _| w.rpc.clone()).close();
            (mark, ws.read_with(vcx, |w, cx| w.back(cx)))
        })
        .collect();
    // the second to lose it comes back first
    for (mark, back) in backs.into_iter().rev() {
        let (ws, vcx) = open(Some(back));
        assert!(settle(vcx, |cx| screen(&view(&ws, cx), cx).contains(&format!("{mark}-42"))), "{mark}: {}", screen(&view(&ws, vcx), vcx));
        assert_eq!(ws.read_with(vcx, |w, _| w.terms.len()), 1, "it took the other window's");
    }
}

#[test]
#[ignore]
fn a_picture_the_agent_drew_shows_in_the_conversation() {
    let (_d, ws, cx) = open("ui-drew");
    // Codex keeps what it draws in its own folder, outside the project
    let away = std::env::temp_dir().join(format!("raylith-drew-{}", std::process::id()));
    std::fs::create_dir_all(&away).expect("dir");
    let file = away.join("an idea.png");
    image::RgbImage::from_pixel(1200, 600, image::Rgb([0, 135, 130])).save(&file).expect("png");
    let path = file.to_str().expect("a path").to_string();
    let pane = ws.read_with(cx, |w, _| w.agent.pane.clone());
    pane.update(cx, |p, cx| p.pretend_picture(&path, cx));
    assert!(settle(cx, |cx| pane.read_with(cx, |p, cx| p.picture_sizes(cx)) == [(1200, 600)]), "never read");
    cx.run_until_parked();
    let b = cx.debug_bounds("tool-picture").expect("under its row");
    assert!(b.size.height > px(100.) && b.size.height < px(400.), "{b:?}");
    click(cx, "tool-picture", Modifiers::default());
    let front = |cx: &mut VisualTestContext| ws.read_with(cx, |w, _| w.active.map(|i| (w.tabs[i].path.clone(), w.tabs[i].preview.is_some())));
    assert_eq!(front(cx), Some((path.clone(), true)), "a click opens it in a tab");
    std::fs::remove_dir_all(&away).expect("clean up");
}

/// What `open` in a terminal does (raylithd's open.go).
fn ask_to_open(d: &crate::testkit::Daemon, path: &std::path::Path) {
    ask_raylithd(d, serde_json::json!({ "term": 0, "path": path }));
}

fn ask_raylithd(d: &crate::testkit::Daemon, what: serde_json::Value) {
    use std::io::{Read as _, Write as _};
    let (addr, _) = d.target.url.trim_start_matches("ws://").split_once('/').expect("an address");
    let body = what.to_string();
    let mut s = std::net::TcpStream::connect(addr).expect("raylithd");
    write!(s, "POST /open?token={} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", d.target.token, body.len()).expect("ask");
    let mut said = String::new();
    s.read_to_string(&mut said).expect("an answer");
    assert!(said.starts_with("HTTP/1.1 204"), "{said}");
}

#[test]
#[ignore]
fn open_in_a_terminal_shows_it_here() {
    let (d, ws, cx) = open("ui-open-typed");
    let repo = d.repo().expect("local").to_path_buf();
    let away = std::env::temp_dir().canonicalize().expect("real").join(format!("raylith-away-{}", std::process::id()));
    std::fs::create_dir_all(&away).expect("dir");
    std::fs::create_dir_all(repo.join("deep/er")).expect("dir");
    std::fs::write(repo.join("deep/er/in.txt"), "in").expect("write");
    let (notes, picture) = (away.join("notes.txt"), away.join("image1.png"));
    std::fs::write(&notes, "one").expect("write");
    image::RgbImage::from_pixel(40, 20, image::Rgb([0, 135, 130])).save(&picture).expect("png");
    // it goes to the window that has a terminal
    ws.update_in(cx, |w, window, cx| w.split_terminal(window, cx));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, cx| w.terminal().read(cx).shell().is_some())), "no terminal");
    let front = |cx: &mut VisualTestContext| ws.read_with(cx, |w, _| w.active.map(|i| w.tabs[i].path.clone()).unwrap_or_default());

    let path = notes.to_str().expect("a path").to_string();
    ask_to_open(&d, &notes);
    assert!(settle(cx, |cx| front(cx) == path), "{}", front(cx));
    let text = |cx: &mut VisualTestContext| ws.read_with(cx, |w, cx| w.tabs.iter().find(|t| t.path == path).map(|t| t.editor.read(cx).value().to_string()).unwrap_or_default());
    // edited and saved where it is, and another program's change shows
    let i = ws.read_with(cx, |w, _| w.active.expect("a tab"));
    ws.update_in(cx, |w, window, cx| {
        w.tabs[i].editor.update(cx, |e, cx| e.set_value("two", window, cx));
        w.save_tab(i, window, cx).detach();
    });
    assert!(settle(cx, |_| std::fs::read_to_string(&notes).is_ok_and(|s| s == "two")), "not saved");
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| !w.tabs[i].dirty)), "still unsaved");
    std::fs::write(&notes, "three").expect("write");
    assert!(settle(cx, |cx| text(cx) == "three"), "{}", text(cx));

    ask_to_open(&d, &picture);
    assert!(settle(cx, |cx| front(cx).ends_with("image1.png")), "{}", front(cx));
    ask_to_open(&d, &repo.join("deep/er/in.txt"));
    assert!(settle(cx, |cx| front(cx) == "deep/er/in.txt"), "{}", front(cx));

    // a folder of the project, with Changes in front and then hidden
    ws.update(cx, |w, cx| {
        w.show_side(true, cx);
        w.side_open = false;
    });
    ask_to_open(&d, &repo.join("deep"));
    assert!(settle(cx, |cx| ws.read_with(cx, |w, _| w.side_open && !w.show_changes)), "the explorer isn't there");
    // one outside it, in a window of its own
    let had = cx.update(|_, cx| cx.windows().len());
    ask_to_open(&d, &away);
    assert!(settle(cx, |cx| cx.update(|_, cx| cx.windows().len()) == had + 1), "no other window");
    assert_eq!(front(cx), "deep/er/in.txt");
    std::fs::remove_dir_all(&away).expect("clean up");
}

#[test]
#[ignore]
fn attach_in_a_terminal_gives_it_to_the_agent() {
    let (d, ws, cx) = open("ui-attach-typed");
    let repo = d.repo().expect("local").to_path_buf();
    assert!(settle(cx, |cx| ws.read_with(cx, |w, cx| w.terminal().read(cx).shell().is_some())), "no terminal");
    open_file(&ws, cx, "a.txt");
    let term = ws.read_with(cx, |w, _| w.terminal().clone());
    term.update_in(cx, |t, window, cx| t.focus_handle(cx).focus(window, cx));
    let chips = |cx: &mut VisualTestContext| ws.read_with(cx, |w, cx| w.agent.pane.read(cx).attached_names());
    // the same one twice is one chip
    for name in ["a.txt", "README.md", "a.txt"] {
        ask_raylithd(&d, serde_json::json!({ "term": 0, "path": repo.join(name), "attach": true }));
    }
    assert!(settle(cx, |cx| chips(cx).len() == 2), "{:?}", chips(cx));
    assert!(settle(cx, |cx| cx.debug_bounds("chip-upload-1").is_some()), "the agent isn't in front");
    assert!(term.update_in(cx, |t, window, cx| t.focus_handle(cx).is_focused(window)), "the keyboard left the terminal");
    let sent = ws.update(cx, |w, cx| w.agent.pane.update(cx, |a, _| a.take_uploads())).expect("something to send");
    assert!(sent.0.contains(&format!("- {}", repo.join("README.md").display())), "{}", sent.0);
    // with its tab closed, it comes back
    let i = ws.read_with(cx, |w, _| w.tabs.iter().position(|t| t.claude.is_some()).expect("an agent"));
    ws.update_in(cx, |w, window, cx| w.close_tab(i, window, cx));
    cx.run_until_parked();
    ask_raylithd(&d, serde_json::json!({ "term": 0, "path": repo, "attach": true }));
    assert!(settle(cx, |cx| cx.debug_bounds("chip-upload-0").is_some()), "{:?}", chips(cx));
}

#[test]
#[ignore]
fn tab_completes_in_the_terminal() {
    let (d, ws, cx) = open_rooted("ui-term-tab");
    std::fs::write(d.repo().expect("local").join("completed-by-tab.txt"), "").expect("write");
    let term = ws.read_with(cx, |w, _| w.terminal().clone());
    let shows = |cx: &mut VisualTestContext, what: &str| term.read_with(cx, |t, _| t.screen_text().contains(what));
    term.update(cx, |t, cx| t.run("PS1='ready> ' exec bash --norc --noprofile", cx));
    assert!(settle(cx, |cx| shows(cx, "\nready> ")), "no bash:\n{}", term.read_with(cx, |t, _| t.screen_text()));
    term.update_in(cx, |t, window, cx| t.focus_handle(cx).focus(window, cx));
    cx.simulate_input("echo completed-b");
    assert!(settle(cx, |cx| shows(cx, "echo completed-b")), "nothing typed");
    cx.simulate_keystrokes("tab");
    assert!(settle(cx, |cx| shows(cx, "echo completed-by-tab.txt")), "Tab didn't complete:\n{}", term.read_with(cx, |t, _| t.screen_text()));
    cx.simulate_keystrokes("shift-tab");
    assert!(term.update_in(cx, |t, window, cx| t.focus_handle(cx).is_focused(window)), "Shift+Tab left the terminal");
    // ⌘← and ⌘→ go to the line's ends
    if cfg!(target_os = "macos") {
        cx.simulate_keystrokes("ctrl-u");
        cx.simulate_input("mid");
        cx.simulate_keystrokes("cmd-left");
        cx.simulate_input("echo start-");
        cx.simulate_keystrokes("cmd-right");
        cx.simulate_input("-end");
        assert!(settle(cx, |cx| shows(cx, "ready> echo start-mid-end")), "{}", term.read_with(cx, |t, _| t.screen_text()));
    }
    // and Ctrl+C still stops what runs
    term.update(cx, |t, cx| t.run("\u{15}sleep 300", cx));
    assert!(settle(cx, |cx| shows(cx, "sleep 300")), "no sleep");
    cx.simulate_keystrokes("ctrl-c");
    term.update(cx, |t, cx| t.run("echo back-$((6*7))", cx));
    assert!(settle(cx, |cx| shows(cx, "back-42")), "Ctrl+C didn't stop it");
}

#[test]
#[ignore]
fn a_link_to_a_line_goes_there() {
    let (d, ws, cx) = open("ui-line-link");
    let repo = d.repo().expect("local").to_path_buf();
    std::fs::write(repo.join("long.rs"), "fn a() {}\n".repeat(200)).expect("write");
    let line = |cx: &mut VisualTestContext| {
        let i = tab_of(&ws, cx, "long.rs")?;
        Some(ws.read_with(cx, |w, cx| w.tabs[i].editor.read(cx).cursor_position().line))
    };
    // once it has opened, and again when it's open already
    for at in [120, 7] {
        ws.update_in(cx, |w, window, cx| w.open_at("long.rs".into(), Some(at), window, cx));
        assert!(settle(cx, |cx| line(cx) == Some(at - 1)), "line {at}: {:?}", line(cx));
    }
}
