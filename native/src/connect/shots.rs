//! Pictures of the connect screen (testkit::shots): `cargo test shots -- --ignored`.

use super::ConnectView;
use crate::store::{Mode, Recent, Store};
use crate::testkit::shots;
use gpui_kit::BorrowAppContext as _;

#[test]
#[ignore]
fn shots_connect() {
    let mut store = Store::default();
    for (host, root) in [("CEDAR", "/srv"), ("CEDAR", "/srv/site"), ("", "/Users/me/code/raylith")] {
        let mode = if host.is_empty() { Mode::Local } else { Mode::Ssh };
        store.remember(Recent { mode, host: host.into(), root: root.into(), at: 1 });
    }
    // a host with a long list, as one that serves many sites has
    for i in 0..30 {
        store.remember(Recent { mode: Mode::Ssh, host: "webhost".into(), root: format!("/srv/www/{}{i}.example.com", ["shop", "blog", "intranet-of-the-company"][i % 3]), at: 1 });
    }
    (store.last_host, store.last_folder) = ("webhost".into(), "/srv/www/blog13.example.com".into());
    store.save();
    let mut cx = shots::app();
    let w = cx.open_window(gpui::size(gpui::px(1100.), gpui::px(700.)), |window, cx| gpui_kit::AppContext::new(cx, |cx| ConnectView::new(window, cx, Box::new(|_, _, _| {}), None))).expect("window");
    shots::save(&mut cx, w.into(), "connect");
    for (name, width, height) in [("connect-large", 1440., 900.), ("connect-small", 900., 560.)] {
        let w = cx.open_window(gpui::size(gpui::px(width), gpui::px(height)), |window, cx| gpui_kit::AppContext::new(cx, |cx| ConnectView::new(window, cx, Box::new(|_, _, _| {}), None))).expect("window");
        shots::save(&mut cx, w.into(), name);
        // a folder that isn't in the list: its host
        cx.update(|cx| w.update(cx, |v, window, cx| v.pick(Mode::Ssh, "CEDAR", window, cx)).ok());
        shots::save(&mut cx, w.into(), &format!("{name}-host"));
    }
    cx.update(|cx| {
        cx.update_global::<crate::Prompts, _>(|p, _| {
            p.open.push(raylith_connect::askpass::Prompt { id: 1, prompt: "Confirm user presence for key ED25519-SK SHA256:abc".into(), kind: "none".into(), host: "CEDAR".into() })
        })
    });
    // as while connecting: the spinning Connect with Close beside it
    cx.update(|cx| {
        w.update(cx, |v, _, cx| {
            v.busy = true;
            v.status = "Checking CEDAR…".into();
            cx.notify();
        })
        .ok();
    });
    shots::save(&mut cx, w.into(), "connect-touch");
    // the folders of a home with many
    cx.update(|cx| {
        w.update(cx, |v, window, cx| {
            v.busy = false;
            v.folder.update(cx, |f, cx| f.focus(window, cx));
            v.suggesting = true;
            v.suggestions = (0..60).map(|i| format!("Project {i}")).collect();
            v.suggest_at = Some(3);
            cx.notify();
        })
        .ok();
    });
    shots::save(&mut cx, w.into(), "connect-folders");
    // a host that only gets a terminal, picked, and then the window it opens
    cx.update(|cx| {
        w.update(cx, |v, window, cx| {
            use raylith_connect::ssh_config::{SshGroup, SshHost};
            let host = |alias: &str, exempt| SshHost { alias: alias.into(), hostname: None, user: None, port: None, exempt };
            v.groups = vec![SshGroup { name: "Network".into(), file: "network".into(), hosts: vec![host("firewall", true), host("switch", true), host("CEDAR", false)] }];
            v.status = "".into();
            v.pick(Mode::Ssh, "firewall", window, cx);
        })
        .ok();
    });
    shots::save(&mut cx, w.into(), "connect-ssh-only");
    let rpc = crate::testkit::stand_in(|_, _| Ok(serde_json::json!({ "id": 1 })));
    let target = raylith_connect::Target { url: String::new(), token: String::new(), root: String::new() };
    let link = std::rc::Rc::new(super::Link(std::sync::Arc::new(raylith_connect::Session::default())));
    let conn = super::Connected { rpc, target, link, server: "firewall".into(), open_file: None, tab: None, back: None, ssh_only: true };
    let w = cx.open_window(gpui::size(gpui::px(1100.), gpui::px(700.)), |window, cx| gpui_kit::AppContext::new(cx, |cx| crate::ssh::SshView::new(conn, window, cx, Box::new(|_, _| {})))).expect("window");
    shots::save(&mut cx, w.into(), "ssh-only");
    let _ = std::fs::remove_dir_all(crate::store::path().parent().expect("dir")); // the test's own store
}
