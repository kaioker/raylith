//! Messages not sent yet, kept on this computer so closing the window doesn't lose
//! them: a file each in drafts/, beside state.json, that only you can read. They never
//! go to the server before you send them.

use crate::agent::Draft;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// One nobody came back for goes after this long.
const KEPT_FOR: Duration = Duration::from_secs(90 * 24 * 3600);

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Saved {
    pub server: String,
    pub root: String,
    /// Claude's own name for the conversation: raylithd's is new each time it starts
    pub claude_id: String,
    /// when it was written, in seconds since 1970: `keep` sets it
    pub at: u64,
    /// its tab was closed: it waits for its conversation to be opened again
    pub closed: bool,
    pub draft: Draft,
}

impl Saved {
    /// It was written in this conversation.
    pub fn is_for(&self, sid: &str, claude_id: &str) -> bool {
        self.draft.sid() == Some(sid) || (!claude_id.is_empty() && self.claude_id == claude_id)
    }
}

/// The files whose message is in a box on screen.
#[derive(Default)]
struct Open(HashSet<String>);
impl Global for Open {}

fn dir() -> PathBuf {
    crate::store::path().with_file_name("drafts")
}

fn file(id: &str) -> PathBuf {
    dir().join(format!("{id}.json"))
}

fn now() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

/// A name no other draft has, in another Raylith either.
fn new_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("{:x}-{:x}-{:x}", now().as_micros(), std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Writes `saved` to its file, `id`'s or a new one, which is its box's from now on. None
/// when it couldn't: then what was there before still is.
pub fn keep(id: Option<&str>, mut saved: Saved, cx: &mut App) -> Option<String> {
    let id = id.map_or_else(new_id, str::to_string);
    saved.at = now().as_secs();
    if !crate::store::write_private(&file(&id), &saved) {
        return None;
    }
    cx.default_global::<Open>().0.insert(id.clone());
    Some(id)
}

/// Its box is gone, and the message stays.
pub fn put_down(id: &str, cx: &mut App) {
    cx.default_global::<Open>().0.remove(id);
}

/// It's been sent, or is in another box now.
pub fn drop_it(id: &str, cx: &mut App) {
    put_down(id, cx);
    let _ = std::fs::remove_file(file(id)); // gone already is as good
}

/// The messages kept for a project that aren't in a box, oldest first.
pub fn waiting(server: &str, root: &str, cx: &App) -> Vec<(String, Saved)> {
    let open = cx.try_global::<Open>();
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(id) = name.strip_suffix(".json") else { continue };
        if open.is_some_and(|o| o.0.contains(id)) {
            continue;
        }
        let Some(saved) = std::fs::read(entry.path()).ok().and_then(|b| serde_json::from_slice::<Saved>(&b).ok()) else { continue };
        if now().as_secs().saturating_sub(saved.at) > KEPT_FOR.as_secs() {
            let _ = std::fs::remove_file(entry.path()); // tried again next time
        } else if saved.server == server && saved.root == root {
            found.push((id.to_string(), saved));
        }
    }
    found.sort_by_key(|(id, s)| (s.at, id.clone()));
    found
}

#[cfg(test)]
mod tests {
    // by name: gpui has a `test` of its own
    use super::{Draft, KEPT_FOR, PathBuf, Saved, dir, file, keep, now, put_down, waiting};

    #[test]
    fn a_draft_is_yours_alone_and_its_projects_alone() {
        let cx = gpui::TestAppContext::single();
        let saved = |root: &str| Saved { server: "cedar".into(), root: root.into(), ..Default::default() };
        let id = cx.update(|cx| keep(None, saved("/srv/one"), cx)).expect("written");
        cx.update(|cx| keep(None, saved("/srv/two"), cx)).expect("written");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |p: PathBuf| std::fs::metadata(p).expect("there").permissions().mode() & 0o777;
            assert_eq!((mode(file(&id)), mode(dir())), (0o600, 0o700), "others can read it");
        }
        let found = |root: &str| cx.update(|cx| waiting("cedar", root, cx).into_iter().map(|(id, _)| id).collect::<Vec<_>>());
        assert!(found("/srv/one").is_empty(), "it's in a box on screen");
        cx.update(|cx| put_down(&id, cx));
        assert_eq!(found("/srv/one"), std::slice::from_ref(&id));
        assert!(found("/srv/three").is_empty());
        // the helper has started again since: only Claude's name for it is the same
        let of = Saved { claude_id: "c1".into(), draft: Draft::of("s1".into()), ..Default::default() };
        assert!(of.is_for("s1", "") && of.is_for("s9", "c1") && !of.is_for("s9", "c2") && !of.is_for("s9", ""));
        assert!(!Saved::default().is_for("s9", ""), "a new conversation's isn't another's");
        // nobody came back for it
        let old = Saved { at: now().as_secs() - KEPT_FOR.as_secs() - 60, ..saved("/srv/one") };
        assert!(crate::store::write_private(&file(&id), &old));
        assert!(found("/srv/one").is_empty() && !file(&id).exists(), "it stayed for good");
    }
}
