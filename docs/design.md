# How Raylith looks, and why

These are the rules the interface follows. They live in code in `native/src/theme.rs` (colours, corners, type), `native/src/seam.rs` (where areas meet) and `native/src/motion.rs` (movement). `native/src/design_tests.rs` fails the build's tests when code goes around them, and says which rule and what to use instead.

## The idea

**Areas touch. What's on top casts a shade on what's below. Teal, or the server's own colour, means something.**

When a new design question comes up, go down this list and stop at the first answer:

1. Is there already a name for it in `theme.rs` or `seam.rs`? Use that.
2. Is it a new area, or a part of one? An area gets a layer (below). A part gets spacing first, a hairline only if spacing isn't enough.
3. Does it need to stand out? Use shade, weight or size before colour.
4. Is it really new? Add it to `theme.rs` with a name that says what it's *for*, to the table here, and to the pairs in `design_tests.rs`.

## Layers and seams

From the bottom up:

| Layer | What | Edge |
|---|---|---|
| Terminal | the shell | shaded along its top by the sheet, and on the left by the explorer |
| Sheet | the open tab: code, Claude, a diff | shaded on the left by the explorer, tabs and all |
| Explorer | Files and Changes | on top of both: nothing shades it |
| Floating | menus, dialogs, a tab being dragged | `lift()`: large corners and a shadow all round |

The top bar and the footer are the frame. They aren't in the pile, so they cast nothing; a line in the server's colour runs along each.

- **Areas touch.** No gaps, no cards-in-a-tray. Use `seam::shade`.
- **The main area's tabs have feet on both sides, the explorer's have none at its edges.** The explorer is on top, so its tabs fill its whole width and reach its top, straight down its edges and footed only where they meet. Only the front one has round top corners, so the one shown stands out. The first main tab's foot starts where the explorer ends, which sets the two areas apart. Never a foot on both sides of a seam: they mirror each other and make a pocket that belongs to neither.
- **No lines between areas.** A pale line is invisible on one side and glaring on the other. `seam::hairline` is for parts of one card.
- **The two accent lines match**: `seam::accent`, 2 px, at the top and the bottom, and nowhere else.
- **Neighbours differ in shade**, so they read as two areas even without the shade between them. That's why the footer isn't the terminal's grey.
- **Areas have square corners.** The shade says what's on top. Curves are for what lies in an area: tabs, cards, buttons, menus.
- **Scrolled content goes under what's above it.** `seam::scrolled` adds the shade as it scrolls and shows nothing at the top: in the explorer, code and Claude. (Not in diffs: that component keeps its scroll position to itself.) Not under a row of tabs: the front tab is one with its page, and the page's shade along the bar's bottom is the tabs' own (see "Tabs stack").
- **What goes on below fades out.** `seam::more_below`, where the conversation meets the message box, and nothing at its end.
- **Two terminals side by side are one dark area**, so `seam::between` draws the one line there is between them.
- **Tabs stack.** Each tab casts a soft shade on the lower tabs beside it, the front one most; nothing behind a tab ever shades it. The shade runs straight down a tab's sides, under its feet, and the front tab's page shades the bar's whole bottom edge the same way (`motion::sheet_shade`), so shades meet and never just stop.
- **You can see there's more.** Whatever scrolls has a round handle at its edge (`scrollbars.rs`): always there, no track, `light` or `dark` for the ground it's on. It goes beside what scrolls, not in it.
- **Every tab stays in sight.** A tab bar never scrolls: the front tab and the one the pointer rests on say their whole name, the rest share what's left and cut theirs short with "…". A tab too narrow for its × goes without it, and an agent tab too narrow for a few letters is known by its bot alone. The one under the pointer keeps its name until the pointer rests on another or leaves the bar, so the tabs making room never take it away from under the pointer. The + for a new tab follows the last one and never gives up its place.
- **Dividers appear when they're useful.** `seam::handle`: nothing at rest, a line under the pointer and while dragging.
- **What a tab shows is said in a strip**: `seam::strip`, 36 px, for Claude, diffs and reviews alike.

## Colour

Paint with a name, never with a number. The names say what a colour is for:

| Name | Colour | For |
|---|---|---|
| `TEAL` | `#008782` | Raylith's accent, and this computer's: fills, outlines, marks |
| `TEAL_STRONG` | `#00706c` | the accent as text on a light ground |
| `INK` | `#272727` | text; the top bar and the terminal |
| `FOOTER` | `#333333` | the footer |
| `CHROME` | `#414141` | cards in Changes; quiet text on a light ground |
| `SIDEBAR` | `#696969` | the explorer; quieter text on a card |
| `HINT` | `#8a9498` | what an empty field says |
| `PAGE` | `#a1acb0` | behind Claude's messages and the tabs; quiet text on a dark ground; hairlines |
| `CARD` | `#e4e8eb` | cards, strips, menus; text on a dark ground |
| `TOOL` | `#d0d6d9` | a tool's card, such as a file read |
| `WHITE` | `#ffffff` | fields, code; text on a filled colour |
| `BLACK` | `#000000` | shades and tints, only ever see-through |
| `TAB_NEAR` | `#c3cbcf` | the tab right behind the front one |
| `TAB_FAR` | `#98a4a9` | the tabs at the back |
| `SIDE_TAB` | `#525252` | the explorer's tab that isn't in front |
| `WARNING` | `#b06d00` | waiting for you: dots and outlines |
| `WARNING_STRONG` | `#8a5500` | the same as text |
| `WARNING_SOFT` | `#fbe7b8` | a ground for it |
| `WARNING_LIGHT` | `#f2c94c` | on a dark ground |
| `ADDED` | `#256018` | lines and files that came, whatever the accent |
| `DANGER` | `#c22a1f` | failed, deleted, can't be undone |
| `DANGER_DEEP` | `#a3190f` | the same as text on a tool's card |
| `DANGER_SOFT` | `#fde3e0` | a ground for it |
| `DANGER_LIGHT` | `#ff8a7a` | on a dark ground |
| `DANGER_FILL` | `#e0533f` | a meter that's nearly full |

- **What Claude says is the lightest.** Its messages are `CARD`, on the way to an answer and at the end, where the final one of a turn has the server's colour around it; its tools are `TOOL`, a shade darker; its thinking is `CARD` at 35% over the page, darker still. A shell command is a piece of terminal: `theme::like_terminal`, with its parts in the ANSI colours. So is code in a message (`agent/code.rs`), whatever its language: `theme::terminal_code`.
- **Plain is for marks, `_STRONG` is for text, `_SOFT` is a ground, `_LIGHT` is for dark grounds.**
- **Text has a contrast of at least 4.5 with what's behind it.** Quiet text and white on teal may go down to 4.3, where Azule's own greys and teal sit. `design_tests.rs` lists the pairs in use; add yours.
- **What's in a field but not typed is faint.** Hints and suggested messages are `HINT`, at 3 with white, the one exception to 4.5: any darker and they pass for something you typed. Every input goes in `theme::field`, which sees to it.
- **Nothing on the explorer's grey is dimmer than `CARD`.** It's a middle grey, so there's no room. Use size instead.
- **The accent is the server's colour in its windows, and teal in what's Raylith's own**: the hosts screen and settings. Paint with `theme::accent()`, `accent_strong()` (text on a light ground) and `accent_deep()` (text on a tool's card); `TEAL` itself is only for those two. A window's outermost view calls `theme::use_accent` first, and `theme::teal` wraps what's Raylith's in a server's window.
- **What's added is green and what's removed is red**, whatever the accent: a server can be red.

Colours that aren't Raylith's to choose have tables of their own: file types in `icons.rs`, servers in `servers.rs`, the terminal's ANSI set, the history's branches and Monaco's code colours in `theme.rs`.

## Corners

| Use | For | Radius |
|---|---|---|
| `round_sm()` | badges, chips | 4 px |
| `round()` | rows, buttons, fields | 6 px |
| `round_lg()` | cards | 10 px |
| `lift()` | anything floating: 10 px and a shadow | 10 px |
| `TAB_RADIUS` | tabs | 8 px |

Something that fills a card takes `theme::inner_radius(outline)`, so the two curves run side by side.

## Buttons

`buttons.rs` makes every button with words on it. All are 24 px high (`small()`), but for Connect and Close on the hosts screen, which are as high as the fields above them.

| Use | For | Look |
|---|---|---|
| `main()` | what you most likely want: Allow, Commit, Send, Stop. One in a group, at most | filled in the accent, white words |
| `other()` | everything else, Cancel included: words alone don't look like a button | white, outline and words in the accent |
| `dropdown()` | a list to choose from | `other()` with a caret |
| `copy()` | copying what's beside it | an icon |

The accent is the server's colour in its windows and teal in Raylith's own (hosts, settings); the buttons take it by themselves. Icons on the dark bars are `bar_button()`.

## Choices

In the settings you see what you can choose; it isn't in a menu. `choices.rs` draws it:

| Use | For |
|---|---|
| `card()` | a choice that takes a few words: an icon, its name, what it does |
| `chip()` | a word or two: a model, a time |
| `swatch()` | a colour |
| the toolkit's `Switch` | on or off |

- **The one picked is outlined and tinted in the accent, with a tick,** so colour isn't all that says so.
- **What you can't have stays in sight,** faded, and says why: `missing()`.
- **A name says what you get.** Never "Default" alone: say whose.
- **One question to a section** (`section()`), in plain words, with a line under it at most. What a choice does goes on the choice.
- **You see what it does.** `workspace/miniature.rs` acts out every setting. A new one needs its scene there.
- **The keyboard gets everywhere:** Tab, then Enter or Space.

## Type

`text_xs`, `text_sm` (most of the interface), `text_base`, `text_lg` and `text_xl`. Code, diffs and the terminal are the mono font at `CODE_SIZE`. `BADGE_SIZE` is for history badges and nothing longer.

## Movement

110 ms for what's under the pointer, 180 ms for what moves or appears, always through `motion.rs`, which stops at once with the system's "Reduce motion" on and asks for no frames when nothing moves.

What's at work turns: `motion::spinner`, never a small dot. An agent at work also says so on the right of its message box's title: what it's doing and for how long, amber once it waits for you. The title keeps its height.

## Menus

A press anywhere outside a menu closes it, and so does a click on its own button. The toolkit's menus do this themselves; one Raylith draws keeps its state in a `popup::Popup`.

The menu bar (`menus.rs`) has every command. A new one goes there as an action, listened for in `workspace/commands.rs` only while it can be done: that's what greys it. A test fails if an item does nothing, or if two share a shortcut.

## Exceptions

Sometimes a rule is wrong for one place. Put the reason on the line, and the tests let it through:

```rust
.rounded(px(2.)) // design: the badge is 11 px tall
```

If the same exception turns up twice, it's a rule that's missing: name it in `theme.rs` and add it here.
