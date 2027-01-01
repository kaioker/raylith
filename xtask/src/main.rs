//! Build tasks for Raylith, in Rust so the repo needs no Node. From anywhere in
//! the repo: `cargo xtask <task>`.
//!
//!   daemon           raylithd for every machine Raylith installs onto over SSH
//!                    (gzipped, dist/daemon/raylithd-<goos>-<goarch>.gz) and for
//!                    this computer (dist/daemon/raylithd), where `cargo run` in
//!                    native/ finds them
//!   build [--debug]  a numbered build of the native app, bundled with its
//!                    daemons: on macOS dist/Raylith Editor.app and a .dmg, on
//!                    Windows a folder and its setup.exe (made by Inno Setup 6),
//!                    elsewhere a folder and a .tar.gz
//!   build --same-version   the same, of the version VERSION has: how GitHub builds
//!                    a release for Linux and Windows (.github/workflows/builds.yml)
//!   release          puts the last build on GitHub, with GitHub's own for Linux and
//!                    Windows, where the installers get them; what it was built from
//!                    has to be committed and pushed
//!   release-key      the key releases are signed with: create, export FILE, import FILE
//!   notices          THIRD_PARTY_NOTICES.txt in dist/: the licenses of the libraries
//!                    in a build, which `build` puts in the bundle
//!   version          the version the next build gets
//!
//! Version: vYY.WW.NN, the ISO year . ISO week . build number that week. NN goes
//! up on every successful release build and starts again at 01 each week. VERSION
//! (at the repo's top, without the "v") is written only once a release build has
//! succeeded; `build --debug` (a test build) is numbered the same but leaves it.
//!
//! The native app's toolchain is pinned in native/rust-toolchain.toml; to build
//! with another installed one of the same version, set RUSTUP_TOOLCHAIN.

mod notices;
mod release;
mod sign;

use chrono::{Datelike, Local, NaiveDate};
use flate2::{Compression, GzBuilder};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs};

const PRODUCT: &str = "Raylith Editor";
#[cfg(target_os = "macos")]
const IDENTIFIER: &str = "com.raylith.editor";

/// Every raylithd build that ships. Hosts are picked by `uname -sm`
/// (remote_asset in crates/raylith-connect/src/install.rs); the Windows builds
/// are this computer's daemon in Windows releases.
const TARGETS: &[(&str, &str)] = &[
    ("linux", "amd64"),
    ("linux", "arm64"),
    ("darwin", "amd64"),
    ("darwin", "arm64"),
    ("freebsd", "amd64"),
    ("freebsd", "arm64"),
    ("windows", "amd64"),
    ("windows", "arm64"),
];

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let res = match args.first().map(String::as_str) {
        Some("daemon") => daemon().map(|_| ()),
        Some("build") => build(args.iter().any(|a| a == "--debug"), args.iter().any(|a| a == "--same-version")),
        Some("release") => release::publish(),
        Some("release-key") => sign::key(&args[1..]),
        Some("notices") => notices().map(|p| println!("wrote {}", p.display())),
        Some("version") => {
            println!("v{}", next_version(&last_version(), Local::now().date_naive()));
            Ok(())
        }
        _ => {
            eprintln!("usage: cargo xtask <daemon | build [--debug] [--same-version] | release | release-key | notices | version>");
            return ExitCode::from(2);
        }
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

type Res<T = ()> = Result<T, String>;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn daemon_dir() -> PathBuf {
    root().join("dist").join("daemon")
}

fn exe(name: &str, goos: &str) -> String {
    if goos == "windows" { format!("{name}.exe") } else { name.to_string() }
}

/// This computer as Go names it.
fn host_target() -> Res<(&'static str, &'static str)> {
    let os = match env::consts::OS {
        "macos" => "darwin",
        "linux" => "linux",
        "freebsd" => "freebsd",
        "windows" => "windows",
        o => return Err(format!("no raylithd build for {o}")),
    };
    let arch = match env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        a => return Err(format!("no raylithd build for {a}")),
    };
    Ok((os, arch))
}

fn run(cmd: &mut Command) -> Res {
    let what = format!("{cmd:?}");
    let st = cmd.status().map_err(|e| format!("{what}: {e}"))?;
    if st.success() { Ok(()) } else { Err(format!("{what} failed ({st})")) }
}

/// Builds every target into dist/daemon; returns the folder.
fn daemon() -> Res<PathBuf> {
    let out = daemon_dir();
    fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let host = host_target()?;
    for &(goos, goarch) in TARGETS {
        let bin = out.join(exe(&format!("raylithd-{goos}-{goarch}"), goos));
        run(Command::new("go")
            // no VCS stamp: the same source gives the same bytes, so hosts reinstall only when it changes
            .args(["build", "-trimpath", "-buildvcs=false", "-ldflags=-s -w", "-o"])
            .arg(&bin)
            .arg(".")
            .current_dir(root().join("daemon"))
            .env("GOOS", goos)
            .env("GOARCH", goarch)
            .env("CGO_ENABLED", "0"))?;
        let bytes = fs::read(&bin).map_err(|e| e.to_string())?;
        if (goos, goarch) == host {
            let local = out.join(exe("raylithd", goos));
            // a new file, not the old one written over: macOS remembers a signed binary's
            // signature by its file, and kills the new one if it's written in place
            match fs::remove_file(&local) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", local.display())),
                _ => {}
            }
            fs::copy(&bin, &local).map_err(|e| format!("{}: {e}", local.display()))?;
            println!("built {}", local.display());
        }
        let gz = out.join(format!("raylithd-{goos}-{goarch}.gz"));
        fs::write(&gz, gzip(&bytes)?).map_err(|e| e.to_string())?;
        fs::remove_file(&bin).map_err(|e| e.to_string())?;
        println!("built {} ({:.1} MB)", gz.display(), fs::metadata(&gz).map(|m| m.len()).unwrap_or(0) as f64 / 1e6);
    }
    Ok(out)
}

/// gzip with no name and mtime 0: the same binary gives the same bytes (and install version).
fn gzip(bytes: &[u8]) -> Res<Vec<u8>> {
    let mut enc = GzBuilder::new().mtime(0).write(Vec::new(), Compression::best());
    enc.write_all(bytes).map_err(|e| e.to_string())?;
    enc.finish().map_err(|e| e.to_string())
}

fn last_version() -> String {
    fs::read_to_string(root().join("VERSION")).unwrap_or_default().trim().to_string()
}

/// The version after `last` (VERSION's contents) on `day`: YY.WW.NN.
fn next_version(last: &str, day: NaiveDate) -> String {
    let w = day.iso_week();
    let yw = format!("{:02}.{:02}", w.year() % 100, w.week());
    let n = last.strip_prefix(&format!("{yw}.")).and_then(|n| n.parse::<u32>().ok()).map_or(1, |n| n + 1);
    format!("{yw}.{n:02}")
}

/// Macs want semver, which has no leading zeros: 26.51.02 -> 26.51.2.
#[cfg(any(target_os = "macos", test))]
fn semver(v: &str) -> String {
    v.split('.').map(|p| p.parse::<u32>().map(|n| n.to_string()).unwrap_or_else(|_| p.to_string())).collect::<Vec<_>>().join(".")
}

fn notices() -> Res<PathBuf> {
    let to = root().join("dist").join("THIRD_PARTY_NOTICES.txt");
    fs::create_dir_all(root().join("dist")).map_err(|e| e.to_string())?;
    notices::write(&to)?;
    Ok(to)
}

/// Raylith's license and its libraries', into the bundle.
fn copy_licenses(to: &Path) -> Res {
    copy(&root().join("LICENSE"), &to.join("LICENSE"))?;
    copy(&notices()?, &to.join("THIRD_PARTY_NOTICES.txt"))
}

fn home() -> Option<PathBuf> {
    env::home_dir().filter(|h| h.components().count() > 1)
}

/// The compiler's flags for a release: file paths, which panics and logs name, without
/// the folders of whoever builds it. RUSTFLAGS that are set still count.
fn without_paths() -> String {
    let mut flags: Vec<String> = env::var("RUSTFLAGS").unwrap_or_default().split_whitespace().map(str::to_string).collect();
    let cargo_home = env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".cargo")));
    // the last that fits is the one used
    let folders = [(home(), "home"), (cargo_home, "cargo"), (Some(root()), "raylith")];
    flags.extend(folders.into_iter().filter_map(|(dir, name)| Some(format!("--remap-path-prefix={}={name}", dir?.display()))));
    flags.join("\x1f")
}

/// Fails if a file that ships names the home folder of whoever built it.
fn names_no_home(file: &Path) -> Res {
    let Some(home) = home() else { return Ok(()) };
    let bytes = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let name = home.to_string_lossy();
    let at: Vec<usize> = bytes.windows(name.len()).enumerate().filter(|(_, w)| *w == name.as_bytes()).map(|(i, _)| i).collect();
    if at.is_empty() {
        return Ok(());
    }
    let some: Vec<String> = at.iter().take(20).map(|i| bytes[*i..].iter().take(160).take_while(|b| (b' '..=b'~').contains(*b)).map(|b| *b as char).collect()).collect();
    Err(format!("{} names your home folder in {} places, so it can't be shared:\n  {}", file.display(), at.len(), some.join("\n  ")))
}

/// The same as without_paths for the libraries in C. (A Mac's have none to leave out, and
/// Microsoft's compiler has no such flag.)
fn c_without_paths(flags: &str) -> String {
    let mut all = env::var(flags).unwrap_or_default();
    if let Some(home) = home().filter(|_| cfg!(target_os = "linux")) {
        all.push_str(&format!(" -ffile-prefix-map={}=home", home.display()));
    }
    all.trim().to_string()
}

fn build(debug: bool, same_version: bool) -> Res {
    let ver = if same_version { last_version() } else { next_version(&last_version(), Local::now().date_naive()) };
    println!("Building {PRODUCT} v{ver}");
    let daemons = daemon()?;

    let native = root().join("native");
    // rustup's `cargo`, not $CARGO (the xtask's own): native/ picks its toolchain (rust-toolchain.toml)
    let mut cargo = Command::new("cargo");
    cargo.arg("build").current_dir(&native).env("RAYLITH_VERSION", &ver);
    cargo.env_remove("RUSTC").env_remove("CARGO");
    if !debug {
        cargo.arg("--release").env("CARGO_ENCODED_RUSTFLAGS", without_paths()).env_remove("RUSTFLAGS");
        cargo.env("CFLAGS", c_without_paths("CFLAGS")).env("CXXFLAGS", c_without_paths("CXXFLAGS"));
    }
    run(&mut cargo)?;
    let (goos, goarch) = host_target()?;
    // where cargo put it: CARGO_TARGET_DIR (relative to native/, where cargo ran) or native/target
    let target = env::var_os("CARGO_TARGET_DIR").map_or_else(|| native.join("target"), |d| native.join(d));
    let app_bin = target.join(if debug { "debug" } else { "release" }).join(exe("raylith", goos));
    let local_daemon = daemons.join(exe("raylithd", goos));
    if !debug {
        for bin in [&app_bin, &local_daemon] {
            names_no_home(bin)?;
        }
    }
    let remotes: Vec<PathBuf> = TARGETS.iter().map(|(o, a)| daemons.join(format!("raylithd-{o}-{a}.gz"))).collect();

    let dist = root().join("dist");
    #[cfg(target_os = "macos")]
    let made = bundle_mac(&dist, &ver, goarch, &app_bin, &local_daemon, &remotes)?;
    #[cfg(not(target_os = "macos"))]
    let made = bundle_folder(&dist, &ver, goos, goarch, &app_bin, &local_daemon, &remotes)?;
    if !debug {
        fs::write(root().join("VERSION"), format!("{ver}\n")).map_err(|e| e.to_string())?;
    }
    println!("Built {PRODUCT} v{ver}: {}", made.display());
    Ok(())
}

fn copy(from: &Path, to: &Path) -> Res {
    fs::copy(from, to).map(|_| ()).map_err(|e| format!("copy {} -> {}: {e}", from.display(), to.display()))
}

fn fresh_dir(p: &Path) -> Res {
    if p.exists() {
        fs::remove_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// dist/Raylith Editor.app (raylithd next to the app binary, the host builds in
/// Resources/remote, where native/src/connect.rs looks) and a .dmg of it.
#[cfg(target_os = "macos")]
fn bundle_mac(dist: &Path, ver: &str, arch: &str, app_bin: &Path, daemon: &Path, remotes: &[PathBuf]) -> Res<PathBuf> {
    let app = dist.join(format!("{PRODUCT}.app"));
    fresh_dir(&app)?;
    let contents = app.join("Contents");
    let (macos, res) = (contents.join("MacOS"), contents.join("Resources"));
    fs::create_dir_all(res.join("remote")).map_err(|e| e.to_string())?;
    fs::create_dir_all(&macos).map_err(|e| e.to_string())?;
    copy(app_bin, &macos.join("raylith"))?;
    copy(daemon, &macos.join("raylithd"))?;
    for r in remotes {
        copy(r, &res.join("remote").join(r.file_name().unwrap()))?;
    }
    copy(&root().join("native/resources/icon.icns"), &res.join("icon.icns"))?;
    copy(&root().join("install.sh"), &res.join("install.sh"))?; // what it updates itself with (updates.rs)
    copy_licenses(&res)?;
    let sv = semver(ver);
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>{PRODUCT}</string>
  <key>CFBundleDisplayName</key><string>{PRODUCT}</string>
  <key>CFBundleIdentifier</key><string>{IDENTIFIER}</string>
  <key>CFBundleExecutable</key><string>raylith</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{sv}</string>
  <key>CFBundleVersion</key><string>{sv}</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
"#
    );
    fs::write(contents.join("Info.plist"), plist).map_err(|e| e.to_string())?;
    // ad-hoc signature, so Apple silicon runs it and Gatekeeper sees one sealed bundle
    run(Command::new("codesign").args(["--force", "--deep", "--sign", "-"]).arg(&app))?;

    // the .dmg: the app and a link to /Applications to drag it onto
    let stage = dist.join("dmg-stage");
    fresh_dir(&stage)?;
    run(Command::new("cp").arg("-R").arg(&app).arg(&stage))?;
    std::os::unix::fs::symlink("/Applications", stage.join("Applications")).map_err(|e| e.to_string())?;
    let dmg = dist.join(format!("Raylith-Editor-{ver}-{arch}.dmg"));
    let _ = fs::remove_file(&dmg);
    run(Command::new("hdiutil").args(["create", "-quiet", "-volname", PRODUCT, "-format", "UDZO", "-srcfolder"]).arg(&stage).arg(&dmg))?;
    let _ = fs::remove_dir_all(&stage);
    Ok(dmg)
}

/// Linux, FreeBSD and Windows: a folder (raylith, raylithd, remote/, and the script it updates
/// itself with) and a package of it.
#[cfg(not(target_os = "macos"))]
fn bundle_folder(dist: &Path, ver: &str, os: &str, arch: &str, app_bin: &Path, daemon: &Path, remotes: &[PathBuf]) -> Res<PathBuf> {
    let name = format!("raylith-{ver}-{os}-{arch}");
    let dir = dist.join(&name);
    fresh_dir(&dir.join("remote"))?;
    copy(app_bin, &dir.join(exe("raylith", os)))?;
    copy(daemon, &dir.join(exe("raylithd", os)))?;
    for r in remotes {
        copy(r, &dir.join("remote").join(r.file_name().unwrap()))?;
    }
    copy_licenses(&dir)?;
    if os == "windows" {
        copy(&root().join("install.ps1"), &dir.join("install.ps1"))?;
        return windows_setup(dist, ver, &dir);
    }
    copy(&root().join("install.sh"), &dir.join("install.sh"))?;
    copy(&root().join("native/resources/icon.png"), &dir.join("icon.png"))?; // for its place in the menu
    let archive = dist.join(format!("{name}.tar.gz"));
    let _ = fs::remove_file(&archive);
    run(Command::new("tar").arg("-czf").arg(&archive).arg("-C").arg(dist).arg(&name))?;
    Ok(archive)
}

/// The setup.exe of the app in `dir`, by Inno Setup (raylith.iss).
#[cfg(not(target_os = "macos"))]
fn windows_setup(dist: &Path, ver: &str, dir: &Path) -> Res<PathBuf> {
    let name = format!("Raylith-Editor-{ver}-windows-x64-setup"); // install.ps1 knows it by its end
    let programs = env::var_os("ProgramFiles(x86)").map(|p| PathBuf::from(p).join("Inno Setup 6").join("ISCC.exe"));
    let iscc = programs.filter(|p| p.is_file()).unwrap_or_else(|| "iscc".into());
    let define = |key: &str, value: &Path| format!("/D{key}={}", value.display());
    run(Command::new(iscc)
        .arg("/Qp")
        .args([format!("/DVersion={ver}"), format!("/DName={name}"), define("From", dir), define("To", dist)])
        .arg(root().join("xtask").join("raylith.iss")))?;
    Ok(dist.join(format!("{name}.exe")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn a_home_folder_is_found() {
        let file = env::temp_dir().join(format!("raylith-home-{}", std::process::id()));
        fs::write(&file, "\0src/main.rs\0").unwrap();
        assert!(names_no_home(&file).is_ok());
        fs::write(&file, format!("\0{}/x.rs\0", home().unwrap().display())).unwrap();
        assert!(names_no_home(&file).is_err());
        fs::remove_file(&file).unwrap();
    }

    #[test]
    fn versions() {
        assert_eq!(next_version("26.51.10", d(2026, 12, 17)), "26.51.11");
        assert_eq!(next_version("26.50.04", d(2026, 12, 17)), "26.51.01");
        assert_eq!(next_version("", d(2026, 12, 17)), "26.51.01");
        // ISO year: 2027-01-01 is a Friday, still in 2026's week 53
        assert_eq!(next_version("", d(2027, 1, 1)), "26.53.01");
        assert_eq!(next_version("26.53.09", d(2027, 1, 4)), "27.01.01");
        assert_eq!(semver("26.51.02"), "26.51.2");
    }

    #[test]
    fn gzip_is_stable() {
        assert_eq!(gzip(b"raylithd").unwrap(), gzip(b"raylithd").unwrap());
    }
}
