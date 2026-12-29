//! Lists the hosts in ~/.ssh/config for the Connect screen, like VS Code's
//! Remote-SSH, except that every file pulled in with `Include` becomes its own
//! group. A group is named after its file (`config.d/work` -> "work"), or by a
//! `# Group: Name` comment placed before the file's first directive. A
//! `# raylith-exempt` comment in a Host block marks a host that can't have raylithd.
//!
//! Follows ssh's rules where they matter for a host list: `~` expansion,
//! relative Include paths resolve against ~/.ssh, glob patterns (sorted),
//! nesting up to 16 deep, wildcard and negated Host patterns are skipped, and
//! the first definition of an alias (and of HostName/User/Port) wins.

use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

const MAX_DEPTH: usize = 16; // ssh's own Include limit

#[derive(Serialize, Clone, Debug)]
pub struct SshHost {
    pub alias: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: Option<String>,
    /// marked `# raylith-exempt`: it can't have raylithd, so it only gets a terminal
    pub exempt: bool,
}

#[derive(Serialize, Debug)]
pub struct SshGroup {
    pub name: String,
    pub file: String, // shown as a tooltip, with ~ for the home folder
    pub hosts: Vec<SshHost>,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Groups in file order; groups with no concrete hosts are left out.
pub fn load() -> Vec<SshGroup> {
    let home = home();
    let ssh_dir = home.join(".ssh");
    let mut p = Parser { home, ssh_dir: ssh_dir.clone(), groups: vec![], files: HashSet::new(), aliases: HashSet::new() };
    p.file(&ssh_dir.join("config"), 0);
    p.groups.retain(|g| !g.hosts.is_empty());
    p.groups
}

/// Whether `host` (an alias, maybe with `user@`) is marked `# raylith-exempt`.
pub fn exempt(groups: &[SshGroup], host: &str) -> bool {
    let alias = host.rsplit('@').next().unwrap_or(host);
    groups.iter().flat_map(|g| &g.hosts).any(|h| h.exempt && h.alias == alias)
}

/// `# raylith-exempt`, whatever is said after it.
fn is_exempt_mark(line: &str) -> bool {
    line.strip_prefix('#').and_then(|c| c.split_whitespace().next()).is_some_and(|w| w.trim_end_matches(':').eq_ignore_ascii_case("raylith-exempt"))
}

struct Parser {
    home: PathBuf,
    ssh_dir: PathBuf,
    groups: Vec<SshGroup>,
    files: HashSet<PathBuf>,   // already read, so a loop of Includes ends
    aliases: HashSet<String>,  // first definition wins, as in ssh
}

impl Parser {
    fn file(&mut self, path: &Path, depth: usize) {
        let key = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if depth > MAX_DEPTH || !self.files.insert(key) {
            return;
        }
        let Ok(text) = fs::read_to_string(path) else { return };

        let gi = self.groups.len();
        self.groups.push(SshGroup { name: self.default_name(path, depth), file: self.display(path), hosts: vec![] });

        let mut current: Vec<usize> = vec![]; // indexes into this group's hosts for the open Host block
        let mut seen_directive = false;
        let mut above = false; // a mark right above a Host line is about that one
        let lines: Vec<&str> = text.lines().collect();
        for (n, raw) in lines.iter().enumerate() {
            let line = raw.trim();
            if is_exempt_mark(line) {
                let next = lines[n + 1..].iter().map(|l| l.trim()).find(|l| !l.starts_with('#')).unwrap_or_default();
                if !raw.starts_with(char::is_whitespace) && split_directive(next).0.eq_ignore_ascii_case("host") {
                    above = true;
                } else {
                    current.iter().for_each(|&i| self.groups[gi].hosts[i].exempt = true);
                }
                continue;
            }
            if line.is_empty() {
                continue;
            }
            if let Some(comment) = line.strip_prefix('#') {
                if !seen_directive {
                    let c = comment.trim();
                    if c.len() > 6 && c[..6].eq_ignore_ascii_case("group:") {
                        let name = c[6..].trim();
                        if !name.is_empty() {
                            self.groups[gi].name = name.to_string();
                        }
                    }
                }
                continue;
            }
            seen_directive = true;
            let (key, value) = split_directive(line);
            match key.to_ascii_lowercase().as_str() {
                "host" => {
                    current.clear();
                    let exempt = std::mem::take(&mut above);
                    for pat in tokens(value) {
                        if pat.starts_with('!') || pat.contains('*') || pat.contains('?') || !self.aliases.insert(pat.clone()) {
                            continue;
                        }
                        current.push(self.groups[gi].hosts.len());
                        self.groups[gi].hosts.push(SshHost { alias: pat, hostname: None, user: None, port: None, exempt });
                    }
                }
                "match" => current.clear(),
                "hostname" | "user" | "port" => {
                    let v = tokens(value).into_iter().next();
                    for &i in &current {
                        let h = &mut self.groups[gi].hosts[i];
                        let slot = match key.to_ascii_lowercase().as_str() {
                            "hostname" => &mut h.hostname,
                            "user" => &mut h.user,
                            _ => &mut h.port,
                        };
                        if slot.is_none() {
                            *slot = v.clone();
                        }
                    }
                }
                "include" => {
                    for pat in tokens(value) {
                        for f in glob(&self.resolve(&pat)) {
                            self.file(&f, depth + 1);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn default_name(&self, path: &Path, depth: usize) -> String {
        if depth == 0 {
            return "Hosts".into();
        }
        let stem = path.file_stem().or_else(|| path.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        // "20-home" -> "home": numbers are often there only to order the files
        let digits = stem.len() - stem.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let name = match stem[digits..].strip_prefix(['-', '_', '.', ' ']) {
            Some(rest) if digits > 0 && !rest.is_empty() => rest.to_string(),
            _ => stem,
        };
        if name.is_empty() { self.display(path) } else { name }
    }

    fn resolve(&self, p: &str) -> PathBuf {
        if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
            return self.home.join(rest);
        }
        let path = PathBuf::from(p);
        if path.is_absolute() { path } else { self.ssh_dir.join(path) }
    }

    fn display(&self, p: &Path) -> String {
        match p.strip_prefix(&self.home) {
            Ok(rest) => format!("~/{}", rest.to_string_lossy().replace('\\', "/")),
            Err(_) => p.to_string_lossy().into_owned(),
        }
    }
}

/// "Key value", "Key=value" or "Key = value".
fn split_directive(line: &str) -> (&str, &str) {
    let end = line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len());
    let (key, rest) = line.split_at(end);
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    (key, rest)
}

/// Whitespace-separated words; double quotes group words, and a trailing comment ends the list.
fn tokens(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    let mut has = false;
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                has = true;
            }
            '#' if !quoted && !has => break,
            c if c.is_whitespace() && !quoted => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

/// Expands * and ? in any path component; results sorted, files only.
fn glob(path: &Path) -> Vec<PathBuf> {
    let mut acc = vec![PathBuf::new()];
    for comp in path.components() {
        let s = comp.as_os_str().to_string_lossy();
        let wild = matches!(comp, Component::Normal(_)) && (s.contains('*') || s.contains('?'));
        if !wild {
            acc.iter_mut().for_each(|a| a.push(comp));
            continue;
        }
        let mut next = vec![];
        for base in &acc {
            let Ok(rd) = fs::read_dir(base) else { continue };
            let mut names: Vec<String> = rd
                .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
                .filter(|n| (s.starts_with('.') || !n.starts_with('.')) && wildcard(&s, n))
                .collect();
            names.sort();
            next.extend(names.into_iter().map(|n| base.join(n)));
        }
        acc = next;
    }
    acc.into_iter().filter(|p| p.is_file()).collect()
}

fn wildcard(pat: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (pat.chars().collect(), s.chars().collect());
    let (mut pi, mut si, mut star, mut mark) = (0, 0, None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directives_and_tokens() {
        assert_eq!(split_directive("Host a b"), ("Host", "a b"));
        assert_eq!(split_directive("Port=22"), ("Port", "22"));
        assert_eq!(split_directive("User = me"), ("User", "me"));
        assert_eq!(tokens(r#"a "b c" d # note"#), vec!["a", "b c", "d"]);
        assert!(wildcard("*.conf", "work.conf"));
        assert!(wildcard("h?st*", "host1"));
        assert!(!wildcard("*.conf", "work.txt"));
    }

    #[test]
    fn exempt_hosts() {
        let dir = std::env::temp_dir().join(format!("raylith-ssh-exempt-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let config = "Host fw switch\n  HostName 10.0.0.1\n  # Raylith-Exempt: no shell\n  User admin\n\nHost plain\n  User me\n# raylith-exempt\nHost above\n  User me\nHost last\n  User me\n  # raylith-exempt\nHost after\n  # raylith-exempted\nHost flat\nUser me\n# raylith-exempt\n\nHost end\n";
        fs::write(dir.join("config"), config).unwrap();
        let mut p = Parser { home: dir.clone(), ssh_dir: dir.clone(), groups: vec![], files: HashSet::new(), aliases: HashSet::new() };
        p.file(&dir.join("config"), 0);
        let marked: Vec<&str> = p.groups[0].hosts.iter().filter(|h| h.exempt).map(|h| h.alias.as_str()).collect();
        assert_eq!(marked, ["fw", "switch", "above", "last", "flat"]);
        assert!(exempt(&p.groups, "admin@fw") && !exempt(&p.groups, "plain") && !exempt(&p.groups, "typed"));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn includes_become_groups() {
        let dir = std::env::temp_dir().join(format!("raylith-ssh-test-{}", std::process::id()));
        let ssh = dir.join(".ssh");
        fs::create_dir_all(ssh.join("config.d")).unwrap();
        fs::write(ssh.join("config"), "Include config.d/*\nHost main1 *.wild !neg\n  HostName 10.0.0.1\n  User root\nHost work1\n  HostName overridden\n").unwrap();
        fs::write(ssh.join("config.d/work"), "# Group: Work servers\nHost work1 work2\n  HostName w.example\n  Port 2222\nInclude ~/.ssh/nested.conf\n").unwrap();
        fs::write(ssh.join("config.d/20-home.conf"), "Host nas\n").unwrap();
        fs::write(ssh.join("nested.conf"), "Host deep\nInclude config.d/*\n").unwrap(); // loop: ignored

        let mut p = Parser { home: dir.clone(), ssh_dir: ssh.clone(), groups: vec![], files: HashSet::new(), aliases: HashSet::new() };
        p.file(&ssh.join("config"), 0);
        p.groups.retain(|g| !g.hosts.is_empty());
        let summary: Vec<(String, Vec<String>)> =
            p.groups.iter().map(|g| (g.name.clone(), g.hosts.iter().map(|h| h.alias.clone()).collect())).collect();
        assert_eq!(
            summary,
            vec![
                ("Hosts".into(), vec!["main1".into()]),
                ("home".into(), vec!["nas".into()]),
                ("Work servers".into(), vec!["work1".into(), "work2".into()]),
                ("nested".into(), vec!["deep".into()]),
            ]
        );
        let w1 = &p.groups[2].hosts[0];
        assert_eq!((w1.hostname.as_deref(), w1.port.as_deref()), (Some("w.example"), Some("2222")));
        assert_eq!(p.groups[0].hosts[0].user.as_deref(), Some("root"));
        assert_eq!(p.groups[2].file, "~/.ssh/config.d/work");
        fs::remove_dir_all(&dir).ok();
    }
}
