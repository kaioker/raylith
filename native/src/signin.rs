//! Signing in to Claude, GitHub or GitLab on a host, without its terminal. The
//! host's own command-line tool does the signing in (daemon/login.go); this opens
//! its page in your browser, shows the code to enter there or takes the one the
//! page gives you, and says how it went.

use crate::rpc::Rpc;
use crate::theme::{self, Corners as _, alpha, hex};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{Value, json};

/// What there is to sign in to; GitLab: which server.
#[derive(Clone, PartialEq, Debug)]
pub enum Site {
    Claude,
    GitHub,
    GitLab(String),
}

impl Site {
    /// As the daemon calls it.
    fn key(&self) -> &'static str {
        match self {
            Site::Claude => "claude",
            Site::GitHub => "github",
            Site::GitLab(_) => "gitlab",
        }
    }

    fn name(&self) -> &str {
        match self {
            Site::Claude => "Claude",
            Site::GitHub => "GitHub",
            Site::GitLab(host) if host == "gitlab.com" => "GitLab",
            Site::GitLab(host) => host,
        }
    }

    /// Whether `url` is a page of its own. The host names it, and no host gets to
    /// open just any page in your browser.
    fn owns(&self, url: &str) -> bool {
        match self {
            Site::Claude => on_site(url, &["claude.ai", "claude.com", "anthropic.com"]),
            Site::GitHub => on_site(url, &["github.com"]),
            Site::GitLab(host) => on_site(url, &[host]),
        }
    }
}

/// An https page on one of `sites`, or on a name under one.
pub fn on_site(url: &str, sites: &[&str]) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default().to_lowercase();
    // a name before an @ or behind a \ isn't where the page is
    !host.contains(['@', '\\']) && sites.iter().any(|s| host == *s || host.strip_suffix(s).is_some_and(|sub| sub.ends_with('.')))
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct Page {
    url: String,
    /// to enter on the page
    code: String,
    /// the page gives you something to paste back
    paste: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage {
    Starting,
    /// it's your turn, in the browser
    Page,
    Checking,
    Failed,
}

pub enum SignInEvent {
    Done,
    Cancelled,
    /// the host's raylithd is too old for this: the terminal has to do
    Unsupported,
}

pub struct SignIn {
    rpc: Rpc,
    site: Site,
    /// the host, as the window calls it
    host: String,
    /// it's this computer: Claude Code opens the page itself, and needs no code then
    here: bool,
    stage: Stage,
    page: Page,
    error: String,
    input: Option<(Entity<InputState>, Subscription)>,
    /// the box takes the keyboard once it's there
    focus: bool,
    copied: bool,
    task: Option<Task<()>>,
    sending: Option<Task<()>>,
}

impl EventEmitter<SignInEvent> for SignIn {}

impl SignIn {
    /// Starts it, and opens the page as soon as it's known.
    pub fn new(rpc: Rpc, site: Site, host: String, here: bool, cx: &mut Context<Self>) -> Self {
        let mut this = Self { rpc, site, host, here, stage: Stage::Starting, page: Page::default(), error: String::new(), input: None, focus: false, copied: false, task: None, sending: None };
        this.start(cx);
        this
    }

    fn params(&self) -> Value {
        let host = if let Site::GitLab(host) = &self.site { host.as_str() } else { "" };
        json!({ "what": self.site.key(), "host": host, "here": self.here })
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.stage = Stage::Starting;
        self.error.clear();
        self.sending = None;
        let (rpc, params) = (self.rpc.clone(), self.params());
        self.task = Some(cx.spawn(async move |this, cx| {
            let page = rpc.get::<Page>("login.start", params.clone()).await;
            let going = this.update(cx, |this, cx| this.found(page, cx));
            if !going.unwrap_or(false) {
                return;
            }
            let end = rpc.call("login.wait", params).await;
            // a closed window has nobody to tell
            let _ = this.update(cx, |this, cx| match end {
                Ok(_) => cx.emit(SignInEvent::Done),
                Err(e) => this.failed(e, cx),
            });
        }));
        cx.notify();
    }

    /// The page is known: true when it's on its way.
    fn found(&mut self, page: Result<Page, String>, cx: &mut Context<Self>) -> bool {
        match page {
            Ok(page) if page.url.is_empty() || self.site.owns(&page.url) => {
                self.page = page;
                self.stage = Stage::Page;
                self.focus = self.page.paste;
                if !self.opens_itself() {
                    self.visit(cx);
                }
                cx.notify();
                true
            }
            Ok(page) => {
                self.failed(format!("{} named a page that isn't {}'s, so it wasn't opened: {}", self.host, self.site.name(), page.url), cx);
                self.stop();
                false
            }
            Err(e) if e.starts_with("unknown method") => {
                cx.emit(SignInEvent::Unsupported);
                false
            }
            Err(e) => {
                self.failed(e, cx);
                false
            }
        }
    }

    /// Claude Code on this computer opens the page, and hears from it without a code.
    fn opens_itself(&self) -> bool {
        self.here && self.site == Site::Claude
    }

    /// Opens the page in your browser, the code to enter there on the clipboard.
    fn visit(&mut self, cx: &mut Context<Self>) {
        if self.page.url.is_empty() {
            return;
        }
        if !self.page.code.is_empty() {
            self.copy(cx);
        }
        cx.open_url(&self.page.url);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.page.code.clone()));
        self.copied = true;
        cx.notify();
    }

    fn failed(&mut self, e: String, cx: &mut Context<Self>) {
        self.stage = Stage::Failed;
        self.error = e;
        cx.notify();
    }

    /// Hands over what the page gave you.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((input, _)) = self.input.as_ref().filter(|_| self.stage == Stage::Page) else { return };
        let code = input.read(cx).value().trim().to_string();
        if code.is_empty() {
            return;
        }
        input.clone().update(cx, |i, cx| i.set_value("", window, cx));
        self.stage = Stage::Checking;
        self.error.clear();
        let (rpc, mut params) = (self.rpc.clone(), self.params());
        params["code"] = code.into();
        self.sending = Some(cx.spawn(async move |this, cx| {
            // taken: login.wait says how it went
            let Err(e) = rpc.call("login.code", params).await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.stage == Stage::Checking {
                    this.stage = Stage::Page; // another can be tried
                    this.focus = true;
                    this.error = e;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// Ends it on the host.
    pub fn stop(&mut self) {
        self.task = None;
        self.sending = None;
        let (rpc, params) = (self.rpc.clone(), self.params());
        smol::spawn(async move {
            let _ = rpc.call("login.stop", params).await; // it may be over, or the host gone
        })
        .detach();
    }

    fn what_to_do(&self) -> String {
        let host = &self.host;
        match (&self.site, self.stage) {
            (_, Stage::Starting) => format!("Asking {host} for the page to sign in on…"),
            (_, Stage::Checking) => "Checking the code…".into(),
            (_, Stage::Failed) => "Trying again opens a new page.".into(),
            (Site::Claude, _) if self.here => "Sign in with your Claude subscription in the browser window that just opened. If it gives you a code, paste it here.".into(),
            (Site::Claude, _) => "Sign in with your Claude subscription on the page that opened in your browser, then paste the code it gives you here.".into(),
            (Site::GitHub, _) => "Paste this code on the page that opened in your browser, and approve it there. The rest goes by itself.".into(),
            (Site::GitLab(_), _) => {
                format!("The page that opened in your browser makes a token, with what Raylith needs already filled in. Create it there and paste it here: glab on {host} keeps it, and git pushes with it.")
            }
        }
    }

    /// The box for the code, made when there's a window to make it in.
    fn code_box(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some((input, _)) = &self.input {
            return input.clone();
        }
        let secret = matches!(self.site, Site::GitLab(_));
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(if secret { "Paste the token" } else { "Paste the code" }));
        if secret {
            input.update(cx, |i, cx| i.set_masked(true, window, cx));
        }
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { .. } => this.submit(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        self.input = Some((input.clone(), sub));
        input
    }
}

impl Render for SignIn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = self.page.paste.then(|| self.code_box(window, cx));
        if let Some(input) = input.as_ref().filter(|_| std::mem::take(&mut self.focus)) {
            input.read(cx).focus_handle(cx).focus(window, cx);
        }
        let (starting, checking, failed) = (self.stage == Stage::Starting, self.stage == Stage::Checking, self.stage == Stage::Failed);
        let turn = !starting && !failed;
        let empty = input.as_ref().is_none_or(|i| i.read(cx).value().trim().is_empty());
        let code = self.page.code.clone();
        theme::card(alpha(theme::accent(), 0.6))
            .debug_selector(|| "signin".into())
            .w_full()
            .gap_2()
            .px_3()
            .py(px(10.))
            .text_sm()
            .text_color(hex(theme::INK))
            .child(
                h_flex()
                    .gap_2()
                    .when(starting || checking, |d| d.child(crate::motion::spinner(hex(theme::accent_strong()), px(14.))))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Sign in to {}", self.site.name()))),
            )
            .child(div().text_xs().text_color(hex(theme::CHROME)).child(self.what_to_do()))
            .when(turn && !code.is_empty(), |d| {
                d.child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .debug_selector(|| "signin-shown".into())
                                .px_3()
                                .py_1()
                                .round()
                                .bg(hex(theme::WHITE))
                                .font_family(theme::mono(cx))
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(theme::copyable("signin-shown", code)),
                        )
                        .child(Button::new("signin-copy").small().label(if self.copied { "Copied" } else { "Copy" }).on_click(cx.listener(|this, _, _, cx| this.copy(cx)))),
                )
            })
            .when_some(input.filter(|_| turn), |d, input| {
                d.child(
                    h_flex()
                        .gap_2()
                        .child(div().debug_selector(|| "signin-code".into()).flex_1().min_w_0().child(Input::new(&input).small().disabled(checking)))
                        .child(
                            Button::new("signin-go")
                                .debug_selector(|| "signin-go".into())
                                .primary()
                                .small()
                                .label("Sign in")
                                .disabled(empty || checking)
                                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                        ),
                )
            })
            .when(!self.error.is_empty(), |d| d.child(div().debug_selector(|| "signin-error".into()).text_xs().text_color(hex(theme::DANGER)).child(theme::copyable("signin-error", self.error.clone()))))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .when(failed, |d| {
                        d.child(Button::new("signin-again").debug_selector(|| "signin-again".into()).primary().small().label("Try again").on_click(cx.listener(|this, _, _, cx| this.start(cx))))
                    })
                    .when(turn && !self.page.url.is_empty(), |d| d.child(Button::new("signin-open").small().label("Open the page again").on_click(cx.listener(|this, _, _, cx| this.visit(cx)))))
                    .child(Button::new("signin-cancel").debug_selector(|| "signin-cancel".into()).small().ghost().label("Cancel").on_click(cx.listener(|this, _, _, cx| {
                        this.stop();
                        cx.emit(SignInEvent::Cancelled);
                    }))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{SignIn, SignInEvent, Site, Stage};
    use crate::rpc::Rpc;
    use gpui::{Entity, Modifiers};
    use serde_json::{Value, json};

    #[test]
    fn only_a_sites_own_pages_open() {
        for (site, url) in [
            (Site::Claude, "https://claude.ai/oauth/authorize?x=1"),
            (Site::Claude, "https://platform.claude.com/oauth"),
            (Site::GitHub, "https://github.com/login/device"),
            (Site::GitLab("git.example.org:8443".into()), "https://git.example.org:8443/-/user_settings"),
        ] {
            assert!(site.owns(url), "{url}");
        }
        for url in ["http://claude.ai/", "https://claude.ai.evil.example/", "https://notclaude.ai/", "https://claude.ai@evil.example/", "https://evil.example\\.claude.ai/", "file:///etc/passwd", ""] {
            assert!(!Site::Claude.owns(url), "{url}");
        }
    }
    use crate::testkit::{settle, stand_in, ui_app};
    use gpui::VisualTestContext;
    use std::sync::{Arc, Condvar, Mutex};

    /// How a stand-in's sign-in ends, once it has.
    type End = Arc<(Mutex<Option<Result<(), String>>>, Condvar)>;

    fn ends(end: &End, how: Result<(), String>) {
        *end.0.lock().unwrap() = Some(how);
        end.1.notify_all();
    }

    /// A daemon that names `page` and takes "good"; the codes it got, and its end.
    fn daemon(page: Value) -> (Rpc, Arc<Mutex<Vec<String>>>, End) {
        let (codes, end) = (Arc::new(Mutex::new(Vec::new())), End::default());
        let (got, over) = (codes.clone(), end.clone());
        let rpc = stand_in(move |method, params| match method {
            "login.start" => {
                *over.0.lock().unwrap() = None;
                Ok(page.clone())
            }
            "login.code" => {
                let code = params["code"].as_str().unwrap_or_default().to_string();
                got.lock().unwrap().push(code.clone());
                match (params["what"].as_str(), code.as_str()) {
                    (_, "good") => ends(&over, Ok(())),
                    (Some("gitlab"), _) => return Err("it didn't take that token".into()),
                    _ => ends(&over, Err("That code wasn't accepted.".into())),
                }
                Ok(Value::Bool(true))
            }
            "login.wait" => {
                let how = over.1.wait_while(over.0.lock().unwrap(), |e| e.is_none()).unwrap();
                how.clone().expect("over").map(|_| Value::Bool(true))
            }
            _ => Ok(Value::Bool(true)),
        });
        (rpc, codes, end)
    }

    struct Test {
        card: Entity<SignIn>,
        heard: Arc<Mutex<Vec<&'static str>>>,
    }

    fn show(rpc: Rpc, site: Site, here: bool) -> (Test, &'static mut VisualTestContext) {
        let mut cx = ui_app();
        let handle = cx.add_window(|_, cx| SignIn::new(rpc, site, "CEDAR".into(), here, cx));
        let card = handle.root(&mut cx).expect("a window");
        let heard = Arc::new(Mutex::new(Vec::new()));
        let hears = heard.clone();
        cx.update(|cx| {
            cx.subscribe(&card, move |_, ev: &SignInEvent, _| {
                hears.lock().unwrap().push(match ev {
                    SignInEvent::Done => "done",
                    SignInEvent::Cancelled => "cancelled",
                    SignInEvent::Unsupported => "unsupported",
                })
            })
            .detach()
        });
        (Test { card, heard }, VisualTestContext::from_window(handle.into(), &cx).into_mut())
    }

    impl Test {
        fn reaches(&self, cx: &mut VisualTestContext, stage: Stage) {
            assert!(settle(cx, |cx| self.card.read_with(cx, |c, _| c.stage == stage)), "not {stage:?}: {:?}", self.card.read_with(cx, |c, _| (c.stage, c.error.clone())));
            cx.run_until_parked();
        }

        fn hears(&self, cx: &mut VisualTestContext, what: &str) {
            assert!(settle(cx, |_| self.heard.lock().unwrap().contains(&what)), "no {what}");
        }
    }

    #[test]
    #[ignore]
    fn claude_opens_its_page_and_takes_the_code() {
        let page = json!({ "url": "https://claude.ai/oauth/authorize?x=1", "paste": true });
        let (rpc, codes, _) = daemon(page.clone());
        let (t, cx) = show(rpc, Site::Claude, false);
        t.reaches(cx, Stage::Page);
        assert_eq!(cx.opened_url().as_deref(), Some("https://claude.ai/oauth/authorize?x=1"));
        // the box has the keyboard: paste and Enter; a wrong one says so, and there's another try
        cx.simulate_input(" wrong ");
        cx.simulate_keystrokes("enter");
        t.reaches(cx, Stage::Failed);
        assert_eq!(t.card.read_with(cx, |c, _| c.error.clone()), "That code wasn't accepted.");
        let at = cx.debug_bounds("signin-again").expect("Try again").center();
        cx.simulate_click(at, Modifiers::none());
        t.reaches(cx, Stage::Page);
        cx.simulate_input("good");
        let at = cx.debug_bounds("signin-go").expect("Sign in").center();
        cx.simulate_click(at, Modifiers::none());
        t.hears(cx, "done");
        assert_eq!(*codes.lock().unwrap(), ["wrong", "good"]);

        // on this computer Claude Code opens the page itself, and may need no code
        let (rpc, _, end) = daemon(page);
        let (t, cx) = show(rpc, Site::Claude, true);
        t.reaches(cx, Stage::Page);
        assert_eq!(cx.opened_url(), None, "it would open twice");
        ends(&end, Ok(()));
        t.hears(cx, "done");
    }

    #[test]
    #[ignore]
    fn github_shows_a_code_and_gitlab_takes_a_token() {
        let (rpc, _, end) = daemon(json!({ "url": "https://github.com/login/device", "code": "AB12-CD34", "paste": false }));
        let (t, cx) = show(rpc, Site::GitHub, false);
        t.reaches(cx, Stage::Page);
        assert_eq!(cx.opened_url().as_deref(), Some("https://github.com/login/device"));
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("AB12-CD34"));
        assert!(cx.debug_bounds("signin-shown").is_some() && cx.debug_bounds("signin-code").is_none());
        ends(&end, Ok(()));
        t.hears(cx, "done");

        // a token that's refused can be put right without starting over
        let (rpc, codes, _) = daemon(json!({ "url": "https://git.example.org/-/user_settings", "paste": true }));
        let (t, cx) = show(rpc, Site::GitLab("git.example.org".into()), false);
        t.reaches(cx, Stage::Page);
        cx.simulate_input("bad");
        cx.simulate_keystrokes("enter");
        assert!(settle(cx, |cx| cx.debug_bounds("signin-error").is_some()));
        t.reaches(cx, Stage::Page);
        cx.simulate_input("good");
        cx.simulate_keystrokes("enter");
        t.hears(cx, "done");
        assert_eq!(*codes.lock().unwrap(), ["bad", "good"]);
    }

    #[test]
    #[ignore]
    fn no_strange_page_opens_and_an_old_daemon_is_no_dead_end() {
        let (rpc, ..) = daemon(json!({ "url": "https://claude.ai.evil.example/", "paste": true }));
        let (t, cx) = show(rpc, Site::Claude, false);
        t.reaches(cx, Stage::Failed);
        assert_eq!(cx.opened_url(), None);
        let at = cx.debug_bounds("signin-cancel").expect("Cancel").center();
        cx.simulate_click(at, Modifiers::none());
        t.hears(cx, "cancelled");

        let (t, cx) = show(stand_in(|m, _| Err(format!("unknown method {m}"))), Site::GitHub, false);
        t.hears(cx, "unsupported");
    }
}
