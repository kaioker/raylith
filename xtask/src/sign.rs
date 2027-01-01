//! Raylith's release key. Each release's SHA256SUMS is signed with it, and the installers
//! (install.sh, and install.ps1 on Windows), which the app updates itself with too, install
//! nothing that isn't. The public half is in both.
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
/// macOS's own, the one install.sh checks with there.
const OPENSSL: &str = if cfg!(target_os = "macos") { "/usr/bin/openssl" } else { "openssl" };
const INSTALLERS: [&str; 2] = ["install.sh", "install.ps1"];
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

/// Makes the key, once ever, and puts its public half in the installers.
fn create() -> Res {
    if stored().is_ok() {
        return Err("there's a release key in this Mac's Keychain already".into());
    }
    for name in INSTALLERS {
        if in_script(&installer(name)?).is_some() {
            return Err(format!("{name} has a release key already: import that one, or nobody's Raylith can update"));
        }
    }
    let private = pipe(OPENSSL, &["ecparam", "-genkey", "-name", "prime256v1", "-noout"], b"")?;
    store(&private)?;
    for name in INSTALLERS {
        fs::write(root().join(name), with_key(&installer(name)?, &public(&private)?)?).map_err(|e| format!("{name}: {e}"))?;
    }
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

/// Signs `file` into `file`.sig, as the installers will check it.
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

/// The key has to be the one both installers check against.
fn is_ours(private: &[u8]) -> Res {
    let public = public(private)?;
    for name in INSTALLERS {
        if in_script(&installer(name)?).as_deref() != Some(public.trim()) {
            return Err(format!("that isn't the release key {name} has"));
        }
    }
    Ok(())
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

fn installer(name: &str) -> Res<String> {
    fs::read_to_string(root().join(name)).map_err(|e| format!("{name}: {e}"))
}

/// The public key in an installer, if it has one yet.
fn in_script(script: &str) -> Option<String> {
    let from = script.find(BEGIN)?;
    let to = script[from..].find(END)? + from + END.len();
    Some(script[from..to].to_string())
}

/// An installer with `key` where it keeps the release key.
fn with_key(script: &str, key: &str) -> Res<String> {
    let old = in_script(script).unwrap_or_else(|| "NO KEY YET".into());
    if script.matches(&old).count() != 1 {
        return Err("the installer has no place for the release key".into());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_goes_in_an_installer_once() {
        let pem = format!("{BEGIN}\nabc\n{END}");
        let made = with_key("KEY\nNO KEY YET\nKEY\n", &format!("{pem}\n")).expect("put in");
        assert_eq!(in_script(&made).as_deref(), Some(pem.as_str()));
        assert_eq!(made, format!("KEY\n{pem}\nKEY\n"));
        assert!(with_key("nowhere", &pem).is_err());
    }

    #[test]
    fn the_installers_have_the_same_key() {
        let [sh, ps1] = INSTALLERS.map(|name| in_script(&installer(name).expect("installer")).expect("its key"));
        assert_eq!(sh, ps1);
        assert!(installer("install.ps1").expect("installer").is_ascii(), "Windows PowerShell 5.1 would misread it");
    }
}

/// The installers against releases made here, signed with a key made here.
#[cfg(test)]
mod install_tests;
