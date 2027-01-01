#![recursion_limit = "512"]
// a window of its own on Windows, without a console behind it
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Raylith Editor, native: GPUI with gpui-component, no web view anywhere.
//! A window starts on the connect screen; connecting swaps in the workspace
//! (file tree, editor, terminal, Claude) talking to raylithd over its WebSocket.

mod agent;
mod buttons;
mod choices;
mod connect;
#[cfg(test)]
mod design_tests;
mod diffview;
mod drafts;
mod files;
mod git;
mod icons;
mod inspect;
mod logging;
mod menus;
mod motion;
mod places;
mod popup;
mod preview;
mod review;
mod rpc;
mod scrollbars;
mod seam;
mod servers;
mod settings;
mod shell;
mod signin;
mod ssh;
mod store;
mod terminal;
#[cfg(test)]
mod testkit;
mod theme;
mod updates;
mod upload;
mod wheel;
mod window_buttons;
mod workspace;

use gpui_kit::component::TitleBar;
use gpui_kit::*;
use raylith_connect::{askpass, graphics, login_path};
use std::sync::{Arc, Mutex};

pub const VERSION: &str = match option_env!("RAYLITH_VERSION") {
    Some(v) => v,
    None => "dev",
};

/// One per window: the connect screen until a folder is open, then the workspace.
pub struct Shell {
    screen: Screen,
    wheel: wheel::Wheel,
    /// has the keyboard when nothing on the connect screen does, so the menus still work
    focus: FocusHandle,
    _subs: [Subscription; 2],
}

enum Screen {
    Connect(Entity<connect::ConnectView>),
    Workspace(Entity<workspace::Workspace>),
    Ssh(Entity<ssh::SshView>),
}

impl Shell {
    fn new(start: Option<connect::Start>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = Self::with(Screen::Connect(Self::connect_view(start, window, cx)), window, cx);
        this.focus.focus(window, cx);
        this
    }

    fn with(screen: Screen, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lost = cx.on_focus_lost(window, |this, window, cx| {
            match &this.screen {
                Screen::Connect(_) => this.focus.focus(window, cx),
                Screen::Ssh(v) => v.clone().update(cx, |v, cx| v.focus(window, cx)),
                Screen::Workspace(_) => {} // it looks after its own
            }
        });
        Self { screen, wheel: wheel::Wheel::default(), focus: cx.focus_handle(), _subs: [lost, places::track(window, cx)] }
    }

    /// A window that starts connected: a tab pulled out of another.
    fn connected(conn: connect::Connected, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with(Screen::Workspace(Self::workspace(conn, window, cx)), window, cx)
    }

    fn connect_view(start: Option<connect::Start>, window: &mut Window, cx: &mut Context<Self>) -> Entity<connect::ConnectView> {
        let shell = cx.entity().downgrade();
        window.set_window_title("Raylith Editor");
        cx.new(|cx| {
            connect::ConnectView::new(
                window,
                cx,
                Box::new(move |conn, window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.open_workspace(conn, window, cx));
                }),
                start,
            )
        })
    }

    fn open_workspace(&mut self, conn: connect::Connected, window: &mut Window, cx: &mut Context<Self>) {
        self.screen = if conn.ssh_only {
            let leave = Self::leaver(cx);
            Screen::Ssh(cx.new(|cx| ssh::SshView::new(conn, window, cx, leave)))
        } else {
            Screen::Workspace(Self::workspace(conn, window, cx))
        };
        cx.notify();
    }

    /// Back to the hosts and folders.
    fn leaver(cx: &mut Context<Self>) -> Box<dyn Fn(&mut Window, &mut App)> {
        let shell = cx.entity().downgrade();
        Box::new(move |window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                shell.screen = Screen::Connect(Shell::connect_view(None, window, cx));
                cx.notify();
            });
        })
    }

    fn workspace(conn: connect::Connected, window: &mut Window, cx: &mut Context<Self>) -> Entity<workspace::Workspace> {
        let (hosts, shell) = (Self::leaver(cx), cx.entity().downgrade());
        let leave = Box::new(move |again, window: &mut Window, cx: &mut App| match again {
            Some(conn) => drop(shell.update(cx, |shell, cx| shell.open_workspace(conn, window, cx))),
            None => hosts(window, cx),
        });
        cx.new(|cx| workspace::Workspace::new(conn, window, cx, leave))
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !matches!(self.screen, Screen::Workspace(_)) {
            menus::show(None, window, cx);
        }
        let root = menus::window_commands(div()).track_focus(&self.focus).relative().size_full().child(wheel::layer(&self.wheel));
        let (id, screen) = match &self.screen {
            Screen::Connect(v) => ("connect-screen", v.clone().into_any_element()),
            Screen::Workspace(v) => ("workspace-screen", v.clone().into_any_element()),
            Screen::Ssh(v) => ("ssh-screen", v.clone().into_any_element()),
        };
        root.bg(theme::hex(theme::PAGE)).child(motion::fade(div().size_full().child(screen), id)).children(updates::progress(cx))
    }
}

fn background() -> bool {
    std::env::var_os("RAYLITH_BACKGROUND").is_some()
}

pub fn open_raylith_window(cx: &mut App) {
    open_window_at(None, cx);
}

/// A new window that starts on a host (and connects, when a folder is given):
/// the connect screen's Cmd-click.
pub fn open_window_at(start: Option<connect::Start>, cx: &mut App) {
    let (bounds, display_id) = places::next(cx);
    let options = WindowOptions { display_id, ..window_options(bounds) };
    gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(start, window, cx))).detach_and_log_err(cx);
}

/// A window on a connection that's already there.
pub fn open_workspace_window(conn: connect::Connected, bounds: Bounds<Pixels>, cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<Shell>)>> {
    gpui_kit::open_window(window_options(WindowBounds::Windowed(bounds)), cx, |window, cx| cx.new(|cx| Shell::connected(conn, window, cx)))
}

fn window_options(bounds: WindowBounds) -> WindowOptions {
    let mut options = WindowOptions {
        window_bounds: Some(bounds),
        window_min_size: Some(size(px(900.), px(560.))),
        app_id: Some("com.raylith.editor".into()),
        focus: !background(),
        ..TitleBar::window_options()
    };
    if let Some(p) = options.titlebar.as_mut().and_then(|t| t.traffic_light_position.as_mut()) {
        (p.x, p.y) = (px(theme::WINDOW_BUTTONS_LEFT), px(theme::WINDOW_BUTTONS_TOP));
    }
    options
}

/// ssh prompts (PIN, passphrase, key touch) waiting for you, oldest first.
/// Every connect window shows them as they come, connecting or not: browsing a
/// host's folders logs in too.
#[derive(Default)]
pub struct Prompts {
    pub open: Vec<askpass::Prompt>,
}
impl Global for Prompts {}

impl Prompts {
    /// Keeps the list up to date from the askpass listener.
    fn follow(rx: smol::channel::Receiver<PromptMsg>, cx: &mut App) {
        cx.spawn(async move |cx| {
            while let Ok(msg) = rx.recv().await {
                cx.update(|cx| {
                    cx.update_global::<Prompts, _>(|p, _| match msg {
                        PromptMsg::Show(prompt) => p.open.push(prompt),
                        PromptMsg::Done(id) => p.open.retain(|q| q.id != id),
                    })
                });
            }
        })
        .detach();
    }
}

pub enum PromptMsg {
    Show(askpass::Prompt),
    Done(u64),
}

struct PromptSender(Mutex<smol::channel::Sender<PromptMsg>>);

impl askpass::PromptSink for PromptSender {
    fn show(&self, p: askpass::Prompt) {
        let _ = self.0.lock().unwrap().try_send(PromptMsg::Show(p));
    }
    fn done(&self, id: u64) {
        let _ = self.0.lock().unwrap().try_send(PromptMsg::Done(id));
    }
}

/// The macOS or the Linux/Windows spelling of a shortcut.
pub const fn key(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") { mac } else { other }
}

fn main() {
    // ssh runs this same binary to ask for a PIN, passphrase or key touch.
    askpass::helper();
    logging::start();
    login_path::adopt(); // ssh/git as in your terminal (security keys need Homebrew's ssh on macOS)
    graphics::adopt();
    let prompts = askpass::prepare();

    gpui_kit::application().with_assets(icons::AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        theme::apply(cx);
        servers::init(cx);
        settings::init(cx);
        places::init(cx);
        workspace::init(cx);
        files::init(cx);
        terminal::init(cx);
        connect::init(cx);
        agent::init(cx);

        let (tx, rx) = smol::channel::unbounded();
        if let Some((listener, token)) = prompts {
            askpass::serve_on(Arc::new(PromptSender(Mutex::new(tx))), listener, token);
        }
        cx.set_global(Prompts::default());
        Prompts::follow(rx, cx);

        menus::init(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        // RAYLITH_BACKGROUND=1 (test runs): open behind whatever you're working in
        if !background() {
            cx.activate(true);
        }
        let open = updates::take_open();
        if open.is_empty() {
            open_raylith_window(cx);
        }
        for start in open {
            open_window_at(Some(start), cx);
        }
        if !background() {
            updates::on_start(cx);
        }
    });
}
