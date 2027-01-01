//! The terminal: a real shell on the host (bash/zsh, PowerShell on Windows)
//! through raylithd's PTY (term.open / term.input / term.resize, term.data and
//! term.exit events). The shell is the daemon's and outlives the window: a new one
//! takes it over with term.attach, which replays what it printed.
//! alacritty_terminal keeps the screen; this view paints its grid, turns keys into
//! what a terminal sends, and selects with the mouse.

use crate::rpc::Rpc;
use crate::theme::{self, hex};
use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions as _, Indexed, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode, test::TermSize};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor, Rgb};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use gpui_kit::component::scroll::ScrollbarHandle;
use gpui_kit::component::{ActiveTheme as _, input};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use std::cell::Cell as StdCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

actions!(raylith_terminal, [TermCopy, TermPaste, TermClear]);

const CONTEXT: &str = "RaylithTerminal";
const FONT_SIZE: f32 = theme::CODE_SIZE;
const PAD: f32 = 6.;

pub fn init(cx: &mut App) {
    use crate::key;
    let ctx = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new(key("cmd-c", "ctrl-shift-c"), TermCopy, ctx),
        KeyBinding::new(key("cmd-v", "ctrl-shift-v"), TermPaste, ctx),
        KeyBinding::new(key("cmd-k", "ctrl-shift-k"), TermClear, ctx),
        KeyBinding::new(key("cmd-\\", "ctrl-shift-d"), crate::menus::SplitTerminal, ctx),
        // the shell's: gpui-kit would go to the next control with these, and copy with Ctrl+C
        KeyBinding::new("tab", NoAction, ctx),
        KeyBinding::new("shift-tab", NoAction, ctx),
        KeyBinding::new("ctrl-c", NoAction, ctx),
    ]);
}

/// What the terminal asks for while parsing (answers to the shell's queries).
#[derive(Clone, Default)]
struct Listener(Arc<Mutex<Vec<TermEvent>>>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        self.0.lock().unwrap().push(event);
    }
}

pub struct TerminalView {
    rpc: Rpc,
    id: Option<u64>,
    starting: bool,
    /// waiting to hear which shell is its own: it starts none until then
    held: bool,
    /// it has been painted, so its size is the real one
    sized: bool,
    /// a command is running in it (the daemon says)
    busy: bool,
    /// what the shell or the program in it calls the window
    title: Option<String>,
    /// events that came before the answer saying which shell is this view's
    early: Vec<(String, Value)>,
    /// the shell exited: the next key starts a new one
    exited: bool,
    term: Term<Listener>,
    parser: Processor,
    events: Listener,
    cols: usize,
    rows: usize,
    /// the ssh host it's a login to, in place of a shell on the daemon's machine
    ssh: Option<String>,
    /// what to type once the shell is up
    pending: Vec<String>,
    /// where the grid was painted (top-left) and one cell's size, for the mouse
    geometry: Rc<StdCell<(Point<Pixels>, Size<Pixels>)>>,
    scrollback: Scrollback,
    /// how far the view is scrolled past whole lines, in pixels (0 up to one cell):
    /// that much of the line above shows at the top
    sub: f32,
    /// scrolling not yet turned into arrow keys, for full-screen programs
    unsent: f32,
    selecting: bool,
    /// text an input method is composing (shown at the cursor until it's committed)
    marked: Option<String>,
    focus: FocusHandle,
    _tasks: Vec<Task<()>>,
}

/// The scrollback, as a scrollbar sees it: the terminal says where it is before each
/// frame, and goes where the handle was dragged to in the next.
#[derive(Clone, Default)]
struct Scrollback(Rc<StdCell<Scrolled>>);

#[derive(Clone, Copy, Default)]
struct Scrolled {
    /// where the grid is painted
    view: Bounds<Pixels>,
    /// how tall what has scrolled off the top is, and how far up in it the view is
    history: Pixels,
    up: Pixels,
    dragged_to: Option<Pixels>,
}

impl ScrollbarHandle for Scrollback {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.get().view
    }

    fn offset(&self) -> Point<Pixels> {
        let s = self.0.get();
        point(px(0.), s.dragged_to.unwrap_or(s.up) - s.history)
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let s = self.0.get();
        self.0.set(Scrolled { dragged_to: Some((s.history + offset.y).clamp(px(0.), s.history)), ..s });
    }

    fn content_size(&self) -> Size<Pixels> {
        let s = self.0.get();
        size(s.view.size.width, s.view.size.height + s.history)
    }
}

/// The shell ended.
pub struct Exited;
impl EventEmitter<Exited> for TerminalView {}

impl TerminalView {
    /// One that starts a shell once it's painted; `held`, only after [`Self::release`]
    /// or [`Self::attach`].
    pub fn new(rpc: Rpc, held: bool, cx: &mut Context<Self>) -> Self {
        let events = Listener::default();
        let term = Term::new(Config { scrolling_history: 5000, ..Config::default() }, &TermSize::new(80, 24), events.clone());
        let stream = rpc.stream("term.");
        let task = cx.spawn(async move |this, cx| {
            while let Ok((name, data)) = stream.recv().await {
                let ok = this.update(cx, |this, cx| {
                    if this.starting {
                        this.early.push((name, data)); // maybe its own: the answer says
                    } else {
                        this.on_event(&name, &data, cx);
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        });
        Self {
            rpc,
            id: None,
            starting: false,
            held,
            sized: false,
            busy: false,
            title: None,
            early: Vec::new(),
            exited: false,
            term,
            parser: Processor::new(),
            events,
            cols: 80,
            rows: 24,
            ssh: None,
            pending: Vec::new(),
            geometry: Rc::new(StdCell::new((Point::default(), size(px(8.), px(17.))))),
            scrollback: Scrollback::default(),
            sub: 0.,
            unsent: 0.,
            selecting: false,
            marked: None,
            focus: cx.focus_handle(),
            _tasks: vec![task],
        }
    }

    /// One that logs in to `host` with ssh.
    pub fn ssh(rpc: Rpc, host: String, cx: &mut Context<Self>) -> Self {
        Self { ssh: Some(host), ..Self::new(rpc, false, cx) }
    }

    fn on_event(&mut self, name: &str, data: &Value, cx: &mut Context<Self>) {
        if self.id.is_none() || data["id"].as_u64() != self.id {
            return;
        }
        match name {
            "term.data" => {
                if let Ok(bytes) = B64.decode(data["data"].as_str().unwrap_or_default()) {
                    self.feed(&bytes, cx);
                }
            }
            "term.running" => {
                self.busy = data["running"].as_bool() == Some(true);
                cx.notify();
            }
            "term.exit" => {
                self.id = None;
                self.exited = true;
                self.busy = false;
                self.title = None;
                let taken = data["taken"].as_bool() == Some(true);
                let what = match self.ssh {
                    Some(_) => "disconnected, press any key to log in again",
                    None if taken => "another window has this terminal now, press any key for a new one",
                    None => "shell exited, press any key for a new one",
                };
                self.feed(format!("\r\n\x1b[2m[{what}]\x1b[0m\r\n").as_bytes(), cx);
                if !taken {
                    cx.emit(Exited);
                }
            }
            _ => {}
        }
    }

    /// There's a shell of its own to start, not one to take over.
    pub fn release(&mut self, cx: &mut Context<Self>) {
        self.held = false;
        if self.sized || !self.pending.is_empty() {
            self.open(cx);
        }
    }

    /// The shell it shows, by the server's number.
    pub fn shell(&self) -> Option<u64> {
        self.id
    }

    /// Takes over shell `id`, left running by a window that's gone: what it printed
    /// is played back. Should it be gone too, a new one starts.
    pub fn attach(&mut self, id: u64, cx: &mut Context<Self>) {
        self.held = false;
        self.starting = true;
        let rpc = self.rpc.clone();
        let task = cx.spawn(async move |this, cx| {
            let res = rpc.call("term.attach", json!({ "id": id })).await;
            // a closed terminal has nothing to show it in
            let _ = this.update(cx, |this, cx| match res {
                Ok(v) => {
                    this.replay(&v["history"]);
                    this.busy = v["running"].as_bool() == Some(true);
                    this.id = Some(id);
                    if this.sized {
                        this.send_size();
                    }
                    this.started(cx);
                }
                Err(_) => {
                    this.starting = false;
                    this.early.clear();
                    this.release(cx);
                }
            });
        });
        self._tasks.push(task);
    }

    /// Plays back what the shell printed, each part at the size the terminal had then.
    fn replay(&mut self, history: &Value) {
        for part in history.as_array().into_iter().flatten() {
            let (cols, rows) = (part["cols"].as_u64().unwrap_or(0) as usize, part["rows"].as_u64().unwrap_or(0) as usize);
            if cols > 0 && rows > 0 {
                self.term.resize(TermSize::new(cols, rows));
            }
            let Ok(bytes) = B64.decode(part["data"].as_str().unwrap_or_default()) else { continue };
            self.parser.advance(&mut self.term, &bytes);
            // the questions in it were answered at the time
            let said = std::mem::take(&mut *self.events.0.lock().unwrap());
            for ev in said {
                self.titled(ev);
            }
        }
        self.term.resize(TermSize::new(self.cols, self.rows));
    }

    fn titled(&mut self, ev: TermEvent) {
        match ev {
            TermEvent::Title(t) => self.title = Some(t).filter(|t| !t.trim().is_empty()),
            TermEvent::ResetTitle => self.title = None,
            _ => {}
        }
    }

    /// Its shell is known: what came for it meanwhile, then what's to be typed.
    fn started(&mut self, cx: &mut Context<Self>) {
        self.starting = false;
        for (name, data) in std::mem::take(&mut self.early) {
            self.on_event(&name, &data, cx);
        }
        self.flush(cx);
        cx.notify();
    }

    /// Ends the shell and what runs in it. (A window that just closes leaves it running.)
    pub fn close(&mut self) {
        let Some(id) = self.id.take() else { return };
        let rpc = self.rpc.clone();
        smol::spawn(async move {
            let _ = rpc.call("term.close", json!({ "id": id })).await; // it may have ended by itself
        })
        .detach();
    }

    /// A command is running in it, not just the shell.
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// What it's called: as its shell says, if it does.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Types `cmd` into the shell and presses Enter, starting a shell if there is none.
    pub fn run(&mut self, cmd: &str, cx: &mut Context<Self>) {
        self.pending.push(format!("{cmd}\r"));
        if self.id.is_some() {
            self.flush(cx);
        } else {
            self.open(cx);
        }
    }

    /// Puts `text` at the prompt without running it, starting a shell if there is none.
    pub fn fill(&mut self, text: &str, cx: &mut Context<Self>) {
        // only Enter and what you type may do more than show up there
        let text: String = text.chars().filter(|c| matches!(c, '\n' | '\t') || !c.is_control()).collect();
        if self.id.is_none() {
            self.open(cx);
        }
        let task = cx.spawn(async move |this, cx| {
            // a shell that's starting says when it takes a paste as one; an old one never does
            for _ in 0..60 {
                let ready = this.read_with(cx, |t, _| t.id.is_some() && t.term.mode().contains(TermMode::BRACKETED_PASTE));
                if ready.unwrap_or(true) {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
            }
            // a closed terminal has no prompt
            let _ = this.update(cx, |t, cx| {
                let out = if t.term.mode().contains(TermMode::BRACKETED_PASTE) {
                    format!("\x1b[200~{}\x1b[201~", text.replace('\n', "\r"))
                } else {
                    // Ctrl+V first: the line break or tab itself, not what its key does
                    text.replace('\n', "\x16\n").replace('\t', "\x16\t")
                };
                t.jump_to_end();
                t.send(out.as_bytes());
                cx.notify();
            });
        });
        self._tasks.push(task);
        self._tasks.retain(|t| !t.is_ready());
    }

    /// A shell is running, or about to.
    pub fn running(&self) -> bool {
        self.id.is_some() || self.starting
    }

    pub fn has_selection(&self) -> bool {
        self.term.selection.as_ref().is_some_and(|s| !s.is_empty())
    }

    /// The selected text, clearing the selection.
    /// What the screen shows, a line per row (for tests).
    #[cfg(test)]
    pub fn screen_text(&self) -> String {
        self.snapshot(false).rows.iter().map(|segs| segs.iter().map(|s| s.text.as_str()).collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    pub fn take_selection(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let text = self.term.selection_to_string().filter(|s| !s.trim().is_empty());
        self.term.selection = None;
        cx.notify();
        text
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        if self.id.is_some() || self.starting || self.held {
            return;
        }
        self.starting = true;
        if self.exited {
            self.exited = false;
            self.term = Term::new(Config { scrolling_history: 5000, ..Config::default() }, &TermSize::new(self.cols, self.rows), self.events.clone());
            self.parser = Processor::new();
        }
        let rpc = self.rpc.clone();
        let (cols, rows) = (self.cols, self.rows);
        let ssh = self.ssh.clone().unwrap_or_default();
        let task = cx.spawn(async move |this, cx| {
            let res = rpc.call("term.open", json!({ "cols": cols, "rows": rows, "ssh": ssh })).await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(v) => {
                        this.id = v["id"].as_u64();
                        // the window may have changed size while the shell started
                        if (this.cols, this.rows) != (cols, rows) {
                            this.send_size();
                        }
                        this.started(cx);
                    }
                    Err(e) => {
                        this.starting = false;
                        this.early.clear();
                        this.exited = true;
                        this.feed(format!("\x1b[31mterminal: {e}\x1b[0m\r\n").as_bytes(), cx);
                    }
                }
            });
        });
        self._tasks.push(task);
        self._tasks.retain(|t| !t.is_ready());
    }

    fn flush(&mut self, _cx: &mut Context<Self>) {
        for s in std::mem::take(&mut self.pending) {
            self.send(s.as_bytes());
        }
    }

    /// What you type.
    fn send(&self, bytes: &[u8]) {
        self.input(bytes, false);
    }

    /// `auto`: the terminal's answer to the shell, which doesn't make it one you've used.
    fn input(&self, bytes: &[u8], auto: bool) {
        let Some(id) = self.id else { return };
        let (rpc, data) = (self.rpc.clone(), B64.encode(bytes));
        smol::spawn(async move {
            let _ = rpc.call("term.input", json!({ "id": id, "data": data, "auto": auto })).await;
        })
        .detach();
    }

    fn send_size(&self) {
        let Some(id) = self.id else { return };
        let (rpc, cols, rows) = (self.rpc.clone(), self.cols, self.rows);
        smol::spawn(async move {
            let _ = rpc.call("term.resize", json!({ "id": id, "cols": cols, "rows": rows })).await;
        })
        .detach();
    }

    fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.parser.advance(&mut self.term, bytes);
        self.settle_sub();
        let events = std::mem::take(&mut *self.events.0.lock().unwrap());
        for ev in events {
            match ev {
                TermEvent::PtyWrite(s) => self.input(s.as_bytes(), true),
                TermEvent::ClipboardStore(_, s) => cx.write_to_clipboard(ClipboardItem::new_string(s)),
                TermEvent::TextAreaSizeRequest(f) => {
                    let (o, c) = self.geometry.get();
                    let _ = o;
                    let ws = alacritty_terminal::event::WindowSize {
                        num_lines: self.rows as u16,
                        num_cols: self.cols as u16,
                        cell_width: f32::from(c.width) as u16,
                        cell_height: f32::from(c.height) as u16,
                    };
                    self.input(f(ws).as_bytes(), true);
                }
                ev => self.titled(ev),
            }
        }
        cx.notify();
    }

    fn resize(&mut self, cols: usize, rows: usize, cx: &mut Context<Self>) {
        let first = !std::mem::replace(&mut self.sized, true); // a shell taken over has another size
        if !first && (cols, rows) == (self.cols, self.rows) && (self.id.is_some() || self.starting || self.held || self.exited) {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.term.resize(TermSize::new(cols, rows));
        self.sub = 0.;
        self.send_size();
        if self.id.is_none() && !self.starting && !self.exited {
            self.open(cx);
        }
        cx.notify();
    }

    // ---- input --------------------------------------------------------------

    fn key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.id.is_none() {
            if self.exited && !ev.keystroke.modifiers.platform {
                cx.stop_propagation();
                self.open(cx);
            }
            return;
        }
        let Some(bytes) = key_bytes(&ev.keystroke, *self.term.mode()) else { return };
        cx.stop_propagation();
        // typing goes back to the bottom and drops the selection
        self.jump_to_end();
        self.term.selection = None;
        self.send(&bytes);
        cx.notify();
    }

    /// Text typed (through the platform's input method, so dead keys and IME work).
    fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.id.is_none() {
            if self.exited {
                self.open(cx);
            }
            return;
        }
        self.jump_to_end();
        self.term.selection = None;
        self.send(text.as_bytes());
        cx.notify();
    }

    /// The cursor's cell on screen, for the input method's candidate window.
    fn cursor_bounds(&self) -> Bounds<Pixels> {
        let (origin, cell) = self.geometry.get();
        let p = self.term.grid().cursor.point;
        let line = (p.line.0 + self.term.grid().display_offset() as i32).max(0) as f32;
        Bounds::new(point(origin.x + cell.width * p.column.0 as f32, origin.y + px(self.sub) + cell.height * line), cell)
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.term.selection_to_string() {
            cx.write_to_clipboard(ClipboardItem::new_string(s));
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        let out = if self.term.mode().contains(TermMode::BRACKETED_PASTE) { format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")) } else { text };
        self.jump_to_end();
        self.send(out.as_bytes());
    }

    pub fn wipe(&mut self, cx: &mut Context<Self>) {
        // like Terminal.app's Cmd+K: scrollback goes, and the shell redraws its prompt
        self.term.grid_mut().clear_history();
        self.sub = 0.;
        if let Some(id) = self.id {
            // nor does it come back with the next window
            let rpc = self.rpc.clone();
            smol::spawn(async move {
                let _ = rpc.call("term.clear", json!({ "id": id })).await;
            })
            .detach();
        }
        self.send(b"\x0c");
        cx.notify();
    }

    /// The grid cell under a window position, and which half of it.
    fn cell_at(&self, pos: Point<Pixels>) -> (GridPoint, Side) {
        let (origin, cell) = self.geometry.get();
        let x = f32::from(pos.x - origin.x).max(0.);
        let y = f32::from(pos.y - origin.y) - self.sub;
        let cw = f32::from(cell.width).max(1.);
        let col = ((x / cw) as usize).min(self.cols.saturating_sub(1));
        let top = if self.sub > 0. { -1 } else { 0 }; // part of the line above shows
        let row = ((y / f32::from(cell.height).max(1.)).floor() as i32).clamp(top, self.rows.saturating_sub(1) as i32);
        let side = if x % cw > cw / 2. { Side::Right } else { Side::Left };
        let offset = self.term.grid().display_offset() as i32;
        (GridPoint::new(Line(row - offset), Column(col)), side)
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let (p, side) = self.cell_at(ev.position);
        let ty = match ev.click_count {
            2 => SelectionType::Semantic,
            n if n >= 3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        if ev.modifiers.shift && self.term.selection.is_some() {
            if let Some(sel) = self.term.selection.as_mut() {
                sel.update(p, side);
            }
        } else {
            self.term.selection = Some(Selection::new(ty, p, side));
        }
        self.selecting = true;
        cx.notify();
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || ev.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let (p, side) = self.cell_at(ev.position);
        if let Some(sel) = self.term.selection.as_mut() {
            sel.update(p, side);
            cx.notify();
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.selecting = false;
        if self.term.selection.as_ref().is_some_and(|s| s.is_empty()) {
            self.term.selection = None;
        }
        cx.notify();
    }

    fn scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let cell = self.geometry.get().1.height;
        let dy = f32::from(ev.delta.pixel_delta(cell).y);
        let cell = f32::from(cell).max(1.);
        let mode = *self.term.mode();
        if mode.contains(TermMode::ALT_SCREEN) {
            if mode.contains(TermMode::ALTERNATE_SCROLL) {
                self.scroll_keys(dy, cell, mode);
            }
            return;
        }
        self.scroll_by(dy, cell, cx);
    }

    /// `dy` pixels further up into the scrollback.
    fn scroll_by(&mut self, dy: f32, cell: f32, cx: &mut Context<Self>) {
        let grid = self.term.grid();
        let now = grid.display_offset();
        let (lines, sub) = scrolled(now, self.sub, dy, cell, grid.history_size());
        if (lines, sub) != (now, self.sub) {
            self.term.scroll_display(Scroll::Delta(lines as i32 - now as i32));
            self.sub = sub;
            cx.notify();
        }
    }

    /// Before each frame: goes where the scrollbar's handle was dragged, and tells it
    /// where that is.
    fn sync_scrollback(&mut self, cx: &mut Context<Self>) {
        let cell = f32::from(self.geometry.get().1.height).max(1.);
        let up = |t: &Self| t.term.grid().display_offset() as f32 * cell + t.sub;
        if let Some(to) = self.scrollback.0.get().dragged_to {
            self.scroll_by(f32::from(to) - up(self), cell, cx);
        }
        let history = px(self.term.grid().history_size() as f32 * cell);
        self.scrollback.0.set(Scrolled { view: self.scrollback.0.get().view, history, up: px(up(self)), dragged_to: None });
    }

    /// Full-screen programs (less, vim) get an arrow key per line scrolled.
    fn scroll_keys(&mut self, dy: f32, cell: f32, mode: TermMode) {
        if self.unsent * dy < 0. {
            self.unsent = 0.; // turned back
        }
        self.unsent += dy;
        let lines = (self.unsent / cell).trunc();
        if lines == 0. {
            return;
        }
        self.unsent -= lines * cell;
        let key: &[u8] = match (lines > 0., mode.contains(TermMode::APP_CURSOR)) {
            (true, true) => b"\x1bOA",
            (true, false) => b"\x1b[A",
            (false, true) => b"\x1bOB",
            (false, false) => b"\x1b[B",
        };
        self.send(&key.repeat((lines.abs() as usize).min(20)));
    }

    fn jump_to_end(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
        self.sub = 0.;
    }

    /// After output: less than a line from the end counts as at the end, and
    /// there may be no line above any more (a full-screen program, a reset).
    fn settle_sub(&mut self) {
        let offset = self.term.grid().display_offset();
        if offset == 0 || offset >= self.term.grid().history_size() {
            self.sub = 0.;
        }
    }

    // ---- painting -----------------------------------------------------------

    /// One frame's worth of what to draw, taken from the terminal.
    fn snapshot(&self, focused: bool) -> Frame {
        let content = self.term.renderable_content();
        let colors = content.colors;
        let offset = content.display_offset as i32;
        // scrolled by part of a line: the line above the screen comes first
        let above = i32::from(self.sub > 0. && content.display_offset < self.term.grid().history_size());
        let count = self.rows + above as usize;
        let top = Line(-offset - above);
        let mut rows: Vec<Vec<Seg>> = vec![Vec::new(); count];
        let mut backgrounds = Vec::new();
        let sel = content.selection;
        let mut selected = Vec::new();
        let start = GridPoint::new(top, Column(0));
        for item in std::iter::once(Indexed { point: start, cell: &self.term.grid()[start] }).chain(self.term.grid().iter_from(start)) {
            let line = (item.point.line - top).0 as usize;
            if line >= count {
                break;
            }
            let cell = item.cell;
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) || cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let col = item.point.column.0;
            let mut fg = color(cell.fg, colors, true);
            let mut bg = color(cell.bg, colors, false);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg.a *= 0.66;
            }
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let width = if wide { 2 } else { 1 };
            if bg != hex(BG) {
                backgrounds.push((line, col, width, bg));
            }
            if sel.is_some_and(|s| s.contains(item.point)) {
                selected.push((line, col, width));
            }
            let ch = if cell.flags.contains(Flags::HIDDEN) { ' ' } else { cell.c };
            let style = Style {
                fg,
                bold: cell.flags.contains(Flags::BOLD),
                italic: cell.flags.contains(Flags::ITALIC),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                strike: cell.flags.contains(Flags::STRIKEOUT),
            };
            let row = &mut rows[line];
            match row.last_mut() {
                Some(s) if !wide && !s.wide && s.style == style && s.col + s.cells == col => {
                    s.text.push(ch);
                    s.cells += 1;
                }
                _ => row.push(Seg { col, cells: width, wide, text: ch.to_string(), style }),
            }
        }
        let show = self.term.mode().contains(TermMode::SHOW_CURSOR);
        let at = content.cursor.point;
        let line = (at.line - top).0;
        let cursor = (show && line >= 0 && (line as usize) < count).then_some((line as usize, at.column.0));
        Frame { rows, backgrounds, selected, cursor, focused, sub: self.sub, above: above == 1 }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Style {
    fg: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
}

#[derive(Clone)]
struct Seg {
    col: usize,
    cells: usize,
    wide: bool,
    text: String,
    style: Style,
}

struct Frame {
    rows: Vec<Vec<Seg>>,
    backgrounds: Vec<(usize, usize, usize, Hsla)>,
    selected: Vec<(usize, usize, usize)>,
    cursor: Option<(usize, usize)>,
    focused: bool,
    /// the first row is the line above the screen, with its last `sub` pixels showing
    above: bool,
    sub: f32,
}

const BG: u32 = theme::TERMINAL;
const FG: u32 = theme::CARD;


fn rgb(c: Rgb) -> Hsla {
    hex(((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32)
}

/// xterm's 256 colours past the first 16.
fn indexed(i: u8) -> Hsla {
    match i {
        0..=15 => hex(theme::ANSI[i as usize]),
        16..=231 => {
            let i = i - 16;
            let v = |n: u8| if n == 0 { 0 } else { 55 + 40 * n as u32 };
            hex((v(i / 36) << 16) | (v((i / 6) % 6) << 8) | v(i % 6))
        }
        _ => {
            let g = 8 + 10 * (i as u32 - 232);
            hex((g << 16) | (g << 8) | g)
        }
    }
}

fn color(c: Color, colors: &alacritty_terminal::term::color::Colors, fg: bool) -> Hsla {
    match c {
        Color::Spec(rgb_) => rgb(rgb_),
        Color::Indexed(i) => colors[i as usize].map(rgb).unwrap_or_else(|| indexed(i)),
        Color::Named(n) => {
            if let Some(set) = colors[n] {
                return rgb(set);
            }
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground => hex(FG),
                NamedColor::Background => hex(BG),
                NamedColor::Cursor => hex(theme::accent()),
                NamedColor::DimForeground => theme::alpha(FG, 0.66),
                n if (n as usize) < 16 => hex(theme::ANSI[n as usize]),
                // the dim ones: their normal colour, faded
                n => {
                    let base = (n as usize).saturating_sub(NamedColor::DimBlack as usize) % 8;
                    let mut c = hex(theme::ANSI[base]);
                    c.a = if fg { 0.66 } else { 1. };
                    c
                }
            }
        }
    }
}

/// The bytes a terminal sends for a key, or None for keys the app keeps (Cmd
/// shortcuts on the Mac) and for plain text, which arrives through the input handler.
fn key_bytes(ks: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let m = &ks.modifiers;
    if m.platform {
        // ⌘← and ⌘→ go to the line's ends, as everywhere on a Mac: Ctrl+A and Ctrl+E to a shell
        let alone = cfg!(target_os = "macos") && !(m.shift || m.alt || m.control);
        return match ks.key.as_str() {
            "left" if alone => Some(vec![1]),
            "right" if alone => Some(vec![5]),
            _ => None,
        };
    }
    let app = mode.contains(TermMode::APP_CURSOR);
    // xterm's modifier parameter: 1 + shift + 2*alt + 4*ctrl
    let param = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
    let csi = |end: char| -> Vec<u8> {
        if param > 1 {
            format!("\x1b[1;{param}{end}").into_bytes()
        } else if app {
            format!("\x1bO{end}").into_bytes()
        } else {
            format!("\x1b[{end}").into_bytes()
        }
    };
    let tilde = |n: u8| -> Vec<u8> { if param > 1 { format!("\x1b[{n};{param}~").into_bytes() } else { format!("\x1b[{n}~").into_bytes() } };
    let out = match ks.key.as_str() {
        "enter" => {
            if m.alt {
                b"\x1b\r".to_vec()
            } else {
                b"\r".to_vec()
            }
        }
        "backspace" => {
            if m.control {
                b"\x08".to_vec()
            } else if m.alt {
                b"\x1b\x7f".to_vec()
            } else {
                b"\x7f".to_vec()
            }
        }
        "tab" => {
            if m.shift {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        "escape" => b"\x1b".to_vec(),
        "up" => csi('A'),
        "down" => csi('B'),
        "right" => csi('C'),
        "left" => csi('D'),
        "home" => csi('H'),
        "end" => csi('F'),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "delete" => tilde(3),
        "insert" => tilde(2),
        "f1" => b"\x1bOP".to_vec(),
        "f2" => b"\x1bOQ".to_vec(),
        "f3" => b"\x1bOR".to_vec(),
        "f4" => b"\x1bOS".to_vec(),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if m.control => vec![0],
        k if m.control && k.chars().count() == 1 => {
            let c = k.chars().next()?.to_ascii_lowercase();
            let b = match c {
                'a'..='z' => c as u8 - b'a' + 1,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '-' | '7' => 0x1f,
                '@' | '2' => 0,
                '?' | '8' => 0x7f,
                _ => return None,
            };
            if m.alt { vec![0x1b, b] } else { vec![b] }
        }
        // Alt is Meta off the Mac (Option types its own characters there)
        k if m.alt && !cfg!(target_os = "macos") && k.chars().count() == 1 => {
            let mut v = vec![0x1b];
            v.extend(ks.key_char.as_deref().unwrap_or(k).as_bytes());
            v
        }
        // plain text comes through the input handler (dead keys, IME)
        _ => return None,
    };
    Some(out)
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.type_text(text, cx);
    }

    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = (!text.is_empty()).then(|| text.to_string());
        cx.notify();
    }

    fn bounds_for_range(&mut self, _: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        Some(self.cursor_bounds())
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_scrollback(cx);
        let frame = self.snapshot(self.focus.is_focused(window));
        let font = Font { family: cx.theme().mono_font_family.clone(), ..Font::default() };
        let (geometry, scrollback) = (self.geometry.clone(), self.scrollback.clone());
        let view = cx.entity().downgrade();
        let entity = cx.entity();
        let focus = self.focus.clone();
        let marked = self.marked.clone();
        let (cols, rows, sized) = (self.cols, self.rows, self.sized);
        let layout = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let g = Grid::measure(bounds, &font, window);
            geometry.set((g.origin, g.cell));
            scrollback.0.set(Scrolled { view: bounds, ..scrollback.0.get() });
            let fit = g.fit(bounds);
            if fit != (cols, rows) || !sized {
                let view = view.clone();
                // a closed terminal has nothing to resize
                cx.defer(move |cx| drop(view.update(cx, |t, cx| t.resize(fit.0, fit.1, cx))));
            }
            (g, font)
        };
        let paint = move |bounds: Bounds<Pixels>, (g, font): (Grid, Font), window: &mut Window, cx: &mut App| {
            window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
            let g = g.scrolled(&frame);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                g.paint_cells(&frame, window);
                g.paint_text(&frame, &font, window, cx);
                if let (Some(text), Some((line, col))) = (marked, frame.cursor) {
                    g.paint_marked(text, line, col, &font, window, cx);
                }
            });
        };
        div()
            .id("terminal")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(|this, _: &TermCopy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &TermPaste, _, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &TermClear, _, cx| this.wipe(cx)))
            // the Edit menu's
            .when(self.has_selection(), |d| d.on_action(cx.listener(|this, _: &input::Copy, _, cx| this.copy(cx))))
            .on_action(cx.listener(|this, _: &input::Paste, _, cx| this.paste(cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll))
            .cursor(CursorStyle::IBeam)
            .relative()
            .size_full()
            .pr(px(12.)) // no text under the scrollbar
            .bg(hex(BG))
            .child(canvas(layout, paint).size_full())
            .child(crate::scrollbars::dark("term-bar", &self.scrollback))
    }
}

/// The view after scrolling `dy` pixels up into the history: whole lines from
/// the end, and the pixels left over.
fn scrolled(lines: usize, sub: f32, dy: f32, cell: f32, history: usize) -> (usize, f32) {
    let at = (lines as f32 * cell + sub + dy).clamp(0., history as f32 * cell);
    let lines = ((at / cell).floor() as usize).min(history);
    let sub = at - lines as f32 * cell;
    (lines, if lines == history { 0. } else { sub.clamp(0., cell) })
}

/// Where the cells are: the top-left one's corner and one cell's size.
struct Grid {
    origin: Point<Pixels>,
    cell: Size<Pixels>,
}

impl Grid {
    /// The cell: one monospace advance wide, 1.35 lines tall.
    fn measure(bounds: Bounds<Pixels>, font: &Font, window: &mut Window) -> Self {
        let ts = window.text_system();
        let id = ts.resolve_font(font);
        let w = ts.advance(id, px(FONT_SIZE), 'm').map(|s| s.width).unwrap_or(px(8.));
        let cell = size(w, px((FONT_SIZE * 1.35).round()));
        Self { origin: point(bounds.origin.x + px(PAD), bounds.origin.y + px(PAD / 2.)), cell }
    }

    /// The columns and rows that fit in `bounds` (at least 10 by 2).
    fn fit(&self, bounds: Bounds<Pixels>) -> (usize, usize) {
        let cols = (f32::from(bounds.size.width - px(PAD * 2.)) / f32::from(self.cell.width)).floor().max(10.) as usize;
        let rows = (f32::from(bounds.size.height - px(PAD)) / f32::from(self.cell.height)).floor().max(2.) as usize;
        (cols, rows)
    }

    /// Moved to where `frame`'s first row goes.
    fn scrolled(mut self, frame: &Frame) -> Self {
        if frame.above {
            self.origin.y += px(frame.sub) - self.cell.height;
        }
        self
    }

    fn at(&self, line: usize, col: usize) -> Point<Pixels> {
        point(self.origin.x + self.cell.width * col as f32, self.origin.y + self.cell.height * line as f32)
    }

    fn span(&self, line: usize, col: usize, n: usize) -> Bounds<Pixels> {
        Bounds::new(self.at(line, col), size(self.cell.width * n as f32, self.cell.height))
    }

    /// Backgrounds, the selection and the cursor.
    fn paint_cells(&self, frame: &Frame, window: &mut Window) {
        for (line, col, n, bg) in &frame.backgrounds {
            window.paint_quad(fill(self.span(*line, *col, *n), *bg));
        }
        for (line, col, n) in &frame.selected {
            window.paint_quad(fill(self.span(*line, *col, *n), theme::alpha(theme::accent(), 0.45)));
        }
        if let Some((line, col)) = frame.cursor {
            let b = Bounds::new(self.at(line, col), self.cell);
            if frame.focused {
                window.paint_quad(fill(b, hex(theme::accent())));
            } else {
                window.paint_quad(outline(b, hex(theme::accent()), BorderStyle::Solid));
            }
        }
    }

    /// Every run of text, a cell wide per character (two for wide ones).
    fn paint_text(&self, frame: &Frame, font: &Font, window: &mut Window, cx: &mut App) {
        for (line, segs) in frame.rows.iter().enumerate() {
            for s in segs {
                if s.text.trim().is_empty() && !s.style.underline {
                    continue;
                }
                let under_cursor = frame.focused && s.cells == 1 && frame.cursor.is_some_and(|(l, c)| l == line && c >= s.col && c < s.col + s.cells);
                let fg = if under_cursor { hex(BG) } else { s.style.fg };
                let advance = if s.wide { self.cell.width * 2. } else { self.cell.width };
                let shaped = window.text_system().shape_line(s.text.clone().into(), px(FONT_SIZE), &[seg_run(s, font, fg)], Some(advance));
                // painting fails only for glyphs the atlas can't take: the rest still shows
                let _ = shaped.paint(self.at(line, s.col), self.cell.height, TextAlign::Left, None, window, cx);
            }
        }
    }

    /// What an input method is composing, underlined at the cursor.
    fn paint_marked(&self, text: String, line: usize, col: usize, font: &Font, window: &mut Window, cx: &mut App) {
        let run = TextRun {
            len: text.len(),
            font: font.clone(),
            color: hex(FG),
            background_color: Some(hex(BG)),
            underline: Some(UnderlineStyle { thickness: px(1.), color: Some(hex(FG)), wavy: false }),
            strikethrough: None,
        };
        let shaped = window.text_system().shape_line(text.into(), px(FONT_SIZE), &[run], None);
        // as in paint_text
        let _ = shaped.paint(self.at(line, col), self.cell.height, TextAlign::Left, None, window, cx);
    }
}

/// A segment's text style as a run of `fg`.
fn seg_run(s: &Seg, font: &Font, fg: Hsla) -> TextRun {
    let mut f = font.clone();
    if s.style.bold {
        f.weight = FontWeight::BOLD;
    }
    if s.style.italic {
        f.style = FontStyle::Italic;
    }
    TextRun {
        len: s.text.len(),
        font: f,
        color: fg,
        background_color: None,
        underline: s.style.underline.then(|| UnderlineStyle { thickness: px(1.), color: Some(fg), wavy: false }),
        strikethrough: s.style.strike.then(|| StrikethroughStyle { thickness: px(1.), color: Some(fg) }),
    }
}

#[cfg(test)]
mod tests {
    use super::{key_bytes, scrolled};
    use alacritty_terminal::term::TermMode;
    use gpui_kit::Keystroke;

    fn k(s: &'static str) -> Vec<u8> {
        key_bytes(&Keystroke::parse(s).unwrap(), TermMode::empty()).unwrap_or_default()
    }

    #[test]
    fn scrolls_by_the_pixel() {
        // slow trackpad steps add up instead of being rounded away
        let mut at = (0, 0.);
        for _ in 0..12 {
            at = scrolled(at.0, at.1, 6., 18., 100);
        }
        assert_eq!(at, (4, 0.));
        assert_eq!(scrolled(4, 0., 5., 18., 100), (4, 5.));
        assert_eq!(scrolled(4, 5., -10., 18., 100), (3, 13.));
        // both ends
        assert_eq!(scrolled(1, 3., -500., 18., 100), (0, 0.));
        assert_eq!(scrolled(99, 3., 500., 18., 100), (100, 0.));
        assert_eq!(scrolled(0, 0., 5., 18., 0), (0, 0.));
    }

    #[test]
    fn keys() {
        assert_eq!(k("enter"), b"\r");
        assert_eq!(k("ctrl-c"), [3]);
        assert_eq!(k("up"), b"\x1b[A");
        if cfg!(target_os = "macos") {
            assert_eq!((k("cmd-left"), k("cmd-right")), (vec![1], vec![5]));
        }
        assert!(k("cmd-shift-left").is_empty() && k("cmd-up").is_empty());
        assert_eq!(k("shift-up"), b"\x1b[1;2A");
        assert_eq!(k("backspace"), [0x7f]);
        assert!(key_bytes(&Keystroke::parse("a").unwrap(), TermMode::empty()).is_none());
        assert_eq!(key_bytes(&Keystroke::parse("up").unwrap(), TermMode::APP_CURSOR).unwrap(), b"\x1bOA");
    }
}
