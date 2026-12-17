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
    pub root: String,    // the project folder as an absolute path on the host
    pub daemon: String,  // <root>/.raylith/raylithd
    pub version: String, // build id of that file, also written to .raylith/version
}

/// <root>/.raylith/daemon.json, written by a running raylithd (-state).
#[derive(serde::Deserialize, Debug)]
struct DaemonState {
    pid: u32,
    addr: String,
    token: String,
    #[serde(default)]
    tag: String,
    #[serde(default)]
    busy: bool,
}

/// A raylithd listening on the host: where (host-side 127.0.0.1:port) and its token.
pub struct Running {
    pub addr: String,
    pub token: String,
    pub root: String,
}

/// Where the shared connection's control socket lives (unix only).
#[cfg(unix)]
pub const CONTROL_PATH: &str = "ControlPath=/tmp/raylith-%C";

/// ssh for short commands. Shares one connection per host, so listing folders,
/// installing and the port forward (see `forward` in lib.rs) all ride on a
/// single login: one security-key touch, one PIN, one password per host.
/// Prompts reach the window through SSH_ASKPASS (askpass.rs), not BatchMode.
pub fn ssh_shared(host: &str) -> Command {
    let mut cmd = Command::new("ssh");
    cmd.args(["-T", "-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3"]);
    // Windows' OpenSSH has no connection sharing; it reconnects each time.
    // The master stays while the tunnel carries a connection, then 10 minutes.
    #[cfg(unix)]
    cmd.args(["-o", "ControlMaster=auto", "-o", CONTROL_PATH, "-o", "ControlPersist=600"]);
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

pub fn ensure(app: &AppHandle, window: &str, host: &str, root: &str) -> Result<Installed, String> {
    // progress goes only to the window that is connecting
    let progress = |msg: String| {
        let _ = app.emit_to(window, "connect-progress", msg);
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
    Ok(Installed { daemon: format!("{abs}/.raylith/raylithd"), root: abs, version })
}

/// Connects to the raylithd already running for this project, or starts one.
///
/// The daemon runs detached (-detach), so it outlives the SSH session: a Claude
/// turn keeps going after the app disconnects, and the next connect lands back
/// in the same conversation. An outdated daemon is replaced only while it is
/// idle; one that is mid-turn is kept until a later connect.
pub fn start_or_reuse(app: &AppHandle, window: &str, host: &str, i: &Installed) -> Result<Running, String> {
    let progress = |msg: String| {
        let _ = app.emit_to(window, "connect-progress", msg);
    };
    let dir = crate::remote_quote(&format!("{}/.raylith", i.root));
    // Running = the pid in daemon.json is alive and really is a raylithd.
    let probe = run(
        host,
        &format!(
            "cd {dir} 2>/dev/null && [ -f daemon.json ] && pid=$(sed -n 's/.*\"pid\":\\([0-9]*\\).*/\\1/p' daemon.json) \
             && [ -n \"$pid\" ] && kill -0 \"$pid\" 2>/dev/null && ps -p \"$pid\" -o args= 2>/dev/null | grep -q raylithd \
             && {{ echo @@running; cat daemon.json; }} || echo @@none"
        ),
        None,
    )?;
    let state = probe
        .lines()
        .skip_while(|l| *l != "@@running")
        .nth(1)
        .and_then(|l| serde_json::from_str::<DaemonState>(l).ok());

    if let Some(st) = state {
        if st.tag == i.version || st.busy {
            progress(if st.busy {
                format!("Reattaching on {host}: Claude is still working…")
            } else {
                format!("Reattaching to raylithd on {host}…")
            });
            return Ok(Running { addr: st.addr, token: st.token, root: i.root.clone() });
        }
        progress(format!("Restarting raylithd on {host} with the new version…"));
        run(host, &format!("kill {pid}; for n in 1 2 3 4 5 6 7 8 9 10; do kill -0 {pid} 2>/dev/null || break; sleep 0.3; done; true", pid = st.pid), None)?;
    }

    progress(format!("Starting raylithd on {host}…"));
    let root = crate::remote_quote(&i.root);
    let out = run(
        host,
        &format!(
            "{daemon} -root {root} -listen 127.0.0.1:0 -state {state} -tag {tag} -idle-exit 12h -detach",
            daemon = crate::remote_quote(&i.daemon),
            state = crate::remote_quote(&format!("{}/.raylith/daemon.json", i.root)),
            tag = i.version,
        ),
        None,
    )
    .map_err(|e| format!("raylithd did not start on {host}: {e}"))?;
    let line = out.lines().rev().find(|l| l.trim_start().starts_with('{')).ok_or_else(|| format!("raylithd did not start on {host}:\n{out}"))?;
    let ready: crate::Ready = serde_json::from_str(line).map_err(|e| format!("unexpected answer from raylithd: {e}\n{line}"))?;
    Ok(Running { addr: ready.addr, token: ready.token, root: ready.root })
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
