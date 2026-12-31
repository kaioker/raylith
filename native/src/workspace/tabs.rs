//! The tab bar: conversations with Claude, files, diffs and reviews in one row.
//! Tabs drag to another place in it; pulled away from it, they go to a window
//! of their own (see carry).

use super::*;
use crate::motion::place_for;

/// From a tab's side to its text: the curved foot, what a neighbour may cover, and some air.
const TAB_PAD: f32 = OVERLAP - FLARE + 10.;
/// The narrowest a tab gets to make room, with many open: its sides and its ×.
const TAB_MIN: f32 = 2. * TAB_PAD + 24.;
/// An agent tab's bot and the gap after it.
const BOT_W: f32 = 22.;
/// How long the pointer rests on a tab before it shows its whole name.
const HOVER_WAIT: Duration = Duration::from_millis(250);
/// How far from the bar a tab is dragged before it comes loose.
pub(super) const PULL: Pixels = px(40.);

/// The tabs' colours, over a `pane` of this one.
fn tab_colors(pane: u32) -> TabColors {
    TabColors { pane: hex(pane), near: hex(theme::TAB_NEAR), far: hex(theme::TAB_FAR) }
}

/// A tab under the pointer.
pub(super) struct Drag {
    id: u64,
    /// the pointer, and how far into the tab it took hold
    at: Point<Pixels>,
    grab: Pixels,
    /// pulled away from the bar: let go, it leaves the window
    out: bool,
}

/// What GPUI carries along: the tab's id.
struct TabDrag(u64);

/// The tab that follows the pointer once it's loose.
struct Ghost {
    ws: WeakEntity<Workspace>,
    name: SharedString,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let loose = self.ws.read_with(cx, |w, _| w.drag.as_ref().is_some_and(|d| d.out)).unwrap_or(false);
        div().when(loose, |d| {
            let tab = h_flex().h(px(30.)).px_3().bg(hex(theme::CARD)).border_1().border_color(hex(theme::accent())).lift().text_sm().text_color(hex(theme::INK));
            d.child(tab.child(div().max_w(px(220.)).truncate().child(self.name.clone())))
        })
    }
}

impl Workspace {
    /// Where the tab with this id is now.
    pub(super) fn at(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// The tab showing conversation `sid`.
    pub(super) fn tab_showing(&self, sid: &str, cx: &App) -> Option<usize> {
        self.tabs.iter().position(|t| t.claude.as_ref().is_some_and(|c| c.pane.read(cx).shown() == Some(sid)))
    }

    /// Every conversation's pane in this window, its tab open or not.
    pub(super) fn panes(&self) -> Vec<Entity<AgentPane>> {
        let mut all: Vec<_> = self.tabs.iter().filter_map(|t| t.claude.as_ref().map(|c| c.pane.clone())).collect();
        if !all.contains(&self.agent.pane) {
            all.push(self.agent.pane.clone());
        }
        all
    }

    /// A tab for a conversation, at the end. Its place.
    pub(super) fn add_claude(&mut self, claude: Claude, window: &mut Window, cx: &mut Context<Self>) -> usize {
        claude.pane.update(cx, |p, _| p.stays());
        let editor = cx.new(|cx| EditorState::new(window, cx));
        self.tabs.push(Tab { claude: Some(claude), ..Tab::new(String::new(), editor, Subscription::new(|| {})) });
        self.tabs.len() - 1
    }

    /// Opens `draft` in a tab of its own.
    pub(super) fn open_claude(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let claude = Self::new_pane(&self.rpc, &self.target.root, &self.server, Begin::This(Box::new(draft)), window, cx);
        let selected = self.tree.read(cx).selection();
        claude.pane.update(cx, |a, cx| a.set_tree_selection(selected, cx));
        let i = self.add_claude(claude, window, cx);
        self.activate(i, window, cx);
    }

    /// A new conversation in a new tab (the others keep running), with the agent the settings say.
    pub(super) fn new_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = crate::settings::get(cx).draft(&self.server, None);
        self.open_claude(draft, window, cx);
    }

    /// A new Claude conversation in a new tab.
    pub(super) fn new_claude(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = crate::settings::get(cx).draft(&self.server, Some(""));
        self.open_claude(draft, window, cx);
    }

    /// A new Codex conversation in a new tab.
    pub(super) fn new_codex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = crate::settings::get(cx).draft(&self.server, Some(crate::agent::CODEX));
        self.open_claude(draft, window, cx);
    }

    /// The conversation waiting for you, or one that's working, in its tab or a new one.
    pub(super) fn show_wanting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sid) = self.agent.pane.read(cx).wanting() else { return };
        match self.tab_showing(&sid, cx) {
            Some(i) => self.activate(i, window, cx),
            None => self.open_claude(Draft::of(sid), window, cx),
        }
    }

    /// Ctrl+Tab and Ctrl+Shift+Tab.
    pub(super) fn cycle(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.active else { return };
        let to = (at as isize + step).rem_euclid(self.tabs.len() as isize);
        self.activate(to as usize, window, cx);
    }

    pub(super) fn close_tab_action(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.active {
            self.close_tab(i, window, cx);
        }
    }

    /// The × on a tab: like Chrome, the tabs keep their places until the
    /// pointer leaves the bar, and the ones after the closed tab take its
    /// width, so the next × slides in under the pointer.
    pub(super) fn close_from_x(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs[i].dirty {
            self.close_tab(i, window, cx); // asks first; no freezing for that
            return;
        }
        let mut widths = self.frozen.take().unwrap_or_else(|| self.strip.borrow().widths.clone());
        if widths.len() > i {
            let w = widths.remove(i);
            for x in widths.iter_mut().skip(i) {
                *x = w;
            }
            self.frozen = Some(widths);
        }
        self.close_tab(i, window, cx);
    }

    /// Close Others (`keep`) / Close All: clean tabs go at once, edited ones ask.
    pub(super) fn close_many(&mut self, keep: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let others: Vec<u64> = self.tabs.iter().map(|t| t.id).filter(|id| Some(*id) != keep).collect();
        for id in others {
            // closing one can close its reviews with it
            if let Some(i) = self.at(id) {
                self.close_tab(i, window, cx);
            }
        }
    }

    /// Puts tab `from` at `to`, the same one staying in front.
    pub(super) fn move_tab(&mut self, from: usize, to: usize) {
        if from == to {
            return;
        }
        let front = self.active.map(|a| self.tabs[a].id);
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = front.and_then(|id| self.at(id));
        // until it's painted again, as it will be
        let widths = &mut self.strip.borrow_mut().widths;
        if from < widths.len() && to < widths.len() {
            let w = widths.remove(from);
            widths.insert(to, w);
        }
    }

    // ---- dragging ----------------------------------------------------------

    /// Takes hold of a tab, `grab` from its left side.
    fn lift(&mut self, id: u64, grab: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.at(id) else { return };
        self.frozen = None;
        self.drag = Some(Drag { id, at: window.mouse_position(), grab, out: false });
        self.activate(i, window, cx);
    }

    /// The pointer moved with a tab: along the bar it changes places with the
    /// others, further off it comes loose.
    fn dragged(&mut self, at: Point<Pixels>, bar: Bounds<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(i) = self.drag.as_ref().and_then(|d| self.at(d.id)) else { return };
        let loose = self.tabs[i].review.is_none(); // a review stays with its conversation
        let Some(d) = &mut self.drag else { return };
        let width = window.viewport_size().width;
        d.at = at;
        d.out = loose && (at.y < bar.top() - PULL || at.y > bar.bottom() + PULL || at.x < -PULL || at.x > width + PULL);
        let (left, out) = (at.x - d.grab, d.out);
        if !out {
            let (origin, mut others) = {
                let s = self.strip.borrow();
                (s.origin.x, s.widths.clone())
            };
            if i < others.len() {
                others.remove(i);
            }
            self.move_tab(i, place_for(left - origin, &others).min(self.tabs.len() - 1));
        }
        cx.notify();
    }

    /// Lets go: a loose tab goes to another window.
    fn let_go(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.drag.take() else { return };
        cx.notify();
        if d.out {
            self.pull_out(d.id, Some((at, d.grab)), window, cx);
        }
    }

    /// Hears the button come up wherever the pointer is, outside the window too.
    fn watch_drop(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                let moved = this.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                        // a window that's gone has nothing to drop
                        let _ = this.update(cx, |this, cx| this.let_go(ev.position, window, cx));
                    }
                });
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && ev.pressed_button.is_none() {
                        // it came up where nobody saw: the tab stays
                        let _ = moved.update(cx, |this, cx| {
                            this.drag = None;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    // ---- names in full ------------------------------------------------------

    /// The pointer came onto tab `id` or left it. Resting on one shows its whole name, and it
    /// keeps it until the pointer rests on another or leaves the bar: as the others make room
    /// they move, and that mustn't take it away from under the pointer.
    fn pointer_over(&mut self, id: u64, on: bool, cx: &mut Context<Self>) {
        if !on {
            if self.pointer_tab == Some(id) {
                self.pointer_tab = None;
            }
            return;
        }
        self.pointer_tab = Some(id);
        if self.hover_tab == Some(id) {
            return;
        }
        self.hover_wait = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_WAIT).await;
            // a window that's closing has no tabs to widen
            let _ = this.update(cx, |this, cx| {
                if this.pointer_tab == Some(id) {
                    this.hover_tab = Some(id);
                    cx.notify();
                }
            });
        }));
    }

    /// The pointer left the bar: only the front tab keeps its whole name.
    fn left_bar(&mut self, cx: &mut Context<Self>) {
        self.pointer_tab = None;
        self.hover_wait = None;
        if self.hover_tab.take().is_some() {
            cx.notify();
        }
    }

    // ---- rendering ---------------------------------------------------------

    /// The + after the last tab: a new conversation. Its right-click is the bar's own.
    fn plus_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "tab-new".into())
            .id("tab-new")
            .flex_none()
            .self_center()
            .ml_1()
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(hex(theme::CHROME))
            .child(motion::glow(theme::alpha(theme::BLACK, 0.1), theme::RADIUS_SM))
            .child(gpui_kit::component::Icon::new(IconName::Plus).size(px(15.)))
            .tooltip(tip("New tab. Right-click for Claude, Codex or a document."))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_agent(window, cx)))
    }

    /// The tabs and the + after them; a double-click on the rest of the bar opens a new
    /// conversation too.
    pub(super) fn tab_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let front = self.active.unwrap_or(0);
        let held = self.drag.as_ref().filter(|d| !d.out).map(|d| (d.id, d.at.x - d.grab));
        let mut stack = Stack::new("tab-stack", front).strip(self.strip.clone()).held(held);
        for (i, t) in self.tabs.iter().enumerate() {
            stack = stack.tab(t.id, self.tab(i, i.abs_diff(front), window, cx));
        }
        let rest = div().debug_selector(|| "tabs-rest".into()).id("tabs-rest").flex_1().h_full().min_w(px(40.)).on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
            if ev.click_count() == 2 {
                this.new_agent(window, cx);
            }
        }));
        let v = cx.entity().downgrade();
        h_flex()
            .id("tabs")
            .h(px(TAB_BAR_H))
            .pt(px(5.))
            .w_full()
            .flex_none()
            .bg(hex(theme::PAGE))
            .overflow_hidden()
            .on_drag_move(cx.listener(|this, ev: &DragMoveEvent<TabDrag>, window, cx| {
                if this.drag.as_ref().is_some_and(|d| d.id == ev.drag(cx).0) {
                    this.dragged(ev.event.position, ev.bounds, window, cx);
                }
            }))
            .when(self.drag.is_some(), |d| d.child(self.watch_drop(cx)))
            .when(self.frozen.is_some(), |d| d.child(self.thaw(cx)))
            .when(self.hover_tab.is_some(), |d| d.child(self.watch_leave(cx)))
            .relative()
            .child(stack)
            .child(self.plus_button(cx))
            .child(rest)
            .child(motion::sheet_shade(self.strip.clone()))
            .context_menu(move |menu, _, _| {
                menu.item(menu_item(&v, "New Agent", |this, window, cx| this.new_agent(window, cx)))
                    .separator()
                    .item(menu_item(&v, "New Claude", |this, window, cx| this.new_claude(window, cx)))
                    .item(menu_item(&v, "New Codex", |this, window, cx| this.new_codex(window, cx)))
                    .item(menu_item(&v, "New Document", |this, window, cx| this.new_document(window, cx)))
            })
    }

    /// Lets the tabs have their own widths again once the pointer leaves the bar.
    fn thaw(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |bar, (), window, _| {
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && !bar.contains(&ev.position) {
                        // the workspace may be gone by now, and then so are its tabs
                        let _ = this.update(cx, |this, cx| {
                            this.frozen = None;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    /// Hears the pointer leave the bar, wherever it goes (the tabs keep it from the bar's own hover).
    fn watch_leave(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |bar, (), window, _| {
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && !bar.contains(&ev.position) {
                        // the workspace may be gone by now, and then so are its tabs
                        let _ = this.update(cx, |this, cx| this.left_bar(cx));
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    /// Runs `f` on the tab with this id, wherever it is by then.
    fn on_tab<E: ?Sized>(cx: &mut Context<Self>, id: u64, f: impl Fn(&mut Self, usize, &E, &mut Window, &mut Context<Self>) + 'static) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        cx.listener(move |this, ev: &E, window, cx| {
            if let Some(i) = this.at(id) {
                f(this, i, ev, window, cx);
            }
        })
    }

    /// Tab `i`: its name (or the box for it), the close button, its menu.
    fn tab(&self, i: usize, depth: usize, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.tabs[i];
        let id = t.id;
        let claude = t.claude.as_ref();
        let state = claude.map_or(State::Idle, |c| c.pane.read(cx).state());
        let drafting = claude.is_some_and(|c| c.pane.read(cx).has_draft(cx));
        let whole = depth == 0 || self.hover_tab == Some(id);
        // a tab squeezed too narrow for its × goes without; hovered, it has its whole name and the ×
        let room = px(2. * TAB_PAD + if claude.is_some() { 48. } else { 26. });
        let width = self.strip.borrow().widths.get(i).copied();
        let roomy = whole || width.is_none_or(|w| w >= room);
        let closes = (claude.is_none() || self.tabs.len() > 1) && roomy;
        // an agent tab too narrow for a few letters is known by its bot alone
        let named = claude.is_none() || whole || width.is_none_or(|w| w >= px(2. * TAB_PAD + BOT_W) + self.name_width(i, window, cx).min(px(if closes { 50. } else { 30. })));
        // while closing from the × the tabs keep their widths, so the next × is under the pointer
        let frozen = self.frozen.as_ref().and_then(|f| f.get(i).copied());
        let loose = self.drag.as_ref().is_some_and(|d| d.id == id && d.out);
        // the front tab and the one the pointer rests on say all of their name; the rest make room
        let whole = whole || frozen.is_some();
        let (v, name) = (cx.entity().downgrade(), SharedString::from(self.title(i, cx)));
        let tab = h_flex()
            .debug_selector(|| format!("tab-{i}"))
            .id(("tab", id))
            .h_full()
            .map(|d| if whole { d.flex_none() } else { d.flex_1().min_w_0() })
            .gap_2()
            .pl(px(TAB_PAD))
            .pr(px(if closes { TAB_PAD - 6. } else { TAB_PAD }))
            .block_mouse_except_scroll() // or the tab behind would be clicked too
            .child(motion::tab(depth, tab_colors(if claude.is_some() { theme::CARD } else { theme::editor::BG }), (End::Foot, End::Foot)))
            .text_sm()
            .cursor_pointer()
            .when(claude.is_some(), |d| d.font_weight(FontWeight::SEMIBOLD).child(match state {
                // at work, its bot is a spinner: seen from any tab, and squeezed too
                State::Busy => motion::spinner(hex(theme::accent_strong()), px(14.)).into_any_element(),
                // you've written something there and not sent it
                _ if drafting => div()
                    .debug_selector(|| format!("tab-draft-{i}"))
                    .flex_none()
                    .child(crate::icons::extra(gpui_kit::assets::IconName::Pencil).size(px(14.)).text_color(hex(theme::WARNING)))
                    .into_any_element(),
                _ => gpui_kit::component::Icon::new(IconName::Bot).size(px(14.)).text_color(hex(theme::accent_strong())).into_any_element(),
            }))
            .when(t.review.is_some() && depth == 0, |d| d.text_color(hex(theme::WARNING_STRONG)))
            .when(t.dirty, |d| d.italic())
            .when(loose, |d| d.opacity(0.35))
            .when_some(frozen, |d, w| d.w(w))
            .when(t.naming.is_none(), |d| {
                d.tooltip(tip(self.tab_tip(i, cx))).on_drag(TabDrag(id), move |_, grab, window, cx| {
                    // only a window that's closing has no workspace to tell
                    let _ = v.update(cx, |this, cx| this.lift(id, grab.x, window, cx));
                    cx.new(|_| Ghost { ws: v.clone(), name: name.clone() })
                })
            })
            .child(div().flex_1().min_w_0().overflow_hidden().child(self.tab_label(i, named, cx)))
            .when(state == State::Waiting, |d| d.child(crate::agent::dot(state)))
            .when(closes, |d| d.child(self.close_button(i, cx)))
            .on_click(Self::on_tab(cx, id, |this, i, ev: &ClickEvent, window, cx| {
                // a double-click names it: the conversation, or the file
                if ev.click_count() == 2 {
                    this.start_naming(i, window, cx);
                } else {
                    this.activate(i, window, cx);
                }
            }))
            .on_mouse_down(MouseButton::Middle, Self::on_tab(cx, id, |this, i, _: &MouseDownEvent, window, cx| this.close_tab(i, window, cx)))
            .on_hover(cx.listener(move |this, on: &bool, _, cx| this.pointer_over(id, *on, cx)))
            .context_menu(self.tab_menu(i, cx));
        let place = div().h_full().flex().when(i > 0, |d| d.ml(px(-OVERLAP)));
        let place = if whole { place.flex_none() } else { place.flex_shrink(1.).min_w(px(TAB_MIN)) };
        motion::fade(place.child(tab), ("tab-in", id))
    }

    fn close_button(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, dirty) = (self.tabs[i].id, self.tabs[i].dirty);
        div()
            .id(("close", id))
            .debug_selector(|| format!("close-{i}"))
            .flex_none()
            .size(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .font_weight(FontWeight::NORMAL)
            .text_color(hex(theme::CHROME))
            .child(motion::glow(theme::alpha(theme::BLACK, 0.1), theme::RADIUS_SM))
            .child(if dirty { "●" } else { "×" })
            .on_click(Self::on_tab(cx, id, |this, i, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.close_from_x(i, window, cx);
            }))
    }

    fn tab_tip(&self, i: usize, cx: &App) -> SharedString {
        let mac = cfg!(target_os = "macos");
        let t = &self.tabs[i];
        if let Some(c) = &t.claude {
            return format!("{} ({}). Double-click to name the conversation.", c.pane.read(cx).who(), if mac { "⌘L" } else { "Ctrl+L" }).into();
        }
        match &t.untitled {
            Some(u) => format!("{u} (not saved yet; {} to pick a name)", if mac { "⌘S" } else { "Ctrl+S" }).into(),
            None => t.path.clone().into(),
        }
    }

    /// Right-click a tab: Close, and what needs others beside it.
    fn tab_menu(&self, i: usize, cx: &mut Context<Self>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let v = cx.entity().downgrade();
        let (id, several, moves) = (self.tabs[i].id, self.tabs.len() > 1, self.tabs[i].review.is_none());
        let closes = several || self.tabs[i].claude.is_none();
        move |menu, _, _| {
            let close = menu_item(&v, "Close", move |this, window, cx| {
                if let Some(i) = this.at(id) {
                    this.close_tab(i, window, cx);
                }
            });
            let menu = if closes { menu.item(close) } else { menu };
            if !several {
                return menu;
            }
            let menu = menu
                .item(menu_item(&v, "Close Others", move |this, window, cx| this.close_many(Some(id), window, cx)))
                .item(menu_item(&v, "Close All", |this, window, cx| this.close_many(None, window, cx)));
            if moves { menu.separator().item(menu_item(&v, "Move to New Window", move |this, window, cx| this.pull_out(id, None, window, cx))) } else { menu }
        }
    }

    /// What a tab is called: the conversation's name, "a.rs", "Diff: a.rs", "a.rs @ abc1234", "Review: a.rs".
    pub(super) fn title(&self, i: usize, cx: &App) -> String {
        let t = &self.tabs[i];
        if let Some(c) = &t.claude {
            // a conversation not started yet is just "Agent": who it'll talk to is the composer's to say
            let pane = c.pane.read(cx);
            let name = pane.conversation_title();
            return if !name.is_empty() { name } else if pane.shown().is_some() { pane.who().into() } else { "Agent".into() };
        }
        let name = tab_name(t);
        match &t.diff {
            _ if t.review.is_some() => format!("Review: {name}"),
            Some(d) if d.read(cx).is_working() => format!("Diff: {name}"),
            Some(d) => format!("{name} @ {}", d.read(cx).label),
            None => name,
        }
    }

    /// How wide an agent tab's name is, said in full.
    fn name_width(&self, i: usize, window: &Window, cx: &App) -> Pixels {
        let name = SharedString::from(self.title(i, cx));
        let mut style = window.text_style();
        style.font_family = cx.theme().font_family.clone();
        style.font_weight = FontWeight::SEMIBOLD;
        let run = style.to_run(name.len());
        window.text_system().shape_line(name, window.rem_size() * 0.875, &[run], None).width
    }

    /// The tab's title, or its box while naming. One that isn't `named` has its title out of
    /// sight but still laid out, so the tab asks for the room to show it.
    fn tab_label(&self, i: usize, named: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.tabs[i];
        let id = t.id;
        if let Some((input, _)) = &t.naming {
            return naming::name_box(("tab-name-box", id).into(), input, cx.entity().downgrade(), move |this, to, window, cx| this.finish_naming(id, to, window, cx));
        }
        h_flex()
            .min_w_0()
            .gap_1()
            .child(div().map(|d| if named { d.debug_selector(|| format!("tab-name-{i}")) } else { d.invisible() }).when(t.claude.is_some(), |d| d.max_w(px(220.))).truncate().child(self.title(i, cx)))
            .when(t.conflict, |d| d.child(div().flex_none().text_color(hex(theme::WARNING_STRONG)).child("⚠")))
            .into_any_element()
    }
}
