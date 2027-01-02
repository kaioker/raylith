//! Pictures of a workspace on a test repository (testkit::shots), on a server
//! named CEDAR: `cargo test shots -- --ignored`.

use super::Workspace;
use crate::testkit::{self, shots};
use gpui_kit::{AppContext as _, Entity};

fn open(cx: &mut gpui::HeadlessAppContext, d: &testkit::Daemon) -> (gpui::WindowHandle<Workspace>, Entity<Workspace>) {
    open_at(cx, d, 1300., 820.)
}

fn open_at(cx: &mut gpui::HeadlessAppContext, d: &testkit::Daemon, width: f32, height: f32) -> (gpui::WindowHandle<Workspace>, Entity<Workspace>) {
    let conn = crate::connect::Connected { server: "CEDAR".into(), ..d.connected() };
    let mut ws = None;
    let w = cx
        .open_window(gpui::size(gpui::px(width), gpui::px(height)), |window, cx| {
            let e = cx.new(|cx| Workspace::new(conn, window, cx, Box::new(|_, _, _| {})));
            ws = Some(e.clone());
            e
        })
        .expect("window");
    shots::run(cx, 1500);
    (w, ws.expect("workspace"))
}

#[test]
#[ignore]
fn shots_workspace() {
    let d = testkit::local_daemon("shots");
    let repo = d.repo().expect("local").to_path_buf();
    for f in ["src/app/main.rs", "src/app/view/list.rs", "src/lib.rs", "docs/guide.md"] {
        let p = repo.join(f);
        std::fs::create_dir_all(p.parent().expect("dir")).expect("dir");
        std::fs::write(p, "fn main() {}\n").expect("write");
    }
    // a picture and a binary file, committed and then changed
    let picture = |color: [u8; 3], stripe: bool| {
        let img = image::RgbImage::from_fn(160, 120, |x, y| image::Rgb(if stripe && (x / 20 + y / 20) % 2 == 0 { [255, 255, 255] } else { color }));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).expect("png");
        out.into_inner()
    };
    let git = |args: &[&str]| assert!(std::process::Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]).args(args).current_dir(&repo).status().expect("git").success());
    std::fs::write(repo.join("logo.png"), picture([0, 135, 130], false)).expect("write");
    std::fs::write(repo.join("data.bin"), [0u8, 1, 2, 3, 255]).expect("write");
    git(&["add", "logo.png", "data.bin"]);
    git(&["commit", "-qm", "Pictures"]);
    std::fs::write(repo.join("logo.png"), picture([124, 58, 237], true)).expect("write");
    std::fs::write(repo.join("data.bin"), vec![7u8; 5000]).expect("write");
    for (name, to) in [("config.php", "a.txt"), ("current", "src"), ("old.log", "nowhere")] {
        std::os::unix::fs::symlink(to, repo.join(name)).expect("link");
    }
    let mut cx = shots::app();
    let (w, ws) = open(&mut cx, &d);
    let tree = cx.update(|cx| ws.read(cx).tree.clone());
    for dir in ["src", "src/app", "src/app/view", "docs"] {
        cx.update(|cx| tree.update(cx, |t, cx| t.expand(dir, cx)));
        shots::run(&mut cx, 400);
    }
    cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.demo(cx))));
    shots::save(&mut cx, w.into(), "workspace");
    // a picture it drew
    let drew = std::env::temp_dir().join("raylith-shots-drew.png");
    std::fs::write(&drew, picture([0, 135, 130], true)).expect("write");
    image::open(&drew).expect("png").resize_exact(1600, 800, image::imageops::FilterType::Nearest).save(&drew).expect("png");
    cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.pretend_picture(drew.to_str().expect("a path"), cx))));
    shots::run(&mut cx, 1500);
    shots::save(&mut cx, w.into(), "picture");
    // the menus in the top bar, as on Linux and Windows
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.menus = Some(crate::menus::Strip::always(cx));
            cx.set_global(crate::window_buttons::Always);
            cx.notify();
        })
    });
    shots::run(&mut cx, 200);
    cx.update(|cx| {
        w.update(cx, |ws, window, cx| ws.menus.clone().map(|m| m.update(cx, |m, cx| m.open(5, window, cx)))).expect("window");
    });
    shots::save(&mut cx, w.into(), "menus");
    cx.update(|cx| ws.update(cx, |w, _| w.menus = None));
    cx.update(|cx| cx.remove_global::<crate::window_buttons::Always>());
    // files picked with Attach, beside one selected in the explorer
    let files = vec![repo.join("a.txt"), repo.join("logo.png")];
    cx.update(|cx| {
        w.update(cx, |ws, window, cx| {
            let pane = ws.agent.pane.clone();
            pane.update(cx, |p, cx| p.attach(files, window, cx));
            pane.update(cx, |p, cx| p.set_tree_selection(vec!["README.md".into()], cx));
        })
        .expect("window");
    });
    shots::run(&mut cx, 800);
    shots::save(&mut cx, w.into(), "attached");
    // something went wrong, over a thought that's open
    cx.update(|cx| {
        w.update(cx, |ws, _, cx| {
            ws.agent.pane.clone().update(cx, |p, cx| {
                p.pretend_thinking("The profile settings decide this. I should look at Cargo.toml first.", cx);
                p.pretend_error("Could not open the conversation: disconnected (IO error: Connection reset by peer)", cx);
            });
        })
        .expect("window");
    });
    shots::run(&mut cx, 800);
    shots::save(&mut cx, w.into(), "error");
    // at work, then waiting for you
    let turn = |cx: &mut gpui::HeadlessAppContext, state| cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.pretend_turn(state, cx))));
    turn(&mut cx, crate::agent::State::Busy);
    cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.pretend_command("cargo test --workspace -- --include-ignored", cx))));
    shots::save(&mut cx, w.into(), "working");
    // sent and not picked up, on its way, and not arrived
    cx.update(|cx| {
        w.update(cx, |ws, window, cx| {
            ws.agent.pane.clone().update(cx, |p, cx| {
                crate::settings::update(cx, |s| s.waiting_shown = true);
                p.pretend_queue(&["Run the whole test suite.", "Then tell me which one is the slowest."], 1, std::time::Duration::from_secs(754), cx);
                p.pretend_sending("Leave the snapshots alone.", cx);
                p.pretend_unsent("And commit it.", "no space left on device", cx);
                p.pretend_typed("Leave the docs for later", window, cx);
            });
        })
        .expect("window");
    });
    shots::run(&mut cx, 800);
    shots::save(&mut cx, w.into(), "unsent");
    cx.update(|cx| w.update(cx, |ws, window, cx| ws.agent.pane.clone().update(cx, |p, cx| p.pretend_typed("", window, cx))).expect("window"));
    turn(&mut cx, crate::agent::State::Waiting);
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.agent.pane.update(cx, |p, cx| {
                p.pretend_ran("cd /srv/app && \\\n  make $TARGET", "make: *** No rule to make target 'all'.  Stop.", true, cx);
                p.pretend_ask("git push origin main # the fix", cx);
            })
        })
    });
    shots::run(&mut cx, 800);
    shots::save(&mut cx, w.into(), "waiting");
    // an edit, showing what it changed
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.agent.pane.update(cx, |p, cx| p.pretend_edit("[profile.dev]\nopt-level = 3\ndebug = true\n", "[profile.dev]\n# quicker builds\nopt-level = 1\ndebug = true\n", cx));
        })
    });
    shots::run(&mut cx, 800);
    shots::save(&mut cx, w.into(), "edit");
    // code in an answer
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            let said = "The release build is what's slow. Try this:\n\n```bash\ncd /srv/app && git pull --rebase\ncargo build --release 2>&1 | grep \"warning\" # what's left\n```\n\nThen set `opt-level` in the profile:\n\n```rust\n// quicker builds\nfn level(fast: bool) -> &'static str {\n    if fast { \"1\" } else { \"3\" }\n}\n```\n\n```\nmake all\n```";
            w.agent.pane.update(cx, |p, cx| p.pretend_said(said, cx));
        })
    });
    shots::run(&mut cx, 1500);
    shots::save(&mut cx, w.into(), "code");
    // signing in to Claude: the page is open, and the card waits for its code
    let page = |url: &'static str| {
        crate::testkit::stand_in(move |method, _| {
            if method == "login.wait" {
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
            Ok(serde_json::json!({ "url": url, "code": if url.contains("github") { "AB12-CD34" } else { "" }, "paste": !url.contains("github") }))
        })
    };
    let rpc = page("https://claude.ai/oauth/authorize");
    cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.pretend_signin(Some(rpc), cx))));
    shots::run(&mut cx, 800);
    shots::save(&mut cx, w.into(), "signin");
    cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.pretend_signin(None, cx))));
    // three terminals side by side, one with a command running
    let split = |cx: &mut gpui::HeadlessAppContext, cmd: &str| {
        cx.update(|cx| w.update(cx, |ws, window, cx| ws.split_terminal(window, cx)).expect("window"));
        shots::run(cx, 400);
        cx.update(|cx| ws.update(cx, |w, cx| w.run_in_terminal(cmd, cx)));
        shots::run(cx, 800);
    };
    split(&mut cx, "ls");
    split(&mut cx, "printf '\\033]2;npm run dev\\007'; sleep 60");
    shots::save(&mut cx, w.into(), "terminals");
    // scrolled up: the conversation fades into the message box
    cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.scroll_log(-190., cx))));
    shots::save(&mut cx, w.into(), "scrolled");
    // all the thinking folded, and the commands
    cx.update(|cx| crate::settings::update(cx, |s| s.thoughts_folded = true));
    shots::run(&mut cx, 800);
    cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.pretend_thinking("Not in sight.", cx))));
    shots::run(&mut cx, 800);
    shots::save(&mut cx, w.into(), "folded");
    turn(&mut cx, crate::agent::State::Idle);
    cx.update(|cx| ws.update(cx, |w, cx| w.show_side(true, cx)));
    shots::run(&mut cx, 1500);
    shots::save(&mut cx, w.into(), "changes");
    for (file, shot) in [("logo.png", "changes-picture"), ("data.bin", "changes-binary")] {
        cx.update(|cx| ws.update(cx, |w, cx| w.git.update(cx, |_, cx| cx.emit(crate::git::GitEvent::Diff(file.into())))));
        shots::run(&mut cx, 1500);
        shots::save(&mut cx, w.into(), shot);
    }
    // Commit, open, with a message and one file left out
    cx.update(|cx| {
        w.update(cx, |ws, window, cx| {
            ws.git.update(cx, |g, cx| {
                g.start_commit(window, cx);
                g.set_commit_message("Tidy the readme", window, cx);
                g.tick("new.txt".into(), false, cx);
            });
        })
        .ok();
    });
    shots::run(&mut cx, 500);
    shots::save(&mut cx, w.into(), "changes-commit");
    cx.update(|cx| ws.update(cx, |w, cx| w.git.update(cx, |g, cx| g.cancel_commit(cx))));
    cx.update(|cx| ws.update(cx, |w, cx| w.show_side(false, cx)));
}

/// Every page of the settings, at the usual size and in the smallest window, and how the
/// window in small follows what's picked.
#[test]
#[ignore]
fn shots_settings() {
    use super::prefs::Page;
    use crate::settings::{self, Pick};
    let d = testkit::local_daemon("shots-settings");
    let mut cx = shots::app();
    for (size, (width, height)) in [("", (1300., 820.)), ("-small", (900., 560.))] {
        let (w, ws) = open_at(&mut cx, &d, width, height);
        cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| {
            p.pretend_agents(true, true, cx);
            p.pretend_codex_offer(&[("read-only", "Read only"), ("agent", "Agent")], &[("gpt-a", "GPT A"), ("gpt-b", "GPT B")], cx);
        })));
        let mut picture = |name: &str, page: Page, own: bool, picks: &[(Pick, &str)]| {
            cx.update(|cx| {
                settings::update(cx, |s| {
                    *s = Default::default();
                    for (p, v) in picks {
                        s.set(own.then_some("CEDAR"), *p, Some(v.to_string()));
                    }
                });
                ws.update(cx, |w, cx| {
                    w.show_page(page, cx);
                    w.show_own(own, cx);
                });
            });
            shots::run(&mut cx, 300);
            shots::save(&mut cx, w.into(), &format!("settings-{name}{size}"));
        };
        picture("agents", Page::Agents, false, &[]);
        picture("leaving", Page::Leaving, false, &[]);
        picture("look", Page::Look, false, &[]);
        picture("git", Page::Git, false, &[]);
        if size.is_empty() {
            picture("ask", Page::Agents, true, &[(Pick::ClaudeMode, "default"), (Pick::ClaudeModel, "opus")]);
            picture("plan", Page::Agents, false, &[(Pick::ClaudeMode, "plan")]);
            picture("codex", Page::Agents, false, &[(Pick::Agent, "codex"), (Pick::CodexMode, "agent")]);
            picture("stop", Page::Leaving, true, &[(Pick::OnClose, "stop"), (Pick::IdleExit, "0s")]);
        }
    }
}

/// The screens with buttons the walk above doesn't come by.
#[test]
#[ignore]
fn shots_buttons() {
    let d = testkit::local_daemon("shots-buttons");
    let mut cx = shots::app();
    let (w, ws) = open(&mut cx, &d);
    // what Claude suggests you say next
    cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.pretend_suggestion("run the tests", cx))));
    shots::save(&mut cx, w.into(), "suggestion");
    // going back to an earlier message, and a host without Claude
    cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.pretend_rewind(cx))));
    shots::save(&mut cx, w.into(), "rewind");
    cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.pretend_agents(false, false, cx))));
    shots::save(&mut cx, w.into(), "setup");
    cx.update(|cx| ws.update(cx, |w, cx| w.agent.pane.update(cx, |p, cx| p.pretend_agents(true, false, cx))));
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.agent.pane.update(cx, |p, cx| p.pretend_usage(cx));
            w.usage_open.clicked(&gpui::ClickEvent::default());
            cx.notify();
        })
    });
    shots::save(&mut cx, w.into(), "usage");
    cx.update(|cx| ws.update(cx, |w, _| w.usage_open.close()));
    // Inspect, in a window of its own: this one has no room for dialogs
    let rpc = d.rpc.clone();
    let i = cx.open_window(gpui::size(gpui::px(480.), gpui::px(640.)), |_, cx| gpui_kit::AppContext::new(cx, |cx| crate::inspect::InspectView::new(rpc, "README.md".into(), cx))).expect("window");
    shots::run(&mut cx, 1000);
    shots::save(&mut cx, i.into(), "inspect");
    cx.update(|cx| {
        w.update(cx, |ws, window, cx| {
            let r = crate::agent::ReviewRequest { sid: "s".into(), id: "r".into(), path: "README.md".into(), original: "# One\n".into(), proposed: "# Two\n".into() };
            let pane = ws.agent.pane.clone();
            ws.open_review(&pane, &r, window, cx);
        })
        .expect("window")
    });
    shots::run(&mut cx, 1000);
    shots::save(&mut cx, w.into(), "review");
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.lost = true;
            cx.notify();
        })
    });
    shots::save(&mut cx, w.into(), "lost");
    let _ = w.update(&mut cx, |w, window, cx| w.pretend_again("ssh to CEDAR failed: connect to host 192.0.2.7 port 22: Operation timed out", window, cx));
    shots::save(&mut cx, w.into(), "lost-again");
}

/// Changes where the folder that's open only holds repositories: several, then one.
#[test]
#[ignore]
fn shots_repositories_inside() {
    let mut cx = shots::app();
    for (name, dirs) in [("repos-several", &["blog", "clients/ann/site", "shop"][..]), ("repos-one", &["shop.example.com"][..])] {
        let d = testkit::local_daemon_over(name, dirs);
        let (w, ws) = open(&mut cx, &d);
        cx.update(|cx| ws.update(cx, |w, cx| w.show_side(true, cx)));
        shots::run(&mut cx, 1500);
        shots::save(&mut cx, w.into(), name);
    }
}
