//! What Raylith remembers between runs (the web client kept it in localStorage):
//! folders connected to before ("mount points"), the last host and folder, and
//! collapsed host groups. One JSON file in the platform's config folder.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Ssh,
    Local,
}

/// A folder connected to before, on a host or this computer.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Recent {
    pub mode: Mode,
    pub host: String, // "" for this computer
    pub root: String, // absolute path, as raylithd resolved it
    pub at: u64,      // last connected, ms since 1970
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct Store {
    pub recent: Vec<Recent>,
    pub last_mode: Option<Mode>,
    pub last_host: String,
    pub last_folder: String,
    pub collapsed_groups: Vec<String>,
}

#[cfg(not(test))]
pub fn path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("Raylith").join("state.json")
}

/// Tests never touch the real file, nor each other's: they run side by side, each on
/// a thread of its own, so each thread has a folder (colors.json is in it too).
#[cfg(test)]
pub fn path() -> PathBuf {
    let run = std::env::temp_dir().join(format!("raylith-test-state-{}", std::process::id()));
    run.join(format!("{:?}", std::thread::current().id())).join("state.json")
}

impl Store {
    pub fn load() -> Store {
        std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        write(&path(), self);
    }

    /// Puts `r` first; one entry per folder (`/srv/site` and `/srv/site/` are one).
    pub fn remember(&mut self, mut r: Recent) {
        r.root = trim_slash(&r.root);
        self.recent.retain(|x| !(x.mode == r.mode && x.host == r.host && trim_slash(&x.root) == r.root));
        self.recent.insert(0, r);
        // a shortcut list, not only the latest: folders brought in from elsewhere stay too
        self.recent.truncate(1000);
    }

    pub fn forget(&mut self, mode: &Mode, host: &str, root: &str) {
        self.recent.retain(|x| !(&x.mode == mode && x.host == host && x.root == root));
    }

    pub fn folders_for(&self, mode: &Mode, host: &str) -> Vec<&Recent> {
        self.recent.iter().filter(|r| &r.mode == mode && r.host == host).collect()
    }
}

/// Writes `v` as JSON: to a temporary file, then a rename, so a crash never leaves half a file.
pub fn write(p: &std::path::Path, v: &impl Serialize) {
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = p.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(v).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, p);
    }
}

pub fn trim_slash(s: &str) -> String {
    let t = s.trim_end_matches(['/', '\\']);
    if t.is_empty() { s.chars().take(1).collect() } else { t.to_string() }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{Store, path};

    #[test]
    fn a_test_keeps_its_files_when_another_deletes_its_own() {
        Store { last_host: "mine".into(), ..Default::default() }.save();
        let other = std::thread::spawn(|| {
            Store { last_host: "other".into(), ..Default::default() }.save();
            let _ = std::fs::remove_dir_all(path().parent().expect("dir"));
        });
        other.join().expect("the other test");
        assert_eq!(Store::load().last_host, "mine");
    }
}
