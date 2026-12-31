//! Code in what Claude says: each block is a piece of terminal, with a button that
//! copies it, and for a command one that puts it at the terminal's prompt.

use super::*;
use crate::workspace::bar_button;
use gpui_kit::component::text::TextViewStyle;
use std::time::Duration;

/// What Claude calls a block of commands.
const SHELLS: [&str; 10] = ["bash", "sh", "zsh", "fish", "ksh", "shell", "console", "terminal", "shellsession", "shell-session"];

/// Markdown from Claude.
pub(super) fn markdown(id: impl Into<ElementId>, text: impl Into<SharedString>, cx: &Context<AgentPane>) -> TextView {
    let pane = cx.weak_entity();
    let from = pane.clone();
    let block = StyleRefinement::default()
        .bg(hex(theme::TERMINAL))
        .text_color(hex(theme::CARD))
        .text_size(px(theme::CODE_SIZE))
        .border_0()
        .py(px(10.))
        .pl_3()
        .pr(px(64.)); // no line runs under the buttons
    TextView::markdown(id, text)
        .selectable(true)
        .on_link_click(move |link, _, _, cx| match super::links::target(link) {
            super::links::Target::Page => cx.open_url(link),
            // a pane that's gone has no window to open it in
            super::links::Target::File(path, line) => {
                let _ = from.update(cx, |this, cx| cx.emit(AgentEvent::OpenFile(this.rel(&path), line)));
            }
        })
        .style(TextViewStyle { highlight_theme: theme::terminal_code(), ..TextViewStyle::default().code_block(block) })
        .code_block_actions(move |block, window, cx| {
            let code = block.code();
            let copied = window.use_keyed_state(ElementId::Name(format!("copied {code}").into()), cx, |_, _| false);
            let (icon, tip) = if *copied.read(cx) { (IconName::Check, "Copied") } else { (IconName::Copy, "Copy") };
            let cmd = commands(block.lang().as_deref(), &code);
            let pane = pane.clone();
            // square, and as dark as the block: the toolkit puts a lighter patch behind it
            h_flex()
                .bg(hex(theme::TERMINAL))
                .children(cmd.map(|cmd| {
                    let put = bar_button("fill", crate::icons::extra(gpui_kit::assets::IconName::Terminal), "Put it in the terminal, to run with Enter");
                    put.debug_selector(|| "code-fill".into()).on_click(move |_, _, cx| {
                        // a pane that's gone has no terminal to put it in
                        let _ = pane.update(cx, |_, cx| cx.emit(AgentEvent::FillTerminal(cmd.clone())));
                    })
                }))
                .child(bar_button("copy", icon, tip).debug_selector(|| "code-copy".into()).on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
                    copied.update(cx, |c, cx| {
                        *c = true;
                        cx.notify();
                    });
                    let copied = copied.downgrade();
                    cx.spawn(async move |cx| {
                        cx.background_executor().timer(Duration::from_millis(1500)).await;
                        let _ = copied.update(cx, |c, cx| {
                            *c = false;
                            cx.notify();
                        });
                    })
                    .detach();
                }))
        })
}

/// What to type for a block: nothing if it's in another language, and without the
/// prompts and the output of one that shows a session.
fn commands(lang: Option<&str>, code: &str) -> Option<String> {
    if lang.is_some_and(|l| !l.is_empty() && !SHELLS.contains(&l.to_lowercase().as_str())) {
        return None;
    }
    let code = code.trim_matches('\n');
    let mut goes_on = false;
    let cmd = if code.starts_with("$ ") {
        let typed = code.lines().filter_map(|l| {
            let typed = l.strip_prefix("$ ").or(goes_on.then_some(l))?;
            goes_on = typed.ends_with('\\');
            Some(typed)
        });
        typed.collect::<Vec<_>>().join("\n")
    } else {
        code.to_string()
    };
    (!cmd.trim().is_empty()).then_some(cmd)
}

#[cfg(test)]
mod tests {
    use super::commands;

    #[test]
    fn only_commands_go_in_the_terminal() {
        let put = |lang, code| commands(lang, code);
        assert_eq!(put(Some("bash"), "make\n").as_deref(), Some("make"));
        assert_eq!(put(None, "make").as_deref(), Some("make"));
        assert_eq!(put(Some("Shell"), "cd a\nmake\n").as_deref(), Some("cd a\nmake"));
        assert_eq!(put(Some("rust"), "fn main() {}"), None);
        assert_eq!(put(Some("bash"), "\n"), None);
        // a session: what was typed, not what it said
        assert_eq!(put(Some("console"), "$ ls -a\n.  ..\n$ make \\\n  all\ndone").as_deref(), Some("ls -a\nmake \\\n  all"));
    }
}
