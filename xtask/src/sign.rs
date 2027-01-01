//! Raylith's release key. Each release's SHA256SUMS is signed with it, and install.sh, which
//! the app updates itself with too, installs nothing that isn't (the public half is in there).
//!
//! The private half is in the login Keychain of each Mac releases are made on, and is only
//! ever handed to Apple's `security` and `openssl` on their standard input. Keep a backup
//! (`export`, into a password manager): without it nobody's Raylith takes another update.

use super::{Res, root};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

const SERVICE: &str = "com.raylith.editor.release-key";
const ACCOUNT: &str = "raylith";
/// macOS's own, the one install.sh checks with.
const OPENSSL: &str = "/usr/bin/openssl";
const BEGIN: &str = "-----BEGIN PUBLIC KEY-----";
const END: &str = "-----END PUBLIC KEY-----";

pub fn key(args: &[String]) -> Res {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["create"] => create(),
        ["export", file] => export(Path::new(file)),
        ["import", file] => import(Path::new(file)),
        _ => Err("usage: cargo xtask release-key <create | export FILE | import FILE>".into()),
    }
}

/// Makes the key, once ever, and puts its public half in install.sh.
fn create() -> Res {
    if stored().is_ok() {
        return Err("there's a release key in this Mac's Keychain already".into());
    }
    let script = install_sh()?;
    if in_script(&script).is_some() {
        return Err("install.sh has a release key already: import that one, or nobody's Raylith can update".into());
    }
    let private = pipe(OPENSSL, &["ecparam", "-genkey", "-name", "prime256v1", "-noout"], b"")?;
    store(&private)?;
    fs::write(root().join("install.sh"), with_key(&script, &public(&private)?)?).map_err(|e| e.to_string())?;
    println!("Made the release key, in this Mac's Keychain. Back it up: cargo xtask release-key export FILE");
    Ok(())
}

fn export(file: &Path) -> Res {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let private = stored()?;
    options.open(file).and_then(|mut f| f.write_all(&private)).map_err(|e| format!("{}: {e}", file.display()))?;
    println!("The release key is in {}. Anyone who has it can sign updates: put it somewhere safe and delete the file.", file.display());
    Ok(())
}

fn import(file: &Path) -> Res {
    let private = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    is_ours(&private)?;
    store(&private)?;
    println!("Imported. Delete {} now.", file.display());
    Ok(())
}

/// Signs `file` into `file`.sig, as install.sh will check it.
pub fn sign(file: &Path) -> Res {
    let private = stored()?;
    is_ours(&private)?;
    sign_with(&private, file)
}

fn sign_with(private: &[u8], file: &Path) -> Res {
    let path = file.to_string_lossy();
    let signature = pipe(OPENSSL, &["dgst", "-sha256", "-sign", "/dev/stdin", &path], private)?;
    let sig = format!("{path}.sig");
    fs::write(&sig, signature).map_err(|e| format!("{sig}: {e}"))
}

/// Says so before building a release that couldn't be signed.
pub fn ready() -> Res {
    is_ours(&stored()?)
}

/// The key has to be the one install.sh checks against.
fn is_ours(private: &[u8]) -> Res {
    if in_script(&install_sh()?).as_deref() == Some(public(private)?.trim()) { Ok(()) } else { Err("that isn't the release key install.sh has".into()) }
}

fn public(private: &[u8]) -> Res<String> {
    String::from_utf8(pipe(OPENSSL, &["ec", "-pubout"], private)?).map_err(|e| e.to_string())
}

fn stored() -> Res<Vec<u8>> {
    let found = pipe("/usr/bin/security", &["find-generic-password", "-s", SERVICE, "-a", ACCOUNT, "-w"], b"");
    let text = found.map_err(|_| "Raylith's release key isn't in this Mac's Keychain: see cargo xtask release-key")?;
    STANDARD.decode(text.trim_ascii()).map_err(|e| e.to_string())
}

fn store(private: &[u8]) -> Res {
    let line = format!("add-generic-password -s {SERVICE} -a {ACCOUNT} -l \"Raylith release key\" -T /usr/bin/security -w {}\n", STANDARD.encode(private));
    pipe("/usr/bin/security", &["-i"], line.as_bytes())?;
    if stored()? == private { Ok(()) } else { Err("the Keychain didn't keep the key".into()) }
}

fn install_sh() -> Res<String> {
    fs::read_to_string(root().join("install.sh")).map_err(|e| format!("install.sh: {e}"))
}

/// The public key in install.sh, if it has one yet.
fn in_script(script: &str) -> Option<String> {
    let from = script.find(BEGIN)?;
    let to = script[from..].find(END)? + from + END.len();
    Some(script[from..to].to_string())
}

/// install.sh with `key` where it keeps the release key.
fn with_key(script: &str, key: &str) -> Res<String> {
    let old = in_script(script).unwrap_or_else(|| "NO KEY YET".into());
    if script.matches(&old).count() != 1 {
        return Err("install.sh has no place for the release key".into());
    }
    Ok(script.replace(&old, key.trim()))
}

/// Runs `program`, giving it `input`; what it prints.
fn pipe(program: &str, args: &[&str], input: &[u8]) -> Res<Vec<u8>> {
    let mut child = Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("{program}: {e}"))?;
    child.stdin.take().ok_or("no input")?.write_all(input).map_err(|e| format!("{program}: {e}"))?;
    let out = child.wait_with_output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() { Ok(out.stdout) } else { Err(format!("{program} {} failed", args.first().unwrap_or(&""))) }
}

/// install.sh against a release made here, signed with a key made here.
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const RELEASES: &str = "https://github.com/$repo/releases";

    struct Releases {
        dir: PathBuf,
        key: Vec<u8>,
    }

    impl Drop for Releases {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn sh(script: &str, dir: &Path) {
        let ok = Command::new("/bin/sh").args(["-euc", script]).current_dir(dir).status().expect("sh").success();
        assert!(ok, "{script}");
    }

    impl Releases {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("raylith-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("apps")).expect("folder");
            let key = pipe(OPENSSL, &["ecparam", "-genkey", "-name", "prime256v1", "-noout"], b"").expect("key");
            let script = with_key(&install_sh().expect("install.sh"), &public(&key).expect("public")).expect("a place for the key");
            assert_eq!(script.matches(RELEASES).count(), 1, "where install.sh downloads from");
            fs::write(dir.join("install.sh"), script.replace(RELEASES, &format!("file://{}", dir.display()))).expect("script");
            Self { dir, key }
        }

        /// Puts out v26.01.`number`: a little app in a disk image, listed and signed.
        fn release(&self, number: u8) -> PathBuf {
            let ver = format!("26.01.{number:02}");
            let at = self.dir.join("download").join(format!("v{ver}"));
            fs::create_dir_all(&at).expect("folder");
            let plist = format!("<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>com.raylith.editor</string><key>CFBundleExecutable</key><string>raylith</string><key>CFBundleShortVersionString</key><string>{ver}</string></dict></plist>");
            let script = format!(
                "A='stage/Raylith Editor.app/Contents'; mkdir -p \"$A/MacOS\"; cp /usr/bin/true \"$A/MacOS/raylith\"; printf '%s' '{plist}' > \"$A/Info.plist\"
                 codesign --force --deep --sign - 'stage/Raylith Editor.app' 2>/dev/null
                 hdiutil create -quiet -volname x -format UDZO -srcfolder stage Raylith-Editor-{ver}-arm64.dmg
                 cp Raylith-Editor-{ver}-arm64.dmg Raylith-Editor-{ver}-amd64.dmg
                 rm -r stage; shasum -a 256 *.dmg > SHA256SUMS"
            );
            sh(&script, &at);
            sign_with(&self.key, &at.join("SHA256SUMS")).expect("signed");
            at
        }

        /// Runs install.sh for `ver`: the version that's in place after, and what it said.
        fn install(&self, ver: &str) -> (bool, String, String) {
            let out = Command::new("/bin/sh").arg(self.dir.join("install.sh")).env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin").env("RAYLITH_INSTALL_DIR", self.dir.join("apps")).env("RAYLITH_INSTALL_VERSION", ver).output().expect("install.sh");
            let plist = self.dir.join("apps/Raylith Editor.app/Contents/Info.plist");
            let have = Command::new("/usr/libexec/PlistBuddy").args(["-c", "Print :CFBundleShortVersionString"]).arg(plist).output().expect("PlistBuddy");
            (out.status.success(), String::from_utf8_lossy(&have.stdout).trim().to_string(), String::from_utf8_lossy(&out.stderr).to_string())
        }
    }

    #[test]
    fn installs_signed_releases_and_nothing_else() {
        let r = Releases::new("signed");
        // the images take a few seconds each, so all at once
        let at = std::thread::scope(|s| {
            let making: Vec<_> = (1..=5).map(|n| s.spawn({ let r = &r; move || r.release(n) })).collect();
            making.into_iter().map(|m| m.join().expect("a release")).collect::<Vec<_>>()
        });
        let (ok, have, said) = r.install("26.01.01");
        assert!(ok && have == "26.01.01", "{have} {said}");

        // each of these leaves what's installed alone
        let refused = |ver: &str, why: &str| {
            let (ok, have, said) = r.install(ver);
            assert!(!ok && have == "26.01.01" && said.contains(why), "{ver}: {have} {said}");
            let left: Vec<_> = fs::read_dir(r.dir.join("apps")).expect("apps").filter_map(Result::ok).map(|e| e.file_name()).collect();
            assert_eq!(left, ["Raylith Editor.app"], "left something behind");
        };
        sh("printf ' ' >> SHA256SUMS", &at[1]);
        refused("26.01.02", "isn't signed");
        sh("for f in *.dmg; do printf x >> $f; done", &at[2]);
        refused("26.01.03", "checksum");
        sh("rm SHA256SUMS.sig", &at[3]);
        refused("26.01.04", "couldn't get");
        // an old release, truly signed, passed off as a new one
        sh("cp -R v26.01.01 v26.01.08", &r.dir.join("download"));
        refused("26.01.08", "no build");
        refused("26.01.99", "couldn't get");

        let (ok, have, said) = r.install("26.01.05");
        assert!(ok && have == "26.01.05", "{have} {said}");
    }

    #[test]
    fn the_key_goes_in_install_sh_once() {
        let pem = format!("{BEGIN}\nabc\n{END}");
        let made = with_key("KEY\nNO KEY YET\nKEY\n", &format!("{pem}\n")).expect("put in");
        assert_eq!(in_script(&made).as_deref(), Some(pem.as_str()));
        assert_eq!(made, format!("KEY\n{pem}\nKEY\n"));
        assert!(with_key("nowhere", &pem).is_err());
    }
}
