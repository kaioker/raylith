//! What Raylith remembers between runs (the web client kept it in localStorage):
//! folders connected to before ("mount points"), the last host and folder, and
//! collapsed host groups. One JSON file in the platform's config folder.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
    /// where each host in the ssh config is, by its name there: how one is known again
    /// under another name. Those gone from the config stay, until they turn up
    pub hosts: BTreeMap<String, Address>,
}

/// Where a host is, as the ssh config has it.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Address {
    pub host: String,
    pub port: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub user: String,
}

impl Address {
    pub fn of(h: &raylith_connect::ssh_config::SshHost) -> Address {
        Address {
            host: h.hostname.as_ref().unwrap_or(&h.alias).to_lowercase(), // as ssh does without a HostName
            port: h.port.clone().unwrap_or_else(|| "22".into()),
            user: h.user.clone().unwrap_or_default(),
        }
    }

    /// What was typed for a host that isn't in the ssh config: host or user@host,
    /// or ssh://user@host:port.
    fn typed(name: &str) -> Address {
        let (url, rest) = name.strip_prefix("ssh://").map_or((false, name), |r| (true, r.trim_end_matches('/')));
        let (user, at) = rest.rsplit_once('@').unwrap_or(("", rest));
        // only an address of that kind has a port in it: elsewhere it's part of an IPv6 one
        let (host, port) = at.rsplit_once(':').filter(|(_, p)| url && p.parse::<u16>().is_ok()).unwrap_or((at, "22"));
        Address { host: host.trim_matches(['[', ']']).to_lowercase(), port: port.into(), user: user.into() }
    }

    /// Host `name` of the ssh config, at `now`, is what this was typed for.
    fn means(&self, name: &str, now: &Address) -> bool {
        let there = (&self.host, &self.port) == (&now.host, &now.port) || name.to_lowercase() == self.host;
        // logging in as someone else is another matter; with nobody named, it's the same machine
        there && (self.user.is_empty() || self.user == now.user)
    }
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

    /// The ssh config names these hosts now. Gives those that go by another name than
    /// before, (old, new): one that's gone, where a single host has its address now, and
    /// one typed by hand that has a host of its own now.
    pub fn see_hosts(&mut self, now: &BTreeMap<String, Address>) -> Vec<(String, String)> {
        let mut renamed = Vec::new();
        let gone = self.hosts.iter().filter(|(name, _)| !now.contains_key(*name)).map(|(name, was)| (name.clone(), was.clone(), false));
        let used = self.recent.iter().filter(|r| r.mode == Mode::Ssh).map(|r| &r.host).chain([&self.last_host]);
        let typed: std::collections::BTreeSet<_> = used.filter(|name| !name.is_empty() && !now.contains_key(*name) && !self.hosts.contains_key(*name)).collect();
        for (old, was, typed) in gone.chain(typed.into_iter().map(|name| (name.clone(), Address::typed(name), true))) {
            let there: Vec<_> = now.iter().filter(|(name, a)| if typed { was.means(name, a) } else { (&a.host, &a.port) == (&was.host, &was.port) }).collect();
            // several names for one machine: the one with the same user
            let new = match there[..] {
                [one] => Some(one),
                _ => {
                    let mut same = there.into_iter().filter(|(_, a)| a.user == was.user);
                    same.next().filter(|_| same.next().is_none())
                }
            };
            if let Some((new, _)) = new {
                renamed.push((old, new.clone()));
            }
        }
        for (old, new) in &renamed {
            self.rename_host(old, new);
        }
        self.hosts.extend(now.iter().map(|(n, a)| (n.clone(), a.clone())));
        renamed
    }

    /// What's kept under host `old` goes to `new`, with what's already there.
    pub fn rename_host(&mut self, old: &str, new: &str) {
        let mut seen = std::collections::HashSet::new();
        for r in self.recent.iter_mut().filter(|r| r.mode == Mode::Ssh && r.host == old) {
            r.host = new.to_string();
        }
        self.recent.retain(|r| r.host != new || r.mode != Mode::Ssh || seen.insert(trim_slash(&r.root)));
        if self.last_host == old {
            self.last_host = new.to_string();
        }
        self.hosts.remove(old);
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

/// As [`write`], for your eyes only: the file, and the folder it's in. False when it couldn't.
#[must_use]
pub fn write_private(p: &std::path::Path, v: &impl Serialize) -> bool {
    use std::io::Write as _;
    let Some(dir) = p.parent() else { return false };
    let (mut folder, mut file) = (std::fs::DirBuilder::new(), std::fs::OpenOptions::new());
    folder.recursive(true);
    file.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
        folder.mode(0o700);
        file.mode(0o600);
    }
    let tmp = p.with_extension("json.tmp");
    let Ok(json) = serde_json::to_vec(v) else { return false };
    let wrote = folder.create(dir).and_then(|()| file.open(&tmp)).and_then(|mut f| f.write_all(&json));
    wrote.and_then(|()| std::fs::rename(&tmp, p)).is_ok()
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
    use super::{Address, Mode, Recent, Store, path};
    use std::collections::BTreeMap;

    fn hosts(list: &[(&str, &str, &str)]) -> BTreeMap<String, Address> {
        list.iter().map(|(name, host, user)| (name.to_string(), Address { host: host.to_string(), port: "22".into(), user: user.to_string() })).collect()
    }

    #[test]
    fn folders_follow_a_renamed_host() {
        let mut s = Store { last_host: "old".into(), ..Default::default() };
        for (host, root) in [("old", "/srv/a"), ("old", "/srv/b"), ("other", "/srv/a")] {
            s.remember(Recent { mode: Mode::Ssh, host: host.into(), root: root.into(), at: 1 });
        }
        assert!(s.see_hosts(&hosts(&[("old", "10.0.0.1", "me"), ("other", "10.0.0.2", "me")])).is_empty());
        // a folder opened under the new name already isn't listed twice
        s.remember(Recent { mode: Mode::Ssh, host: "new".into(), root: "/srv/a/".into(), at: 2 });
        let now = hosts(&[("new", "10.0.0.1", "me"), ("other", "10.0.0.2", "me")]);
        assert_eq!(s.see_hosts(&now), [("old".to_string(), "new".to_string())]);
        assert_eq!(s.folders_for(&Mode::Ssh, "new").len(), 2);
        assert!(s.folders_for(&Mode::Ssh, "old").is_empty() && s.folders_for(&Mode::Ssh, "other").len() == 1);
        assert_eq!(s.last_host, "new");
        assert!(s.see_hosts(&now).is_empty(), "once is enough");
    }

    /// What was typed moves to the host made for it.
    #[test]
    fn a_typed_host_goes_to_the_one_made_for_it() {
        let after = |typed: &str, now: &[(&str, &str, &str)]| {
            let mut s = Store::default();
            s.remember(Recent { mode: Mode::Ssh, host: typed.into(), root: "/srv/a".into(), at: 1 });
            s.see_hosts(&hosts(now));
            s.recent[0].host.clone()
        };
        let made = [("web", "web.example.com", "root"), ("db", "10.0.0.5", "me")];
        for (typed, host) in [
            ("root@web.example.com", "web"),
            ("Web.Example.com", "web"),
            ("WEB", "web"),
            ("root@web", "web"),
            ("10.0.0.5", "db"),
            ("ssh://me@10.0.0.5:22/", "db"),
            // someone else there, another port, another machine: left alone
            ("me@web.example.com", "me@web.example.com"),
            ("ssh://me@10.0.0.5:2222", "ssh://me@10.0.0.5:2222"),
            ("10.0.0.55", "10.0.0.55"),
            ("fe80::22", "fe80::22"),
        ] {
            assert_eq!(after(typed, &made), host, "{typed}");
        }
        let two = [("a", "10.0.0.5", "me"), ("b", "10.0.0.5", "root")];
        assert_eq!((after("10.0.0.5", &two), after("root@10.0.0.5", &two)), ("10.0.0.5".into(), "b".into()), "which one, unless it says");
    }

    #[test]
    fn a_host_is_only_renamed_when_its_clear_which_it_is() {
        let was = hosts(&[("old", "10.0.0.1", "me")]);
        let after = |now: &[(&str, &str, &str)]| Store { hosts: was.clone(), ..Default::default() }.see_hosts(&hosts(now));
        assert!(after(&[]).is_empty(), "a config that can't be read renames nothing");
        assert!(after(&[("new", "10.0.0.9", "me")]).is_empty(), "that's another machine");
        assert!(after(&[("a", "10.0.0.1", "me"), ("b", "10.0.0.1", "me")]).is_empty(), "either could be it");
        assert_eq!(after(&[("a", "10.0.0.1", "root"), ("b", "10.0.0.1", "me")]), [("old".to_string(), "b".to_string())]);
        // gone for a while, then back under another name
        let mut s = Store { hosts: was.clone(), ..Default::default() };
        s.see_hosts(&hosts(&[]));
        assert_eq!(s.see_hosts(&hosts(&[("new", "10.0.0.1", "me")])).len(), 1);
    }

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
