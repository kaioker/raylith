//! The window in small, beside the settings: whatever you pick there, it shows what that
//! does. Nothing in it can be clicked.

use super::*;
use crate::icons::extra;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;

/// What the miniature acts out.
pub(super) enum Scene {
    /// a conversation: who with, how much it does without asking, and what the footer says
    Asked { who: &'static str, how: How, corner: String },
    /// leaving: whether what's running stops, and how long the server stays ready
    Left { who: &'static str, stops: bool, ready: String },
    /// this computer: nothing outlives its window
    LeftHere,
    /// the server's colour, and a message that's waiting
    Colored { who: &'static str, waiting: bool },
    /// a repository as Publish starts it
    Repository { public: bool, branch: String },
}

/// How far an agent goes by itself.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum How {
    Asks,
    Edits,
    Plans,
    Works,
    /// as the agent itself is set up
    AsSet,
}

impl How {
    /// What a mode comes to: Claude's by their names, Codex's by what theirs say.
    pub(super) fn of(mode: &str) -> How {
        let m = mode.to_lowercase();
        match m.as_str() {
            "" => How::AsSet,
            "acceptedits" => How::Edits,
            "default" => How::Asks,
            _ if m.contains("plan") => How::Plans,
            _ if m.contains("read") => How::Asks,
            _ if ["auto", "agent", "full"].iter().any(|w| m.contains(w)) => How::Works,
            _ => How::AsSet,
        }
    }
}

impl Scene {
    /// Its name while nothing about it changes, so a change fades in.
    fn key(&self) -> String {
        match self {
            Scene::Asked { who, how, .. } => format!("asked-{who}-{how:?}"),
            Scene::Left { who, stops, ready } => format!("left-{who}-{stops}-{ready}"),
            Scene::LeftHere => "left-here".into(),
            Scene::Colored { waiting, .. } => format!("colored-{waiting}"),
            Scene::Repository { public, branch } => format!("repository-{public}-{branch}"),
        }
    }
}

/// What you asked, on your side.
fn yours(text: &'static str, color: u32, waiting: bool) -> Div {
    let bubble = div().px_2().py_1().round().border_1().border_color(hex(color)).text_xs();
    let bubble = if waiting { bubble.border_dashed().bg(hex(theme::WHITE)) } else { bubble.bg(hex(color)).text_color(hex(theme::WHITE)) };
    h_flex().justify_end().child(bubble.child(text))
}

/// The agent's last word, outlined in the server's colour.
fn answer(text: impl Into<SharedString>, color: u32) -> Div {
    div().px_2().py_1().round().border_1().border_color(hex(color)).bg(hex(theme::CARD)).text_xs().child(text.into())
}

fn line(icon: Icon, text: impl Into<SharedString>) -> Div {
    h_flex().items_start().gap_1p5().text_xs().child(div().flex_none().pt(px(2.)).child(icon.size(px(11.)))).child(div().min_w_0().child(text.into()))
}

/// Something it did by itself.
fn did(text: &'static str) -> Div {
    line(Icon::new(IconName::Check).text_color(hex(theme::ADDED)), text).px_2().py_1().round_sm().bg(hex(theme::TOOL))
}

/// Something it asks first.
fn asks(text: &'static str) -> Div {
    let button = |label: &'static str, main: bool| {
        let b = div().px_1p5().round_sm().border_1().border_color(hex(theme::WARNING)).child(label);
        if main { b.bg(hex(theme::WARNING_STRONG)).text_color(hex(theme::WHITE)) } else { b.bg(hex(theme::WHITE)) }
    };
    v_flex()
        .gap_1()
        .px_2()
        .py_1()
        .round()
        .border_1()
        .border_color(hex(theme::WARNING))
        .bg(hex(theme::WARNING_SOFT))
        .text_xs()
        .child(text)
        .child(h_flex().gap_1().child(button("Allow", true)).child(button("Deny", false)))
}

/// A conversation, as far as it gets on its own.
fn conversation(how: How, who: &str, color: u32) -> Div {
    let d = v_flex().gap_1p5().child(yours("Fix the login page", color, false));
    match how {
        How::Asks => d.child(asks("Edit login.php?")),
        How::Edits => d.child(did("Edited login.php")).child(asks("Run the tests?")),
        How::Plans => d.child(answer("1. Check the session\n2. Fix the redirect\n3. Run the tests", color)).child(line(extra(Lucide::Hand), "Changes nothing until you say so")),
        How::Works => d.child(did("Edited login.php")).child(did("Ran the tests")).child(answer("Fixed, and the tests pass.", color)),
        How::AsSet => d.child(answer(format!("Asks as much as {who} is set up to on the server."), color)),
    }
}

/// What happens from the moment you leave, a step under another.
fn leaving(who: &str, stops: bool, ready: &str) -> Div {
    let step = |icon: Icon, title: String, then: &'static str| {
        line(icon, title).font_weight(FontWeight::SEMIBOLD).map(|t| {
            v_flex().px_2().py_1p5().round().bg(hex(theme::CARD)).child(t).when(!then.is_empty(), |d| d.child(div().pl(px(17.)).text_xs().child(then)))
        })
    };
    let d = v_flex().gap_1p5().child(step(extra(Lucide::LogOut), "You close the window".into(), ""));
    let d = if stops {
        d.child(step(extra(Lucide::Power).text_color(hex(theme::DANGER)), format!("{who} stops"), "Commands end too."))
    } else {
        d.child(step(extra(Lucide::Zap), format!("{who} finishes the job"), "Commands run on too."))
    };
    let clock = || extra(Lucide::Clock);
    match ready {
        "0s" => d.child(step(clock(), "Then the server is left alone".into(), "Chats with Claude come back, the rest starts fresh.")),
        "never" => d.child(step(clock(), "The server stays ready".into(), "All as you left it.")),
        _ => d
            .child(step(clock(), format!("Ready for {ready} more"), "All as you left it."))
            .child(step(extra(Lucide::Moon), "After that".into(), "Chats with Claude come back, the rest starts fresh.")),
    }
}

fn repository(public: bool, branch: &str) -> Div {
    let (icon, name, who) = if public { (Lucide::Globe, "Public", "Anyone can see the code.") } else { (Lucide::Lock, "Private", "Only you, and who you invite.") };
    v_flex()
        .gap_2()
        .p_2p5()
        .round()
        .bg(hex(theme::CARD))
        .child(h_flex().justify_between().text_sm().font_weight(FontWeight::SEMIBOLD).child("my-project").child(line(extra(icon), name)))
        .child(div().text_xs().child(who))
        .child(h_flex().child(line(extra(Lucide::GitBranch), branch.to_string()).px_1p5().round_sm().bg(hex(theme::TOOL))))
}

/// The window around `scene`, in the server's `color` and with its name in the corner.
pub(super) fn window(scene: Scene, place: String, color: u32) -> Div {
    let key = scene.key();
    let corner = match &scene {
        Scene::Asked { corner, .. } => corner.clone(),
        _ => String::new(),
    };
    let body = match &scene {
        Scene::Asked { who, how, .. } => conversation(*how, who, color),
        Scene::Left { who, stops, ready } => leaving(who, *stops, ready),
        Scene::LeftHere => v_flex().child(answer("On this computer, agents and terminals end with the window. Conversations with Claude come back.", color)),
        Scene::Colored { who, waiting } => v_flex()
            .gap_1p5()
            .child(yours("Fix the login page", color, false))
            .child(answer("Fixed, and the tests pass.", color))
            .child(yours("Now the sign-up page", color, *waiting))
            .when(*waiting, |d| d.child(h_flex().justify_end().text_color(hex(theme::WARNING_STRONG)).child(line(extra(Lucide::Clock), format!("Waiting for {who}"))))),
        Scene::Repository { public, branch } => repository(*public, branch),
    };
    let dot = || div().size(px(6.)).rounded_full().bg(hex(theme::SIDEBAR));
    let file = |on: bool| div().h(px(6.)).round_sm().bg(if on { hex(color) } else { theme::alpha(theme::CARD, 0.35) });
    v_flex()
        .debug_selector(|| "miniature".into())
        .w_full()
        .flex_1()
        .min_h_0()
        .max_h(px(330.))
        .overflow_hidden()
        .text_color(hex(theme::INK))
        .child(h_flex().flex_none().h(px(18.)).px_2().gap_1().rounded_t(theme::RADIUS).bg(hex(theme::INK)).children([dot(), dot(), dot()]))
        .child(seam::accent(color))
        .child(
            h_flex()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .child(v_flex().flex_none().w(px(34.)).p_1p5().gap_1p5().bg(hex(theme::SIDEBAR)).children([false, true, false, false].map(file)))
                .child(div().flex_1().min_w_0().p_2().bg(hex(theme::PAGE)).child(motion::fade(body, ElementId::Name(key.into())))),
        )
        .child(seam::accent(color))
        .child(
            h_flex()
                .flex_none()
                .h(px(20.))
                .justify_between()
                .gap_2()
                .rounded_b(theme::RADIUS)
                .bg(hex(theme::FOOTER))
                .text_color(hex(theme::CARD))
                .text_xs()
                .child(h_flex().h_full().min_w_0().px_1p5().rounded_bl(theme::RADIUS).bg(hex(color)).text_color(hex(theme::WHITE)).child(div().truncate().child(place)))
                .child(div().min_w_0().truncate().pr_1p5().child(corner)),
        )
}

#[cfg(test)]
mod tests {
    use super::How;

    #[test]
    fn every_mode_has_its_scene() {
        let of = |m: &str| How::of(m);
        assert_eq!(crate::agent::MODES.map(|(m, _)| of(m)), [How::Asks, How::Edits, How::Plans, How::Works]);
        assert_eq!([of(""), of("read-only"), of("agent"), of("agent-full-access")], [How::AsSet, How::Asks, How::Works, How::Works]);
    }
}
