//! THIRD_PARTY_NOTICES.txt, which goes into every build beside Raylith's own LICENSE:
//! the libraries compiled into the app (for the machine it's built on) and into
//! raylithd (for every host), with the license texts they came with.

use crate::{Res, TARGETS, root};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Library {
    /// name and version
    name: String,
    license: String,
    home: String,
    texts: Vec<String>,
}

pub fn write(to: &Path) -> Res {
    let mut all = crates()?;
    all.extend(go_modules()?);
    fs::write(to, page(&all)?).map_err(|e| format!("{}: {e}", to.display()))
}

fn output(cmd: &mut Command) -> Res<String> {
    let what = format!("{cmd:?}");
    let out = cmd.output().map_err(|e| format!("{what}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{what} failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("{what}: {e}"))
}

/// The app's crates: what it's built from, without what only builds or tests it.
fn crates() -> Res<Vec<Library>> {
    let native = root().join("native");
    // rustup's own, as for the app's build: native/ picks its toolchain
    let tool = |name: &str| {
        let mut c = Command::new(name);
        c.current_dir(&native).env_remove("RUSTC").env_remove("CARGO");
        c
    };
    let about = output(tool("rustc").arg("-vV"))?;
    let host = about.lines().find_map(|l| l.strip_prefix("host: ")).ok_or("rustc -vV names no host")?;
    let meta = output(tool("cargo").args(["metadata", "--locked", "--format-version", "1", "--filter-platform", host]))?;
    let meta: Value = serde_json::from_str(&meta).map_err(|e| format!("cargo metadata: {e}"))?;
    let used = used(&meta);
    let packages = meta["packages"].as_array().ok_or("cargo metadata lists no packages")?;
    // ours have no source: they're folders here
    packages.iter().filter(|p| !p["source"].is_null() && p["id"].as_str().is_some_and(|id| used.contains(id))).map(library).collect()
}

/// The ids of every package the app is made of, following normal dependencies.
fn used(meta: &Value) -> BTreeSet<&str> {
    let nodes: HashMap<&str, &Value> = meta["resolve"]["nodes"].as_array().into_iter().flatten().filter_map(|n| Some((n["id"].as_str()?, n))).collect();
    let mut seen = BTreeSet::new();
    let mut next: Vec<&str> = meta["resolve"]["root"].as_str().into_iter().collect();
    while let Some(id) = next.pop() {
        if !seen.insert(id) {
            continue;
        }
        let deps = nodes.get(id).and_then(|n| n["deps"].as_array()).into_iter().flatten();
        let normal = |d: &&Value| d["dep_kinds"].as_array().is_some_and(|k| k.iter().any(|k| k["kind"].is_null()));
        next.extend(deps.filter(normal).filter_map(|d| d["pkg"].as_str()));
    }
    seen
}

fn library(p: &Value) -> Res<Library> {
    let text = |key: &str| p[key].as_str().unwrap_or_default().to_string();
    let dir = PathBuf::from(text("manifest_path")).parent().map(Path::to_path_buf).unwrap_or_default();
    let mut files = license_files(&dir)?;
    if let Some(f) = p["license_file"].as_str().map(|f| dir.join(f)).filter(|f| f.is_file() && !files.contains(f)) {
        files.push(f);
    }
    let license = if text("license").is_empty() { "see its text below".into() } else { text("license") };
    let home = if text("repository").is_empty() { format!("https://crates.io/crates/{}", text("name")) } else { text("repository") };
    Ok(Library { name: format!("{} {}", text("name"), text("version")), license, home, texts: read(&files)? })
}

/// raylithd's modules, for every host it's built for, and Go itself.
fn go_modules() -> Res<Vec<Library>> {
    let go = |os: &str, args: &[&str]| output(Command::new("go").args(args).current_dir(root().join("daemon")).env("GOOS", os).env("CGO_ENABLED", "0"));
    let mut modules = BTreeSet::new();
    let hosts: BTreeSet<&str> = TARGETS.iter().map(|(os, _)| *os).collect();
    for os in hosts {
        let list = go(os, &["list", "-deps", "-f", "{{with .Module}}{{if not .Main}}{{.Path}}\t{{.Version}}\t{{.Dir}}{{end}}{{end}}", "."])?;
        modules.extend(list.lines().filter(|l| !l.is_empty()).map(str::to_string));
    }
    let mut all = Vec::new();
    for m in &modules {
        let [path, version, dir] = m.split('\t').collect::<Vec<_>>()[..] else { return Err(format!("go list said {m:?}")) };
        let texts = read(&license_files(Path::new(dir))?)?;
        if texts.is_empty() {
            return Err(format!("{path} came without its license"));
        }
        all.push(Library { name: format!("{path} {version}"), license: "see its text below".into(), home: format!("https://{path}"), texts });
    }
    let env = go("linux", &["env", "GOROOT", "GOVERSION"])?;
    let (goroot, version) = env.trim().split_once('\n').ok_or("go env names no GOROOT")?;
    // some installs (Homebrew's) keep it a folder up
    let dirs = [PathBuf::from(goroot), PathBuf::from(goroot).join("..")];
    let texts = dirs.iter().map(|d| license_files(d)).collect::<Res<Vec<_>>>()?.into_iter().find(|f| !f.is_empty()).ok_or("Go came without its license")?;
    all.push(Library { name: format!("The Go runtime and standard library, {version}"), license: "BSD-3-Clause".into(), home: "https://go.dev".into(), texts: read(&texts)? });
    Ok(all)
}

fn license_files(dir: &Path) -> Res<Vec<PathBuf>> {
    let list = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let is_one = |p: &PathBuf| {
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_uppercase();
        let code = [".RS", ".GO", ".PY", ".JS"].iter().any(|e| name.ends_with(e));
        !code && p.is_file() && ["LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE", "PATENTS"].iter().any(|n| name.starts_with(n))
    };
    let mut files: Vec<PathBuf> = list.filter_map(|e| Some(e.ok()?.path())).filter(is_one).collect();
    files.sort();
    Ok(files)
}

fn read(files: &[PathBuf]) -> Res<Vec<String>> {
    files.iter().map(|f| fs::read(f).map(|b| String::from_utf8_lossy(&b).replace("\r\n", "\n").trim().to_string()).map_err(|e| format!("{}: {e}", f.display()))).collect()
}

/// The list, then each text once with the libraries it came with.
fn page(all: &[Library]) -> Res<String> {
    let mut out = String::from("Raylith Editor is under the MIT License (LICENSE). It's built with the libraries below,\nwhich are under their own licenses.\n\n");
    let list: BTreeSet<String> = all.iter().map(|l| format!("{} ({}) {}\n", l.name, l.license, l.home)).collect();
    out.extend(list);
    out.push_str("The Rust standard library (MIT OR Apache-2.0) https://www.rust-lang.org\n");
    let mut texts: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for l in all {
        for t in &l.texts {
            texts.entry(t).or_default().insert(&l.name);
        }
    }
    let rule = "=".repeat(80);
    for (text, names) in &texts {
        let names: Vec<&str> = names.iter().copied().collect();
        out.push_str(&format!("\n{rule}\n{}\n{rule}\n\n{text}\n", names.join(", ")));
    }
    let bare: BTreeSet<&str> = all.iter().filter(|l| l.texts.is_empty()).map(|l| l.name.as_str()).collect();
    if !bare.is_empty() {
        let mit = fs::read_to_string(root().join("LICENSE")).map_err(|e| format!("LICENSE: {e}"))?;
        let terms = mit.split_once("Permission is").map(|(_, t)| format!("Permission is{t}")).ok_or("LICENSE isn't the MIT License")?;
        let names: Vec<&str> = bare.into_iter().collect();
        out.push_str(&format!(
            "\n{rule}\nThese came without a license text of their own. Their licenses are in the list above;\nthe Apache License 2.0 is among the texts above, and the MIT License's terms are below.\n{}\n{rule}\n\n{terms}",
            names.join(", ")
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_only_what_ships() {
        let dep = |id: &str, kind: Value| serde_json::json!({ "pkg": id, "dep_kinds": [{ "kind": kind }] });
        let meta = serde_json::json!({ "resolve": { "root": "app", "nodes": [
            { "id": "app", "deps": [dep("lib", Value::Null), dep("tester", "dev".into())] },
            { "id": "lib", "deps": [dep("app", Value::Null), dep("deep", Value::Null), dep("builder", "build".into())] },
            { "id": "deep", "deps": [] }, { "id": "tester", "deps": [] }, { "id": "builder", "deps": [] },
        ] } });
        assert_eq!(used(&meta), BTreeSet::from(["app", "deep", "lib"]));
    }

    #[test]
    fn a_shared_text_is_there_once() {
        let lib = |name: &str, texts: &[&str]| Library { name: name.into(), license: "MIT".into(), home: "https://x.example".into(), texts: texts.iter().map(|t| t.to_string()).collect() };
        let p = page(&[lib("a 1", &["SAME"]), lib("b 1", &["SAME"]), lib("bare 1", &[])]).unwrap();
        assert_eq!(p.matches("\nSAME\n").count(), 1);
        assert!(p.contains("a 1, b 1") && p.contains("bare 1 (MIT)") && p.contains("Permission is hereby granted"));
    }
}
