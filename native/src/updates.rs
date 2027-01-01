//! Updates: when Raylith starts (and from Check for Updates…) it asks GitHub for the
//! newest release, and offers it. Update runs the installer this app came with (install.sh,
//! or install.ps1 on Windows), which checks the release's signature and swaps the app;
//! then Raylith restarts with the same folders open.

use crate::connect::Start;
use crate::store::{self, Mode};
use crate::theme::{self, Corners as _};
use crate::{VERSION, motion, workspace};
use gpui_kit::component::h_flex;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const LATEST: &str = "https://github.com/kaioker/raylith/releases/latest";
const APP: &str = "Raylith Editor.app";
const LINUX_APP: &str = "raylith-editor";
/// What the installers start its reasons with.
const REFUSED: &str = "Raylith wasn't installed: ";
/// How many windows come back after an update.
const REOPENED: usize = 12;

/// What's being done about updates; every window shows a download (`progress`).
#[derive(Clone, Default, PartialEq, Debug)]
pub enum Updating {
    #[default]
    No,
    Checking,
    /// the question is up
    Asking,
    /// this version is being downloaded and put in place
    Installing(String),
}
impl Global for Updating {}

fn now(cx: &App) -> Updating {
    cx.try_global::<Updating>().cloned().unwrap_or_default()
}

fn set(to: Updating, cx: &mut App) {
    cx.set_global(to);
    cx.refresh_windows();
}

/// As Raylith starts: says something only if there's an update. Not in a build that has no version.
pub fn on_start(cx: &mut App) {
    if cfg!(windows) {
        let _ = std::fs::remove_dir_all(fetched()); // the last update's, if there was one
    }
    if numbers(VERSION).is_some() {
        check(false, cx);
    }
}

/// Asks GitHub; `asked` is from the menu, which gets an answer either way.
pub fn check(asked: bool, cx: &mut App) {
    if now(cx) != Updating::No {
        return;
    }
    set(Updating::Checking, cx);
    cx.spawn(async move |cx| {
        let newest = cx.background_spawn(latest()).await;
        cx.update(|cx| answer(newest, VERSION, asked, cx));
    })
    .detach();
}

/// The newest release's version, from where GitHub sends the "latest" page.
async fn latest() -> Option<String> {
    let mut curl = raylith_connect::quiet_command("curl");
    curl.args(["-sS", "--max-time", "15", "-o", if cfg!(windows) { "NUL" } else { "/dev/null" }, "-w", "%{redirect_url}", LATEST]);
    let out = smol::process::Command::from(curl).output().await.ok()?;
    version_in(&String::from_utf8_lossy(&out.stdout))
}

/// "…/releases/tag/v26.53.28" → "26.53.28"; None for anything else.
fn version_in(page: &str) -> Option<String> {
    let v = page.trim().rsplit_once("/releases/tag/v")?.1;
    numbers(v).map(|_| v.to_string())
}

/// "26.53.28" → [26, 53, 28].
fn numbers(v: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = v.split('.').map(|n| if n.chars().all(|c| c.is_ascii_digit()) { n.parse().ok() } else { None }).collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn is_newer(v: &str, than: &str) -> bool {
    matches!((numbers(v), numbers(than)), (Some(a), Some(b)) if a > b)
}

/// What GitHub said, next to what this is.
fn answer(newest: Option<String>, have: &str, asked: bool, cx: &mut App) {
    set(Updating::No, cx);
    match newest {
        Some(v) if is_newer(&v, have) => offer(v, have, cx),
        _ if !asked => {}
        None => say("Couldn't check for updates.", "Raylith couldn't reach github.com.", cx),
        Some(v) if numbers(have).is_none() => say("This is a development build.", &format!("The newest release is v{v}."), cx),
        Some(_) => say("Raylith is up to date.", &format!("You have v{have}, the newest version."), cx),
    }
}

/// The window to ask in: the front one, or any.
fn a_window(cx: &App) -> Option<AnyWindowHandle> {
    cx.active_window().or_else(|| cx.windows().first().copied())
}

fn say(title: &str, detail: &str, cx: &mut App) {
    if let Some(w) = a_window(cx) {
        // there's only OK to answer
        let _ = w.update(cx, |_, window, cx| drop(window.prompt(PromptLevel::Info, title, Some(detail), &["OK"], cx)));
    }
}

fn offer(v: String, have: &str, cx: &mut App) {
    let Some(w) = a_window(cx) else { return };
    let app = installed();
    let (detail, yes) = match &app {
        Some(_) => (format!("You have v{have}. Update now? Raylith will restart, with the same folders open."), "Update"),
        None => (format!("You have v{have}. This copy can't update itself, but you can get the new one from GitHub."), "Open GitHub"),
    };
    let Ok(choice) = w.update(cx, |_, window, cx| window.prompt(PromptLevel::Info, &format!("Raylith v{v} is available"), Some(&detail), &[yes, "Later"], cx)) else { return };
    set(Updating::Asking, cx);
    cx.spawn(async move |cx| {
        let yes = choice.await == Ok(0);
        cx.update(|cx| match app {
            Some(app) if yes => install(app, v, cx),
            _ => {
                set(Updating::No, cx);
                if yes {
                    cx.open_url(LATEST);
                }
            }
        });
    })
    .detach();
}

/// A copy that the installer it came with can replace.
#[derive(Clone, PartialEq, Debug)]
struct Installed {
    exe: PathBuf,
    /// what the app is in, which the installer is told
    folder: PathBuf,
    script: PathBuf,
}

/// The copy this runs from, if it can be replaced.
fn installed() -> Option<Installed> {
    let at = installed_at(raylith_connect::app_exe()?, std::env::consts::OS)?;
    at.script.is_file().then_some(at)
}

/// Where the installers put it: …/Raylith Editor.app on a Mac, …/raylith-editor on Linux, and
/// any folder with an install.ps1 on Windows, where only the installer leaves one. Not when
/// macOS runs a download from a read-only place of its own (translocation): the real app is
/// elsewhere.
fn installed_at(exe: &Path, os: &str) -> Option<Installed> {
    let (app, script) = match os {
        "macos" => (exe.ancestors().nth(3).filter(|a| is_named(a, APP))?, "Contents/Resources/install.sh"),
        "linux" => (exe.parent().filter(|a| is_named(a, LINUX_APP))?, "install.sh"),
        "windows" => (exe.parent()?, "install.ps1"),
        _ => return None,
    };
    let moved = app.components().any(|c| c.as_os_str() == "AppTranslocation");
    (!moved).then_some(Installed { exe: exe.into(), folder: app.parent()?.into(), script: app.join(script) })
}

fn is_named(folder: &Path, name: &str) -> bool {
    folder.file_name().is_some_and(|n| n == name)
}

fn install(app: Installed, v: String, cx: &mut App) {
    set(Updating::Installing(v.clone()), cx);
    cx.spawn(async move |cx| {
        let done = cx.background_spawn(run_script(app.clone(), v)).await;
        cx.update(|cx| {
            set(Updating::No, cx);
            match done {
                Ok(()) => workspace::restart(move |cx| start_new(&app, cx), cx),
                Err(why) => say("The update wasn't installed.", &format!("{why}\n\nNothing was changed: you still have v{VERSION}."), cx),
            }
        });
    })
    .detach();
}

/// Runs the installer the app came with for version `v`. On a Mac and Linux that swaps the
/// app; Windows can't replace one that's running, so there it only fetches and checks the
/// new one (`start_new` runs it).
async fn run_script(app: Installed, v: String) -> Result<(), String> {
    let mut cmd = if cfg!(windows) {
        let mut ps = raylith_connect::quiet_command("powershell");
        ps.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(&app.script).env("RAYLITH_INSTALL_DOWNLOAD", fetched());
        ps
    } else {
        let mut sh = std::process::Command::new("/bin/sh");
        sh.arg(&app.script).env("RAYLITH_INSTALL_DIR", &app.folder);
        if cfg!(target_os = "macos") {
            sh.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"); // only the tools macOS comes with
        }
        sh
    };
    cmd.env("RAYLITH_INSTALL_VERSION", v);
    let out = smol::process::Command::from(cmd).output().await.map_err(|e| format!("The installer couldn't start ({e})."))?;
    if out.status.success() { Ok(()) } else { Err(reason(&String::from_utf8_lossy(&out.stderr))) }
}

/// Where install.ps1 leaves the new version's setup.exe, and nothing else is.
fn fetched() -> PathBuf {
    std::env::temp_dir().join("raylith-update")
}

/// Leaves for the new version, which has the folders to open from `keep_open`.
fn start_new(app: &Installed, cx: &mut App) {
    if !cfg!(windows) {
        if cfg!(target_os = "linux") {
            cx.set_restart_path(app.exe.clone()); // else it's the old one's, which is gone
        }
        return cx.restart();
    }
    // the setup waits for this to close, and opens Raylith whether it worked or not
    let (pid, exe) = (std::process::id(), app.exe.display());
    let mut setup = std::process::Command::new(fetched().join("setup.exe"));
    setup.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).arg(format!("/waitfor={pid}")).arg(format!("/relaunch={exe}"));
    match setup.spawn() {
        Ok(_) => cx.quit(),
        Err(e) => say("The update wasn't installed.", &format!("Its installer couldn't start ({e})."), cx),
    }
}

/// Why the installer stopped, as a sentence.
fn reason(said: &str) -> String {
    let Some(why) = said.lines().rev().find_map(|l| l.strip_prefix(REFUSED)) else { return "The installer stopped without saying why.".into() };
    let mut letters = why.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Along the bottom of every window while an update downloads.
pub fn progress(cx: &App) -> Option<Div> {
    let Updating::Installing(v) = now(cx) else { return None };
    let card = h_flex()
        .debug_selector(|| "updating".into())
        .lift()
        .gap_2()
        .px_3()
        .py_2()
        .bg(theme::hex(theme::INK))
        .text_sm()
        .text_color(theme::hex(theme::WHITE))
        .child(motion::spinner(theme::hex(theme::WHITE), px(14.)))
        .child(format!("Downloading Raylith v{v}. It restarts when it's ready."));
    Some(h_flex().absolute().bottom(px(40.)).left_0().right_0().justify_center().child(card))
}

// ---- the same folders after a restart ----------------------------------------

/// A window to open again.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
struct Open {
    mode: Mode,
    host: String,
    root: String,
}

fn open_file() -> PathBuf {
    store::path().with_file_name("reopen.json")
}

/// Kept for the next start: each window's server ("" for this computer) and folder.
pub fn keep_open(windows: Vec<(String, String)>) {
    let all: Vec<Open> = windows.into_iter().take(REOPENED).map(|(host, root)| Open { mode: if host.is_empty() { Mode::Local } else { Mode::Ssh }, host, root }).collect();
    store::write(&open_file(), &all);
}

/// What was open when Raylith restarted itself, once.
pub fn take_open() -> Vec<Start> {
    let all: Vec<Open> = std::fs::read(open_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let _ = std::fs::remove_file(open_file());
    all.into_iter().take(REOPENED).map(|o| Start { mode: o.mode, host: o.host, root: o.root }).collect()
}

#[cfg(test)]
mod tests {
    // by name: gpui_kit has a `test` of its own
    use super::{Mode, Updating, answer, installed_at, is_newer, keep_open, now, reason, take_open, version_in};
    use std::path::Path;

    struct Blank;
    impl gpui_kit::Render for Blank {
        fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
            gpui_kit::div()
        }
    }

    fn app() -> gpui::TestAppContext {
        let mut cx = crate::testkit::ui_app();
        cx.add_window(|_, _| Blank);
        cx
    }

    fn told(newest: Option<&str>, have: &str, asked: bool) -> Option<(String, String)> {
        let cx = app();
        cx.update(|cx| answer(newest.map(str::to_string), have, asked, cx));
        cx.run_until_parked();
        cx.pending_prompt()
    }

    #[test]
    fn reads_the_version_from_where_github_sends_it() {
        assert_eq!(version_in("https://github.com/kaioker/raylith/releases/tag/v26.53.28\n").as_deref(), Some("26.53.28"));
        for other in ["", "https://github.com/kaioker/raylith/releases", "https://github.com/x/releases/tag/v1.2", "https://github.com/x/releases/tag/v1.2.3/../..", "https://github.com/x/releases/tag/v1.2.$(id)"] {
            assert_eq!(version_in(other), None, "{other}");
        }
    }

    #[test]
    fn newer_goes_by_number() {
        for (v, than) in [("26.53.10", "26.53.9"), ("27.01.01", "26.53.28"), ("26.53.09", "26.53.8")] {
            assert!(is_newer(v, than) && !is_newer(than, v), "{v} {than}");
        }
        assert!(!is_newer("26.53.28", "26.53.28") && !is_newer("26.53.28", "dev"));
    }

    #[test]
    fn a_start_only_speaks_up_for_an_update() {
        assert_eq!(told(Some("26.53.28"), "26.53.28", false), None);
        assert_eq!(told(None, "26.53.28", false), None, "offline isn't worth a dialog");
        let (title, detail) = told(Some("26.53.29"), "26.53.28", false).expect("an offer");
        assert!(title.contains("v26.53.29") && detail.contains("v26.53.28"), "{title} {detail}");
    }

    #[test]
    fn the_menu_always_gets_an_answer() {
        for (newest, have, says) in [(Some("26.53.28"), "26.53.28", "up to date"), (None, "26.53.28", "Couldn't check"), (Some("26.53.28"), "dev", "development build"), (Some("26.53.29"), "26.53.28", "is available")] {
            let (title, _) = told(newest, have, true).expect("an answer");
            assert!(title.contains(says), "{title}");
        }
    }

    #[test]
    fn later_leaves_it_be_and_it_can_be_asked_again() {
        let cx = app();
        cx.update(|cx| answer(Some("26.53.29".into()), "26.53.28", false, cx));
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| now(cx)), Updating::Asking);
        cx.simulate_prompt_answer("Later");
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| now(cx)), Updating::No);
    }

    #[test]
    fn only_an_installed_app_replaces_itself() {
        let at = |os: &str, p: &str| installed_at(Path::new(p), os).map(|i| (i.folder, i.script));
        let both = |folder: &str, script: &str| Some((folder.into(), script.into()));
        assert_eq!(at("macos", "/Applications/Raylith Editor.app/Contents/MacOS/raylith"), both("/Applications", "/Applications/Raylith Editor.app/Contents/Resources/install.sh"));
        assert_eq!(at("linux", "/home/ann/.local/share/raylith-editor/raylith"), both("/home/ann/.local/share", "/home/ann/.local/share/raylith-editor/install.sh"));
        assert_eq!(at("windows", "/Programs/Raylith Editor/raylith.exe"), both("/Programs", "/Programs/Raylith Editor/install.ps1"));
        for other in ["/src/raylith/native/target/debug/raylith", "/Applications/Other.app/Contents/MacOS/raylith", "/private/var/x/AppTranslocation/1/d/Raylith Editor.app/Contents/MacOS/raylith", "raylith"] {
            assert_eq!(at("macos", other), None, "{other}");
        }
        for other in ["/src/raylith/native/target/debug/raylith", "/home/ann/raylith-26.53.30-linux-amd64/raylith", "raylith"] {
            assert_eq!(at("linux", other), None, "{other}");
        }
    }

    #[test]
    fn says_why_the_installer_stopped() {
        assert_eq!(reason("curl: (22) 404\nRaylith wasn't installed: the download didn't finish.\n"), "The download didn't finish.");
        assert!(reason("sh: gone").contains("without saying why"));
    }

    #[test]
    fn the_folders_come_back_once() {
        assert!(take_open().is_empty());
        keep_open(vec![("devbox".into(), "/srv/site".into()), (String::new(), "/home/ann/x".into())]);
        let back: Vec<_> = take_open().into_iter().map(|s| (s.mode, s.host, s.root)).collect();
        assert_eq!(back, [(Mode::Ssh, "devbox".into(), "/srv/site".into()), (Mode::Local, String::new(), "/home/ann/x".into())]);
        assert!(take_open().is_empty(), "again and again");
    }
    #[test]
    #[ignore]
    fn shots_updating() {
        use crate::testkit::shots;
        let mut cx = shots::app();
        let w = cx.open_window(gpui::size(gpui::px(1100.), gpui::px(700.)), |window, cx| gpui_kit::AppContext::new(cx, |cx| crate::Shell::new(None, window, cx))).expect("window");
        cx.update(|cx| super::set(Updating::Installing("26.53.29".into()), cx));
        shots::save(&mut cx, w.into(), "updating");
    }
}
