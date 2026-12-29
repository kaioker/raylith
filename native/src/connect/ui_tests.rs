//! The connect screen driven headlessly: Cmd-click opens hosts and folders in
//! new windows. Uses a throwaway store (see store::path) and, for the folder,
//! a real raylithd in a temporary repository: `cargo test -- --ignored`.

use super::ConnectView;
use crate::store::{Mode, Recent, Store};
use crate::testkit::settle;
use gpui::{AppContext as _, InteractiveElement as _, Modifiers, ParentElement as _, Styled as _, VisualTestContext};
use gpui_kit::Entity;
use std::process::Command;

/// Around the screen as main's Shell is: a press on nothing in particular gives it the keys.
struct Frame {
    view: Entity<ConnectView>,
    focus: gpui::FocusHandle,
}

impl gpui::Render for Frame {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        gpui::div().track_focus(&self.focus).size_full().child(self.view.clone())
    }
}

/// The connect screen in a window, with ssh prompts wired up as main() does.
fn open() -> (Entity<ConnectView>, &'static mut VisualTestContext) {
    let mut cx = crate::testkit::ui_app();
    cx.update(|cx| cx.set_global(crate::Prompts::default()));
    let handle = cx.add_window(|window, cx| Frame { view: cx.new(|cx| ConnectView::new(window, cx, Box::new(|_, _, _| {}), None)), focus: cx.focus_handle() });
    let view = handle.root(&mut cx).expect("connect window").read_with(&cx, |f, _| f.view.clone());
    let vcx = VisualTestContext::from_window(handle.into(), &cx).into_mut();
    std::mem::forget(cx); // keeps the window alive for the rest of the test
    (view, vcx)
}

#[test]
#[ignore]
fn cmd_click_opens_new_windows() {
    // a folder connected to before, to Cmd-click
    let dir = std::env::temp_dir().join(format!("raylith-ui-connect-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir); // left from an earlier run, or not there
    std::fs::create_dir_all(&dir).expect("dir");
    assert!(Command::new("git").args(["init", "-q"]).current_dir(&dir).status().is_ok_and(|s| s.success()));
    let root = dir.canonicalize().expect("path").to_string_lossy().to_string();
    let mut store = Store::default();
    store.remember(Recent { mode: Mode::Local, host: String::new(), root: root.clone(), at: 1 });
    store.save();

    let (_view, cx) = open();
    let cmd = if cfg!(target_os = "macos") { Modifiers::command() } else { Modifiers::control() };
    assert!(settle(cx, |cx| cx.debug_bounds("host--true").is_some()), "no This computer row");
    let before = cx.cx.windows().len();
    cx.run_until_parked();
    let b = cx.debug_bounds("host--true").expect("This computer");
    cx.simulate_click(b.center(), cmd);
    assert!(settle(cx, |cx| cx.cx.windows().len() == before + 1), "Cmd-click on a host opened no window");
    // the folder: a new window that connects there (and remembers it)
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    // debug_bounds takes a &'static str: this one lives for the (short) test process
    let folder: &'static str = Box::leak(format!("mount--{root}").into_boxed_str());
    assert!(settle(cx, |cx| cx.debug_bounds(folder).is_some()), "no row for {name}");
    let b = cx.debug_bounds(folder).expect("folder row");
    cx.simulate_click(b.center(), cmd);
    assert!(settle(cx, |cx| cx.cx.windows().len() == before + 2), "Cmd-click on a folder opened no window");
    assert!(settle(cx, |_| Store::load().recent.first().is_some_and(|r| r.root == root && r.at > 1)), "the new window didn't connect");
    let _ = std::fs::remove_dir_all(&dir); // the daemon may still hold it open; temp anyway
    let _ = std::fs::remove_dir_all(crate::store::path().parent().expect("dir")); // as above
}

#[test]
#[ignore]
fn a_host_brings_its_home_and_a_folder_its_own() {
    let (view, cx) = open();
    let folder = |view: &Entity<ConnectView>, cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.folder_text(cx));
    // a folder of the host's, then the host itself: back to its home
    let r = Recent { mode: Mode::Ssh, host: "devbox".into(), root: "/srv/site".into(), at: 1 };
    view.update_in(cx, |v, window, cx| v.fill_in(&r, window, cx));
    assert_eq!(folder(&view, cx), "/srv/site");
    view.update_in(cx, |v, window, cx| v.pick(Mode::Ssh, "devbox", window, cx));
    assert_eq!(folder(&view, cx), "~");
    view.update_in(cx, |v, window, cx| v.pick(Mode::Local, "", window, cx));
    assert_eq!(folder(&view, cx), "~");
}

#[test]
#[ignore]
fn close_stops_a_connect_and_frees_the_form() {
    let (view, cx) = open();
    let dir = std::env::temp_dir().join(format!("raylith-ui-close-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let attempt = super::Attempt { mode: Mode::Local, host: String::new(), folder: dir.to_string_lossy().into(), open_file: None, remember: false };
    view.update_in(cx, |v, window, cx| {
        v.run_connect(attempt, window, cx);
        assert!(v.busy && v.running.is_some());
        v.close(cx); // at once: whatever the attempt comes back with, it's over
    });
    assert!(cx.debug_bounds("connect-close").is_none() || view.read_with(cx, |v, _| v.busy), "Close shown while idle");
    assert!(settle(cx, |cx| view.read_with(cx, |v, _| !v.busy)), "the form never came back");
    view.read_with(cx, |v, _| {
        assert!(v.running.is_none());
        assert_eq!(v.status.as_ref(), "Stopped.");
        assert!(v.error.is_empty(), "{}", v.error);
        assert!(v.on_connected.is_some(), "it connected anyway");
    });
}

#[test]
#[ignore]
fn a_click_outside_the_folder_suggestions_closes_them() {
    let (view, cx) = open();
    let dir = std::env::temp_dir().join(format!("raylith-ui-suggest-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("inner")).expect("dir");
    let typed = format!("{}/", dir.to_string_lossy());
    let listed = |cx: &mut VisualTestContext| {
        view.update_in(cx, |v, window, cx| {
            v.pick(Mode::Local, "", window, cx);
            let folder = v.folder.clone();
            folder.update(cx, |f, cx| {
                f.set_value(typed.clone(), window, cx);
                f.focus(window, cx);
            });
            v.suggest(window, cx);
        });
        for _ in 0..200 {
            cx.executor().advance_clock(std::time::Duration::from_millis(200));
            cx.run_until_parked();
            if cx.debug_bounds("suggest").is_some() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        false
    };
    // the window's bare background, which takes no focus from the folder box
    assert!(listed(cx), "no suggestions");
    let corner = cx.update(|window, _| window.viewport_size());
    cx.simulate_click(gpui::point(corner.width - gpui::px(20.), corner.height - gpui::px(20.)), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("suggest").is_none(), "still open after a click outside");
    assert_eq!(view.read_with(cx, |v, cx| v.folder_text(cx)), typed, "what was typed stays");
    // the list pushes Connect down: a click on it there still connects
    assert!(listed(cx), "no suggestions the second time");
    let connect = cx.debug_bounds("connect").expect("Connect").center();
    cx.simulate_click(connect, Modifiers::none());
    assert!(view.read_with(cx, |v, _| v.busy), "the click on Connect was lost");
    view.update(cx, |v, cx| v.close(cx));
    let _ = std::fs::remove_dir_all(&dir); // the daemon may still hold it open; temp anyway
}

#[test]
fn folders_take_the_columns_there_is_room_for() {
    use super::Fit;
    let fit = |w: f32| Fit::new(gpui::px(w));
    assert_eq!(fit(200.), Fit { beside: false, columns: 1 });
    assert_eq!(fit(538.), Fit { beside: false, columns: 2 }, "the smallest window");
    assert_eq!(fit(1078.), Fit { beside: true, columns: 3 }, "a new window");
    assert_eq!(fit(738.), Fit { beside: true, columns: 2 });
    assert_eq!(fit(1900.), Fit { beside: true, columns: 6 });
}

#[test]
#[ignore]
fn the_hosts_fill_the_window() {
    let mut store = Store::default();
    for i in 0..30 {
        store.remember(Recent { mode: Mode::Local, host: String::new(), root: format!("/srv/site{i}"), at: 1 });
    }
    store.save();
    let (_view, cx) = open();
    let mut at = |w: f32, h: f32| {
        cx.simulate_resize(gpui::size(gpui::px(w), gpui::px(h)));
        assert!(settle(cx, |cx| cx.debug_bounds("mount--/srv/site0").is_some()), "no folders");
        let mut b = |s: &'static str| cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} isn't there"));
        (b("hosts-panel"), b("host--true"), b("mount--/srv/site29"), b("mount--/srv/site28"), b("mount--/srv/site0"), b("connect"))
    };
    // the last one opened comes first
    let (panel, host, first, second, last, connect) = at(1440., 900.);
    assert_eq!(panel.bottom(), gpui::px(900.));
    assert!(first.left() >= host.right() && first.top() < host.bottom(), "not beside its host: {first:?} {host:?}");
    assert!(second.top() == first.top() && second.left() >= first.right(), "one folder a line");
    assert!(last.bottom() < panel.bottom(), "30 folders still need scrolling");
    assert!(connect.left() >= panel.right() && connect.right() <= gpui::px(1440.));
    // the smallest window: under the host, two a line
    let (panel, host, first, second, _, connect) = at(900., 560.);
    assert_eq!(panel.bottom(), gpui::px(560.));
    assert!(first.top() >= host.bottom());
    assert!(second.top() == first.top() && second.right() <= panel.right());
    assert!(connect.right() <= gpui::px(900.) && connect.bottom() <= gpui::px(560.), "Connect is out of sight");
}

#[test]
#[ignore]
fn the_list_shows_what_the_form_holds() {
    let mut store = Store::default();
    for i in 0..60 {
        store.remember(Recent { mode: Mode::Ssh, host: "picked-host".into(), root: format!("/srv/site{i}"), at: 1 });
    }
    // as after connecting to one of them, near the end of the list
    (store.last_host, store.last_folder) = ("picked-host".into(), "/srv/site3/".into());
    store.save();
    let (view, cx) = open();
    cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(560.)));
    let picked = |cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.picked(cx));
    let in_view = |cx: &mut VisualTestContext, row: &'static str| {
        settle(cx, |cx| {
            let list = view.read_with(cx, |v, _| v.hosts_scroll.bounds());
            cx.debug_bounds(row).is_some_and(|b| b.top() >= list.top() && b.bottom() <= list.bottom())
        })
    };
    assert!(picked(cx).root.as_deref() == Some("/srv/site3"), "the folder filled in isn't what's picked");
    assert!(settle(cx, |cx| view.read_with(cx, |v, _| !v.local_id.is_empty())), "the hosts never loaded");
    assert!(in_view(cx, "mount-picked-host-/srv/site3"), "the folder filled in is out of sight");
    // scrolled away, it isn't brought back until something else is picked
    view.update(cx, |v, cx| {
        v.hosts_scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.hosts_scroll.offset().y), gpui::px(0.));
    // a folder that isn't in the list: its host
    let folder = view.read_with(cx, |v, _| v.folder.clone());
    folder.update_in(cx, |f, window, cx| f.set_value("/srv/elsewhere", window, cx));
    view.update(cx, |_, cx| cx.notify());
    assert!(picked(cx).is_host(&Mode::Ssh, "picked-host"));
    assert!(in_view(cx, "host-picked-host-false"), "the host is out of sight");
}

#[test]
#[ignore]
fn a_right_click_takes_a_folder_off_the_list() {
    let mut store = Store::default();
    for root in ["/srv/menu-gone", "/srv/menu-kept"] {
        store.remember(Recent { mode: Mode::Ssh, host: "menu-host".into(), root: root.into(), at: 1 });
    }
    store.save();
    let (view, cx) = open();
    let roots = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.store.folders_for(&Mode::Ssh, "menu-host").iter().map(|r| r.root.clone()).collect::<Vec<_>>());
    let filter = view.read_with(cx, |v, _| v.filter.clone());
    filter.update_in(cx, |f, window, cx| f.set_value("/srv/menu-", window, cx));
    view.update(cx, |_, cx| cx.notify());
    assert!(settle(cx, |cx| cx.debug_bounds("mount-menu-host-/srv/menu-gone").is_some()), "the folder isn't listed");
    let at = cx.debug_bounds("mount-menu-host-/srv/menu-gone").expect("the folder").center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(roots(cx).len(), 2, "a right-click only opens the menu");
    cx.simulate_keystrokes("up enter"); // the last one: Remove from List
    cx.run_until_parked();
    assert_eq!(roots(cx), ["/srv/menu-kept"]);
    assert_eq!(Store::load().folders_for(&Mode::Ssh, "menu-host").len(), 1, "it's back after a restart");
}

#[test]
#[ignore]
fn a_host_under_an_old_name_can_be_told_its_new_one() {
    use raylith_connect::ssh_config::{SshGroup, SshHost};
    let host = |alias: &str, at: &str| SshHost { alias: alias.into(), hostname: Some(at.into()), user: None, port: None, exempt: false };
    let group = |hosts| vec![SshGroup { name: "Test".into(), file: "test".into(), hosts }];
    let mut store = Store { last_host: "was-a".into(), last_mode: Some(Mode::Ssh), ..Default::default() };
    for (host, root) in [("was-a", "/srv/one"), ("was-b", "/srv/two")] {
        store.remember(Recent { mode: Mode::Ssh, host: host.into(), root: root.into(), at: 1 });
    }
    store.save();
    let (view, cx) = open();
    cx.run_until_parked();
    let folders = |cx: &mut VisualTestContext, host: &str| view.read_with(cx, |v, _| v.store.folders_for(&Mode::Ssh, host).len());
    let read = |cx: &mut VisualTestContext, groups: Vec<SshGroup>| {
        view.update_in(cx, |v, window, cx| {
            v.see_hosts(&groups, window, cx);
            v.groups = groups;
            cx.notify();
        });
        cx.run_until_parked();
    };
    // the same address under another name: its folders, color and settings go along
    read(cx, group(vec![host("was-a", "10.9.9.1")]));
    cx.update(|_, cx| {
        crate::servers::set("was-a", "Pink", cx);
        crate::settings::update(cx, |s| s.connections.entry("was-a".into()).or_default().set(crate::settings::Pick::ClaudeModel, Some("opus".into())));
    });
    read(cx, group(vec![host("is-a", "10.9.9.1"), host("is-b", "10.9.9.2")]));
    assert_eq!((folders(cx, "is-a"), folders(cx, "was-a")), (1, 0));
    assert_eq!(view.read_with(cx, |v, cx| v.host_text(cx)), "is-a", "the form has the old name");
    cx.update(|_, cx| {
        assert_eq!(crate::servers::known("is-a", cx), crate::servers::known("was-a", cx));
        assert!(crate::settings::get(cx).connections.contains_key("is-a"));
    });
    // one typed by hand goes to the host made for it, for good
    view.update(cx, |v, _| {
        v.store.remember(Recent { mode: Mode::Ssh, host: "root@10.9.9.3".into(), root: "/srv/three".into(), at: 1 });
        v.store.save();
    });
    let at = |user: &str| SshHost { user: Some(user.into()), ..host("is-c", "10.9.9.3") };
    read(cx, group(vec![host("is-a", "10.9.9.1"), host("is-b", "10.9.9.2"), at("root")]));
    assert_eq!((folders(cx, "is-c"), folders(cx, "root@10.9.9.3")), (1, 0));
    assert_eq!(Store::load().folders_for(&Mode::Ssh, "is-c").len(), 1, "it's back after a restart");
    read(cx, group(vec![host("is-a", "10.9.9.1"), host("is-b", "10.9.9.2")]));
    // one nothing's known about is said by hand: right-click, This Host Is Now, the second host
    assert_eq!(folders(cx, "was-b"), 1);
    let at = cx.debug_bounds("host-was-b-false").expect("it's under Other hosts").center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("down right down enter");
    cx.run_until_parked();
    assert_eq!((folders(cx, "is-a") + folders(cx, "is-b"), folders(cx, "was-b")), (2, 0), "it's still under the old name");
    assert!(Store::load().folders_for(&Mode::Ssh, "was-b").is_empty(), "it's back after a restart");
}

#[test]
#[ignore]
fn only_the_caret_folds_a_section() {
    let (view, cx) = open();
    cx.run_until_parked();
    let folded = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.store.collapsed_groups.iter().any(|g| g == "Local"));
    let was = folded(cx);
    let row = cx.debug_bounds("group-Local").expect("the heading");
    cx.simulate_click(row.center(), Modifiers::none());
    cx.simulate_click(gpui::point(row.left() + gpui::px(40.), row.center().y), Modifiers::none()); // its name
    assert_eq!(folded(cx), was, "the heading folded it");
    for now in [!was, was] {
        let caret = cx.debug_bounds("caret-Local").expect("the caret").center();
        cx.simulate_click(caret, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(folded(cx), now, "the caret didn't");
    }
}

#[test]
fn folders_go_by_name_and_say_more_only_when_two_would_read_the_same() {
    let named = |roots: &[&str]| {
        let mounts: Vec<Recent> = roots.iter().map(|r| Recent { mode: Mode::Ssh, host: "web".into(), root: r.to_string(), at: 0 }).collect();
        super::mount_names(&mounts)
    };
    assert_eq!(named(&["/srv/shop", "/srv/blog/"]), ["shop", "blog"]);
    assert_eq!(named(&["/srv/a/html", "/srv/b/html", "/etc"]), ["a/html", "b/html", "etc"]);
    assert_eq!(named(&["/a/x/html", "/b/x/html"]), ["a/x/html", "b/x/html"]);
    assert_eq!(named(&["/", "~", "/html", "/a/html"]), ["/", "~", "html", "a/html"]);
}

#[test]
#[ignore]
fn a_long_list_of_folders_scrolls_and_keeps_its_rows_whole() {
    let (view, cx) = open();
    let list = |cx: &mut VisualTestContext, n: usize| {
        view.update_in(cx, |v, window, cx| {
            v.folder.update(cx, |f, cx| f.focus(window, cx));
            v.suggesting = true;
            v.suggestions = (0..n).map(|i| format!("folder{i}")).collect();
            cx.notify();
        });
        cx.run_until_parked();
        let (first, second) = (cx.debug_bounds("dir-0").expect("a folder"), cx.debug_bounds("dir-1").expect("another"));
        assert!(second.top() >= first.bottom(), "one over the other: {first:?} {second:?}");
        first.size.height
    };
    let few = list(cx, 3);
    assert_eq!(list(cx, 200), few, "squashed");
}

/// A folder with folders in it, typed into the form.
fn browsing(view: &Entity<ConnectView>, cx: &mut VisualTestContext, name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("raylith-ui-{name}-{}", std::process::id()));
    for d in ["alpha/one", "alpha/two", "beta", ".hidden"] {
        std::fs::create_dir_all(dir.join(d)).expect("dir");
    }
    let base = format!("{}/", dir.to_string_lossy());
    view.update_in(cx, |v, window, cx| {
        v.pick(Mode::Local, "", window, cx);
        v.folder.update(cx, |f, cx| {
            f.set_value(base.clone(), window, cx);
            f.focus(window, cx);
        });
        v.suggest(window, cx);
    });
    listed(view, cx);
    base
}

/// Waits for the list of what's typed now.
fn listed(view: &Entity<ConnectView>, cx: &mut VisualTestContext) {
    for _ in 0..200 {
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        cx.run_until_parked();
        if view.read_with(cx, |v, _| v.suggesting && !v.listing) && cx.debug_bounds("suggest").is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("no suggestions");
}

#[test]
#[ignore]
fn a_click_on_a_suggested_folder_takes_it() {
    let (view, cx) = open();
    let base = browsing(&view, cx, "dir-click");
    let row = cx.debug_bounds("dir-1").expect("beta").center();
    cx.simulate_click(row, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, cx| v.folder_text(cx)), format!("{base}beta/"));
    assert!(cx.debug_bounds("suggest").is_none(), "still open");
    // the keys are still the box's: Enter connects
    cx.simulate_keystrokes("enter");
    assert!(view.read_with(cx, |v, _| v.busy), "Enter after a pick didn't connect");
    view.update(cx, |v, cx| v.close(cx));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
#[ignore]
fn keys_pick_a_suggested_folder() {
    let (view, cx) = open();
    let base = browsing(&view, cx, "dir-keys");
    let text = |cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.folder_text(cx));
    // arrows and Enter: picks, and doesn't connect
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    assert_eq!(text(cx), format!("{base}beta/"));
    assert!(view.read_with(cx, |v, _| !v.busy && !v.suggesting), "Enter on a folder connected");
    // Tab completes what's typed and goes in; pressed before the list is there, it waits
    let base = browsing(&view, cx, "dir-keys");
    cx.simulate_input("al");
    cx.simulate_keystrokes("tab");
    assert_eq!(text(cx), format!("{base}al"));
    for _ in 0..100 {
        listed(&view, cx);
        if text(cx).ends_with("alpha/") {
            break;
        }
    }
    assert_eq!(text(cx), format!("{base}alpha/"));
    listed(&view, cx);
    assert_eq!(view.read_with(cx, |v, _| v.suggestions.clone()), ["one", "two"]);
    // the list goes round: up from the top is the last one
    cx.simulate_keystrokes("up tab");
    assert_eq!(text(cx), format!("{base}alpha/two/"));
    listed(&view, cx);
    // Escape leaves what's typed
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("suggest").is_none(), "Escape left it open");
    assert_eq!(text(cx), format!("{base}alpha/two/"));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
#[ignore]
fn an_exempt_host_gets_a_terminal_and_no_folder() {
    use raylith_connect::ssh_config::{SshGroup, SshHost};
    let mut store = Store::default();
    store.remember(Recent { mode: Mode::Ssh, host: "test-fw".into(), root: "/srv/old".into(), at: 1 });
    store.save();
    let (view, cx) = open();
    let got = std::rc::Rc::new(std::cell::RefCell::new(None));
    let to = got.clone();
    cx.run_until_parked();
    view.update_in(cx, |v, window, cx| {
        let host = |alias: &str, exempt| SshHost { alias: alias.into(), hostname: Some("10.9.9.9".into()), user: None, port: None, exempt };
        v.groups = vec![SshGroup { name: "Test".into(), file: "test".into(), hosts: vec![host("test-fw", true), host("test-box", false)] }];
        v.on_connected = Some(Box::new(move |conn, _, _| *to.borrow_mut() = Some(conn)));
        v.pick(Mode::Ssh, "test-box", window, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("folder-box").is_some() && cx.debug_bounds("ssh-only").is_none(), "an ordinary host has a folder");
    assert!(cx.debug_bounds("mount-test-fw-/srv/old").is_none(), "a folder it can't open is listed");
    let row = cx.debug_bounds("host-test-fw-false").expect("its row").center();
    cx.simulate_click(row, Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("folder-box").is_none() && cx.debug_bounds("ssh-only").is_some(), "it asks for a folder");
    let connect = cx.debug_bounds("connect").expect("Connect").center();
    cx.simulate_click(connect, Modifiers::none());
    assert!(settle(cx, |_| got.borrow().is_some()), "didn't connect: {}", view.read_with(cx, |v, _| v.error.to_string()));
    let conn = got.borrow_mut().take().expect("connected");
    assert!(conn.ssh_only && conn.server == "test-fw");
    // this computer's raylithd, in a folder of Raylith's own; and it's no folder of the host's
    assert!(conn.target.root.ends_with("/ssh"), "{}", conn.target.root);
    assert_eq!(Store::load().recent.len(), 1, "a folder was remembered for it");
}
