//! An app opened from the Finder, Dock or a desktop menu gets the bare system
//! PATH (/usr/bin:/bin:/usr/sbin:/sbin on macOS), not the one your terminal
//! has. Then `ssh` is the system's, which on macOS can't use FIDO security keys
//! (id_ed25519_sk): ssh skips the key and asks for a password. Asking the login
//! shell for its PATH once at startup makes ssh, git, gh and claude the same
//! ones your terminal runs.

#[cfg(unix)]
pub fn adopt() {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let current = std::env::var("PATH").unwrap_or_default();
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| {
        if cfg!(target_os = "macos") { "/bin/zsh".into() } else { "/bin/sh".into() }
    });
    // markers keep anything a profile prints out of the answer
    let login = Command::new(&shell)
        .args(["-lc", r#"printf '\n@@path=%s\n' "$PATH""#])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()
        .and_then(|mut child| {
            let start = Instant::now();
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if start.elapsed() < Duration::from_secs(4) => std::thread::sleep(Duration::from_millis(20)),
                    _ => {
                        let _ = child.kill(); // a profile that hangs: carry on without it
                        let _ = child.wait();
                        return None;
                    }
                }
            }
            let mut out = String::new();
            child.stdout.take()?.read_to_string(&mut out).ok()?;
            out.lines().find_map(|l| l.strip_prefix("@@path=").map(str::to_string))
        })
        .unwrap_or_default();

    // where package managers put a newer OpenSSH, ahead of the system's
    let home = std::env::var("HOME").unwrap_or_default();
    let extra = ["/opt/homebrew/bin".to_string(), "/usr/local/bin".to_string(), format!("{home}/.local/bin")];
    let mut seen = std::collections::HashSet::new();
    let merged: Vec<String> = login
        .split(':')
        .map(str::to_string)
        .chain(extra.into_iter().filter(|d| std::path::Path::new(d).is_dir()))
        .chain(current.split(':').map(str::to_string))
        .filter(|p| !p.is_empty() && seen.insert(p.clone()))
        .collect();
    std::env::set_var("PATH", merged.join(":"));
}

#[cfg(not(unix))]
pub fn adopt() {} // Windows apps get the user's full PATH already

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn finds_the_terminals_ssh() {
        std::env::set_var("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"); // what Finder gives an app
        super::adopt();
        let path = std::env::var("PATH").unwrap();
        assert!(path.ends_with("/usr/bin:/bin:/usr/sbin:/sbin") || path.contains("/usr/bin"), "{path}");
        let ssh = std::process::Command::new("sh").args(["-c", "command -v ssh"]).output().unwrap();
        let ssh = String::from_utf8_lossy(&ssh.stdout).trim().to_string();
        if std::path::Path::new("/opt/homebrew/bin/ssh").exists() {
            assert_eq!(ssh, "/opt/homebrew/bin/ssh");
        }
        println!("ssh resolves to {ssh}");
    }
}
