//! Installs raylithd on an SSH host, next to the project it serves:
//! connecting to /srv/site puts the daemon in /srv/site/.raylith/raylithd.
//!
//! The app bundles gzipped builds for each OS/arch (binaries/remote, made by
//! `npm run daemon`). On connect we ask the host for its real path, `uname -sm`
//! and the version already in .raylith, and upload only when it differs. The
//! folder gets a `*` .gitignore so it never shows as a change in the user's repo,
//! and raylithd itself hides .raylith from the file tree.

use std::hash::Hasher;
use std::io::Write;
use std::process::{Command, Stdio};
use tauri::{AppHandle, Emitter, Manager};

pub struct Installed {
    pub root: String,   // the project folder as an absolute path on the host
    pub daemon: String, // <root>/.raylith/raylithd
}

/// ssh for short commands. Shares one connection per host (kept for two
/// minutes) so listing folders and installing don't redo the handshake.
pub fn ssh_shared(host: &str) -> Command {
    let mut cmd = Command::new("ssh");
    cmd.args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10"]);
    // Windows' OpenSSH has no connection sharing; it reconnects each time.
    #[cfg(unix)]
    cmd.args(["-o", "ControlMaster=auto", "-o", "ControlPath=/tmp/raylith-%C", "-o", "ControlPersist=120"]);
    cmd.arg(host);
    crate::no_window(&mut cmd);
    cmd
}

/// Runs a remote shell command, feeding it `input` on stdin; returns stdout.
fn run(host: &str, script: &str, input: Option<Vec<u8>>) -> Result<String, String> {
    let mut cmd = ssh_shared(host);
    cmd.arg(script)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("could not run ssh: {e}"))?;
    let writer = input.map(|bytes| {
        let mut stdin = child.stdin.take().unwrap();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes); // dropping stdin sends EOF
        })
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if let Some(w) = writer {
        let _ = w.join();
    }
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).map(str::trim);
        return Err(last.unwrap_or("ssh failed").to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `uname -sm` output -> the build name in binaries/remote (see scripts/build-daemon.mjs).
fn remote_asset(uname: &str) -> Option<&'static str> {
    let mut parts = uname.split_whitespace();
    Some(match (parts.next()?, parts.next()?) {
        ("Linux", "x86_64" | "amd64") => "linux-amd64",
        ("Linux", "aarch64" | "arm64") => "linux-arm64",
        ("Darwin", "x86_64") => "darwin-amd64",
        ("Darwin", "arm64") => "darwin-arm64",
        ("FreeBSD", "amd64" | "x86_64") => "freebsd-amd64",
        _ => return None,
    })
}

/// Stable id of a bundled build, written to .raylith/version on the host.
fn version_of(bytes: &[u8]) -> String {
    #[allow(deprecated)] // SipHasher's fixed keys are exactly what we want: same bytes, same id
    let mut h = std::hash::SipHasher::new();
    h.write(bytes);
    format!("{:016x}-{}", h.finish(), bytes.len())
}

pub fn ensure(app: &AppHandle, host: &str, root: &str) -> Result<Installed, String> {
    let progress = |msg: String| {
        let _ = app.emit("connect-progress", msg);
    };
    progress(format!("Checking {host}…"));

    // Markers keep anything a login script prints out of the answer.
    let probe = run(
        host,
        &format!(
            "cd {} 2>/dev/null || {{ echo @@nodir; exit 0; }}; echo @@raylith; pwd; uname -sm; cat .raylith/version 2>/dev/null; echo",
            crate::remote_quote(root)
        ),
        None,
    )?;
    if probe.lines().any(|l| l == "@@nodir") {
        return Err(format!("{root} doesn't exist on {host}."));
    }
    let mut lines = probe.lines().skip_while(|l| *l != "@@raylith").skip(1);
    let (abs, uname, installed) = (
        lines.next().unwrap_or_default().to_string(),
        lines.next().unwrap_or_default().to_string(),
        lines.next().unwrap_or_default().trim().to_string(),
    );
    if !abs.starts_with('/') {
        return Err(format!("unexpected answer from {host}:\n{probe}"));
    }
    let asset = remote_asset(&uname).ok_or_else(|| format!("Raylith has no raylithd build for {uname} ({host})."))?;

    let file = app
        .path()
        .resource_dir()
        .map_err(|e| e.to_string())?
        .join("binaries/remote")
        .join(format!("raylithd-{asset}.gz"));
    let bytes = std::fs::read(&file).map_err(|e| format!("this build of Raylith is missing {} ({e}); run `npm run daemon`", file.display()))?;
    let version = version_of(&bytes);
    let q = crate::remote_quote(&abs);

    if installed != version {
        progress(format!("Installing raylithd in {abs}/.raylith on {host} ({} KB)…", bytes.len() / 1024));
        // Unpack to a temp name and rename, so a running daemon keeps its file
        // and an interrupted upload never leaves a broken binary behind.
        run(
            host,
            &format!(
                "cd {q} && mkdir -p .raylith && printf '*\\n' > .raylith/.gitignore \
                 && gzip -dc > .raylith/raylithd.new && chmod 755 .raylith/raylithd.new \
                 && mv -f .raylith/raylithd.new .raylith/raylithd && echo {version} > .raylith/version"
            ),
            Some(bytes),
        )
        .map_err(|e| format!("could not install raylithd in {abs}/.raylith on {host}: {e}"))?;
    }
    progress(format!("Starting raylithd on {host}…"));
    Ok(Installed { daemon: format!("{abs}/.raylith/raylithd"), root: abs })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assets_and_versions() {
        assert_eq!(remote_asset("Linux x86_64"), Some("linux-amd64"));
        assert_eq!(remote_asset("Linux aarch64"), Some("linux-arm64"));
        assert_eq!(remote_asset("Darwin arm64"), Some("darwin-arm64"));
        assert_eq!(remote_asset("SunOS i86pc"), None);
        assert_eq!(version_of(b"abc"), version_of(b"abc"));
        assert_ne!(version_of(b"abc"), version_of(b"abd"));
    }
}
