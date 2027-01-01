//! The pictures on the website (docs/), of made-up projects on made-up servers.
//! scripts/site/pictures.sh takes them and puts them in docs/assets.

use super::Workspace;
use super::prefs::Page;
use crate::agent::State;
use crate::store::{Mode, Recent, Store};
use crate::testkit::{self, shots};
use crate::theme;
use gpui::HeadlessAppContext;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity};
use raylith_connect::ssh_config::{SshGroup, SshHost};
use std::path::Path;

const CART: &str = "<?php

class Cart
{
    private array $items = [];
    private int $discount = 0;

    public function add(Item $item): void
    {
        $this->items[] = $item;
    }

    public function total(): int
    {
        $sum = array_sum(array_map(fn($i) => $i->price, $this->items));
        return $sum - $this->discount;
    }
}
";
const OLD: &str = "        return $sum - $this->discount;\n";
const NEW: &str = "        // a discount never takes a cart below zero\n        return max(0, $sum - $this->discount);\n";

/// A small shop: a few commits, and the fix to its cart not committed yet.
fn shop(repo: &Path) {
    for e in std::fs::read_dir(repo).expect("the test repository") {
        let p = e.expect("an entry").path();
        if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) }.expect("removed");
    }
    let write = |file: &str, text: &str| {
        let p = repo.join(file);
        std::fs::create_dir_all(p.parent().expect("a folder")).expect("made");
        std::fs::write(p, text).expect("written");
    };
    let git = |args: &[&str]| {
        let who = ["-c", "user.name=Ann", "-c", "user.email=ann@example.com", "-c", "commit.gpgsign=false"];
        assert!(std::process::Command::new("git").args(who).args(args).current_dir(repo).status().expect("git").success(), "git {args:?}");
    };
    let commit = |message: &str| {
        git(&["add", "-A"]);
        git(&["commit", "-qm", message]);
    };
    git(&["init", "-q", "-b", "main"]);
    for f in ["public/index.php", "public/style.css", "src/Checkout.php", "src/Item.php", "composer.json", "README.md"] {
        write(f, "\n");
    }
    commit("Open the shop");
    write("src/Cart.php", CART);
    write("tests/CartTest.php", "<?php\n");
    commit("Add a cart");
    git(&["tag", "v1.0"]);
    write("public/style.css", "body { margin: 0 }\n");
    commit("Tidy the styles");
    git(&["remote", "add", "origin", "ann@git.example.com:shop.git"]);
    write("src/Cart.php", &CART.replace(OLD, NEW));
    write("tests/CartTest.php", "<?php\n\n// a discount bigger than the cart\n");
}

/// A window on `server`, whose project it calls `root`.
fn open(cx: &mut HeadlessAppContext, d: &testkit::Daemon, server: &str, root: &str, color: &str, size: (f32, f32)) -> (gpui::WindowHandle<Workspace>, Entity<Workspace>) {
    cx.update(|cx| crate::servers::set(server, color, cx));
    let mut conn = crate::connect::Connected { server: server.into(), ..d.connected() };
    conn.target.root = root.into();
    let mut ws = None;
    let w = cx
        .open_window(gpui::size(gpui::px(size.0), gpui::px(size.1)), |window, cx| {
            let e = cx.new(|cx| Workspace::new(conn, window, cx, Box::new(|_, _, _| {})));
            ws = Some(e.clone());
            e
        })
        .expect("window");
    shots::run(cx, 1500);
    let ws = ws.expect("workspace");
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.info.os = "linux".into();
            w.agent.pane.update(cx, |p, cx| p.site_start(cx));
        })
    });
    shots::run(cx, 800);
    (w, ws)
}

/// Saves the window as it looks on a Mac: rounded, with its three buttons.
fn save(cx: &mut HeadlessAppContext, window: AnyWindowHandle, name: &str) {
    let path = shots::save(cx, window, name);
    let mut img = image::open(&path).expect("the picture").into_rgba8();
    let (w, h) = (img.width() as f32, img.height() as f32);
    // how much of a pixel is inside a circle
    let inside = |x: f32, y: f32, cx: f32, cy: f32, r: f32| (r + 0.5 - (x + 0.5 - cx).hypot(y + 0.5 - cy)).clamp(0., 1.);
    for (n, color) in [[255u8, 95, 87], [254, 188, 46], [40, 200, 64]].into_iter().enumerate() {
        let (left, top, r) = (2. * (theme::WINDOW_BUTTONS_LEFT + 7. + 20. * n as f32), 2. * (theme::WINDOW_BUTTONS_TOP + 7.), 12.);
        for y in (top - r) as u32 - 1..(top + r) as u32 + 2 {
            for x in (left - r) as u32 - 1..(left + r) as u32 + 2 {
                let a = inside(x as f32, y as f32, left, top, r);
                for (c, to) in color.into_iter().enumerate() {
                    let was = f32::from(img.get_pixel(x, y)[c]);
                    img.get_pixel_mut(x, y)[c] = (was + (f32::from(to) - was) * a) as u8;
                }
            }
        }
    }
    let r = 20.;
    for (x, y, p) in img.enumerate_pixels_mut() {
        let (x, y) = (x as f32, y as f32);
        let (cx, cy) = (x.clamp(r, w - r), y.clamp(r, h - r));
        p[3] = (255. * inside(x, y, cx, cy, r)) as u8;
    }
    img.save(&path).expect("saved");
}

fn cart_fix(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) {
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.agent.pane.update(cx, |p, cx| {
                p.site_call("Negative totals at checkout", 18, "auto", State::Idle, cx);
                p.site_asked("Some orders come out at less than zero. Find out why and fix it.", cx);
                p.site_thought("A total below zero means something takes off more than the cart holds. The discount is the likely one.", 2.4, cx);
                p.site_edit("src/Cart.php", OLD, NEW, cx);
                p.pretend_ran("vendor/bin/phpunit --testdox tests/CartTest.php", "OK (7 tests, 12 assertions)", false, cx);
                p.site_answer("Fixed. A discount bigger than the cart made the **total negative**; `Cart::total()` now stops at zero. I added a test for it, and all 7 pass.", cx);
            })
        })
    });
    shots::run(cx, 800);
}

#[test]
#[ignore]
fn site_workspace() {
    let d = testkit::local_daemon("site");
    shop(d.repo().expect("local"));
    let mut cx = shots::app();
    let (w, ws) = open(&mut cx, &d, "CEDAR", "/srv/shop", "Purple", (1200., 790.));
    let tree = cx.update(|cx| ws.read(cx).tree.clone());
    for dir in ["public", "src", "tests"] {
        cx.update(|cx| tree.update(cx, |t, cx| t.expand(dir, cx)));
        shots::run(&mut cx, 400);
    }
    cart_fix(&mut cx, &ws);
    save(&mut cx, w.into(), "site-hero");
    cx.update(|cx| ws.update(cx, |w, cx| w.show_side(true, cx)));
    cx.update(|cx| w.update(cx, |ws, window, cx| ws.open_diff("src/Cart.php".into(), window, cx)).expect("window"));
    shots::run(&mut cx, 2000);
    save(&mut cx, w.into(), "site-changes");
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.show_side(false, cx);
            w.show_page(Page::Agents, cx);
        })
    });
    shots::run(&mut cx, 600);
    save(&mut cx, w.into(), "site-settings");
}

/// Two more servers, each in its color and at something else, the second with Codex.
#[test]
#[ignore]
fn site_servers() {
    let d = testkit::local_daemon("site-servers");
    shop(d.repo().expect("local"));
    let mut cx = shots::app();
    let size = (1200., 790.);
    let (w, ws) = open(&mut cx, &d, "MAPLE", "/srv/api", "Orange", size);
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.agent.pane.update(cx, |p, cx| {
                p.site_call("Ship the new rates", 31, "default", State::Waiting, cx);
                p.site_asked("The rates are ready. Put them live.", cx);
                p.pretend_ran("make test", "ok  rates  0.412s", false, cx);
                p.site_ask("Put the new rates live", "make deploy ENV=production", cx);
            })
        })
    });
    shots::run(&mut cx, 800);
    save(&mut cx, w.into(), "site-asking");
    let (w, ws) = open(&mut cx, &d, "BIRCH", "/srv/search", "Blue", size);
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.agent.pane.update(cx, |p, cx| {
                p.site_call("Rebuild the index", 9, "auto", State::Busy, cx);
                p.site_codex(cx);
                p.site_ran(std::time::Duration::from_secs(754));
                p.site_asked("Rebuild the search index and tell me when it's done.", cx);
                p.site_thought("Three million rows, in batches. This will take a while.", 1.1, cx);
                p.pretend_command("bin/reindex --batch 5000", cx);
            })
        })
    });
    shots::run(&mut cx, 800);
    save(&mut cx, w.into(), "site-working");
}

#[test]
#[ignore]
fn site_hosts() {
    let mut store = Store::default();
    let folders = [("CEDAR", "/srv/shop"), ("CEDAR", "/srv/blog"), ("MAPLE", "/srv/api"), ("BIRCH", "/srv/search"), ("BIRCH", "/srv/status"), ("BIRCH", "/srv/docs"), ("", "/Users/ann/code/notes")];
    for (host, root) in folders {
        let mode = if host.is_empty() { Mode::Local } else { Mode::Ssh };
        store.remember(Recent { mode, host: host.into(), root: root.into(), at: 1 });
    }
    (store.last_host, store.last_folder) = ("CEDAR".into(), "/srv/shop".into());
    store.save();
    let mut cx = shots::app();
    for (server, color) in [("CEDAR", "Purple"), ("MAPLE", "Orange"), ("BIRCH", "Blue"), ("WILLOW", "Green")] {
        cx.update(|cx| crate::servers::set(server, color, cx));
    }
    let w = cx
        .open_window(gpui::size(gpui::px(1000.), gpui::px(600.)), |window, cx| cx.new(|cx| crate::connect::ConnectView::new(window, cx, Box::new(|_, _, _| {}), None)))
        .expect("window");
    shots::run(&mut cx, 800); // it has read the ssh config of this home, which has none
    let host = |alias: &str, exempt| SshHost { alias: alias.into(), hostname: None, user: None, port: None, exempt };
    cx.update(|cx| {
        w.update(cx, |v, _, cx| {
            let group = |name: &str, hosts| SshGroup { name: name.into(), file: name.to_lowercase(), hosts };
            v.site_groups(vec![group("Live", vec![host("CEDAR", false), host("MAPLE", false)]), group("Testing", vec![host("BIRCH", false), host("WILLOW", false)]), group("Network", vec![host("firewall", true)])], cx);
        })
        .expect("window")
    });
    save(&mut cx, w.into(), "site-hosts");
}

/// What the guide (docs/guide) shows of a window at work on the shop.
#[test]
#[ignore]
fn site_guide() {
    let d = testkit::local_daemon("site-guide");
    shop(d.repo().expect("local"));
    for (key, to) in [("user.name", "Ann"), ("user.email", "ann@example.com")] {
        let set = std::process::Command::new("git").args(["config", key, to]).current_dir(d.repo().expect("local")).status();
        assert!(set.expect("git").success(), "git config {key}");
    }
    let mut cx = shots::app();
    let (w, ws) = open(&mut cx, &d, "CEDAR", "/srv/shop", "Purple", (1200., 790.));
    let tree = cx.update(|cx| ws.read(cx).tree.clone());
    for dir in ["public", "src", "tests"] {
        cx.update(|cx| tree.update(cx, |t, cx| t.expand(dir, cx)));
        shots::run(&mut cx, 400);
    }
    cart_fix(&mut cx, &ws);
    let pane = cx.update(|cx| ws.read(cx).agent.pane.clone());
    cx.update(|cx| pane.update(cx, |p, cx| p.site_conversations(cx)));
    save(&mut cx, w.into(), "site-guide-conversations");
    cx.update(|cx| pane.update(cx, |p, cx| p.site_conversations_done(cx)));
    // what goes along with a message
    let log = std::env::temp_dir().join("error.log");
    std::fs::write(&log, "a line\n").expect("written");
    cx.update(|cx| {
        w.update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                p.attach(vec![log], window, cx);
                p.set_tree_selection(vec!["src/Cart.php".into(), "src/Item.php".into()], cx);
                p.pretend_typed("Customers say checkout failed around noon. Is it in this log?", window, cx);
            });
        })
        .expect("window");
    });
    shots::run(&mut cx, 800);
    save(&mut cx, w.into(), "site-guide-attached");
    // terminals side by side
    for cmd in ["clear; printf 'PASS  CartTest\\nPASS  CheckoutTest\\n\\n12 tests, 0 failures\\n'", "printf '\\033]2;npm run dev\\007'; clear; printf 'Watching public/ for changes\\n'; sleep 60"] {
        cx.update(|cx| ws.update(cx, |w, cx| w.run_in_terminal(cmd, cx)));
        shots::run(&mut cx, 1200);
        if cmd.starts_with("clear") {
            cx.update(|cx| w.update(cx, |ws, window, cx| ws.split_terminal(window, cx)).expect("window"));
            shots::run(&mut cx, 600);
        }
    }
    save(&mut cx, w.into(), "site-guide-terminals");
    // an edit to go over before it's made
    let asked = crate::agent::ReviewRequest { sid: "s".into(), id: "r".into(), path: "src/Cart.php".into(), original: CART.into(), proposed: CART.replace(OLD, NEW) };
    cx.update(|cx| w.update(cx, |ws, window, cx| ws.open_review(&pane, &asked, window, cx)).expect("window"));
    shots::run(&mut cx, 1000);
    save(&mut cx, w.into(), "site-guide-review");
    // a commit, leaving one file out
    cx.update(|cx| ws.update(cx, |w, cx| w.show_side(true, cx)));
    cx.update(|cx| w.update(cx, |ws, window, cx| ws.open_diff("src/Cart.php".into(), window, cx)).expect("window"));
    shots::run(&mut cx, 1500);
    cx.update(|cx| {
        w.update(cx, |ws, window, cx| {
            ws.git.update(cx, |g, cx| {
                g.start_commit(window, cx);
                g.set_commit_message("Stop a cart's total at zero", window, cx);
                g.tick("tests/CartTest.php".into(), false, cx);
            });
        })
        .expect("window");
    });
    shots::run(&mut cx, 500);
    save(&mut cx, w.into(), "site-guide-commit");
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.git.update(cx, |g, cx| g.cancel_commit(cx));
            w.show_page(Page::Leaving, cx);
        })
    });
    shots::run(&mut cx, 600);
    save(&mut cx, w.into(), "site-guide-leaving");
}

/// One conversation, two agents: Codex goes over what Claude did.
#[test]
#[ignore]
fn site_switch() {
    let d = testkit::local_daemon("site-switch");
    shop(d.repo().expect("local"));
    let mut cx = shots::app();
    let (w, ws) = open(&mut cx, &d, "CEDAR", "/srv/shop", "Purple", (1200., 790.));
    cart_fix(&mut cx, &ws);
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.agent.pane.update(cx, |p, cx| {
                p.site_switched(cx);
                p.site_asked("Go over that fix. Did it miss anything?", cx);
                p.pretend_ran("grep -rn 'discount' src public", "src/Cart.php:6\nsrc/Cart.php:17\nsrc/Checkout.php:41", false, cx);
                p.site_answer("The fix is right, and the test covers it. One thing was missed: `src/Checkout.php` still **prints the full discount** on the receipt, also when only part of it was used. Shall I correct that too?", cx);
            })
        })
    });
    shots::run(&mut cx, 1200);
    save(&mut cx, w.into(), "site-switch");
}

/// Rewind, and the window when the connection is gone.
#[test]
#[ignore]
fn site_guide_back() {
    let d = testkit::local_daemon("site-guide-back");
    shop(d.repo().expect("local"));
    let mut cx = shots::app();
    let (w, ws) = open(&mut cx, &d, "CEDAR", "/srv/shop", "Purple", (1200., 790.));
    cart_fix(&mut cx, &ws);
    let pane = cx.update(|cx| ws.read(cx).agent.pane.clone());
    cx.update(|cx| pane.update(cx, |p, cx| p.site_rewind(Some(&["src/Cart.php", "tests/CartTest.php"]), cx)));
    save(&mut cx, w.into(), "site-guide-rewind"); // it has to be drawn before it can scroll
    cx.update(|cx| pane.update(cx, |p, cx| p.scroll_log(-2000., cx)));
    save(&mut cx, w.into(), "site-guide-rewind");
    cx.update(|cx| pane.update(cx, |p, cx| p.site_rewind(None, cx)));
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            w.lost = true;
            cx.notify();
        })
    });
    save(&mut cx, w.into(), "site-guide-lost");
}
