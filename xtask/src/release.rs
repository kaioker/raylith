//! Puts the build in dist/ on GitHub as a release, for install.sh and the releases page.

use super::{PRODUCT, Res, last_version, root, run, sign};
use std::fs;
use std::path::Path;
use std::process::Command;

/// What a release starts with; what's new since the last one comes after.
const HOW_TO: &str = "**On a Mac with Apple silicon**, install it or update it in Terminal:

```bash
curl -fsSL https://raw.githubusercontent.com/kaioker/raylith/main/install.sh | sh
```

Or download the `.dmg` below, open it and drag Raylith Editor to Applications. It isn't notarized by Apple, so the first time macOS won't open it: go to System Settings > Privacy & Security and press **Open Anyway**.";

/// Publishes the version in VERSION, tagged where it was built.
pub fn publish() -> Res {
    sign::ready()?;
    let ver = last_version();
    let tag = format!("v{ver}");
    let built = built_at(&ver)?;
    let dist = root().join("dist");
    let files = files_of(&dist, &ver)?;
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

/// The builds of `ver` in `dist`, by name.
fn files_of(dist: &Path, ver: &str) -> Res<Vec<String>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dist).map_err(|e| format!("{}: {e}", dist.display()))? {
        let name = entry.map_err(|e| e.to_string())?.file_name().to_string_lossy().to_string();
        if is_build_of(&name, ver) {
            found.push(name);
        }
    }
    found.sort();
    if found.is_empty() { Err(format!("dist/ has no build of v{ver}: run cargo xtask build")) } else { Ok(found) }
}

fn is_build_of(name: &str, ver: &str) -> bool {
    [".dmg", ".tar.gz", ".zip"].iter().any(|end| name.ends_with(end)) && name.to_lowercase().starts_with("raylith-") && name.contains(&format!("-{ver}-"))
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
        for other in ["Raylith-Editor-26.53.20-arm64.dmg", "raylith-26.53.02-linux-amd64", "SHA256SUMS", "Raylith Editor.app"] {
            assert!(!is_build_of(other, "26.53.02"), "{other}");
        }
    }

    #[test]
    fn whats_new_leaves_out_the_numbering() {
        assert_eq!(news("v26.53.02\nview the log\nFix it\n\nv26.53.01"), "- view the log\n- Fix it");
    }
}
