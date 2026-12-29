//! How things move: short, eased, and the same in every pane. Nothing here asks
//! for a frame once it has arrived, and with the system's "Reduce motion" on
//! everything simply is where it ends up.

use gpui_kit::base::animation::{Lerp as _, ease_out_cubic};
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::component::{Icon, IconName, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use crate::theme;
use gpui_kit::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Colours following the pointer and the selection.
const QUICK: Duration = Duration::from_millis(110);
/// Things that move, open or appear.
const SOFT: Duration = Duration::from_millis(180);

/// Whether cards told to open or close at `start` may still be moving, by the clock they move by.
pub fn settling(start: Instant, cx: &App) -> bool {
    cx.background_executor().now().saturating_duration_since(start) < SOFT + QUICK
}

/// Moves the value kept under `key` to `target`. The first one is taken as it is.
fn glide(key: impl Into<ElementId>, target: f32, window: &mut Window, cx: &mut App) -> f32 {
    transition(key.into(), target, Transition::new(SOFT), window, cx)
}

/// 0 to 1 as `on` comes and goes, at the pace of things under the pointer.
pub fn ease(key: impl Into<ElementId>, on: bool, window: &mut Window, cx: &mut App) -> f32 {
    transition(key.into(), if on { 1. } else { 0. }, Transition::new(QUICK), window, cx)
}

/// How far something that began at `start` has come, 0 to 1.
pub fn since(start: Instant, window: &Window, cx: &App) -> f32 {
    let t = start.elapsed().as_secs_f32() / SOFT.as_secs_f32();
    if t >= 1. || cx.reduce_motion() {
        return 1.;
    }
    window.request_animation_frame();
    ease_out_cubic(t)
}

// ---- colours ---------------------------------------------------------------

/// Something's background, painted by `paint`, which is told whether the pointer
/// is over it. Make it the first child of an element with an id.
fn backdrop(paint: impl FnOnce(Bounds<Pixels>, bool, &mut Window, &mut App) + 'static) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| {
            let over = hitbox.is_hovered(window);
            paint(bounds, over, window, cx);
            let view = window.current_view();
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && hitbox.is_hovered(window) != over {
                    cx.notify(view);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// A row's or button's background: `rest`, easing to `over` under the pointer and
/// to a new `rest` when that changes (a row being selected).
pub fn fill(rest: Hsla, over: Hsla, radius: Pixels) -> impl IntoElement {
    backdrop(move |bounds, hovered, window, cx| {
        let target = if hovered { over } else { rest };
        let color = transition("fill", target, Transition::new(QUICK), window, cx);
        if color.a > 0. {
            window.paint_quad(gpui_kit::fill(bounds, color).corner_radii(radius));
        }
    })
}

/// `fill` for something with no colour of its own.
pub fn glow(over: Hsla, radius: Pixels) -> impl IntoElement {
    fill(over.alpha(0.), over, radius)
}

// ---- appearing -------------------------------------------------------------

fn soft() -> Animation {
    Animation::new(SOFT).with_easing(ease_out_cubic)
}

/// Fades `el` in when it first shows, and again whenever `id` is a new one.
pub fn fade<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>) -> AnimationElement<E> {
    el.with_animation(id, soft(), |el, t| el.opacity(t))
}

/// A ring with a bright part going round, for something at work. It's an SVG because GPUI
/// turns those without drawing the window again, and Claude can be at it for hours.
pub fn spinner(color: Hsla, size: Pixels) -> Svg {
    const RING: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="black" stroke-width="2.6" stroke-linecap="round"><circle cx="8" cy="8" r="6.2" stroke-opacity="0.28"/><path d="M8 1.8a6.2 6.2 0 0 1 6.2 6.2"/></svg>"#;
    let turn = TimedTransformation::rotation(Duration::from_millis(900), Transformation::default()).with_max_fps(30.);
    svg().data(RING).size(size).flex_none().text_color(color).with_timed_transformation(turn)
}

/// A menu that hangs from what opened it: it drops into place.
pub fn drop_in<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>) -> AnimationElement<E> {
    el.with_animation(id, soft(), |el, t| el.opacity(t).mt(px(-8. * (1. - t))))
}

/// A menu that stands on what opened it: it rises into place.
pub fn rise<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>) -> AnimationElement<E> {
    el.with_animation(id, soft(), |el, t| el.opacity(t).mb(px(-8. * (1. - t))))
}

/// The part of a card that opens and closes, at its height for this frame; None
/// when it is shut. `open` at first sight is simply open: it doesn't play again
/// for a card that was scrolled away.
pub fn reveal(key: impl Into<ElementId>, open: bool, window: &mut Window, cx: &mut App, content: impl FnOnce() -> AnyElement) -> Option<Div> {
    let key = key.into();
    let at = glide(key.clone(), if open { 1. } else { 0. }, window, cx);
    if !open && at <= 0. {
        return None;
    }
    let height_key = ElementId::NamedChild(std::sync::Arc::new(key), "height".into());
    let height = window.use_keyed_state(height_key, cx, |_, _| Rc::new(Cell::new(px(0.)))).read(cx).clone();
    let full = height.get();
    let inner = div().flex_none().w_full().child(content());
    Some(
        v_flex()
            .w_full()
            .overflow_hidden()
            .when(at < 1., |d| d.h(full * at).opacity(at))
            .on_children_prepainted(move |bounds, _, _| height.set(bounds.first().map_or(px(0.), |b| b.size.height)))
            .child(inner),
    )
}

/// The little triangle of something that opens: it turns as it does.
pub fn chevron(key: impl Into<ElementId>, open: bool, window: &mut Window, cx: &mut App) -> Icon {
    let at = glide(key, if open { 1. } else { 0. }, window, cx);
    Icon::new(IconName::ChevronRight).size(px(12.)).rotate(radians(at * std::f32::consts::FRAC_PI_2))
}

/// When rows joined the end of a list, so that they, and not the ones scrolled
/// back to, come in softly.
#[derive(Default)]
pub struct Arrivals(Vec<(usize, Instant)>);

impl Arrivals {
    /// Rows `first` and up are new. Forgets the ones that have settled.
    pub fn add(&mut self, first: usize) {
        self.0.retain(|(_, at)| at.elapsed() < SOFT);
        self.0.push((first, Instant::now()));
    }

    /// How far row `ix` has come in, 0 to 1.
    pub fn progress(&self, ix: usize, window: &Window, cx: &App) -> f32 {
        self.0.iter().rev().find(|(first, _)| ix >= *first).map_or(1., |(_, at)| since(*at, window, cx))
    }
}

// ---- tabs ------------------------------------------------------------------

/// How far a tab's foot curves out on each side.
pub const FLARE: f32 = 8.;
/// How much of a tab its neighbour covers: the foot, and some of the tab itself.
pub const OVERLAP: f32 = 2. * FLARE + 8.;

/// A set of tabs' colours: the front one has its pane's, the rest go from `near`
/// to `far` with every step back.
#[derive(Clone, Copy)]
pub struct TabColors {
    pub pane: Hsla,
    pub near: Hsla,
    pub far: Hsla,
}

impl TabColors {
    fn at(&self, depth: f32) -> Hsla {
        if depth < 1. {
            return self.pane.lerp(&self.near, depth);
        }
        self.near.lerp(&self.far, 1. - 0.55_f32.powf(depth - 1.))
    }
}

/// A tab's shade on its neighbours: strokes along its outline, each this wide, one over
/// another, so it's darkest at the tab's side and fades out half the widest away.
const CAST_WIDTHS: [f32; 6] = [2., 4., 6., 8., 10., 12.];
/// How dark each of them is.
const CAST_ALPHA: f32 = 0.0175; // halved: shadows stay quiet

/// How a tab ends on one side.
#[derive(Clone, Copy, PartialEq)]
pub enum End {
    /// a foot curving out, among other tabs or in the open
    Foot,
    /// straight down the area's own edge, `FLARE` in from the tab's; its top corners are
    /// round only while it's the front tab
    Edge,
}

/// A tab's background, `depth` tabs behind the front one (0): lower, and darker, the
/// further back it stands. Where tabs fill a panel from edge to edge they all reach
/// its top. Give the tab an id and make this its first child.
pub fn tab(depth: usize, colors: TabColors, ends: (End, End)) -> impl IntoElement {
    tab_shaped(depth, colors, ends, ends == (End::Foot, End::Foot), px(0.))
}

/// A tab whose top corners are round wherever it stands, standing on a sheet whose
/// top corners are round by `bevel`: where it's at the sheet's edge it reaches down
/// into that corner and fills it (the settings' pages).
pub fn sheet_tab(depth: usize, colors: TabColors, ends: (End, End), bevel: Pixels) -> impl IntoElement {
    tab_shaped(depth, colors, ends, true, bevel)
}

fn tab_shaped(depth: usize, colors: TabColors, ends: (End, End), round: bool, bevel: Pixels) -> impl IntoElement {
    backdrop(move |bounds, hovered, window, cx| {
        let at = glide("depth", depth as f32, window, cx);
        let rest = colors.at(at);
        let target = if hovered && depth > 0 { rest.lerp(&colors.pane, 0.4) } else { rest };
        // while the tab is on the move its colour moves with it already
        let color = if at == depth as f32 { transition("fill", target, Transition::new(QUICK), window, cx) } else { rest };
        let mut b = bounds;
        let down = if ends == (End::Foot, End::Foot) {
            px(at.min(3.) * 2.)
        } else if round {
            px(0.)
        } else {
            px(2. * (1. - at.min(1.))) // a panel's front tab leaves a little room over it; the one behind fills the bar
        };
        b.origin.y += down;
        b.size.height -= down;
        // a panel's tabs round off only the front one, easing as it changes
        let r = if round { theme::TAB_RADIUS } else { theme::TAB_RADIUS * (1. - at.min(1.)) };
        let shape = Shape { ends, r: px(r), feet: true };
        // no line down an area's edge, where the tab is one with what's under it
        let shoulder = b.top() + px(r);
        // the shade it casts on the lower tabs beside it, painted before it so none falls on itself;
        // the front one stands highest and casts the most. It goes straight down the sides, so
        // its own feet cover it bit by bit; along the bottom, `sheet_shade` takes over.
        // A panel's tab behind is one with its bar: no edge, no shade.
        let edge = if round { 1. } else { 1. - at.min(1.) };
        let cast = (1. - 0.5 * at.min(1.)) * edge;
        for w in CAST_WIDTHS {
            if let Ok(p) = tab_outline(PathBuilder::stroke(px(w)), b, Shape { feet: false, ..shape }, shoulder).build() {
                window.paint_path(p, theme::alpha(theme::BLACK, CAST_ALPHA * cast));
            }
        }
        if let Ok(p) = tab_outline(PathBuilder::fill(), b, shape, b.bottom()).build() {
            window.paint_path(p, color);
        }
        // down into the round corner of the sheet under it, at the sheet's edge
        if bevel > px(0.) {
            let f = px(FLARE);
            for (side, x, inward) in [(ends.0, b.left() + f, bevel), (ends.1, b.right() - f, -bevel)] {
                if side != End::Edge {
                    continue;
                }
                let mut p = PathBuilder::fill();
                p.move_to(point(x, b.bottom()));
                p.line_to(point(x, b.bottom() + bevel));
                p.arc_to(point(bevel, bevel), px(0.), false, inward > px(0.), point(x + inward, b.bottom()));
                p.close();
                if let Ok(p) = p.build() {
                    window.paint_path(p, color);
                }
            }
        }
        if let Ok(p) = tab_outline(PathBuilder::stroke(px(1.)), b, shape, shoulder).build() {
            window.paint_path(p, theme::alpha(theme::BLACK, 0.16 * edge));
        }
    })
}

/// How a tab's outline ends on each side, and how round its top corners are.
#[derive(Clone, Copy)]
struct Shape {
    ends: (End, End),
    r: Pixels,
    /// a foot curves out to the bottom; without, its side goes straight down
    feet: bool,
}

/// Up the left side, over the top and down the right; a side at the area's edge only from `edge` up.
fn tab_outline(mut p: PathBuilder, b: Bounds<Pixels>, Shape { ends: (start, end), r, feet }: Shape, edge: Pixels) -> PathBuilder {
    let f = px(FLARE);
    let (left, right) = (b.left() + f, b.right() - f);
    // a corner with no radius left is a plain line to it
    let arc = |p: &mut PathBuilder, radius: Pixels, outward: bool, x: Pixels, y: Pixels| {
        if radius < px(0.5) { p.line_to(point(x, y)) } else { p.arc_to(point(radius, radius), px(0.), false, outward, point(x, y)) }
    };
    match start {
        End::Foot if feet => {
            p.move_to(b.bottom_left());
            arc(&mut p, f, false, left, b.bottom() - f);
        }
        End::Foot => p.move_to(point(left, b.bottom())),
        End::Edge => p.move_to(point(left, edge)),
    }
    p.line_to(point(left, b.top() + r));
    arc(&mut p, r, true, left + r, b.top());
    p.line_to(point(right - r, b.top()));
    arc(&mut p, r, true, right, b.top() + r);
    match end {
        End::Foot if feet => {
            p.line_to(point(right, b.bottom() - f));
            arc(&mut p, f, false, b.right(), b.bottom());
        }
        End::Foot => p.line_to(point(right, b.bottom())),
        End::Edge => p.line_to(point(right, edge)),
    }
    p
}

/// The front tab's page stands over the rest of its bar, so it shades the bar's bottom
/// edge: the [`Stack`] does under its tabs, this does on the empty bar beyond them.
/// The last child of the bar, which has to be `relative`; the bar's tabs are `strip`'s.
pub fn sheet_shade(strip: Rc<RefCell<Strip>>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let tabs = strip.borrow().span;
            for (l, r) in around(bounds.left(), bounds.right(), tabs) {
                paint_sheet_shade(l, r, bounds.bottom(), window);
            }
        },
    )
    .absolute()
    .left_0()
    .bottom_0()
    .w_full()
    .h(px(CAST_WIDTHS[CAST_WIDTHS.len() - 1] / 2.))
}

/// The page's shade along a bar's bottom from `left` to `right`: the same strokes as a
/// tab's side casts, lying flat, so the two meet without a seam.
fn paint_sheet_shade(left: Pixels, right: Pixels, bottom: Pixels, window: &mut Window) {
    for w in CAST_WIDTHS {
        let top = bottom - px(w / 2.);
        window.paint_quad(gpui_kit::fill(Bounds::from_corners(point(left, top), point(right, bottom)), theme::alpha(theme::BLACK, CAST_ALPHA)));
    }
}

/// `left` to `right` in at most two pieces, leaving out `gap`.
fn around(left: Pixels, right: Pixels, gap: Option<(Pixels, Pixels)>) -> Vec<(Pixels, Pixels)> {
    let Some((l, r)) = gap else { return vec![(left, right)] };
    [(left, l.min(right)), (r.max(left), right)].into_iter().filter(|(a, b)| b > a).collect()
}

/// Tabs in a row that overlap like a hand of cards: the front one covers its
/// neighbours, they cover theirs. Tabs slide to their places when others come,
/// go or change width. Space them with a margin of -`OVERLAP`.
pub struct Stack {
    id: ElementId,
    front: usize,
    /// takes the whole width instead of only what the tabs need
    wide: bool,
    /// how it was painted, for whoever wants to know
    strip: Rc<RefCell<Strip>>,
    /// the tab being dragged and where its left side is in the window
    held: Option<(u64, Pixels)>,
    tabs: Vec<(u64, AnyElement)>,
}

/// Where a [`Stack`] was last painted in the window, and its tabs' widths.
#[derive(Default)]
pub struct Strip {
    pub origin: Point<Pixels>,
    pub widths: Vec<Pixels>,
    /// the tabs' own left and right, all of them together
    pub span: Option<(Pixels, Pixels)>,
}

/// The place for a tab whose left side is at `x` (from the stack's) among others
/// of these widths: past every one it covers more than half of. The places of
/// the others don't depend on it, so a tab held still never flips back and forth.
pub fn place_for(x: Pixels, others: &[Pixels]) -> usize {
    let mut left = px(0.);
    let mut place = 0;
    for w in others {
        if x <= left + *w / 2. {
            break;
        }
        left += *w - px(OVERLAP);
        place += 1;
    }
    place
}

/// Where one tab is on its way to.
#[derive(Clone, Copy)]
struct Slide {
    from: Pixels,
    to: Pixels,
    began: Instant,
    /// under the pointer: it goes where that goes, and slides home when let go
    held: bool,
}

impl Slide {
    fn at(&self, now: Instant) -> (Pixels, bool) {
        let t = now.saturating_duration_since(self.began).as_secs_f32() / SOFT.as_secs_f32();
        if t >= 1. { (self.to, true) } else { (self.from.lerp(&self.to, ease_out_cubic(t)), false) }
    }
}

impl Stack {
    /// `front` is the tab on top, by place. Each tab has a key that stays its own.
    pub fn new(id: impl Into<ElementId>, front: usize) -> Self {
        Self { id: id.into(), front, wide: false, strip: Rc::default(), held: None, tabs: Vec::new() }
    }

    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    /// Where to write down how it was painted.
    pub fn strip(mut self, strip: Rc<RefCell<Strip>>) -> Self {
        self.strip = strip;
        self
    }

    /// The tab being dragged, by key, and where its left side is in the window.
    pub fn held(mut self, tab: Option<(u64, Pixels)>) -> Self {
        self.held = tab;
        self
    }

    pub fn tab(mut self, key: u64, tab: impl IntoElement) -> Self {
        self.tabs.push((key, tab.into_any_element()));
        self
    }

    /// The tabs' places from the furthest back to the front: what is painted later is on top.
    fn back_to_front(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.tabs.len()).collect();
        order.sort_by_key(|i| std::cmp::Reverse(i.abs_diff(self.front)));
        order
    }

    /// Where every tab is drawn this frame, given where it belongs.
    fn slide(&self, id: &GlobalElementId, left: Pixels, places: &[Pixels], window: &mut Window, cx: &App) -> Vec<Pixels> {
        let (now, still) = (Instant::now(), cx.reduce_motion());
        let (at, moving) = window.with_element_state(id, |old: Option<HashMap<u64, Slide>>, _| {
            let opening = old.is_none();
            let old = old.unwrap_or_default();
            let (mut new, mut at, mut moving) = (HashMap::new(), Vec::new(), false);
            for ((key, _), &to) in self.tabs.iter().zip(places) {
                let go = |from| Slide { from, to, began: now, held: false };
                let slide = match (self.held, old.get(key)) {
                    (Some((k, x)), _) if k == *key => Slide { held: true, ..go((x - left).max(px(0.))) },
                    _ if still || opening => go(to),
                    (_, Some(s)) if s.held => go(s.from),
                    (_, Some(s)) if s.to == to => *s,
                    (_, Some(s)) => go(s.at(now).0),
                    // a new tab comes out from behind the one before it
                    (_, None) => go(to - px(OVERLAP)),
                };
                let (x, done) = if slide.held { (slide.from, true) } else if slide.from == to { (to, true) } else { slide.at(now) };
                moving |= !done;
                at.push(x);
                new.insert(*key, slide);
            }
            ((at, moving), new)
        });
        if moving {
            window.request_animation_frame();
        }
        at
    }
}

impl Element for Stack {
    type RequestLayoutState = Vec<LayoutId>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, Vec<LayoutId>) {
        let ids: Vec<LayoutId> = self.tabs.iter_mut().map(|(_, tab)| tab.request_layout(window, cx)).collect();
        // tabs that can shrink do when the row runs out of room, so all of them stay in sight
        let mut style = Style { display: Display::Flex, flex_shrink: 1., ..Default::default() };
        style.min_size.width = px(0.).into();
        style.size.height = relative(1.).into();
        if self.wide {
            style.size.width = relative(1.).into();
        }
        (window.request_layout(style, ids.iter().copied(), cx), ids)
    }

    fn prepaint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, ids: &mut Vec<LayoutId>, window: &mut Window, cx: &mut App) {
        let laid: Vec<Bounds<Pixels>> = ids.iter().map(|id| window.layout_bounds(*id)).collect();
        let places: Vec<Pixels> = laid.iter().map(|b| b.left() - bounds.left()).collect();
        let at = id.map_or_else(|| places.clone(), |id| self.slide(id, bounds.left(), &places, window, cx));
        let span = Some((bounds.left(), bounds.right()));
        *self.strip.borrow_mut() = Strip { origin: bounds.origin, widths: laid.iter().map(|b| b.size.width).collect(), span };
        // in painting order here too: the tab on top gets the click
        for i in self.back_to_front() {
            let offset = point(at[i] - places[i], px(0.));
            window.with_element_offset(offset, |window| self.tabs[i].1.prepaint(window, cx));
        }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut Vec<LayoutId>, _: &mut (), window: &mut Window, cx: &mut App) {
        for i in self.back_to_front() {
            // the front tab's page shades the others' bottoms; the front tab, feet and all, covers its own
            if i == self.front {
                paint_sheet_shade(bounds.left(), bounds.right(), bounds.bottom(), window);
            }
            self.tabs[i].1.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    // by name: gpui_kit::* would bring its own `test` macro
    use super::{OVERLAP, SOFT, Slide, Stack, TabColors, around, place_for};
    use gpui_kit::{div, hsla, px};
    use std::time::Instant;

    #[test]
    fn tabs_stack_from_the_front_one_back() {
        let stack = |front| (0..5).fold(Stack::new("tabs", front), |s, k| s.tab(k, div()));
        assert_eq!(stack(2).back_to_front(), [0, 4, 1, 3, 2]);
        assert_eq!(stack(0).back_to_front(), [4, 3, 2, 1, 0]);
        assert_eq!(stack(4).back_to_front(), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn a_tab_slides_to_its_place_and_stops() {
        let began = Instant::now();
        let s = Slide { from: px(100.), to: px(40.), began, held: false };
        assert_eq!(s.at(began), (px(100.), false));
        let (mid, done) = s.at(began + SOFT / 2);
        assert!(mid < px(70.) && mid > px(40.) && !done, "eases out: {mid:?}");
        assert_eq!(s.at(began + SOFT), (px(40.), true));
    }

    #[test]
    fn a_dragged_tab_takes_the_place_it_mostly_covers() {
        let others = [px(100.), px(60.), px(100.)];
        // where the others start without it: 0, then 100 and 60 less the overlap
        let (second, third) = (100. - OVERLAP, 160. - 2. * OVERLAP);
        assert_eq!(place_for(px(0.), &others), 0);
        assert_eq!(place_for(px(50.), &others), 0, "half covered: stays");
        assert_eq!(place_for(px(51.), &others), 1);
        assert_eq!(place_for(px(second + 31.), &others), 2);
        assert_eq!(place_for(px(third + 51.), &others), 3, "past the last");
        assert_eq!(place_for(px(-40.), &others), 0);
        assert_eq!(place_for(px(500.), &[]), 0);
    }

    #[test]
    fn the_sheet_shades_the_bar_around_its_tab() {
        assert_eq!(around(px(0.), px(500.), None), [(px(0.), px(500.))]);
        assert_eq!(around(px(0.), px(500.), Some((px(100.), px(260.)))), [(px(0.), px(100.)), (px(260.), px(500.))]);
        // a front tab past the bar's ends: only the rest
        assert_eq!(around(px(0.), px(250.), Some((px(-8.), px(133.)))), [(px(133.), px(250.))]);
        assert_eq!(around(px(0.), px(250.), Some((px(120.), px(258.)))), [(px(0.), px(120.))]);
    }

    #[test]
    fn tabs_darken_with_every_step_back() {
        let grey = |l| hsla(0., 0., l, 1.); // design: made-up greys for a test
        let colors = TabColors { pane: grey(1.), near: grey(0.8), far: grey(0.5) };
        let l: Vec<f32> = (0..6).map(|d| colors.at(d as f32).l).collect();
        assert_eq!(l[..2], [1., 0.8]);
        assert!(l.windows(2).all(|w| w[0] > w[1]) && l[5] > 0.5, "{l:?}");
    }
}
