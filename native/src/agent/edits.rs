//! What Claude changed in a file, in the conversation: the lines that went and the
//! lines that came. All of them show, or none, as you last left one.

use super::*;
use similar::{ChangeTag, TextDiff};

/// Unchanged lines shown around a change.
const AROUND: usize = 3;
/// The most of one edit that's shown, in characters: as much as of what a command said.
const MOST: usize = 4000;

pub(super) fn is_edit(tool: &str) -> bool {
    EDIT_TOOLS.contains(&tool)
}

/// An edit's lines, each after its mark: '-' it went, '+' it came, ' ' it was there
/// already, '~' some are left out here.
pub(super) fn lines(tool: &str, input: &Value) -> String {
    let s = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
    let changes: Vec<(String, String)> = match tool {
        "MultiEdit" => input["edits"].as_array().into_iter().flatten().map(|e| (s(e, "old_string"), s(e, "new_string"))).collect(),
        "Write" => vec![(String::new(), s(input, "content"))],
        "NotebookEdit" => vec![(String::new(), s(input, "new_source"))],
        _ => vec![(s(input, "old_string"), s(input, "new_string"))],
    };
    let mut out: Vec<String> = Vec::new();
    for (old, new) in &changes {
        let diff = TextDiff::from_lines(old, new);
        for ops in diff.grouped_ops(AROUND) {
            if !out.is_empty() {
                out.push("~".into());
            }
            for change in ops.iter().flat_map(|op| diff.iter_changes(op)) {
                let mark = match change.tag() {
                    ChangeTag::Delete => '-',
                    ChangeTag::Insert => '+',
                    ChangeTag::Equal => ' ',
                };
                out.push(format!("{mark}{}", change.value().trim_end_matches(['\r', '\n'])));
            }
        }
    }
    out.join("\n")
}

/// Runs of lines with the same mark, up to [`MOST`]; and how many lines that leaves out.
fn blocks(lines: &str) -> (Vec<(char, String)>, usize) {
    let mut out: Vec<(char, String)> = Vec::new();
    let (mut room, mut left_out) = (MOST, 0);
    for line in lines.lines() {
        let mut rest = line.chars();
        let mark = rest.next().unwrap_or(' ');
        let text = rest.as_str();
        let size = text.chars().count() + 1;
        if left_out > 0 || (size > room && !out.is_empty()) {
            left_out += 1;
            continue;
        }
        room = room.saturating_sub(size);
        let text: String = text.chars().take(MOST).collect();
        match out.last_mut() {
            Some((m, block)) if *m == mark => {
                block.push('\n');
                block.push_str(&text);
            }
            _ => out.push((mark, text)),
        }
    }
    (out, left_out)
}

impl AgentPane {
    /// The file, how many lines came and went, and open, the lines themselves.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_edit(&self, i: usize, name: &str, path: &str, lines: &str, result: Option<&(String, bool)>, open: bool, file: Option<&(String, bool)>, mono: SharedString, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let failed = result.filter(|r| r.1).map(|r| r.0.clone());
        let body = motion::reveal(self.row_key("tool-open", i), open, window, cx, || {
            let (blocks, left_out) = blocks(lines);
            let more = (left_out > 0).then(|| format!("… {left_out} more line{}", if left_out == 1 { "" } else { "s" }));
            let quiet = |t: String| div().px(px(10.)).py_0p5().text_color(hex(theme::CHROME)).child(t);
            v_flex()
                .debug_selector(|| "edit-lines".into())
                .bg(hex(theme::WHITE))
                .font_family(mono.clone())
                .text_size(px(theme::CODE_SIZE))
                .text_color(hex(theme::INK))
                .whitespace_normal()
                .children(blocks.into_iter().enumerate().map(|(n, (mark, text))| {
                    let (sign, color, ground) = match mark {
                        '-' => ("−", theme::DANGER, hex(theme::DANGER_SOFT)),
                        '+' => ("+", theme::ADDED, alpha(theme::ADDED, 0.12)),
                        '~' => return quiet("⋯".into()),
                        _ => ("", theme::CHROME, hex(theme::WHITE)),
                    };
                    let id = ElementId::Name(format!("edit-{i}-{n}").into());
                    div().flex().items_start().px(px(10.)).bg(ground).child(div().flex_none().w(px(16.)).text_color(hex(color)).child(sign)).child(div().flex_1().min_w_0().child(theme::copyable(id, text)))
                }))
                .children(more.map(quiet))
                .children(failed.clone().map(|t| div().px(px(10.)).py(px(6.)).bg(hex(theme::DANGER_SOFT)).text_color(hex(theme::DANGER)).child(theme::copyable(("tool-out", i), t))))
                .into_any_element()
        });
        let count = |mark| lines.lines().filter(|l| l.starts_with(mark)).count();
        let (came, went) = (count('+'), count('-'));
        let edge = match result {
            None => alpha(theme::SIDEBAR, 0.5),
            Some((_, false)) => alpha(theme::accent(), 0.5),
            Some((_, true)) => hex(theme::DANGER),
        };
        theme::plain_card(edge)
            .bg(hex(theme::TOOL))
            .text_xs()
            .child(
                h_flex()
                    .id(("tool", i))
                    .debug_selector(move || format!("edit-{i}"))
                    .gap_2()
                    .px(px(10.))
                    .py(px(6.))
                    .cursor_pointer()
                    .child(motion::glow(alpha(theme::accent(), 0.2), px(0.)))
                    .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(hex(if failed.is_some() { theme::DANGER_DEEP } else { theme::accent_deep() })).child(name.to_string()))
                    .child(div().min_w_0().truncate().font_family(mono).text_color(hex(theme::CHROME)).child(path.to_string()))
                    .when(came > 0, |d| d.child(div().flex_none().text_color(hex(theme::ADDED)).child(format!("+{came}"))))
                    .when(went > 0, |d| d.child(div().flex_none().text_color(hex(theme::DANGER_DEEP)).child(format!("−{went}"))))
                    .child(div().flex_1())
                    .when(result.is_none(), |d| d.child(div().flex_none().text_color(hex(theme::CHROME)).child("…"))) // still at it
                    .when_some(file.cloned(), |d, (path, _)| {
                        d.child(
                            div()
                                .id(("tool-open", i))
                                .flex_none()
                                .px_1()
                                .text_color(hex(theme::accent_deep()))
                                .hover(|s| s.underline())
                                .child("diff")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(AgentEvent::OpenFile(path.clone(), None));
                                })),
                        )
                    })
                    .child(
                        div()
                            .id(("tool-caret", i))
                            .flex_none()
                            .px_1()
                            .text_color(hex(theme::CHROME))
                            .child(Icon::new(if open { IconName::ChevronUp } else { IconName::ChevronDown }).size(px(14.)))
                            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(if open { "Hide what edits changed" } else { "Show what edits changed" }).build(window, cx)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.fold_tool(i, cx))),
            )
            .children(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{MOST, blocks, lines};
    use serde_json::json;

    #[test]
    fn an_edit_is_the_lines_that_changed() {
        let one = json!({ "old_string": "a\nb\nc\n", "new_string": "a\nB\nc\n" });
        assert_eq!(lines("Edit", &one), " a\n-b\n+B\n c");
        let two = json!({ "edits": [{ "old_string": "x", "new_string": "y" }, { "old_string": "", "new_string": "z" }] });
        assert_eq!(lines("MultiEdit", &two), "-x\n+y\n~\n+z");
        assert_eq!(lines("Write", &json!({ "content": "one\n\ntwo\n" })), "+one\n+\n+two");
    }

    #[test]
    fn a_long_one_is_cut_at_a_line_and_says_so() {
        let (shown, left_out) = blocks("-a\n-b\n+c");
        assert_eq!((shown, left_out), (vec![('-', "a\nb".to_string()), ('+', "c".to_string())], 0));
        let long = lines("Write", &json!({ "content": "0123456789\n".repeat(1000) }));
        let (shown, left_out) = blocks(&long);
        let kept = shown[0].1.lines().count();
        assert!(shown[0].1.len() <= MOST && kept > 300, "{kept}");
        assert_eq!(kept + left_out, 1000);
    }
}
