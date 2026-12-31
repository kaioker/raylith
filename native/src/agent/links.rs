//! Links in an answer. One to a file opens it here, at its line if it names one
//! ("src/main.rs:12", "/srv/site/a.php#L30"); anything else is for the browser.

/// What a link in an answer leads to.
#[derive(Debug, PartialEq)]
pub(super) enum Target {
    Page,
    /// a path as it's written, and a line counted from 1
    File(String, Option<u32>),
}

pub(super) fn target(link: &str) -> Target {
    let path = match link.strip_prefix("file://") {
        // file:///srv/a and file://localhost/srv/a are the same file
        Some(rest) => rest.strip_prefix("localhost").unwrap_or(rest),
        None if link.contains("://") || link.starts_with("mailto:") || link.starts_with('#') => return Target::Page,
        None => link,
    };
    let (path, line) = line_of(path);
    let path = decode(path);
    // "/C:/site/a.php", from a file:// link on Windows
    let drive = path.as_bytes().first() == Some(&b'/') && path.as_bytes().get(2) == Some(&b':');
    Target::File(if drive { path[1..].to_string() } else { path }, line)
}

/// Takes the line off the end of a path: `:12`, `:12:5`, `#L12` or `#L12-L20`.
fn line_of(path: &str) -> (&str, Option<u32>) {
    if let Some((file, at)) = path.rsplit_once('#') {
        let digits: String = at.trim_start_matches('L').chars().take_while(char::is_ascii_digit).collect();
        return (file, digits.parse().ok());
    }
    let number = |s: &str| s.parse::<u32>().ok();
    let Some((rest, last)) = path.rsplit_once(':') else { return (path, None) };
    let Some(last) = number(last) else { return (path, None) };
    // the last of two is the column
    match rest.rsplit_once(':').and_then(|(file, line)| Some((file, number(line)?))) {
        Some((file, line)) => (file, Some(line)),
        None => (rest, Some(last)),
    }
}

/// Undoes %20 and the like; what isn't one stays as it is.
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let code = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::{Target, target};

    #[test]
    fn links_to_files_and_pages() {
        let file = |link: &str, path: &str, line: Option<u32>| assert_eq!(target(link), Target::File(path.into(), line), "{link}");
        file("src/main.rs", "src/main.rs", None);
        file("/srv/site/src/main.rs:12", "/srv/site/src/main.rs", Some(12));
        file("src/main.rs:12:5", "src/main.rs", Some(12));
        file("src/main.rs#L30-L40", "src/main.rs", Some(30));
        file("file:///srv/site/my%20notes.md", "/srv/site/my notes.md", None);
        file("file:///C:/site/a.php:3", "C:/site/a.php", Some(3));
        file("C:/site/a.php", "C:/site/a.php", None);
        file("100%.txt", "100%.txt", None);
        for page in ["https://example.com/a.rs:12", "mailto:ann@example.com", "#top"] {
            assert_eq!(target(page), Target::Page, "{page}");
        }
    }
}
