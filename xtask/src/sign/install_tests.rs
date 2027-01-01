use super::*;
use std::path::PathBuf;
#[cfg(unix)]
use std::process::Output;

struct Releases {
    dir: PathBuf,
    key: Vec<u8>,
}

impl Drop for Releases {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// What the installers need to be told to download from `dir` and not GitHub.
fn url(dir: &Path) -> String {
    let path = dir.display().to_string().replace('\\', "/");
    format!("file://{}{path}", if path.starts_with('/') { "" } else { "/" })
}

impl Releases {
    /// A folder for releases, and `installer` with our key that looks there and not at `from`.
    fn new(name: &str, script: &str, from: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("raylith-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("apps")).expect("folder");
        let key = pipe(OPENSSL, &["ecparam", "-genkey", "-name", "prime256v1", "-noout"], b"").expect("key");
        let text = with_key(&installer(script).expect("installer"), &public(&key).expect("public")).expect("a place for the key");
        assert_eq!(text.matches(from).count(), 1, "where {script} downloads from");
        fs::write(dir.join(script), text.replace(from, &url(&dir))).expect("script");
        Self { dir, key }
    }

    fn at(&self, ver: &str) -> PathBuf {
        let at = self.dir.join("download").join(format!("v{ver}"));
        fs::create_dir_all(&at).expect("folder");
        at
    }
}

#[cfg(unix)]
mod unix {
    use super::*;

    const FROM: &str = "https://github.com/$repo/releases";

    fn sh(script: &str, dir: &Path) {
        let ok = Command::new("/bin/sh").args(["-euc", script]).current_dir(dir).status().expect("sh").success();
        assert!(ok, "{script}");
    }

    const SUMS: &str = "if command -v sha256sum >/dev/null; then sha256sum raylith-* Raylith-*; else shasum -a 256 raylith-* Raylith-*; fi 2>/dev/null > SHA256SUMS || true";

    impl Releases {
        fn sign(&self, at: &Path) {
            sh(SUMS, at);
            sign_with(&self.key, &at.join("SHA256SUMS")).expect("signed");
        }

        /// Puts out v26.01.`number` for a Mac: a little app in a disk image.
        #[cfg(target_os = "macos")]
        fn release(&self, number: u8) -> PathBuf {
            let ver = format!("26.01.{number:02}");
            let at = self.at(&ver);
            let plist = format!("<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>com.raylith.editor</string><key>CFBundleExecutable</key><string>raylith</string><key>CFBundleShortVersionString</key><string>{ver}</string></dict></plist>");
            let script = format!(
                "A='stage/Raylith Editor.app/Contents'; mkdir -p \"$A/MacOS\"; cp /usr/bin/true \"$A/MacOS/raylith\"; printf '%s' '{plist}' > \"$A/Info.plist\"
                 codesign --force --deep --sign - 'stage/Raylith Editor.app' 2>/dev/null
                 hdiutil create -quiet -volname x -format UDZO -srcfolder stage Raylith-Editor-{ver}-arm64.dmg
                 cp Raylith-Editor-{ver}-arm64.dmg Raylith-Editor-{ver}-amd64.dmg
                 rm -r stage"
            );
            sh(&script, &at);
            self.sign(&at);
            at
        }

        /// Puts out v26.01.`number` for Linux: a package with an app that says its version.
        fn linux_release(&self, number: u8) -> PathBuf {
            let ver = format!("26.01.{number:02}");
            let at = self.at(&ver);
            let name = format!("raylith-{ver}-linux-amd64");
            let script = format!(
                "mkdir {name}; printf '#!/bin/sh\\necho {ver}\\n' > {name}/raylith; cp {name}/raylith {name}/raylithd; chmod +x {name}/raylith*
                 cp ../../install.sh {name}/; tar -czf {name}.tar.gz {name}; rm -r {name}"
            );
            sh(&script, &at);
            self.sign(&at);
            at
        }

        fn run(&self, ver: &str, args: &[&str], path: &str) -> Output {
            let mut cmd = Command::new("/bin/sh");
            cmd.arg(self.dir.join("install.sh")).args(args).env("PATH", path).env("RAYLITH_INSTALL_VERSION", ver);
            cmd.env("HOME", self.dir.join("home")).env_remove("XDG_DATA_HOME").env_remove("XDG_CONFIG_HOME");
            cmd.env("RAYLITH_INSTALL_DIR", self.dir.join("apps")).output().expect("install.sh")
        }

        /// Runs install.sh for `ver`: whether it went well, the version in place after, and what it said.
        #[cfg(target_os = "macos")]
        fn install(&self, ver: &str) -> (bool, String, String) {
            let out = self.run(ver, &[], "/usr/bin:/bin:/usr/sbin:/sbin");
            let plist = self.dir.join("apps/Raylith Editor.app/Contents/Info.plist");
            let have = Command::new("/usr/libexec/PlistBuddy").args(["-c", "Print :CFBundleShortVersionString"]).arg(plist).output().expect("PlistBuddy");
            (out.status.success(), String::from_utf8_lossy(&have.stdout).trim().to_string(), String::from_utf8_lossy(&out.stderr).to_string())
        }

        /// The same as on a Linux PC, also when this is a Mac: `uname` is ours.
        fn install_linux(&self, ver: &str) -> (bool, String, String) {
            let out = self.run(ver, &[], &self.linux_path());
            let have = Command::new(self.dir.join("apps/raylith-editor/raylith")).output().map(|o| o.stdout).unwrap_or_default();
            (out.status.success(), String::from_utf8_lossy(&have).trim().to_string(), String::from_utf8_lossy(&out.stderr).to_string())
        }

        fn linux_path(&self) -> String {
            format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", self.dir.join("bin").display())
        }

        /// Everything that should be refused is, and leaves what's installed (`app`) alone.
        fn refuses(&self, at: &[PathBuf], app: &str, install: impl Fn(&str) -> (bool, String, String)) {
            let refused = |ver: &str, why: &str| {
                let (ok, have, said) = install(ver);
                assert!(!ok && have == "26.01.01" && said.contains(why), "{ver}: {have} {said}");
                let left: Vec<_> = fs::read_dir(self.dir.join("apps")).expect("apps").filter_map(Result::ok).map(|e| e.file_name()).collect();
                assert_eq!(left, [app], "left something behind");
            };
            sh("printf ' ' >> SHA256SUMS", &at[1]);
            refused("26.01.02", "isn't signed");
            sh("for f in *ylith-*; do printf x >> $f; done", &at[2]);
            refused("26.01.03", "checksum");
            sh("rm SHA256SUMS.sig", &at[3]);
            refused("26.01.04", "couldn't get");
            // an old release, truly signed, passed off as a new one
            sh("cp -R v26.01.01 v26.01.08", &self.dir.join("download"));
            refused("26.01.08", "no build");
            refused("26.01.99", "couldn't get");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_installs_signed_releases_and_nothing_else() {
        let r = Releases::new("signed", "install.sh", FROM);
        // the images take a few seconds each, so all at once
        let at = std::thread::scope(|s| {
            let making: Vec<_> = (1..=5).map(|n| s.spawn({ let r = &r; move || r.release(n) })).collect();
            making.into_iter().map(|m| m.join().expect("a release")).collect::<Vec<_>>()
        });
        let (ok, have, said) = r.install("26.01.01");
        assert!(ok && have == "26.01.01", "{have} {said}");
        r.refuses(&at, "Raylith Editor.app", |ver| r.install(ver));
        let (ok, have, said) = r.install("26.01.05");
        assert!(ok && have == "26.01.05", "{have} {said}");
    }

    fn linux(name: &str) -> Releases {
        let r = Releases::new(name, "install.sh", FROM);
        sh("mkdir -p bin home; printf '#!/bin/sh\\n[ \"$1\" = -m ] && echo x86_64 || echo Linux\\n' > bin/uname; chmod +x bin/uname", &r.dir);
        r
    }

    #[test]
    fn linux_installs_signed_releases_and_nothing_else() {
        let r = linux("linux");
        let at: Vec<_> = (1..=5).map(|n| r.linux_release(n)).collect();
        let (ok, have, said) = r.install_linux("26.01.01");
        assert!(ok && have == "26.01.01", "{have} {said}");
        r.refuses(&at, "raylith-editor", |ver| r.install_linux(ver));
        let (ok, have, said) = r.install_linux("26.01.05");
        assert!(ok && have == "26.01.05", "{have} {said}");
    }

    #[test]
    fn linux_gets_a_menu_entry_and_a_link_and_loses_them_again() {
        let r = linux("menu");
        r.linux_release(1);
        let home = r.dir.join("home");
        let (menu, link) = (home.join(".local/share/applications/com.raylith.editor.desktop"), home.join(".local/bin/raylith"));
        assert!(r.install_linux("26.01.01").0);
        let exe = r.dir.join("apps/raylith-editor/raylith");
        assert!(fs::read_to_string(&menu).expect("menu entry").contains(&format!("\nExec=\"{}\"\n", exe.display())));
        assert_eq!(fs::read_link(&link).expect("link"), exe);

        let removed = r.run("", &["remove"], &r.linux_path());
        assert!(removed.status.success(), "{}", String::from_utf8_lossy(&removed.stderr));
        assert!(!menu.exists() && fs::symlink_metadata(&link).is_err() && !r.dir.join("apps/raylith-editor").exists());

        // a `raylith` that isn't ours stays as it is, when installing and when removing
        fs::write(&link, "theirs").expect("another raylith");
        assert!(r.install_linux("26.01.01").0);
        assert!(r.run("", &["remove"], &r.linux_path()).status.success());
        assert_eq!(fs::read_to_string(&link).expect("still there"), "theirs");
    }
}

#[cfg(windows)]
mod windows {
    use super::*;

    /// Puts out v26.01.`number`, whose setup is only a few words.
    fn release(r: &Releases, number: u8) -> PathBuf {
        let ver = format!("26.01.{number:02}");
        let (at, name) = (r.at(&ver), format!("Raylith-Editor-{ver}-windows-x64-setup.exe"));
        fs::write(at.join(&name), format!("setup {ver}")).expect("setup");
        sums(r, &at, &name);
        at
    }

    fn sums(r: &Releases, at: &Path, name: &str) {
        let sum = pipe(OPENSSL, &["dgst", "-sha256", "-r", &at.join(name).to_string_lossy()], b"").expect("sum");
        let sum = String::from_utf8(sum).expect("text");
        let list = at.join("SHA256SUMS");
        fs::write(&list, format!("{}  {name}\n", sum.split_whitespace().next().expect("sum"))).expect("list");
        let sig = pipe(OPENSSL, &["dgst", "-sha256", "-sign", &key_file(r), &list.to_string_lossy()], b"").expect("signed");
        fs::write(at.join("SHA256SUMS.sig"), sig).expect("signature");
    }

    /// There's no /dev/stdin to hand openssl this test's key on.
    fn key_file(r: &Releases) -> String {
        let file = r.dir.join("key.pem");
        fs::write(&file, &r.key).expect("key");
        file.to_string_lossy().into_owned()
    }

    /// Runs install.ps1 as an update does: the setup that's there after, and what it said.
    fn fetch(r: &Releases, ver: &str) -> (bool, String, String) {
        let to = r.dir.join("apps");
        let mut ps = Command::new("powershell");
        ps.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(r.dir.join("install.ps1"));
        let out = ps.env("RAYLITH_INSTALL_VERSION", ver).env("RAYLITH_INSTALL_DOWNLOAD", &to).output().expect("install.ps1");
        let have = fs::read_to_string(to.join("setup.exe")).unwrap_or_default();
        (out.status.success(), have, String::from_utf8_lossy(&out.stderr).to_string())
    }

    #[test]
    fn windows_takes_signed_releases_and_nothing_else() {
        let r = Releases::new("windows", "install.ps1", "https://github.com/kaioker/raylith/releases");
        let at: Vec<_> = (1..=5).map(|n| release(&r, n)).collect();
        let (ok, have, said) = fetch(&r, "26.01.01");
        assert!(ok && have == "setup 26.01.01", "{have} {said}");
        let refused = |ver: &str, why: &str| {
            let (ok, have, said) = fetch(&r, ver);
            assert!(!ok && have == "setup 26.01.01" && said.contains(why), "{ver}: {have} {said}");
            assert!(said.lines().any(|l| l.starts_with("Raylith wasn't installed: ")), "the app couldn't say why: {said}");
        };
        fs::write(at[1].join("SHA256SUMS"), "0  Raylith-Editor-26.01.02-windows-x64-setup.exe\n").expect("another list");
        refused("26.01.02", "isn't signed");
        fs::write(at[2].join("Raylith-Editor-26.01.03-windows-x64-setup.exe"), "another").expect("another setup");
        refused("26.01.03", "checksum");
        fs::remove_file(at[3].join("SHA256SUMS.sig")).expect("no signature");
        refused("26.01.04", "couldn't get");
        // an old release, truly signed, passed off as a new one
        let passed_off = r.at("26.01.08");
        for name in ["SHA256SUMS", "SHA256SUMS.sig", "Raylith-Editor-26.01.01-windows-x64-setup.exe"] {
            fs::copy(at[0].join(name), passed_off.join(name)).expect("copied");
        }
        refused("26.01.08", "no build");
        refused("26.01.99", "couldn't get");
        refused("latest", "isn't a version");
        // signatures differ in length from one to the next: many, so that every shape comes by
        for n in 10..40 {
            release(&r, n);
            let (ok, have, said) = fetch(&r, &format!("26.01.{n}"));
            assert!(ok && have == format!("setup 26.01.{n}"), "{have} {said}");
        }
    }
}
