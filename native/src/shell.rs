//! Colours for a shell command, from the terminal's own set:
//! the commands, their flags, strings, variables, pipes and comments. A small
//! tokenizer, not a parser: enough for the one-liners Claude runs.

use crate::theme::{hex, shell::*};
use gpui_kit::{HighlightStyle, StyledText};
use std::ops::Range;

/// What each part of a command is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Command,
    Flag,
    Str,
    Variable,
    Operator,
    Comment,
}

impl Part {
    fn color(self) -> u32 {
        match self {
            Part::Command => COMMAND,
            Part::Flag => FLAG,
            Part::Str => STRING,
            Part::Variable => VARIABLE,
            Part::Operator => OPERATOR,
            Part::Comment => COMMENT,
        }
    }
}

const KEYWORDS: [&str; 14] = ["if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until", "case", "esac", "function"];

/// The parts of `cmd` worth a colour, by byte range; the rest is plain.
pub fn parts(cmd: &str) -> Vec<(Range<usize>, Part)> {
    let b = cmd.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut command_next = true; // the next word is a command
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' => i += 1,
            // the command goes on, on the next line
            b'\\' if b.get(i + 1) == Some(&b'\n') => i += 2,
            b'\n' => {
                command_next = true;
                i += 1;
            }
            b'#' => {
                let end = cmd[i..].find('\n').map_or(b.len(), |n| i + n);
                out.push((i..end, Part::Comment));
                i = end;
            }
            b'|' | b'&' | b';' | b'(' | b')' | b'<' | b'>' => {
                let start = i;
                while i < b.len() && matches!(b[i], b'|' | b'&' | b';' | b'<' | b'>') && i - start < 2 {
                    i += 1;
                }
                if i == start {
                    i += 1;
                }
                // after a pipe, ;, && or ( comes a command; after a redirect, a file
                command_next = !matches!(c, b'<' | b'>' | b')');
                out.push((start..i, Part::Operator));
            }
            b'\'' | b'"' => {
                let start = i;
                i += 1;
                while i < b.len() && b[i] != c {
                    i += if c == b'"' && b[i] == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(b.len());
                out.push((start..i, Part::Str));
                command_next = false;
            }
            b'$' => {
                let start = i;
                i += 1;
                if i < b.len() && b[i] == b'(' {
                    out.push((start..i + 1, Part::Operator));
                    i += 1;
                    command_next = true;
                    continue;
                }
                if i < b.len() && b[i] == b'{' {
                    i = cmd[i..].find('}').map_or(b.len(), |n| i + n + 1);
                } else {
                    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || (i == start + 1 && matches!(b[i], b'?' | b'@' | b'#' | b'*' | b'$' | b'!'))) {
                        i += 1;
                    }
                }
                out.push((start..i, Part::Variable));
                command_next = false;
            }
            _ => {
                let start = i;
                while i < b.len() && !matches!(b[i], b' ' | b'\t' | b'\n' | b'|' | b'&' | b';' | b'(' | b')' | b'<' | b'>' | b'\'' | b'"' | b'$') {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i = i.min(b.len());
                let word = &cmd[start..i];
                if KEYWORDS.contains(&word) && command_next {
                    out.push((start..i, Part::Operator));
                } else if command_next && word.contains('=') && !word.starts_with('=') {
                    // FOO=bar before the command
                    out.push((start..start + word.find('=').unwrap_or(0), Part::Variable));
                } else if command_next {
                    out.push((start..i, Part::Command));
                    command_next = false;
                } else if word.starts_with('-') {
                    out.push((start..i, Part::Flag));
                }
            }
        }
    }
    out
}

/// `cmd` coloured, for a row or a box.
pub fn styled(cmd: String) -> StyledText {
    let highlights = highlights(&cmd);
    StyledText::new(cmd).with_highlights(highlights)
}

/// The colours of a command's parts.
pub fn highlights(cmd: &str) -> Vec<(Range<usize>, HighlightStyle)> {
    parts(cmd).into_iter().map(|(r, p)| (r, HighlightStyle { color: Some(hex(p.color())), ..Default::default() })).collect()
}

#[cfg(test)]
mod tests {
    use super::{Part, parts};

    fn named(cmd: &str) -> Vec<(&str, Part)> {
        parts(cmd).into_iter().map(|(r, p)| (&cmd[r], p)).collect()
    }

    #[test]
    fn a_line_can_go_on_in_the_next() {
        assert_eq!(named("cd a && \\\n make -j \\\n x"), vec![("cd", Part::Command), ("&&", Part::Operator), ("make", Part::Command), ("-j", Part::Flag)]);
    }

    #[test]
    fn commands_flags_strings_and_pipes() {
        assert_eq!(
            named(r#"cd /srv && git log -n 3 --oneline | grep "fix it" # recent"#),
            vec![
                ("cd", Part::Command),
                ("&&", Part::Operator),
                ("git", Part::Command),
                ("-n", Part::Flag),
                ("--oneline", Part::Flag),
                ("|", Part::Operator),
                ("grep", Part::Command),
                ("\"fix it\"", Part::Str),
                ("# recent", Part::Comment),
            ]
        );
    }

    #[test]
    fn variables_substitutions_and_redirects() {
        assert_eq!(
            named("RUST_LOG=debug cargo test 2>&1 > out.txt; echo $HOME ${X} $(date)"),
            vec![
                ("RUST_LOG", Part::Variable),
                ("cargo", Part::Command),
                (">&", Part::Operator),
                (">", Part::Operator),
                (";", Part::Operator),
                ("echo", Part::Command),
                ("$HOME", Part::Variable),
                ("${X}", Part::Variable),
                ("$(", Part::Operator),
                ("date", Part::Command),
                (")", Part::Operator),
            ]
        );
    }

    #[test]
    fn never_splits_a_character() {
        for cmd in ["echo 'héllo wörld' | wc -c", "ls \"unterminated", "a\\", "$", "${", "x=", "#"] {
            for (r, _) in parts(cmd) {
                assert!(cmd.is_char_boundary(r.start) && cmd.is_char_boundary(r.end), "{cmd}: {r:?}");
            }
        }
    }
}
