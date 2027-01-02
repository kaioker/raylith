//! Installs raylithd on an SSH host: in ~/.raylith of the account you log in as, the same
//! on every host.
//!
//!   raylithd            the program, one copy for all projects (version: which build)
//!   bin/open            a link to it, which it makes: `open` in its terminals (daemon/open.go)
//!   projects/<name>/    one per project: `folder` (which one), daemon.json (the running
//!                       daemon's port and token), daemon.log, open.json, conversations/
//!
//! No other account may open it, which is made sure of on every connect, and by raylithd
//! every second; if it can't be, nothing runs. It can't be in the project, because a
//! project's owner and permissions aren't ours to rely on: a site's are often reset by a
//! script, which would hand the token and the program to the site's account. Nothing here
//! gets big: the conversations kept are text, and capped (daemon/conversations.go). What can (deleted files, what you attach) is in <project>/.raylith, on the
//! project's disk, with a log of what was done to it (daemon/sitefolder.go).
//!
//! The app bundles gzipped builds for each OS/arch (Resources/remote in the app, made by
//! `cargo xtask daemon`). On connect we ask the host for the project's real path,
//! `uname -sm` and the SHA-256 of the raylithd it has, and upload ours unless it's the
//! same program. It's checked once more in the command that starts it, so what runs as
//! you is what this app shipped. (version is only there for people to read.)
//!
//! Versions up to 26.53.18 kept all of it in <project>/.raylith: see `retire_old`.

use std::hash::Hasher;
use crate::wait;
use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

pub struct Installed {
    pub root: String,    // the project folder on the host, links followed
    pub named: String,   // the same as it was typed, which older versions went by
    pub base: String,    // the account's folder of Raylith's, ~/.raylith
    pub daemon: String,  // <base>/raylithd
    pub dir: String,     // <base>/projects/<this one>
    pub sha: String,     // that file's SHA-256, also the running daemon's -tag
}

/// A project's daemon.json, written by a running raylithd (-state).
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
    cmd.env(crate::askpass::HOST_ENV, host); // so a prompt can say which host asks
    crate::no_window(&mut cmd);
    cmd
}

/// How long a command may take on a connection that's already up.
pub const QUICK: Duration = Duration::from_secs(20);
/// How long logging in may take, not counting the time you're being asked something.
const LOGIN: Duration = Duration::from_secs(30);

/// Runs `script` on `host` over the shared connection (`input` on its stdin),
/// logging in first when there's none: one login per host at a time, and a
/// connection that stopped answering is dropped and logged into again.
pub fn shared_output(host: &str, script: &str, input: Option<Vec<u8>>, limit: Duration) -> Result<Output, String> {
    let command = || {
        let mut cmd = ssh_shared(host);
        cmd.arg(script);
        cmd
    };
    if master_up(host) {
        match wait::output(command(), input.clone(), limit) {
            Err(e) if e.starts_with("ssh stopped answering") => drop_master(host),
            done => return done,
        }
    }
    let lock = wait::login(host);
    let _one_at_a_time = lock.lock().unwrap_or_else(|e| e.into_inner());
    // whoever held the lock may have logged in: then this rides on it
    let limit = if master_up(host) { limit } else { limit + LOGIN };
    wait::output(command(), input, limit)
}

/// Whether a shared connection to `host` is up. One that doesn't even answer
/// that is dropped.
#[cfg(unix)]
fn master_up(host: &str) -> bool {
    let mut cmd = Command::new("ssh");
    cmd.args(["-o", CONTROL_PATH, "-O", "check", host]);
    match wait::output(cmd, None, Duration::from_secs(5)) {
        Ok(out) => out.status.success(),
        Err(_) => {
            drop_master(host);
            false
        }
    }
}

#[cfg(not(unix))]
fn master_up(_host: &str) -> bool {
    false // Windows' OpenSSH has no shared connections
}

/// Ends the shared connection to `host` and removes its socket, so the next
/// ssh logs in again.
#[cfg(unix)]
pub fn drop_master(host: &str) {
    let mut cmd = Command::new("ssh");
    cmd.args(["-G", "-o", CONTROL_PATH, host]);
    let Ok(out) = wait::output(cmd, None, Duration::from_secs(5)) else { return };
    let text = String::from_utf8_lossy(&out.stdout);
    let Some(path) = text.lines().find_map(|l| l.strip_prefix("controlpath ")).map(str::trim) else { return };
    // the master's process title is "ssh: <socket> [mux]"
    let pattern = format!("ssh: {path} \\[mux\\]");
    let _ = Command::new("pkill").args(["-TERM", "-f", &pattern]).status();
    std::thread::sleep(Duration::from_millis(300));
    let _ = Command::new("pkill").args(["-KILL", "-f", &pattern]).status();
    let _ = std::fs::remove_file(path);
}

#[cfg(not(unix))]
pub fn drop_master(_host: &str) {}

/// Runs a script in the host's plain `sh`, whatever shell the account logs in to,
/// feeding it `input` on stdin; returns stdout.
fn run(host: &str, script: &str, input: Option<Vec<u8>>) -> Result<String, String> {
    // an upload may take a while on a slow line
    let limit = if input.is_some() { Duration::from_secs(600) } else { QUICK };
    let out = shared_output(host, &format!("exec sh -c {}", crate::remote_quote(script)), input, limit)?;
    if !out.status.success() {
        return Err(wait::last_line(&out.stderr).unwrap_or_else(|| "ssh failed".into()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `uname -sm` output -> the build name in binaries/remote (see TARGETS in xtask/src/main.rs).
fn remote_asset(uname: &str) -> Option<&'static str> {
    let mut parts = uname.split_whitespace();
    Some(match (parts.next()?, parts.next()?) {
        ("Linux", "x86_64" | "amd64") => "linux-amd64",
        ("Linux", "aarch64" | "arm64") => "linux-arm64",
        ("Darwin", "x86_64") => "darwin-amd64",
        ("Darwin", "arm64") => "darwin-arm64",
        ("FreeBSD", "amd64" | "x86_64") => "freebsd-amd64",
        ("FreeBSD", "arm64" | "aarch64") => "freebsd-arm64",
        _ => return None,
    })
}

/// SHA-256 of the program inside a bundled build, as `sha256sum` prints it.
fn sha_of(gz: &[u8]) -> std::io::Result<String> {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    std::io::copy(&mut flate2::read::GzDecoder::new(gz), &mut Hashing(&mut h))?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

struct Hashing<'a>(&'a mut sha2::Sha256);

impl std::io::Write for Hashing<'_> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        sha2::Digest::update(self.0, b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Defines `sha <file>` in a remote script: the file's SHA-256, nothing when it
/// isn't there, or "none" on a host with no tool for it. (Linux has sha256sum,
/// macOS shasum, FreeBSD sha256.)
const SHA_FN: &str = "sha() { [ -f \"$1\" ] || return 0; \
    if command -v sha256sum >/dev/null 2>&1; then sha256sum \"$1\"; \
    elif command -v shasum >/dev/null 2>&1; then shasum -a 256 \"$1\"; \
    elif command -v sha256 >/dev/null 2>&1; then sha256 -q \"$1\"; \
    elif command -v openssl >/dev/null 2>&1; then openssl dgst -sha256 -r \"$1\"; \
    else echo none; fi 2>/dev/null | cut -d' ' -f1; }";

/// Defines `private <folder>` in a remote script: makes the folder if it isn't there,
/// closes it to other accounts, and fails unless that worked. A link, somebody else's
/// folder and a disk that ignores permissions all fail.
const PRIVATE_FN: &str = "private() { \
    if [ ! -L \"$1\" ]; then \
        [ -d \"$1\" ] || mkdir -m 700 \"$1\" || return 1; \
        [ -O \"$1\" ] && chmod 700 \"$1\" && case \"$(ls -ld \"$1\")\" in drwx--[-S]---*) return 0;; esac; \
    fi; \
    [ -L \"$1\" ] || [ -O \"$1\" ] || { ls -ld \"$1\" | { read -r _ _ who _; echo \"$1 belongs to $who, not to $(id -un), so Raylith won't run from it\" >&2; }; return 1; }; \
    echo \"$1 has to be a real folder that no other account can open, and it can't be made one, so Raylith won't run from it\" >&2; return 1; }";

/// Defines `live <folder>`: prints @@running and its daemon.json when the raylithd it
/// names is alive. Both have to be ours, and the file nobody else's to change: another
/// account's daemon would be handed everything you type.
const LIVE_FN: &str = "live() { ( cd \"$1\" 2>/dev/null && [ -f daemon.json ] && [ -O daemon.json ] \
    && case \"$(ls -l daemon.json)\" in -rw-?--?--*) ;; *) false;; esac \
    && pid=$(sed -n 's/.*\"pid\":\\([0-9]*\\).*/\\1/p' daemon.json) \
    && [ -n \"$pid\" ] && kill -0 \"$pid\" 2>/dev/null && ps -p \"$pid\" -o args= 2>/dev/null | grep -q raylithd \
    && [ \"$(ps -p \"$pid\" -o uid= | tr -d ' ')\" = \"$(id -u)\" ] && echo @@running && cat daemon.json ); }";

/// What the folder says about itself, for whoever looks after the server.
const ABOUT: &str = "Raylith (an editor) runs from here for this account, on every project it opens.\n\
\n\
raylithd    its helper. The app starts it over ssh; it listens on 127.0.0.1 only and stops when idle.\n\
bin/        what `open` and `attach` run in Raylith's terminals, to show a file in its window\n\
\x20           or give it to the agent: raylithd again\n\
install-codex.sh  what Install Codex runs, if this account has no Codex\n\
projects/   one folder per project, removed when nobody has opened it for 90 days:\n\
\x20  folder        the project's folder\n\
\x20  daemon.json   the running helper's port and token (gone when it stops)\n\
\x20  daemon.log    what it did, at most 512 KB\n\
\x20  open.json     conversations to reopen\n\
\x20  conversations/  those Codex took part in, to open again: at most 50 MB, gone\n\
\x20                after 90 days (Claude Code keeps its own in ~/.claude)\n\
\n\
What was done to a project, and files deleted from it or attached, are in the project's own\n\
.raylith folder. (If this home folder is itself opened as a project, that's this one.)\n\
Only the account that owns this folder may open it. If that changes, raylithd puts it back or stops.\n\
With no raylithd running, this folder can be deleted; Raylith makes it again when it next connects.\n";

/// The name of the project at `root` under projects/: its path with + for / (srv+site),
/// so a person can tell which it is. A hash is added when a character had to be replaced
/// or the name cut, so no two projects share one.
fn project_name(root: &str) -> String {
    use sha2::Digest;
    let path = root.trim_matches('/');
    if path.is_empty() {
        return "=root".into();
    }
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./".contains(c);
    let name: String = path.chars().take(100).map(|c| if c == '/' { '+' } else if plain(c) { c } else { '_' }).collect();
    // . and .. are never a project's real path; -x and .x are fine as a folder's name here
    if path.chars().all(plain) && path.len() <= 100 {
        return name;
    }
    let id: String = sha2::Sha256::digest(root.as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect();
    format!("{name}={id}")
}

/// Stable id of a bundled build, written to version on the host.
fn version_of(bytes: &[u8]) -> String {
    #[allow(deprecated)] // SipHasher's fixed keys are exactly what we want: same bytes, same id
    let mut h = std::hash::SipHasher::new();
    h.write(bytes);
    format!("{:016x}-{}", h.finish(), bytes.len())
}

/// `remote_dir` holds the bundled builds (raylithd-<os>-<arch>.gz); `progress`
/// gets one line per step, for the window that is connecting.
pub fn ensure(remote_dir: &Path, progress: &dyn Fn(String), host: &str, root: &str) -> Result<Installed, String> {
    progress(format!("Checking {host}…"));

    // Markers keep anything a login script prints out of the answer.
    let probe = run(
        host,
        &format!(
            "{SHA_FN}; cd {} 2>/dev/null || {{ echo @@nodir; exit 0; }}; echo @@raylith; pwd -P; pwd; uname -sm; \
             b=$(cd && pwd -P) || exit 1; b=${{b%/}}/.raylith; echo \"$b\"; sha \"$b/raylithd\"; echo",
            crate::remote_quote(root)
        ),
        None,
    )?;
    if probe.lines().any(|l| l == "@@nodir") {
        return Err(format!("{root} doesn't exist on {host}."));
    }
    let mut lines = probe.lines().skip_while(|l| *l != "@@raylith").skip(1).map(str::to_string);
    let mut next = || lines.next().unwrap_or_default();
    let (abs, named, uname, base, installed) = (next(), next(), next(), next(), next());
    if !abs.starts_with('/') || !base.starts_with('/') {
        return Err(format!("unexpected answer from {host}:\n{probe}"));
    }
    let asset = remote_asset(&uname).ok_or_else(|| format!("Raylith has no raylithd build for {uname} ({host})."))?;

    let file = remote_dir.join(format!("raylithd-{asset}.gz"));
    let bytes = std::fs::read(&file).map_err(|e| format!("this build of Raylith is missing {} ({e}); run `cargo xtask daemon`", file.display()))?;
    let sha = sha_of(&bytes).map_err(|e| format!("{} is damaged ({e}); reinstall Raylith", file.display()))?;

    // a host that can't say what it has ("none") gets ours again
    if installed.trim() != sha {
        progress(format!("Installing raylithd in ~/.raylith on {host} ({} KB)…", bytes.len() / 1024));
        upload(host, &base, &sha, bytes).map_err(|e| format!("could not install raylithd in ~/.raylith on {host}: {e}"))?;
    }
    Ok(Installed { daemon: format!("{base}/raylithd"), dir: format!("{base}/projects/{}", project_name(&abs)), root: abs, named, base, sha })
}

/// Unpacks to a temp name and renames, so a running daemon keeps its file and an
/// interrupted upload (or a full disk) leaves neither a broken program nor a piece of
/// one. The folder is closed to other accounts first: nobody gets to change what's checked.
fn upload(host: &str, base: &str, sha: &str, bytes: Vec<u8>) -> Result<(), String> {
    let version = version_of(&bytes);
    run(
        host,
        &format!(
            "{SHA_FN}; {PRIVATE_FN}; umask 077; b={base}; private \"$b\" && cd \"$b\" || exit 1; true \
             && printf '*\\n' > .gitignore && printf '%s' {about} > README \
             && rm -f raylithd.new && gzip -dc > raylithd.new && chmod 700 raylithd.new \
             && case \"$(sha raylithd.new)\" in {sha}|none) ;; *) echo 'the upload arrived damaged' >&2; false;; esac \
             && mv -f raylithd.new raylithd && echo {version} > version || {{ rm -f raylithd.new; exit 1; }}",
            base = crate::remote_quote(base),
            about = crate::remote_quote(ABOUT),
        ),
        Some(bytes),
    )
    .map(|_| ())
}

/// The daemon.json after @@running in a script's answer.
fn running_in(answer: &str) -> Option<DaemonState> {
    answer.lines().skip_while(|l| *l != "@@running").nth(1).and_then(|l| serde_json::from_str(l).ok())
}

/// Connects to the raylithd already running for this project, or starts one.
///
/// The daemon runs detached (-detach), so it outlives the SSH session: a Claude
/// turn keeps going after the app disconnects, and the next connect lands back
/// in the same conversation. An outdated daemon is replaced only while it is
/// idle; one that is mid-turn is kept until a later connect.
pub fn start_or_reuse(progress: &dyn Fn(String), host: &str, i: &Installed) -> Result<Running, String> {
    let probe = run(
        host,
        &format!(
            "{PRIVATE_FN}; {LIVE_FN}; b={base}; d={dir}; private \"$b\" && private \"$b/projects\" && private \"$d\" \
             && printf '%s\\n' {root} > \"$d/folder\" || exit 1; live \"$d\"; \
             o={root}; o=${{o%/}}/.raylith; [ \"$o\" = \"$b\" ] || for f in raylithd version daemon.json daemon.log open.json; do \
                 [ ! -e \"$o/$f\" ] || {{ echo; echo @@old; break; }}; done; true",
            base = crate::remote_quote(&i.base),
            dir = crate::remote_quote(&i.dir),
            root = crate::remote_quote(&i.root),
        ),
        None,
    )
    .map_err(|e| format!("could not use ~/.raylith on {host}: {e}"))?;
    let reuse = |st: DaemonState| Running { addr: st.addr, token: st.token, root: i.root.clone() };

    if let Some(st) = running_in(&probe) {
        // an older version's daemon was busy when this one started: it may be done now
        if probe.lines().any(|l| l == "@@old") {
            let _ = retire_old(host, i, true); // only tidying: it's tried again at the next connect
        }
        if st.tag == i.sha || st.busy {
            progress(if st.busy {
                format!("Reattaching on {host}: something is still running there…")
            } else {
                format!("Reattaching to raylithd on {host}…")
            });
            return Ok(reuse(st));
        }
        progress(format!("Restarting raylithd on {host} with the new version…"));
        run(host, &format!("kill {pid}; for n in 1 2 3 4 5 6 7 8 9 10; do kill -0 {pid} 2>/dev/null || break; sleep 0.3; done; true", pid = st.pid), None)?;
    } else if let Some(st) = retire_old(host, i, false)? {
        progress(format!("Reattaching on {host}: something is still running there…"));
        return Ok(reuse(st));
    }
    progress(format!("Starting raylithd on {host}…"));
    start(host, i)
}

/// Stops this account's other daemons for the project, and clears up after versions
/// that kept everything in <project>/.raylith.
///
/// They're found by their command line, not by the pid in a file others may have
/// written. An idle one is stopped. A busy one is kept, and returned to connect to if
/// its daemon.json is still only ours; otherwise it finishes by itself and goes at a
/// later connect, or once it's been idle for a day. `keep_ours` leaves the one from
/// ~/.raylith alone. When nobody has one running from the
/// project, everything there goes, but the log and the conversations to reopen first
/// move to ~/.raylith if they're still ours, as they're acted on. raylithd sees to the
/// trash and attachments, which stay in the project.
fn retire_old(host: &str, i: &Installed, keep_ours: bool) -> Result<Option<DaemonState>, String> {
    let answer = run(
        host,
        &format!(
            "{LIVE_FN}; r={root}; n={named}; b={base}; d={dir}; o=${{r%/}}/.raylith; \
             old() {{ ps -ww \"$@\" -o pid= -o args= 2>/dev/null | while read -r p a; do case \"$a\" in \
                 *raylithd*\" -root $r \"*\" -state \"*|*raylithd*\" -root $n \"*\" -state \"*) s=${{a#* -state }}; echo \"$p ${{s%% -tag *}}\";; esac; done; }}; \
             old -U \"$(id -u)\" | while read -r p s; do \
                 if {keep_ours} && [ \"$s\" = \"$d/daemon.json\" ]; then continue; fi; \
                 if grep -q '\"busy\":true' \"$s\" 2>/dev/null; then live \"${{s%/*}}\"; continue; fi; \
                 kill \"$p\"; for t in 1 2 3 4 5 6 7 8 9 10; do kill -0 \"$p\" 2>/dev/null || break; sleep 0.3; done; \
             done; \
             [ -d \"$o\" ] && [ ! -L \"$o\" ] && ! old -A | grep -q '/\\.raylith/daemon\\.json$' && cd \"$o\" || exit 0; \
             rm -f daemon.json daemon.json.tmp; [ \"$o\" = \"$b\" ] || rm -f raylithd raylithd.new version; \
             for f in open.json daemon.log; do [ -f $f ] && [ ! -L $f ] && [ -O $f ] && [ ! -e \"$d/$f\" ] && mv $f \"$d/\"; rm -f $f; done; \
             true",
            root = crate::remote_quote(&i.root),
            named = crate::remote_quote(&i.named),
            base = crate::remote_quote(&i.base),
            dir = crate::remote_quote(&i.dir),
        ),
        None,
    )?;
    Ok(running_in(&answer))
}

/// Starts the raylithd that `ensure` put there, if it still is that one.
fn start(host: &str, i: &Installed) -> Result<Running, String> {
    let out = run(
        host,
        &format!(
            "{SHA_FN}; case \"$(sha {daemon})\" in {sha}|none) ;; *) echo 'the raylithd there is not the one Raylith installed: connect again to replace it' >&2; exit 1;; esac; \
             {daemon} -root {root} -listen 127.0.0.1:0 -state {state} -tag {sha} -idle-exit 24h -detach; \
             s=$?; [ $s != 126 ] || echo 'programs are not allowed to run from its folder there (the disk may be mounted noexec)' >&2; exit $s",
            daemon = crate::remote_quote(&i.daemon),
            root = crate::remote_quote(&i.root),
            state = crate::remote_quote(&format!("{}/daemon.json", i.dir)),
            sha = i.sha,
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

    #[test]
    fn each_project_has_a_folder_of_its_own() {
        assert_eq!(project_name("/srv/site"), "srv+site");
        assert_eq!(project_name("/home/ann/my.site-2"), "home+ann+my.site-2");
        assert_eq!(project_name("/"), "=root");
        // where a character's replaced, the hash keeps them apart
        assert!(project_name("/srv/my site").starts_with("srv+my_site="));
        for (a, b) in [("/srv/my site", "/srv/my_site"), ("/srv/a+b", "/srv/a/b"), ("/srv/a b", "/srv/a'b"), ("/=root", "/"), ("/srv/é", "/srv/è")] {
            assert_ne!(project_name(a), project_name(b));
        }
        let long = format!("/srv/{}", "x".repeat(300));
        assert!(project_name(&long).len() < 120 && project_name(&long) != project_name(&format!("{long}y")));
    }
}
