//! Files from this computer to the host: what a drop holds (folders walked),
//! which of them are already there, and sending each one in chunks over
//! fs.upload, which writes a part file and renames it into place when done.

use crate::rpc::Rpc;
use futures::AsyncReadExt as _;
use serde_json::json;
use std::path::{Path, PathBuf};

/// fs.upload's chunk: big enough to be quick, small enough for one WebSocket message.
pub const CHUNK: usize = 1 << 20;
/// The most files one drop sends (a folder walk stops there).
pub const MAX_FILES: usize = 20_000;

/// One file to send: where it is here, and its path in the project.
pub struct Item {
    pub local: PathBuf,
    pub remote: String,
}

/// What a drop of `tops` into `dir` sends, and the project paths of the
/// dropped things themselves (to select afterwards). Hidden folders inside
/// dropped folders are skipped, as `walk` does.
pub fn collect(tops: &[PathBuf], dir: &str, map: impl Fn(&str) -> String) -> (Vec<Item>, Vec<String>) {
    let mut items = Vec::new();
    let mut names = Vec::new();
    for top in tops {
        let Some(name) = top.file_name().map(|n| map(&n.to_string_lossy())) else { continue };
        if name.is_empty() {
            continue;
        }
        let at = join(dir, &name);
        if top.is_dir() {
            for f in walk(top, MAX_FILES.saturating_sub(items.len())) {
                let rel = f.strip_prefix(top).map(|r| r.components().map(|c| map(&c.as_os_str().to_string_lossy())).collect::<Vec<_>>().join("/"));
                let Ok(rel) = rel else { continue };
                items.push(Item { local: f, remote: format!("{at}/{rel}") });
            }
        } else if top.is_file() {
            items.push(Item { local: top.clone(), remote: at.clone() });
        }
        names.push(at);
        if items.len() >= MAX_FILES {
            break;
        }
    }
    (items, names)
}

/// The files under `dir`, folders walked with an explicit stack and at most `max` files.
pub fn walk(dir: &Path, max: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if out.len() >= max {
                return out;
            }
            let hidden = e.file_name().to_string_lossy().starts_with('.');
            match e.file_type() {
                Ok(t) if t.is_dir() && !hidden => stack.push(e.path()),
                Ok(t) if t.is_file() => out.push(e.path()),
                _ => {}
            }
        }
    }
    out
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") }
}

/// The project paths among `items` that already exist on the host.
pub async fn existing(rpc: &Rpc, items: &[Item]) -> Vec<String> {
    let mut there = Vec::new();
    for it in items {
        if rpc.call("fs.stat", json!({ "path": it.remote })).await.is_ok() {
            there.push(it.remote.clone());
        }
    }
    there
}

/// The question before replacing: (message, detail listing up to six names).
pub fn replace_question(there: &[String], dir: &str) -> (String, String) {
    let n = there.len();
    let mut list = there.iter().take(6).map(|p| p.rsplit('/').next().unwrap_or(p)).collect::<Vec<_>>().join("\n");
    if n > 6 {
        list.push_str(&format!("\n…and {} more", n - 6));
    }
    let place = if dir.is_empty() { "the project" } else { dir };
    let msg = if n == 1 { format!("This file is already in {place}:") } else { format!("{n} files are already in {place}:") };
    (msg, list)
}

/// Total bytes to send, for the progress bar (at least 1).
pub fn total_size(items: &[Item]) -> u64 {
    items.iter().map(|it| std::fs::metadata(&it.local).map_or(0, |m| m.len())).sum::<u64>().max(1)
}

/// One file going up, a chunk per `step`; the number of steps is fixed by
/// the file's size when it was opened.
pub struct Sending {
    file: smol::fs::File,
    remote: String,
    overwrite: bool,
    buf: Vec<u8>,
    chunks: u64,
    k: u64,
    offset: u64,
}

impl Sending {
    pub async fn open(it: &Item, overwrite: bool) -> Result<Self, String> {
        let err = |e: std::io::Error| format!("{}: {e}", it.local.display());
        let file = smol::fs::File::open(&it.local).await.map_err(err)?;
        let size = file.metadata().await.map_err(err)?.len();
        let chunks = size.div_ceil(CHUNK as u64).max(1); // an empty file is one empty chunk
        Ok(Self { file, remote: it.remote.clone(), overwrite, buf: vec![0u8; CHUNK], chunks, k: 0, offset: 0 })
    }

    /// Sends the next chunk: its size, or None once the file is in place.
    pub async fn step(&mut self, rpc: &Rpc) -> Result<Option<u64>, String> {
        use base64::Engine as _;
        if self.k >= self.chunks {
            return Ok(None);
        }
        let n = read_full(&mut self.file, &mut self.buf).await.map_err(|e| format!("{}: {e}", self.remote))?;
        self.k += 1;
        let data = base64::engine::general_purpose::STANDARD.encode(&self.buf[..n]);
        let params = json!({ "path": self.remote, "data": data, "offset": self.offset, "done": self.k == self.chunks, "overwrite": self.overwrite });
        rpc.call("fs.upload", params).await?;
        self.offset += n as u64;
        Ok(Some(n as u64))
    }
}

/// Fills `buf` unless the file ends first; the bytes read.
async fn read_full(file: &mut smol::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        let k = file.read(&mut buf[n..]).await?;
        if k == 0 {
            break;
        }
        n += k;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::{collect, replace_question};

    #[test]
    fn collects_folders_and_files() {
        let tmp = std::env::temp_dir().join(format!("raylith-upload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp); // left over from an earlier run, or not there
        std::fs::create_dir_all(tmp.join("pics/.git")).unwrap();
        std::fs::write(tmp.join("pics/a.png"), b"a").unwrap();
        std::fs::write(tmp.join("pics/.git/x"), b"x").unwrap();
        std::fs::write(tmp.join("one.txt"), b"1").unwrap();
        let (items, names) = collect(&[tmp.join("pics"), tmp.join("one.txt")], "docs", str::to_string);
        let mut remote: Vec<_> = items.iter().map(|i| i.remote.as_str()).collect();
        remote.sort();
        assert_eq!(remote, ["docs/one.txt", "docs/pics/a.png"]);
        assert_eq!(names, ["docs/pics", "docs/one.txt"]);
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn question() {
        let there: Vec<String> = (0..8).map(|i| format!("d/f{i}")).collect();
        let (msg, list) = replace_question(&there, "");
        assert_eq!(msg, "8 files are already in the project:");
        assert!(list.starts_with("f0\nf1") && list.ends_with("…and 2 more"));
        assert_eq!(replace_question(&there[..1], "d").0, "This file is already in d:");
    }
}

/// Against a real raylithd: `cargo test -- --ignored` (see testkit).
#[cfg(test)]
mod wire {
    use super::{Sending, collect, existing};
    use serde_json::json;

    #[test]
    #[ignore]
    fn chunks_and_replace() {
        let d = crate::testkit::daemon("upload");
        let here = std::env::temp_dir().join(format!("raylith-wire-src-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&here); // left from an earlier run, or not there
        std::fs::create_dir_all(here.join("drop/sub")).expect("dir");
        let big: Vec<u8> = (0..2_500_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(here.join("drop/big.bin"), &big).expect("write");
        std::fs::write(here.join("drop/sub/empty.txt"), b"").expect("write");
        let dir = format!("raylith-wiretest-{}", std::process::id());
        let (items, names) = collect(&[here.join("drop")], &dir, str::to_string);
        assert_eq!(items.len(), 2);
        smol::block_on(async {
            assert!(existing(&d.rpc, &items).await.is_empty());
            for it in &items {
                let mut f = Sending::open(it, false).await.expect("open");
                let mut steps = 0;
                while f.step(&d.rpc).await.expect("step").is_some() {
                    steps += 1;
                }
                assert_eq!(steps, if it.remote.ends_with("big.bin") { 3 } else { 1 });
            }
            assert_eq!(existing(&d.rpc, &items).await.len(), 2);
            let big_remote = format!("{dir}/drop/big.bin");
            let st = d.rpc.call("fs.stat", json!({ "path": big_remote })).await.expect("stat");
            assert_eq!(st["size"].as_u64(), Some(2_500_000), "{st}");
            // a second upload without overwrite is refused; with it, it replaces
            let mut again = Sending::open(&items[0], false).await.expect("open");
            let refused = loop {
                match again.step(&d.rpc).await {
                    Ok(Some(_)) => {}
                    Ok(None) => break false,
                    Err(_) => break true,
                }
            };
            assert!(refused, "replaced without being asked");
            let mut f = Sending::open(&items[0], true).await.expect("open");
            while f.step(&d.rpc).await.expect("step").is_some() {}
            d.rpc.call("fs.trash", json!({ "paths": [dir] })).await.expect("clean up");
        });
        assert_eq!(names, [format!("{dir}/drop")]);
        std::fs::remove_dir_all(&here).expect("clean up");
    }
}
