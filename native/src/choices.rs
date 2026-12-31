//! What you choose from in the settings, laid out to be seen rather than hidden in a menu:
//! cards that say what each choice does, chips for short ones, swatches for colours.
//! The one picked is outlined and tinted in the accent. docs/design.md has the rules.

use crate::theme::{self, Corners as _, hex};
use crate::{motion, seam};
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Something to pick, as wide and high as what's in it. The caller says what a click does.
fn choice(id: String, label: &str, on: bool) -> Stateful<Div> {
    let accent = theme::accent();
    let (rest, over) = if on { (theme::HOVERED, theme::PRESSED) } else { (0., theme::HOVERED) };
    div()
        .id(ElementId::Name(id.clone().into()))
        .debug_selector(move || id)
        .relative()
        .round()
        .border_2()
        .border_color(hex(if on { accent } else { theme::TAB_NEAR }))
        .cursor_pointer()
        // Tab gets here, and Enter or Space picks it
        .tab_index(0)
        .focus_visible(|s| s.border_color(hex(theme::INK)))
        .role(Role::RadioButton)
        .aria_label(label.to_string())
        .aria_selected(on)
        .child(motion::fill(hex(theme::tint(accent, rest)), hex(theme::tint(accent, over)), theme::RADIUS_SM))
}

/// A choice that takes a few words: its icon, its name, what it does.
pub fn card(id: String, icon: Icon, title: impl Into<SharedString>, hint: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let title = title.into();
    let ink = hex(if on { theme::accent_strong() } else { theme::CHROME });
    choice(id, &title, on).p_2p5().flex().gap_2().items_start().child(div().flex_none().pt(px(1.)).child(icon.small().text_color(ink))).child(
        v_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(
                h_flex()
                    .justify_between()
                    .gap_1()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title)
                    // so it isn't the colour alone that says so
                    .when(on, |d| d.child(Icon::new(IconName::Check).xsmall().flex_none().text_color(ink))),
            )
            .child(div().text_xs().text_color(hex(theme::CHROME)).child(hint.into())),
    )
}

/// One you can't have here, and why: it stays in sight.
pub fn missing(card: Stateful<Div>) -> Stateful<Div> {
    card.opacity(0.5).cursor_default().tab_stop(false)
}

/// Cards side by side, as wide as each other, and as high.
pub fn cards(each: Vec<Stateful<Div>>) -> Div {
    div().grid().grid_cols(2).gap_2().children(each)
}

/// A choice of a word or two.
pub fn chip(id: String, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let label = label.into();
    choice(id, &label, on)
        .px_2p5()
        .py_1()
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .text_color(hex(if on { theme::accent_strong() } else { theme::INK }))
        .child(div().relative().child(label))
}

/// Chips, on as many lines as they need.
pub fn chips(each: Vec<Stateful<Div>>) -> Div {
    h_flex().flex_wrap().gap_1p5().children(each)
}

/// A colour to pick, ringed once it is.
pub fn swatch(id: String, name: &'static str, color: u32, on: bool) -> Stateful<Div> {
    div()
        .id(ElementId::Name(id.clone().into()))
        .debug_selector(move || id)
        .size(px(32.))
        .p(px(2.))
        .rounded_full()
        .border_2()
        .border_color(if on { hex(color) } else { transparent_black() })
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(|s| s.border_color(hex(theme::INK)))
        .role(Role::RadioButton)
        .aria_label(name)
        .aria_selected(on)
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(name).build(window, cx))
        .child(
            div()
                .size_full()
                .rounded_full()
                .bg(hex(color))
                .flex()
                .items_center()
                .justify_center()
                .when(on, |d| d.child(Icon::new(IconName::Check).small().text_color(hex(theme::WHITE)))),
        )
}

/// One question the settings ask: its name, a line on it, and beside the name whatever
/// `aside` has to say. What you choose from goes in it.
pub fn section(title: impl Into<SharedString>, hint: impl Into<SharedString>, aside: Option<AnyElement>) -> Div {
    let hint = hint.into();
    v_flex()
        .gap_2()
        .child(
            v_flex()
                .child(h_flex().min_h(px(24.)).justify_between().gap_2().child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(title.into())).children(aside))
                .when(!hint.is_empty(), |d| d.child(div().text_xs().text_color(hex(theme::CHROME)).child(hint))),
        )
}

/// Sections under each other, a line between them.
pub fn sections(each: Vec<Div>) -> Div {
    let last = each.len().saturating_sub(1);
    v_flex().gap_4().children(each.into_iter().enumerate().map(|(i, s)| if i == last { s } else { seam::hairline(s).pb_4() }))
}

/// Two sides of one switch: whose settings these are. `None` for a side without a colour of its own.
pub fn side(id: &'static str, label: impl Into<SharedString>, dot: Option<u32>, on: bool) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .debug_selector(move || id.into())
        .h_full()
        .px_3()
        .flex()
        .items_center()
        .gap_1p5()
        .round_sm()
        .text_sm()
        .cursor_pointer()
        .tab_index(0)
        .border_1()
        .border_color(transparent_black())
        .focus_visible(|s| s.border_color(hex(theme::INK)))
        .role(Role::RadioButton)
        .aria_label(label.clone())
        .aria_selected(on)
        .map(|d| if on { d.bg(hex(theme::WHITE)).font_weight(FontWeight::SEMIBOLD) } else { d.text_color(hex(theme::CHROME)) })
        .children(dot.map(|c| div().flex_none().size(px(8.)).rounded_full().bg(hex(c))))
        .child(label)
}
