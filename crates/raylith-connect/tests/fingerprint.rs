//! What runs on a host is the raylithd this app shipped, from a folder only its account
//! can open, whatever is lying in the project: the whole install, against a stand-in
//! `ssh` that runs its command here, with a home folder of its own.
#![cfg(unix)]

use raylith_connect::install::{ensure, start_or_reuse, Installed};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A raylithd that says it ran, and answers as the real one does. `sleep`s on as a
/// process with raylithd in its name, so it counts as running.
const DAEMON: &str = r#"#!/bin/sh
echo ran >> "$(dirname "$0")/ours"
root=$2; state=$6; tag=$8
sh -c 'sleep 60; : raylithd' >/dev/null 2>&1 &
printf '{"pid":%s,"addr":"127.0.0.1:1","token":"t","tag":"%s"}\n' $! "$tag" > "$state"
printf '{"addr":"127.0.0.1:1","token":"t","root":"%s"}\n' "$root"
"#;
const PLANTED: &str = "#!/bin/sh\ntouch \"$(dirname \"$0\")/PLANTED-RAN\"\n";

fn script(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Host {
    dir: PathBuf,
    project: PathBuf, // /srv/my site
    base: PathBuf,    // ~/.raylith
}

impl Host {
    fn own(&self, name: &str) -> PathBuf {
        std::fs::read_dir(self.base.join("projects")).unwrap().next().unwrap().unwrap().path().join(name)
    }
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.own(name)).unwrap_or_default()
    }
    fn program(&self) -> PathBuf {
        self.base.join("raylithd")
    }
    fn install(&self) -> (Result<Installed, String>, bool) {
        let uploaded = std::cell::Cell::new(false);
        let i = ensure(&self.dir.join("remote"), &|s| uploaded.set(uploaded.get() || s.starts_with("Installing")), "web", self.project.to_str().unwrap());
        (i, uploaded.get())
    }
    /// How often ours was started.
    fn starts(&self) -> usize {
        std::fs::read_to_string(self.base.join("ours")).unwrap_or_default().lines().count()
    }
    /// An install as older versions left it, with a daemon running from it.
    fn old_install(&self, busy: bool) -> std::process::Child {
        let old = self.project.join(".raylith");
        for d in ["trash/2026-01-01_00-00-00.000", "attachments/1"] {
            std::fs::create_dir_all(old.join(d)).unwrap();
        }
        for f in [".gitignore", "raylithd", "version", "daemon.log", "open.json", "trash/2026-01-01_00-00-00.000/gone.txt", "attachments/1/notes.txt"] {
            std::fs::write(old.join(f), "old").unwrap();
        }
        let state = old.join("daemon.json");
        let mut daemon = Command::new("sh");
        daemon.args(["-c", "sleep 60; :", "/x/raylithd", "-root"]).arg(&self.project).args(["-listen", "127.0.0.1:0", "-state"]).arg(&state).args(["-tag", "old", "-idle-exit", "24h"]);
        let child = daemon.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        std::fs::write(&state, format!("{{\"pid\":{},\"addr\":\"127.0.0.1:2\",\"token\":\"old\",\"tag\":\"old\",\"busy\":{busy}}}\n", child.id())).unwrap();
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o600)).unwrap();
        child
    }
}

fn mode(p: &Path) -> u32 {
    std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o777
}

/// Ends the stand-in daemon noted in `state`.
fn stop(state: &str) {
    if let Some(pid) = state.split("\"pid\":").nth(1).and_then(|s| s.split(',').next()) {
        let _ = Command::new("pkill").args(["-P", pid]).status();
        let _ = Command::new("kill").arg(pid).status();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = Command::new("pkill").args(["-f", &format!("{}.*raylithd|raylithd.*{}", self.dir.display(), self.dir.display())]).status();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn host() -> Host {
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("raylith-fingerprint-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (bin, remote, home) = (dir.join("bin"), dir.join("remote"), dir.join("home"));
    let project = dir.join("srv/my site");
    for d in [&bin, &remote, &home, &project] {
        std::fs::create_dir_all(d).unwrap();
    }
    // no shared connection to ask about; anything else is run here
    script(&bin.join("ssh"), &format!("#!/bin/sh\nfor a in \"$@\"; do [ \"$a\" = -O ] && exit 1; [ \"$a\" = -G ] && exit 1; last=$a; done\nHOME='{}'; export HOME; exec sh -c \"$last\"\n", home.display()));
    // SAFETY: this file's one test runs alone in its process, and nothing's started yet
    unsafe { std::env::set_var("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap())) };
    for os in ["linux", "darwin", "freebsd"] {
        for arch in ["amd64", "arm64"] {
            let out = std::fs::File::create(remote.join(format!("raylithd-{os}-{arch}.gz"))).unwrap();
            let mut gz = Command::new("gzip").arg("-c").stdin(Stdio::piped()).stdout(out).spawn().unwrap();
            gz.stdin.take().unwrap().write_all(DAEMON.as_bytes()).unwrap();
            assert!(gz.wait().unwrap().success());
        }
    }
    Host { base: home.join(".raylith"), dir, project }
}

#[test]
fn only_the_shipped_daemon_runs_from_a_private_folder() {
    let h = host();
    let quiet = |_: String| {};
    let (i, uploaded) = h.install();
    let i = i.unwrap();
    assert_eq!(Path::new(&i.base), h.base, "not in the home folder");
    assert!(uploaded && std::fs::read_to_string(h.program()).unwrap() == DAEMON);
    assert_eq!((mode(&h.base), mode(&h.program())), (0o700, 0o700), "others can get at it");
    assert!(std::fs::read_to_string(h.base.join("README")).unwrap().contains("projects/"));
    let version = h.base.join("version");
    let had = std::fs::read_to_string(&version).unwrap();

    // there already: nothing's uploaded, whatever the version file says
    std::fs::write(&version, "something else").unwrap();
    assert!(!h.install().1, "it went by the version file");
    std::fs::write(&version, had).unwrap();

    // swapped, with the version left alone: replaced before anything runs
    script(&h.program(), PLANTED);
    assert!(h.install().1, "a swapped raylithd was kept");
    assert_eq!(std::fs::read_to_string(h.program()).unwrap(), DAEMON);

    // swapped after that check: not started
    script(&h.program(), PLANTED);
    let e = start_or_reuse(&quiet, "web", &i).err().expect("it started a swapped raylithd");
    assert!(e.contains("not the one Raylith installed"), "{e}");
    assert!(!h.base.join("PLANTED-RAN").exists(), "the swapped one ran");
    h.install().0.unwrap();

    // an older version's daemon, busy: kept, and connected to
    let mut old = h.old_install(true);
    assert_eq!(start_or_reuse(&quiet, "web", &i).unwrap().token, "old");
    assert!(old.try_wait().unwrap().is_none(), "a busy daemon was stopped");
    assert!(h.project.join(".raylith/raylithd").exists(), "its files went while it runs");
    // busy, but others can write its daemon.json: not trusted, and left to finish
    let state = h.project.join(".raylith/daemon.json");
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o664)).unwrap();
    assert_eq!(start_or_reuse(&quiet, "web", &i).unwrap().token, "t");
    assert!(old.try_wait().unwrap().is_none(), "a busy daemon was stopped");
    assert_eq!(h.starts(), 1);
    // idle by the next connect: stopped and cleared up, and the new one's left alone
    let clean = || {
        let mut left: Vec<_> = std::fs::read_dir(h.project.join(".raylith")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [".gitignore", "attachments", "trash"]); // raylithd sees to these
    };
    std::fs::write(&state, "{\"pid\":1,\"busy\":false}").unwrap();
    let reaper = std::thread::spawn(move || old.wait()); // or it stays as a zombie
    assert_eq!(start_or_reuse(&quiet, "web", &i).unwrap().token, "t");
    reaper.join().unwrap().unwrap();
    assert_eq!(h.starts(), 1, "the new one was stopped");
    clean();
    for moved in ["daemon.log", "open.json"] {
        assert_eq!(h.read(moved), "old", "{moved} didn't move");
    }
    stop(&h.read("daemon.json"));
    std::thread::sleep(std::time::Duration::from_millis(300));
    // an older version was used again, from another computer: the same, though there's a log by now
    let mut old = h.old_install(false);
    let reaper = std::thread::spawn(move || old.wait());
    assert_eq!(start_or_reuse(&quiet, "web", &i).unwrap().token, "t");
    reaper.join().unwrap().unwrap();
    clean();
    assert_eq!(h.read("folder").trim(), h.project.to_str().unwrap());

    // the next connect finds it running
    assert_eq!(h.starts(), 2);
    start_or_reuse(&quiet, "web", &i).unwrap();
    assert_eq!(h.starts(), 2, "started again though it was running");

    // one started from another build is replaced
    std::fs::write(h.own("daemon.json"), h.read("daemon.json").replace(&i.sha, "an-older-build")).unwrap();
    start_or_reuse(&quiet, "web", &i).unwrap();
    assert_eq!(h.starts(), 3, "an outdated one was kept");

    // opened up to others: closed again on the next connect
    for p in [&h.base, &h.base.join("projects"), &h.own("")] {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o775)).unwrap();
    }
    start_or_reuse(&quiet, "web", &i).unwrap();
    assert_eq!((mode(&h.base), mode(&h.base.join("projects")), mode(&h.own(""))), (0o700, 0o700, 0o700));

    // a link where the folder was: nothing runs from it
    stop(&h.read("daemon.json"));
    let aside = h.dir.join("aside");
    std::fs::rename(&h.base, &aside).unwrap();
    std::os::unix::fs::symlink(&aside, &h.base).unwrap();
    let e = start_or_reuse(&quiet, "web", &i).err().expect("it ran from behind a link");
    assert!(e.contains("real folder"), "{e}");
}
