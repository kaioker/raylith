//! What runs on a host is the raylithd this app shipped, whatever is lying in the
//! project: the whole install, against a stand-in `ssh` that runs its command here.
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
    project: PathBuf,
}

impl Host {
    fn file(&self, name: &str) -> PathBuf {
        self.project.join(".raylith").join(name)
    }
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.file(name)).unwrap_or_default()
    }
    fn install(&self) -> (Result<Installed, String>, bool) {
        let uploaded = std::cell::Cell::new(false);
        let i = ensure(&self.dir.join("remote"), &|s| uploaded.set(uploaded.get() || s.starts_with("Installing")), "web", self.project.to_str().unwrap());
        (i, uploaded.get())
    }
    fn stop(&self) {
        if let Some(pid) = self.read("daemon.json").split("\"pid\":").nth(1).and_then(|s| s.split(',').next().map(String::from)) {
            let _ = Command::new("pkill").args(["-P", &pid]).status();
            let _ = Command::new("kill").arg(&pid).status();
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn host() -> Host {
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("raylith-fingerprint-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (bin, remote, project) = (dir.join("bin"), dir.join("remote"), dir.join("my site"));
    for d in [&bin, &remote, &project] {
        std::fs::create_dir_all(d).unwrap();
    }
    // no shared connection to ask about; anything else is run here
    script(&bin.join("ssh"), "#!/bin/sh\nfor a in \"$@\"; do [ \"$a\" = -O ] && exit 1; [ \"$a\" = -G ] && exit 1; last=$a; done\nexec sh -c \"$last\"\n");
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
    Host { dir, project }
}

#[test]
fn only_the_shipped_daemon_runs() {
    let h = host();
    let quiet = |_: String| {};
    let (i, uploaded) = h.install();
    let i = i.unwrap();
    assert!(uploaded && h.read("raylithd") == DAEMON);
    assert_eq!(std::fs::metadata(h.file("")).unwrap().permissions().mode() & 0o777, 0o700, "others can get at it");
    let version = h.read("version");
    assert!(!version.is_empty(), "the version's still written");

    // there already: nothing's uploaded, whatever the version file says
    std::fs::write(h.file("version"), "something else").unwrap();
    assert!(!h.install().1, "it went by the version file");
    std::fs::write(h.file("version"), &version).unwrap();

    // swapped, with the version left alone: replaced before anything runs
    script(&h.file("raylithd"), PLANTED);
    assert!(h.install().1, "a swapped raylithd was kept");
    assert_eq!(h.read("raylithd"), DAEMON);

    // swapped after that check: not started
    script(&h.file("raylithd"), PLANTED);
    let e = start_or_reuse(&quiet, "web", &i).err().expect("it started a swapped raylithd");
    assert!(e.contains("not the one Raylith installed"), "{e}");
    assert!(!h.file("PLANTED-RAN").exists(), "the swapped one ran");

    // put right, it starts, and the next connect finds it running
    h.install().0.unwrap();
    assert_eq!(start_or_reuse(&quiet, "web", &i).unwrap().token, "t");
    assert_eq!(h.read("ours").lines().count(), 1);
    start_or_reuse(&quiet, "web", &i).unwrap();
    assert_eq!(h.read("ours").lines().count(), 1, "started again though it was running");

    // one started from another build is replaced
    let state = h.read("daemon.json").replace(&i.sha, "an-older-build");
    std::fs::write(h.file("daemon.json"), state).unwrap();
    start_or_reuse(&quiet, "web", &i).unwrap();
    assert_eq!(h.read("ours").lines().count(), 2, "an outdated one was kept");
}
