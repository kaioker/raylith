//! Puts the build in dist/ on GitHub as a release, for the installers and the releases page.
//! The Linux and Windows builds of the same commit are GitHub's own (builds.yml, which
//! starts when VERSION is pushed): this waits for them, so a release is whole from the start
//! and one signature, made here, covers all of it.

use super::{PRODUCT, Res, fresh_dir, last_version, root, run, sign};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

/// What a release starts with; what's new since the last one comes after.
const HOW_TO: &str = "**On a Mac with Apple silicon, or Linux**, install it or update it in a terminal:

```bash
curl -fsSL https://raw.githubusercontent.com/kaioker/raylith/main/install.sh | sh
```

**On Windows**, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/kaioker/raylith/main/install.ps1 | iex
```

Or download it below:

- **Mac**: the `.dmg`. Open it and drag Raylith Editor to Applications. It isn't notarized by Apple, so the first time macOS won't open it: go to System Settings > Privacy & Security and press **Open Anyway**.
- **Windows**: the `setup.exe`. It isn't signed with a Microsoft certificate, so Windows may warn about it: press **More info**, then **Run anyway**.";

const WORKFLOW: &str = "builds.yml";
/// What a release has, by how the files' names end.
const PARTS: [&str; 4] = ["-arm64.dmg", "-linux-amd64.tar.gz", "-linux-arm64.tar.gz", "-windows-x64-setup.exe"];

/// Publishes the version in VERSION, tagged where it was built.
pub fn publish() -> Res {
    sign::ready()?;
    let ver = last_version();
    let tag = format!("v{ver}");
    let built = built_at(&ver)?;
    let dist = root().join("dist");
    files_of(&dist, &ver, &PARTS[..1])?;
    fetch_builds(&built, &dist)?;
    let files = files_of(&dist, &ver, &PARTS)?;
    same_daemons(&dist, &ver)?;
    let sums = dist.join("SHA256SUMS");
    let list = output(Command::new("shasum").args(["-a", "256"]).args(&files).current_dir(&dist))?;
    fs::write(&sums, list + "\n").map_err(|e| format!("{}: {e}", sums.display()))?;
    sign::sign(&sums)?;

    let mut gh = Command::new("gh");
    gh.args(["release", "create", &tag, "--target", &built, "--title", &format!("{PRODUCT} {tag}"), "--notes", &notes(&built)?, "--latest"]);
    run(gh.args(&files).args(["SHA256SUMS", "SHA256SUMS.sig"]).current_dir(&dist))?;
    println!("Published {PRODUCT} {tag}");
    Ok(())
}

/// The commit `ver` was built as. Everything has to be on GitHub, or the tag would be of something else.
fn built_at(ver: &str) -> Res<String> {
    git(&["fetch", "-q", "origin"])?;
    if !git(&["status", "--porcelain"])?.is_empty() {
        return Err("commit your changes first".into());
    }
    if git(&["rev-parse", "HEAD"])? != git(&["rev-parse", "origin/main"])? {
        return Err("this isn't what's on GitHub: push or pull first".into());
    }
    let commit = git(&["log", "-1", "--format=%H", "--", "VERSION"])?;
    if git(&["show", &format!("{commit}:VERSION")])? != ver {
        return Err(format!("no commit has v{ver} in VERSION"));
    }
    Ok(commit)
}

/// Waits for GitHub's builds of `commit` and puts them in `dist`.
fn fetch_builds(commit: &str, dist: &Path) -> Res {
    let run_id = run_of(commit)?;
    println!("Waiting for GitHub's Linux and Windows builds: https://github.com/kaioker/raylith/actions/runs/{run_id}");
    let gh = |args: &[&str]| run(Command::new("gh").args(args).current_dir(root()).stdout(std::process::Stdio::null()));
    gh(&["run", "watch", &run_id, "--exit-status", "--interval", "30"])?;
    let fetched = dist.join("github");
    fresh_dir(&fetched)?;
    gh(&["run", "download", &run_id, "--pattern", "release-*", "--dir", &fetched.to_string_lossy()])?;
    for part in fs::read_dir(&fetched).map_err(|e| e.to_string())? {
        for file in fs::read_dir(part.map_err(|e| e.to_string())?.path()).map_err(|e| e.to_string())? {
            let file = file.map_err(|e| e.to_string())?;
            fs::rename(file.path(), dist.join(file.file_name())).map_err(|e| format!("{}: {e}", file.path().display()))?;
        }
    }
    fs::remove_dir_all(&fetched).map_err(|e| format!("{}: {e}", fetched.display()))
}

/// The run that builds `commit`, which GitHub starts soon after the push.
fn run_of(commit: &str) -> Res<String> {
    for _ in 0..12 {
        let found = output(Command::new("gh").args(["run", "list", "--workflow", WORKFLOW, "--commit", commit, "--limit", "1", "--json", "databaseId", "--jq", ".[].databaseId"]).current_dir(root()))?;
        if !found.is_empty() {
            return Ok(found);
        }
        sleep(Duration::from_secs(10));
    }
    Err(format!("GitHub isn't building {commit}: start {WORKFLOW} on its Actions page"))
}

/// Everyone's raylithd has to be the same file, or a host that's used from a Mac and a PC
/// would reinstall it each time. It is if Go is the same version here and there.
fn same_daemons(dist: &Path, ver: &str) -> Res {
    let daemon = "raylithd-linux-amd64.gz";
    let name = format!("raylith-{ver}-linux-amd64");
    let theirs = Command::new("tar").arg("-xzOf").arg(dist.join(format!("{name}.tar.gz"))).arg(format!("{name}/remote/{daemon}")).output().map_err(|e| format!("tar: {e}"))?;
    let ours = fs::read(dist.join("daemon").join(daemon)).map_err(|e| format!("{daemon}: {e}"))?;
    if theirs.stdout == ours { Ok(()) } else { Err("GitHub's raylithd isn't the same as this Mac's: is `go version` the one in daemon/go.mod?".into()) }
}

/// The builds of `ver` in `dist`, by name: one of each of `parts`.
fn files_of(dist: &Path, ver: &str, parts: &[&str]) -> Res<Vec<String>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dist).map_err(|e| format!("{}: {e}", dist.display()))? {
        let name = entry.map_err(|e| e.to_string())?.file_name().to_string_lossy().to_string();
        if is_build_of(&name, ver) {
            found.push(name);
        }
    }
    found.sort();
    match parts.iter().find(|end| !found.iter().any(|f| f.ends_with(*end))) {
        Some(end) => Err(format!("dist/ has no raylith-{ver}{end}: run cargo xtask build")),
        None => Ok(found),
    }
}

fn is_build_of(name: &str, ver: &str) -> bool {
    let named = [format!("Raylith-Editor-{ver}"), format!("raylith-{ver}")];
    PARTS.iter().any(|end| name.strip_suffix(end).is_some_and(|n| named.iter().any(|m| m == n)))
}

fn notes(built: &str) -> Res<String> {
    let releases = git(&["tag", "--merged", built, "--sort=-creatordate", "--list", "v*"])?;
    let Some(last) = releases.lines().next() else { return Ok(HOW_TO.into()) };
    let log = git(&["log", "--format=%s", &format!("{last}..{built}")])?;
    let news = news(&log);
    Ok(if news.is_empty() { HOW_TO.into() } else { format!("{HOW_TO}\n\n**New since {last}**\n\n{news}") })
}

/// Commit titles as a list, without the ones that only number a build.
fn news(log: &str) -> String {
    let numbers = |l: &str| l.strip_prefix('v').is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'));
    log.lines().filter(|l| !l.is_empty() && !numbers(l)).map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n")
}

fn git(args: &[&str]) -> Res<String> {
    output(Command::new("git").args(args).current_dir(root()))
}

fn output(cmd: &mut Command) -> Res<String> {
    let out = cmd.output().map_err(|e| format!("{cmd:?}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{cmd:?} failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::{is_build_of, news};

    #[test]
    fn only_this_versions_builds() {
        assert!(is_build_of("Raylith-Editor-26.53.02-arm64.dmg", "26.53.02"));
        assert!(is_build_of("raylith-26.53.02-linux-amd64.tar.gz", "26.53.02"));
        assert!(is_build_of("Raylith-Editor-26.53.02-windows-x64-setup.exe", "26.53.02"));
        for other in ["Raylith-Editor-26.53.20-arm64.dmg", "raylith-26.53.02-linux-amd64", "SHA256SUMS", "Raylith Editor.app"] {
            assert!(!is_build_of(other, "26.53.02"), "{other}");
        }
    }

    #[test]
    fn whats_new_leaves_out_the_numbering() {
        assert_eq!(news("v26.53.02\nview the log\nFix it\n\nv26.53.01"), "- view the log\n- Fix it");
    }
}
