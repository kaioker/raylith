//! Quitting: asks once, for every window, when files have unsaved changes, and
//! stops the prompts still running where the settings say leaving does (leave.rs).

use super::*;

/// How many files the question names.
const NAMED: usize = 5;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(super) enum Quitting {
    #[default]
    No,
    /// the question is up: another ⌘Q doesn't ask again
    Asking,
    Going,
}
impl Global for Quitting {}

/// ⌘Q and the menu's Quit.
pub fn quit(cx: &mut App) {
    if *cx.default_global::<Quitting>() != Quitting::No {
        return;
    }
    cx.set_global(Quitting::Asking);
    // not right now: the window the key was pressed in is busy with it
    cx.spawn(async move |cx| {
        let answer = cx.update(ask);
        if let Some(answer) = answer
            && answer.await != Ok(0)
        {
            cx.update(|cx| cx.set_global(Quitting::No));
            return;
        }
        cx.update(|cx| cx.set_global(Quitting::Going));
        for stopping in cx.update(stop_prompts) {
            stopping.await;
        }
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// Asks in a window with unsaved files, the front one if it has any; None when nothing's unsaved.
fn ask(cx: &mut App) -> Option<futures::channel::oneshot::Receiver<usize>> {
    let front = cx.active_window();
    let (mut names, mut windows) = (Vec::new(), Vec::new());
    for (window, ws) in carry::windows(cx) {
        let unsaved = ws.read(cx).unsaved(cx);
        if !unsaved.is_empty() {
            names.extend(unsaved);
            windows.push(window);
        }
    }
    windows.sort_by_key(|w| Some(*w) != front);
    let title = if names.len() == 1 { "1 file has unsaved changes.".into() } else { format!("{} files have unsaved changes.", names.len()) };
    let detail = format!("{}\n\nQuit anyway? Your changes will be lost.", listed(&names));
    windows.into_iter().find_map(|w| {
        w.update(cx, |_, window, cx| {
            window.activate_window();
            window.prompt(PromptLevel::Warning, &title, Some(&detail), &["Quit", "Cancel"], cx)
        })
        .ok() // that window just closed: the next one asks
    })
}

/// The first few names, and how many more.
fn listed(names: &[String]) -> String {
    let first = names.iter().take(NAMED).map(String::as_str).collect::<Vec<_>>().join(", ");
    if names.len() > NAMED { format!("{first} and {} more", names.len() - NAMED) } else { first }
}

/// Each server's prompts stopping, where that's the setting; all at once.
fn stop_prompts(cx: &mut App) -> Vec<Task<()>> {
    let all: Vec<_> = carry::windows(cx).into_iter().map(|(_, ws)| ws).filter(|ws| ws.read(cx).stops_prompts(cx)).collect();
    all.into_iter().map(|ws| ws.read(cx).rpc.clone()).map(|rpc| cx.background_spawn(leave::stop_running(rpc))).collect()
}

impl Workspace {
    fn unsaved(&self, cx: &App) -> Vec<String> {
        (0..self.tabs.len()).filter(|i| self.tabs[*i].dirty).map(|i| self.title(i, cx)).collect()
    }
}
