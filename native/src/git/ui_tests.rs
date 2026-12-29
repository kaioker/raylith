//! The Changes / History panel driven headlessly against a real raylithd in a
//! temporary repository: `cargo test -- --ignored` (see testkit).

use super::{GitEvent, GitPanel};
use crate::testkit::settle;
use gpui::VisualTestContext;
use gpui_kit::{AppContext as _, Entity};
use std::sync::{Arc, Mutex};

/// The panel in a window of its own, recording what it asks the workspace for.
fn open(name: &str) -> (crate::testkit::Daemon, Entity<GitPanel>, Arc<Mutex<Vec<String>>>, &'static mut VisualTestContext) {
    let mut cx = crate::testkit::ui_app();
    let d = crate::testkit::local_daemon(name);
    let rpc = d.rpc.clone();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let handle = cx.add_window(|window, cx| {
        let panel = cx.new(|cx| GitPanel::new(rpc, window, cx));
        cx.subscribe(&panel, move |_, _, ev: &GitEvent, _| {
            let what = match ev {
                GitEvent::Diff(p) => format!("diff {p}"),
                GitEvent::CommitDiff { path, hash, .. } => format!("commit {path} {}", &hash[..7]),
                GitEvent::Count(n) => format!("count {n}"),
                GitEvent::RunInTerminal(c) => format!("run {c}"),
                GitEvent::Published => "published".into(),
                GitEvent::ShowPublish => "show publish".into(),
            };
            if let Ok(mut l) = log.lock() {
                l.push(what);
            }
        })
        .detach();
        Holder(panel)
    });
    let panel = handle.read_with(&cx, |h, _| h.0.clone()).expect("panel");
    let vcx = VisualTestContext::from_window(handle.into(), &cx).into_mut();
    std::mem::forget(cx); // keeps the window alive for the rest of the test
    (d, panel, asked, vcx)
}

/// A root view that just shows the panel.
struct Holder(Entity<GitPanel>);

impl gpui_kit::Render for Holder {
    fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
        use gpui_kit::{ParentElement as _, Styled as _};
        gpui_kit::div().size_full().child(self.0.clone())
    }
}

#[test]
#[ignore]
fn changes_history_and_revert() {
    let (d, panel, asked, cx) = open("ui-git");
    let repo = d.repo().expect("local").to_path_buf();
    panel.update(cx, |p, cx| p.refresh_all(cx));
    assert!(settle(cx, |cx| panel.read_with(cx, |p, _| p.count() == 2 && p.rows.len() == 2)), "changes and history never loaded");
    // a commit: its detail, and a file of it opens that commit's diff
    let first = panel.read_with(cx, |p, _| p.rows[0].c.hash.clone());
    panel.update(cx, |p, cx| p.select(first.clone(), cx));
    assert!(settle(cx, |cx| panel.read_with(cx, |p, _| matches!(&p.detail, Some(Ok(d)) if d.message.trim() == "Second" && d.files.iter().any(|f| f.path == "a.txt")))), "no commit detail");
    // revert asks; Cancel keeps the change, Discard drops it
    let readme = panel.read_with(cx, |p, _| match &p.status {
        Some(Ok(st)) => st.changes.iter().find(|c| c.path == "README.md").cloned(),
        _ => None,
    });
    let readme = readme.expect("README.md changed");
    let r = readme.clone();
    panel.update_in(cx, |p, window, cx| p.revert(r, window, cx));
    let (msg, _) = cx.cx.pending_prompt().expect("revert asks");
    assert!(msg.contains("Discard all changes to README.md"), "{msg}");
    cx.cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(repo.join("README.md")).ok().as_deref(), Some("# hi\nmore\n"));
    panel.update_in(cx, |p, window, cx| p.revert(readme, window, cx));
    cx.cx.simulate_prompt_answer("Discard");
    assert!(settle(cx, |_| std::fs::read_to_string(repo.join("README.md")).ok().as_deref() == Some("# hi\n")), "not reverted");
    assert!(settle(cx, |cx| panel.read_with(cx, |p, _| p.count() == 1)), "list didn't follow");
    assert!(asked.lock().map(|l| l.iter().any(|a| a == "count 1")).unwrap_or(false), "workspace not told the new count");
}

#[test]
#[ignore]
fn commit_takes_the_ticked_files() {
    let (d, panel, _asked, cx) = open("ui-commit");
    let repo = d.repo().expect("local").to_path_buf();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").args(args).current_dir(&repo).output().expect("git");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    // whoever runs the tests: never this computer's own git name, nor a GitHub lookup
    git(&["config", "user.name", "t"]);
    git(&["config", "user.email", "t@example.com"]);
    panel.update(cx, |p, cx| p.refresh_changes(cx));
    assert!(settle(cx, |cx| panel.read_with(cx, |p, _| p.count() == 2)), "changes never loaded");
    // the button, then the box: every file ticked, nothing to commit without a message
    assert!(cx.debug_bounds("commit-button").is_some(), "no Commit button above the changes");
    panel.update_in(cx, |p, window, cx| p.start_commit(window, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("commit-form").is_some(), "the commit box didn't open");
    assert_eq!(panel.read_with(cx, |p, _| p.ticked().len()), 2);
    panel.update_in(cx, |p, window, cx| {
        p.commit(false, window, cx); // no message: nothing happens
        let f = p.commit.as_ref().expect("still open");
        f.message.update(cx, |m, cx| m.set_value("Just the readme\n\nnew.txt can wait", window, cx));
        p.tick("new.txt".into(), false, cx);
    });
    assert_eq!(panel.read_with(cx, |p, _| p.ticked()), vec!["README.md".to_string()]);
    panel.update_in(cx, |p, window, cx| p.commit(false, window, cx));
    assert!(settle(cx, |cx| panel.read_with(cx, |p, _| p.commit.is_none() && p.count() == 1)), "the commit never finished: {:?}", panel.read_with(cx, |p, _| p.commit.as_ref().map(|f| f.error.clone())));
    let note = panel.read_with(cx, |p, _| p.commit_note.clone()).unwrap_or_default();
    assert!(note.starts_with("Committed ") && !note.contains("push"), "{note}");
    assert_eq!(git(&["log", "-1", "--format=%B"]), "Just the readme\n\nnew.txt can wait");
    assert_eq!(git(&["show", "--name-only", "--format=", "HEAD"]), "README.md");
    assert_eq!(git(&["status", "--porcelain"]), "?? new.txt", "the unticked file stays a change");
}

#[test]
#[ignore]
fn no_remote_offers_three_ways_and_adds_one() {
    let (d, panel, _asked, cx) = open("ui-remote");
    let repo = d.repo().expect("local").to_path_buf();
    let shared = repo.with_extension("shared.git");
    let _ = std::fs::remove_dir_all(&shared);
    panel.update(cx, |p, cx| {
        p.refresh_changes(cx);
        p.refresh_github(cx);
    });
    assert!(settle(cx, |cx| panel.read_with(cx, |p, _| p.gh.is_some() && p.count() == 2)), "never loaded");
    cx.run_until_parked();
    assert!(cx.debug_bounds("git-offer").is_some(), "no card offering GitHub, GitLab or a remote");
    panel.update_in(cx, |p, window, cx| {
        p.start_publish(super::Target::Remote, window, cx);
        p.remote_url.update(cx, |i, cx| i.set_value(shared.to_string_lossy().to_string(), window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("remote-form").is_some(), "the remote box didn't open");
    panel.update(cx, |p, cx| {
        p.refresh_github(cx); // asked before it's added: whenever this answers, it's out of date
        p.add_remote(cx);
    });
    assert!(
        settle(cx, |cx| panel.read_with(cx, |p, _| p.gh.as_ref().is_some_and(|s| s.forge == "other") && !p.gh_open)),
        "the remote wasn't added: {:?}",
        panel.read_with(cx, |p, _| p.gh_error.clone())
    );
    assert!(shared.join("HEAD").exists(), "no repository made at {}", shared.display());
    // Commit & Push is offered now, and the card says where pushes go
    assert!(settle(cx, |cx| panel.read_with(cx, |p, _| matches!(&p.status, Some(Ok(s)) if s.remote))), "status has no remote");
    cx.run_until_parked();
    assert!(cx.debug_bounds("git-offer").is_none());
    let _ = std::fs::remove_dir_all(&shared);
}
