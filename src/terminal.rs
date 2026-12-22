//! A real terminal: alacritty_terminal does the shell and VT parsing, we paint the grid with GPUI.

thread_local! {
    static HOLD_RESIZE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While on, terminals keep their grid size (the panes are animating).
pub fn hold_resize(on: bool) {
    HOLD_RESIZE.with(|h| h.set(on));
}

use std::{borrow::Cow, cell::RefCell, collections::HashMap, path::PathBuf, sync::Arc, time::Instant};

thread_local! {
    /// Screen areas covered by floating glass (menus); the grid leaves them empty.
    pub static OCCLUDE: RefCell<Vec<Bounds<Pixels>>> = const { RefCell::new(Vec::new()) };
}

/// zsh startup shim: loads the user's own files, then shortens the stock
/// `user@host dir %` prompt to `dir %` (only if they never customised it).
/// Team mode: `velvet` on PATH, and every Claude started here learns how to use it.
const TEAM: &str = r#"export PATH="$HOME/.config/velvet/bin:$PATH"
claude() { command claude --append-system-prompt "$(cat "$HOME/.config/velvet/team.md" 2>/dev/null)" "$@"; }
"#;

fn zsh_shim() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var("HOME").ok()?).join(".config/velvet/zsh");
    std::fs::create_dir_all(&dir).ok()?;
    let src = |f: &str| format!("[[ -f \"$HOME/{f}\" ]] && ZDOTDIR=\"$HOME\" source \"$HOME/{f}\"\n");
    let files = [
        (".zshenv", src(".zshenv")),
        (".zprofile", src(".zprofile")),
        (".zshrc", format!("{}[[ \"$PROMPT\" == '%n@%m %1~ %#'* ]] && PROMPT='%1~ %# '\nPROMPT_EOL_MARK=''\nZDOTDIR=\"$HOME\"\n{TEAM}", src(".zshrc"))),
        (".zlogin", src(".zlogin")),
    ];
    for (name, body) in files {
        std::fs::write(dir.join(name), body).ok()?;
    }
    Some(dir)
}

use alacritty_terminal::{
    event::{Event as TermEvent, EventListener, WindowSize},
    event_loop::{EventLoop, EventLoopSender, Msg},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point as GridPoint, Side},
    selection::{Selection, SelectionType},
    sync::FairMutex,
    term::{cell::Flags, test::TermSize, Config, Term, TermMode},
    tty,
    vte::ansi::{Color as AnsiColor, NamedColor, Rgb},
};
use futures::{channel::mpsc, StreamExt};
use gpui::{
    canvas, div, fill, font, point, px, size, App, Bounds, ClipboardItem, Context, EventEmitter,
    FocusHandle, Focusable, Font, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Render, ScrollWheelEvent, SharedString, Styled, TextRun,
    Window,
};

use crate::theme;

#[derive(Clone)]
pub struct Listener(mpsc::UnboundedSender<TermEvent>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let _ = self.0.unbounded_send(event);
    }
}

pub enum TerminalEvent {
    TitleChanged,
    Exited,
    /// Images pasted (⌘V with a picture on the clipboard): saved to disk, path typed in.
    Attached(Vec<PathBuf>),
    /// The program rang the bell (BEL): Claude Code does it when it wants you.
    Bell,
}

pub const IMAGE_EXTS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "heic", "bmp"];

pub fn is_image(p: &std::path::Path) -> bool {
    p.extension().map(|e| IMAGE_EXTS.contains(&e.to_string_lossy().to_lowercase().as_str())).unwrap_or(false)
}

/// Backslash-escapes a path the way Terminal.app does when you drop a file.
pub fn shell_escape(p: &std::path::Path) -> String {
    let mut out = String::new();
    for c in p.to_string_lossy().chars() {
        if " '\"\\$&()[]{};<>|*?!#`~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Where pasted pictures land.
fn paste_dir() -> PathBuf {
    let d = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Caches/Velvet/pastes");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub struct TerminalView {
    term: Arc<FairMutex<Term<Listener>>>,
    sender: EventLoopSender,
    cols: usize,
    rows: usize,
    pub title: SharedString,
    pub cwd: PathBuf,
    focus: FocusHandle,
    font_size: Pixels,
    /// Canvas zoom: the grid keeps its columns and rows, only drawn bigger or smaller.
    scale: f32,
    scroll_rest: f32,
    /// Last time the program printed something: drives the "working" ring in the dock.
    pub last_output: Instant,
    pub started: Instant,
    /// Where the grid was painted last frame: turns mouse pixels into cells.
    grid_origin: gpui::Point<Pixels>,
    cell: gpui::Size<Pixels>,
    selecting: bool,
    /// A click that hasn't turned into a drag yet (for click-to-move-cursor).
    press: Option<(GridPoint, bool)>,
    /// Mouse buttons the program asked for (vim, htop, TUIs): we forward them.
    reporting: bool,
    /// A dead key waiting for its letter (˜ before a, ´ before e): macOS composes, we wait.
    marked: Option<String>,
    shell_pid: i32,
    /// Our own dup of the pty master, to ask who's in the foreground.
    pty_fd: i32,
    /// The phone is looking at this pane: its size (cols, rows) and when it last asked.
    phone: Arc<std::sync::Mutex<Option<(usize, usize, Instant)>>>,
}

impl Drop for TerminalView {
    fn drop(&mut self) {
        if self.pty_fd >= 0 {
            unsafe { libc::close(self.pty_fd) };
        }
    }
}

/// argv and environment of a process (same user), via sysctl KERN_PROCARGS2.
pub fn proc_args_env(pid: i32) -> Option<(Vec<String>, Vec<(String, String)>)> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    unsafe {
        if libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) != 0 || size < 4 {
            return None;
        }
    }
    let mut buf = vec![0u8; size];
    unsafe {
        if libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr() as *mut libc::c_void, &mut size, std::ptr::null_mut(), 0) != 0 {
            return None;
        }
    }
    buf.truncate(size);
    let argc = i32::from_ne_bytes(buf[..4].try_into().ok()?) as usize;
    // argc, exec path, NUL padding, argv[..argc], env[..], NUL.
    let mut parts = buf[4..].split(|b| *b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned());
    let exec = parts.next()?;
    let mut args = vec![exec];
    args.extend(parts.by_ref().take(argc));
    let env = parts.filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), v.to_string()))).collect();
    Some((args, env))
}

/// The working directory of any process (macOS proc_pidinfo, no shelling out).
pub fn proc_cwd(pid: i32) -> Option<PathBuf> {
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
    let r = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, &mut info as *mut _ as *mut libc::c_void, size) };
    if r != size {
        return None;
    }
    let s = unsafe { std::ffi::CStr::from_ptr(info.pvi_cdir.vip_path.as_ptr() as *const libc::c_char) };
    let s = s.to_string_lossy();
    (!s.is_empty()).then(|| PathBuf::from(s.into_owned()))
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn terminal_font() -> Font {
    font("Menlo")
}

impl TerminalView {
    pub fn new(cwd: PathBuf, cx: &mut Context<Self>) -> Self {
        Self::with_command(cwd, None, cx)
    }

    /// `command` runs first inside a login shell; when it quits you land in zsh.
    pub fn with_command(cwd: PathBuf, command: Option<&str>, cx: &mut Context<Self>) -> Self {
        let mut env = HashMap::new();
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        env.insert("COLORTERM".to_string(), "truecolor".to_string());
        env.insert("TERM_PROGRAM".to_string(), "Velvet".to_string());
        env.insert("VELVET_SOCK".to_string(), crate::team::sock_path().to_string_lossy().to_string());
        if let Some(dir) = zsh_shim() {
            env.insert("ZDOTDIR".to_string(), dir.to_string_lossy().to_string());
        }
        // Straight to zsh (not login(1)), so no "Last login" banner, like Govi.
        let args: Vec<String> = match command {
            Some(c) => vec!["-l".into(), "-i".into(), "-c".into(), format!("{c}; exec zsh -l")],
            None => vec!["-l".into()],
        };
        let shell = Some(tty::Shell::new("/bin/zsh".into(), args));
        let options = tty::Options { shell, working_directory: Some(cwd.clone()), drain_on_exit: true, env };
        let window_size = WindowSize { num_lines: 24, num_cols: 80, cell_width: 8, cell_height: 16 };
        let pty = tty::new(&options, window_size, 0).expect("could not open a pty");
        let shell_pid = pty.child().id() as i32;
        let pty_fd = { use std::os::fd::AsRawFd; unsafe { libc::dup(pty.file().as_raw_fd()) } };

        let (tx, mut rx) = mpsc::unbounded();
        let term = Term::new(Config::default(), &TermSize::new(80, 24), Listener(tx.clone()));
        let term = Arc::new(FairMutex::new(term));
        let event_loop = EventLoop::new(term.clone(), Listener(tx), pty, true, false).expect("event loop");
        let sender = event_loop.channel();
        event_loop.spawn();

        // Terminal events arrive on another thread; batch them into one repaint.
        cx.spawn(async move |this, cx| {
            while let Some(event) = rx.next().await {
                let mut events = vec![event];
                while let Ok(Some(more)) = rx.try_next() {
                    events.push(more);
                }
                let alive = this.update(cx, |view, cx| {
                    for e in events {
                        view.handle(e, cx);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
                // At most ~40 repaints a second per terminal: an agent's spinner and streaming
                // text otherwise repaint the whole window for every chunk it prints.
                cx.background_executor().timer(std::time::Duration::from_millis(25)).await;
            }
        })
        .detach();

        let title = shell_title(&cwd);
        Self {
            term,
            sender,
            cols: 80,
            rows: 24,
            title,
            cwd,
            focus: cx.focus_handle(),
            font_size: px(13.0),
            scale: 1.0,
            scroll_rest: 0.0,
            last_output: Instant::now(),
            started: Instant::now(),
            grid_origin: point(px(0.), px(0.)),
            cell: size(px(8.), px(17.)),
            selecting: false,
            press: None,
            reporting: false,
            marked: None,
            shell_pid,
            pty_fd,
            phone: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    fn handle(&mut self, event: TermEvent, cx: &mut Context<Self>) {
        match event {
            TermEvent::Title(t) => {
                // Agents spin a glyph at the start of the title (✳ ⠂ ⠐…) many times a second:
                // only a change in the words wakes the workspace (and every overlay window).
                let words = |s: &str| s.trim_start_matches(|c: char| !c.is_alphanumeric()).to_string();
                let changed = words(&t) != words(&self.title);
                self.title = t.into();
                if changed {
                    cx.emit(TerminalEvent::TitleChanged);
                }
            }
            TermEvent::ResetTitle => {
                self.title = shell_title(&self.cwd);
                cx.emit(TerminalEvent::TitleChanged);
            }
            TermEvent::PtyWrite(s) => self.write(s.into_bytes()),
            TermEvent::ClipboardStore(_, s) => cx.write_to_clipboard(ClipboardItem::new_string(s)),
            TermEvent::ClipboardLoad(_, format) => {
                let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                self.write(format(&text).into_bytes());
            }
            TermEvent::ChildExit(_) | TermEvent::Exit => cx.emit(TerminalEvent::Exited),
            TermEvent::Wakeup => self.last_output = Instant::now(),
            TermEvent::Bell => cx.emit(TerminalEvent::Bell),
            _ => {}
        }
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let _ = self.sender.send(Msg::Input(bytes.into()));
    }

    /// Types text as a paste (bracketed when the program asked for it), no Enter.
    pub fn paste(&self, text: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        let bytes = if bracketed { format!("\x1b[200~{text}\x1b[201~") } else { text };
        self.term.lock().scroll_display(Scroll::Bottom);
        self.write(bytes.into_bytes());
    }

    /// Drops files in like Finder → Terminal: escaped paths, separated by spaces.
    pub fn insert_paths(&self, paths: &[PathBuf]) {
        let mut s: String = paths.iter().map(|p| shell_escape(p)).collect::<Vec<_>>().join(" ");
        s.push(' ');
        self.paste(&s);
    }

    /// The last `n` lines of output (scrollback included), soft-wrapped rows joined back.
    pub fn recent_text(&self, n: usize) -> String {
        let term = self.term.lock();
        let grid = term.grid();
        let hist = grid.history_size() as i32;
        let screen = term.screen_lines() as i32;
        let cols = term.columns();
        let from = (-(hist)).max(screen - n as i32);
        let mut out = String::new();
        for l in from..screen {
            let row = &grid[Line(l)];
            for c in 0..cols {
                let ch = row[Column(c)].c;
                out.push(if ch == '\0' { ' ' } else { ch });
            }
            if !row[Column(cols - 1)].flags.contains(Flags::WRAPLINE) {
                let t = out.trim_end_matches(' ').len();
                out.truncate(t);
                out.push('\n');
            }
        }
        out
    }

    /// What's on screen right now, as plain text (the pane's copy button).
    pub fn visible_text(&self) -> String {
        let term = self.term.lock();
        let offset = term.grid().display_offset() as i32;
        let mut out = String::new();
        for r in 0..term.screen_lines() {
            let row = &term.grid()[Line(r as i32 - offset)];
            let line: String = (0..term.columns()).map(|c| row[Column(c)].c).collect();
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out.trim_end().to_string() + "\n"
    }

    /// Mouse pixel → grid cell (scrollback-aware) and which half of the cell.
    fn grid_point(&self, pos: gpui::Point<Pixels>) -> (GridPoint, Side) {
        let x = f32::from(pos.x - self.grid_origin.x).max(0.0);
        let y = f32::from(pos.y - self.grid_origin.y).max(0.0);
        let cw = f32::from(self.cell.width).max(1.0);
        let ch = f32::from(self.cell.height).max(1.0);
        let col = ((x / cw) as usize).min(self.cols.saturating_sub(1));
        let row = ((y / ch) as usize).min(self.rows.saturating_sub(1));
        let side = if (x / cw).fract() < 0.5 { Side::Left } else { Side::Right };
        let offset = self.term.lock().grid().display_offset() as i32;
        (GridPoint::new(Line(row as i32 - offset), Column(col)), side)
    }

    /// 1 click starts a drag, 2 picks the word, 3 the whole line.
    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window);
        if self.wants_mouse(e.modifiers.shift) {
            self.reporting = true;
            self.report_mouse(0, self.mouse_cell(e.position), true);
            return;
        }
        let (pt, side) = self.grid_point(e.position);
        self.press = (e.click_count == 1 && !e.modifiers.shift).then_some((pt, false));
        let ty = match e.click_count {
            2 => SelectionType::Semantic,
            n if n >= 3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        let mut term = self.term.lock();
        if e.modifiers.shift && ty == SelectionType::Simple {
            if let Some(sel) = term.selection.as_mut() {
                sel.update(pt, side);
                drop(term);
                self.selecting = true;
                cx.notify();
                return;
            }
        }
        term.selection = Some(Selection::new(ty, pt, side));
        drop(term);
        self.selecting = true;
        if ty != SelectionType::Simple {
            self.copy_selection(cx);
        }
        cx.notify();
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.reporting {
            if e.pressed_button == Some(MouseButton::Left) && self.term.lock().mode().intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                self.report_mouse(32, self.mouse_cell(e.position), true);
            }
            return;
        }
        if !self.selecting || e.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let (pt, side) = self.grid_point(e.position);
        if let Some(p) = self.press.as_mut() {
            p.1 |= p.0 != pt;
        }
        if let Some(sel) = self.term.lock().selection.as_mut() {
            sel.update(pt, side);
        }
        cx.notify();
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.reporting) {
            self.report_mouse(0, self.mouse_cell(e.position), false);
            return;
        }
        if !self.selecting {
            return;
        }
        self.selecting = false;
        let press = self.press.take();
        let empty = self.term.lock().selection.as_ref().map_or(true, |s| s.is_empty());
        if empty {
            self.term.lock().selection = None;
            // A plain click on the line you're typing on moves the cursor there.
            if let Some((pt, false)) = press {
                self.click_cursor(pt);
            }
        } else {
            self.copy_selection(cx);
        }
        cx.notify();
    }

    /// Click inside the prompt line → arrow keys until the cursor gets there.
    fn click_cursor(&self, pt: GridPoint) {
        let term = self.term.lock();
        if term.grid().display_offset() != 0 || term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let cur = term.grid().cursor.point;
        if pt.line != cur.line {
            return;
        }
        let app_cursor = term.mode().contains(TermMode::APP_CURSOR);
        drop(term);
        let delta = pt.column.0 as i32 - cur.column.0 as i32;
        if delta == 0 {
            return;
        }
        let key: &[u8] = match (delta > 0, app_cursor) {
            (true, false) => b"\x1b[C",
            (true, true) => b"\x1bOC",
            (false, false) => b"\x1b[D",
            (false, true) => b"\x1bOD",
        };
        self.write(key.repeat(delta.unsigned_abs() as usize));
    }

    /// Copy-on-select, like iTerm: no ⌘C needed.
    fn copy_selection(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.term.lock().selection_to_string().filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Where the shell (or whatever runs in front of it) is right now, after any `cd`.
    pub fn live_cwd(&self) -> PathBuf {
        let fg = if self.pty_fd >= 0 { unsafe { libc::tcgetpgrp(self.pty_fd) } } else { -1 };
        (if fg > 0 { proc_cwd(fg) } else { None }).or_else(|| proc_cwd(self.shell_pid)).unwrap_or_else(|| self.cwd.clone())
    }

    /// The program in the foreground of this pane (claude, codex…): argv + env.
    pub fn foreground(&self) -> Option<(Vec<String>, Vec<(String, String)>)> {
        self.foreground_proc().map(|p| (p.1, p.2))
    }

    /// Same, with its pid.
    pub fn foreground_proc(&self) -> Option<(i32, Vec<String>, Vec<(String, String)>)> {
        let fg = if self.pty_fd >= 0 { unsafe { libc::tcgetpgrp(self.pty_fd) } } else { -1 };
        if fg <= 0 || fg == self.shell_pid {
            return None;
        }
        proc_args_env(fg).map(|(a, e)| (fg, a, e))
    }

    /// Sends a mouse event the way the program asked (SGR when it can, X10 otherwise).
    fn report_mouse(&self, button: u8, pt: (usize, usize), pressed: bool) {
        let mode = *self.term.lock().mode();
        let (col, row) = (pt.0 + 1, pt.1 + 1);
        let bytes = if mode.contains(TermMode::SGR_MOUSE) {
            format!("\x1b[<{button};{col};{row}{}", if pressed { 'M' } else { 'm' }).into_bytes()
        } else {
            let b = if pressed { button } else { 3 + (button & !3) };
            if col > 223 || row > 223 {
                return;
            }
            vec![0x1b, b'[', b'M', 32 + b, 32 + col as u8, 32 + row as u8]
        };
        self.write(bytes);
    }

    fn mouse_cell(&self, pos: gpui::Point<Pixels>) -> (usize, usize) {
        let x = f32::from(pos.x - self.grid_origin.x).max(0.0) / f32::from(self.cell.width).max(1.0);
        let y = f32::from(pos.y - self.grid_origin.y).max(0.0) / f32::from(self.cell.height).max(1.0);
        ((x as usize).min(self.cols.saturating_sub(1)), (y as usize).min(self.rows.saturating_sub(1)))
    }

    fn wants_mouse(&self, shift: bool) -> bool {
        !shift && self.term.lock().mode().intersects(TermMode::MOUSE_MODE)
    }

    pub fn set_font_size(&mut self, s: f32) {
        self.font_size = px(s);
    }

    /// The canvas zoom (1 = normal). Columns and rows stay; text and cells scale.
    pub fn set_scale(&mut self, k: f32) -> bool {
        let k = k.clamp(0.2, 3.0);
        if (self.scale - k).abs() < 0.001 {
            return false;
        }
        self.scale = k;
        true
    }

    pub fn shell_pid(&self) -> i32 {
        self.shell_pid
    }

    pub fn remote(&self) -> RemoteHandle {
        RemoteHandle { term: self.term.clone(), sender: self.sender.clone(), phone: self.phone.clone(), pty_fd: self.pty_fd, shell_pid: self.shell_pid }
    }

    pub fn focus(&self, window: &mut Window) {
        window.focus(&self.focus);
    }

    fn resize(&mut self, cols: usize, rows: usize, cell: gpui::Size<Pixels>) {
        // Panes gliding to a new layout: the program is told the new size once, when they land
        // (a resize every frame makes TUIs redraw over and over).
        if HOLD_RESIZE.with(|h| h.get()) && self.cols > 0 {
            return;
        }
        // While the phone watches this pane the program draws at the phone's width;
        // 45 s after it stops asking (screen locked, slow tunnel…) the pane goes back to the Mac's size.
        // Shorter made it flip between the two sizes and the agent redrew everything each time.
        let mut phone = self.phone.lock().unwrap();
        match *phone {
            Some((_, _, t)) if t.elapsed() < std::time::Duration::from_secs(45) => return,
            Some(_) => {
                *phone = None;
                self.cols = 0;
            }
            None => {}
        }
        drop(phone);
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.term.lock().resize(TermSize::new(cols, rows));
        let _ = self.sender.send(Msg::Resize(WindowSize {
            num_lines: rows as u16,
            num_cols: cols as u16,
            cell_width: f32::from(cell.width) as u16,
            cell_height: f32::from(cell.height) as u16,
        }));
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Typing on the Mac takes the pane back from the phone at once.
        if self.phone.lock().unwrap().take().is_some() {
            self.cols = 0;
            cx.notify();
        }
        let ks = &event.keystroke;
        let m = ks.modifiers;
        if m.platform {
            match ks.key.as_str() {
                "v" => {
                    let item = cx.read_from_clipboard();
                    let text = item.as_ref().and_then(|c| c.text());
                    let image = item.as_ref().and_then(|c| c.entries().iter().find_map(|e| match e {
                        gpui::ClipboardEntry::Image(i) => Some(i.clone()),
                        _ => None,
                    }));
                    match (text, image) {
                        (_, Some(img)) => {
                            let ext = match img.format() {
                                gpui::ImageFormat::Jpeg => "jpg",
                                gpui::ImageFormat::Gif => "gif",
                                gpui::ImageFormat::Webp => "webp",
                                gpui::ImageFormat::Tiff => "tiff",
                                gpui::ImageFormat::Bmp => "bmp",
                                gpui::ImageFormat::Svg => "svg",
                                _ => "png",
                            };
                            let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                            let path = paste_dir().join(format!("print-{ms}.{ext}"));
                            if std::fs::write(&path, img.bytes()).is_ok() {
                                self.insert_paths(std::slice::from_ref(&path));
                                cx.emit(TerminalEvent::Attached(vec![path]));
                            }
                        }
                        (Some(text), None) => self.paste(&text),
                        _ => {}
                    }
                    cx.stop_propagation();
                }
                "c" => {
                    self.copy_selection(cx);
                    cx.stop_propagation();
                }
                "a" => {
                    let mut term = self.term.lock();
                    let top = GridPoint::new(Line(-(term.grid().history_size() as i32)), Column(0));
                    let bottom = GridPoint::new(Line(term.screen_lines() as i32 - 1), Column(term.columns() - 1));
                    let mut sel = Selection::new(SelectionType::Simple, top, Side::Left);
                    sel.update(bottom, Side::Right);
                    term.selection = Some(sel);
                    drop(term);
                    self.copy_selection(cx);
                    cx.notify();
                    cx.stop_propagation();
                }
                // ⌘K clears; ⌘⇧K is Velvet's (the canvas), so it goes on up.
                "k" if !event.keystroke.modifiers.shift => {
                    self.write(b"\x0c".to_vec());
                    cx.stop_propagation();
                }
                // ⌘⌫ clears what you typed (Ctrl-U: kill to line start), like Terminal/iTerm.
                "backspace" => {
                    let mut term = self.term.lock();
                    term.scroll_display(Scroll::Bottom);
                    term.selection = None;
                    drop(term);
                    self.write(b"\x15".to_vec());
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }
        let app_cursor = self.term.lock().mode().contains(TermMode::APP_CURSOR);
        // Letters are not written here: left alone, they go on to macOS, which composes
        // accents (˜ then a = ã) and hands the finished text to `replace_text_in_range`.
        // A key held down is the exception — it repeats, instead of opening the accent popup.
        let ch = if event.is_held { ks.key_char.as_deref() } else { None };
        if let Some(bytes) = key_bytes(&ks.key, ch, m.control, m.alt, m.shift, app_cursor) {
            // Typing jumps back to the live screen and drops the selection.
            let mut term = self.term.lock();
            term.scroll_display(Scroll::Bottom);
            term.selection = None;
            drop(term);
            self.write(bytes);
            cx.stop_propagation();
            cx.notify();
        }
        let _ = window;
    }

    fn scroll(&mut self, event: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let line_h = (f32::from(self.font_size) * 1.32).round();
        let dy = f32::from(event.delta.pixel_delta(px(line_h)).y) / line_h + self.scroll_rest;
        let lines = dy.trunc();
        self.scroll_rest = dy - lines;
        if lines != 0.0 {
            if self.wants_mouse(event.modifiers.shift) {
                let at = self.mouse_cell(event.position);
                for _ in 0..(lines.abs() as usize).min(10) {
                    self.report_mouse(if lines > 0.0 { 64 } else { 65 }, at, true);
                }
                return cx.notify();
            }
            let mut term = self.term.lock();
            if term.mode().contains(TermMode::ALT_SCREEN) {
                drop(term);
                let seq: &[u8] = if lines > 0.0 { b"\x1b[A" } else { b"\x1b[B" };
                for _ in 0..(lines.abs() as usize).min(10) {
                    self.write(seq.to_vec());
                }
            } else {
                term.scroll_display(Scroll::Delta(lines as i32));
            }
            cx.notify();
        }
    }
}

fn shell_title(cwd: &PathBuf) -> SharedString {
    let home = std::env::var("HOME").unwrap_or_default();
    let p = cwd.to_string_lossy();
    let short = if p == home { "~".to_string() } else { cwd.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string()) };
    format!("zsh {short}").into()
}

fn key_bytes(key: &str, ch: Option<&str>, ctrl: bool, alt: bool, shift: bool, app_cursor: bool) -> Option<Vec<u8>> {
    let arrow = |c: u8| -> Vec<u8> { if app_cursor { vec![0x1b, b'O', c] } else { vec![0x1b, b'[', c] } };
    let bytes = match key {
        "enter" => vec![b'\r'],
        "backspace" => if alt { vec![0x1b, 0x7f] } else { vec![0x7f] },
        "tab" => if shift { b"\x1b[Z".to_vec() } else { vec![b'\t'] },
        "escape" => vec![0x1b],
        "up" => arrow(b'A'),
        "down" => arrow(b'B'),
        "right" => if alt { b"\x1bf".to_vec() } else { arrow(b'C') },
        "left" => if alt { b"\x1bb".to_vec() } else { arrow(b'D') },
        "home" => b"\x1b[H".to_vec(),
        "end" => b"\x1b[F".to_vec(),
        "delete" => b"\x1b[3~".to_vec(),
        "pageup" => b"\x1b[5~".to_vec(),
        "pagedown" => b"\x1b[6~".to_vec(),
        _ => {
            if ctrl && key.len() == 1 {
                let c = key.as_bytes()[0].to_ascii_lowercase();
                return match c {
                    b'a'..=b'z' => Some(vec![c - b'a' + 1]),
                    b'[' => Some(vec![0x1b]),
                    b'\\' => Some(vec![0x1c]),
                    b']' => Some(vec![0x1d]),
                    b' ' | b'2' => Some(vec![0]),
                    _ => None,
                };
            }
            if key == "space" {
                return Some(vec![b' ']);
            }
            return ch.map(|c| c.as_bytes().to_vec());
        }
    };
    Some(bytes)
}

/// The 256-colour palette: our 16 + the xterm cube and greys.
fn indexed(i: u8) -> Rgb {
    let i = i as usize;
    if i < 16 {
        return theme::ansi(i);
    }
    if i < 232 {
        let i = i - 16;
        let v = |n: usize| if n == 0 { 0 } else { (55 + n * 40) as u8 };
        return Rgb { r: v(i / 36), g: v((i / 6) % 6), b: v(i % 6) };
    }
    let g = (8 + (i - 232) * 10) as u8;
    Rgb { r: g, g, b: g }
}

fn resolve(color: AnsiColor, colors: &alacritty_terminal::term::color::Colors, bold: bool) -> Rgb {
    match color {
        AnsiColor::Spec(rgb) => rgb,
        AnsiColor::Indexed(i) => {
            let i = if bold && i < 8 { i + 8 } else { i };
            colors[i as usize].unwrap_or_else(|| indexed(i))
        }
        AnsiColor::Named(n) => {
            if let Some(c) = colors[n as usize] {
                return c;
            }
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground => theme::fg(),
                NamedColor::DimForeground => dim(theme::fg()),
                NamedColor::Background => theme::bg(),
                NamedColor::Cursor => theme::cursor(),
                _ => {
                    let idx = n as usize;
                    if idx < 16 {
                        let idx = if bold && idx < 8 { idx + 8 } else { idx };
                        theme::ansi(idx)
                    } else {
                        // Dim variants follow Foreground..Cursor in the enum.
                        dim(theme::ansi((idx - NamedColor::DimBlack as usize) % 8))
                    }
                }
            }
        }
    }
}

fn dim(c: Rgb) -> Rgb {
    Rgb { r: (c.r as f32 * 0.66) as u8, g: (c.g as f32 * 0.66) as u8, b: (c.b as f32 * 0.66) as u8 }
}

/// What a remote viewer needs to drive one pane, all thread-safe.
#[derive(Clone)]
pub struct RemoteHandle {
    pub term: Arc<FairMutex<Term<Listener>>>,
    pub sender: EventLoopSender,
    pub phone: Arc<std::sync::Mutex<Option<(usize, usize, Instant)>>>,
    pty_fd: i32,
    shell_pid: i32,
}

impl RemoteHandle {
    /// The program in front (claude…): argv + env, and where it is. For the phone's chat view.
    pub fn foreground(&self) -> (Option<(Vec<String>, Vec<(String, String)>)>, Option<PathBuf>) {
        let fg = if self.pty_fd >= 0 { unsafe { libc::tcgetpgrp(self.pty_fd) } } else { -1 };
        if fg <= 0 || fg == self.shell_pid {
            return (None, None);
        }
        (proc_args_env(fg), proc_cwd(fg))
    }

    /// The phone shows this pane at cols×rows: the program redraws at that size.
    pub fn fit(&self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.clamp(30, 400), rows.clamp(10, 200));
        let mut phone = self.phone.lock().unwrap();
        // Only a new width redraws: the height moves with the keyboard and the address bar,
        // and resizing on each of those made the program repaint over and over.
        let same = matches!(*phone, Some((c, _, _)) if c == cols);
        *phone = Some((cols, rows, Instant::now()));
        drop(phone);
        if same {
            return;
        }
        self.term.lock().resize(TermSize::new(cols, rows));
        let _ = self.sender.send(Msg::Resize(WindowSize { num_lines: rows as u16, num_cols: cols as u16, cell_width: 8, cell_height: 16 }));
    }

    pub fn write(&self, bytes: Vec<u8>) {
        let _ = self.sender.send(Msg::Input(bytes.into()));
    }

    pub fn paste(&self, text: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        self.term.lock().scroll_display(Scroll::Bottom);
        self.write(if bracketed { format!("\x1b[200~{text}\x1b[201~") } else { text }.into_bytes());
    }

    /// The live screen as rows of styled runs: (text, 0xRRGGBB, bold), plus the cursor.
    pub fn snapshot(&self) -> (Vec<Vec<(String, u32, bool)>>, (usize, usize)) {
        self.snapshot_hist(0)
    }

    /// Like `snapshot`, with up to `hist` lines of scrollback on top (the phone scrolls up through them).
    pub fn snapshot_hist(&self, hist: usize) -> (Vec<Vec<(String, u32, bool)>>, (usize, usize)) {
        let term = self.term.lock();
        let colors = term.colors();
        let grid = term.grid();
        let rows = term.screen_lines();
        let cols = term.columns();
        let h = hist.min(grid.history_size());
        let mut out = Vec::with_capacity(rows + h);
        for r in -(h as i32)..rows as i32 {
            let row = &grid[Line(r)];
            let mut runs: Vec<(String, u32, bool)> = vec![];
            for c in 0..cols {
                let cell = &row[Column(c)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let bold = cell.flags.contains(Flags::BOLD);
                let mut fg = resolve(cell.fg, colors, bold);
                if cell.flags.contains(Flags::INVERSE) {
                    fg = resolve(cell.bg, colors, false);
                }
                if cell.flags.contains(Flags::DIM) {
                    fg = dim(fg);
                }
                let rgb = ((fg.r as u32) << 16) | ((fg.g as u32) << 8) | fg.b as u32;
                let ch = if cell.c == '\0' || cell.flags.contains(Flags::HIDDEN) { ' ' } else { cell.c };
                match runs.last_mut() {
                    Some(l) if l.1 == rgb && l.2 == bold => l.0.push(ch),
                    _ => runs.push((ch.to_string(), rgb, bold)),
                }
            }
            if let Some(l) = runs.last_mut() {
                let t = l.0.trim_end().len();
                l.0.truncate(t);
            }
            out.push(runs);
        }
        let cur = grid.cursor.point;
        (out, (cur.line.0.max(0) as usize + h, cur.column.0))
    }
}

pub fn hsla(c: Rgb) -> Hsla {
    gpui::Rgba { r: c.r as f32 / 255.0, g: c.g as f32 / 255.0, b: c.b as f32 / 255.0, a: 1.0 }.into()
}

struct Glyph {
    c: char,
    fg: Rgb,
    bg: Option<Rgb>,
    bold: bool,
    italic: bool,
}

impl gpui::EntityInputHandler for TerminalView {
    fn text_for_range(&mut self, _: std::ops::Range<usize>, _: &mut Option<std::ops::Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<gpui::UTF16Selection> {
        Some(gpui::UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        self.marked.as_ref().map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    /// The finished text (a plain letter, or the composed "ã") goes to the shell.
    fn replace_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        if !text.is_empty() {
            let mut term = self.term.lock();
            term.scroll_display(Scroll::Bottom);
            term.selection = None;
            drop(term);
            self.write(text.as_bytes().to_vec());
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, new_text: &str, _: Option<std::ops::Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = (!new_text.is_empty()).then(|| new_text.to_string());
        cx.notify();
    }

    fn bounds_for_range(&mut self, _: std::ops::Range<usize>, element_bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        // Roughly where the cursor is, so the accent / emoji popup opens near the text.
        let cur = self.term.lock().grid().cursor.point;
        let at = point(element_bounds.origin.x + self.cell.width * cur.column.0 as f32, element_bounds.origin.y + self.cell.height * cur.line.0.max(0) as f32);
        Some(Bounds::new(at, self.cell))
    }

    fn character_index_for_point(&mut self, _: gpui::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let term = self.term.clone();
        let focused = self.focus.is_focused(window);
        let base = self.font_size;
        let scale = self.scale;
        // Zoomed on the canvas: shaped at the scaled size, laid out at the normal one.
        let font_size = px(f32::from(base) * scale);
        let (input, focus) = (cx.entity(), self.focus.clone());

        div()
            .id("terminal")
            .track_focus(&self.focus)
            .size_full()
            .on_key_down(cx.listener(Self::key_down))
            .on_scroll_wheel(cx.listener(Self::scroll))
            .cursor(gpui::CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let font_id = window.text_system().resolve_font(&terminal_font());
                        let cell_w = window
                            .text_system()
                            .advance(font_id, base, 'm')
                            .map(|s| s.width)
                            .unwrap_or(px(8.0));
                        let unit = size(cell_w, px((f32::from(base) * 1.32).round()));
                        let cell = size(px(f32::from(unit.width) * scale), px(f32::from(unit.height) * scale));
                        let cols = ((f32::from(bounds.size.width) / f32::from(cell.width)).floor() as usize).max(2);
                        let rows = ((f32::from(bounds.size.height) / f32::from(cell.height)).floor() as usize).max(1);
                        this.update(cx, |view, _| {
                            view.grid_origin = bounds.origin;
                            view.cell = cell;
                            // Zooming rounds a column or a row either way: not worth a redraw of the program.
                            let near = view.cols > 0 && cols.abs_diff(view.cols) <= 1 && rows.abs_diff(view.rows) <= 1;
                            if !((scale - 1.0).abs() > 0.001 && near) {
                                view.resize(cols, rows, unit);
                            }
                        });
                        cell
                    },
                    move |bounds, cell, window, cx| {
                        // Lets macOS compose text for us: accents (˜+a = ã), emoji picker, IMEs.
                        window.handle_input(&focus, gpui::ElementInputHandler::new(bounds, input.clone()), cx);
                        paint_grid(&term, bounds, cell, font_size, focused, window, cx);
                    },
                )
                .size_full(),
            )
    }
}

fn paint_grid(
    term: &Arc<FairMutex<Term<Listener>>>,
    bounds: Bounds<Pixels>,
    cell: gpui::Size<Pixels>,
    font_size: Pixels,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let term = term.lock();
    let content = term.renderable_content();
    let rows = term.screen_lines();
    let cols = term.columns();
    let offset = content.display_offset as i32;
    let selection = content.selection;
    let mut grid: Vec<Vec<Glyph>> = (0..rows)
        .map(|_| (0..cols).map(|_| Glyph { c: ' ', fg: theme::fg(), bg: None, bold: false, italic: false }).collect())
        .collect();

    for item in content.display_iter {
        let row = (item.point.line.0 + offset) as usize;
        let col = item.point.column.0;
        if row >= rows || col >= cols {
            continue;
        }
        let c = item.cell;
        let flags = c.flags;
        if flags.contains(Flags::WIDE_CHAR_SPACER) {
            grid[row][col].c = '\0';
            continue;
        }
        let bold = flags.contains(Flags::BOLD);
        let mut fg = resolve(c.fg, content.colors, bold);
        let bg_rgb = resolve(c.bg, content.colors, false);
        let mut bg = if matches!(c.bg, AnsiColor::Named(NamedColor::Background)) { None } else { Some(bg_rgb) };
        if flags.contains(Flags::INVERSE) {
            let old = fg;
            fg = bg.unwrap_or(theme::bg());
            bg = Some(old);
        }
        if flags.contains(Flags::DIM) {
            fg = dim(fg);
        }
        let ch = if flags.contains(Flags::HIDDEN) { ' ' } else { c.c };
        grid[row][col] = Glyph { c: ch, fg, bg, bold, italic: flags.contains(Flags::ITALIC) };
    }

    // Cursor: solid yellow block while focused, a yellow outline otherwise.
    let cur = content.cursor.point;
    let cursor_row = (cur.line.0 + offset) as usize;
    let cursor_col = cur.column.0;
    let show_cursor = content.display_offset == 0 && content.mode.contains(TermMode::SHOW_CURSOR);
    drop(term);
    let selected = |r: usize, c: usize| {
        selection.as_ref().is_some_and(|s| s.contains(GridPoint::new(Line(r as i32 - offset), Column(c))))
    };

    let origin = bounds.origin;
    let cell_at = |r: usize, c: usize| Bounds::new(point(origin.x + cell.width * c as f32, origin.y + cell.height * r as f32), cell);
    let occluders = OCCLUDE.with(|o| o.borrow().clone());
    let mut show_cursor = show_cursor;
    if !occluders.is_empty() {
        for (r, line) in grid.iter_mut().enumerate() {
            for (c, g) in line.iter_mut().enumerate() {
                if occluders.iter().any(|o| o.intersects(&cell_at(r, c))) {
                    g.c = ' ';
                    g.bg = None;
                }
            }
        }
        if occluders.iter().any(|o| o.intersects(&cell_at(cursor_row, cursor_col))) {
            show_cursor = false;
        }
    }
    for (r, line) in grid.iter_mut().enumerate() {
        let y = origin.y + cell.height * r as f32;
        for (c, g) in line.iter().enumerate() {
            if selected(r, c) {
                window.paint_quad(fill(Bounds::new(point(origin.x + cell.width * c as f32, y), cell), theme::selection()));
            } else if let Some(bg) = g.bg {
                window.paint_quad(fill(
                    Bounds::new(point(origin.x + cell.width * c as f32, y), cell),
                    hsla(bg),
                ));
            }
        }
        if show_cursor && r == cursor_row && cursor_col < line.len() {
            let b = Bounds::new(point(origin.x + cell.width * cursor_col as f32, y), cell);
            if focused {
                window.paint_quad(fill(b, hsla(theme::cursor())));
                line[cursor_col].fg = theme::bg();
            } else {
                window.paint_quad(gpui::outline(b, hsla(theme::cursor()), gpui::BorderStyle::Solid));
            }
        }

        // One shaped line per row, runs split where the style changes.
        let mut text = String::new();
        let mut runs: Vec<TextRun> = Vec::new();
        for g in line.iter() {
            if g.c == '\0' {
                continue;
            }
            let start = text.len();
            text.push(if g.c == '\t' { ' ' } else { g.c });
            let len = text.len() - start;
            let mut f = terminal_font();
            if g.bold {
                f.weight = FontWeight::BOLD;
            }
            if g.italic {
                f.style = gpui::FontStyle::Italic;
            }
            let color = hsla(g.fg);
            match runs.last_mut() {
                Some(last) if last.color == color && last.font == f => last.len += len,
                _ => runs.push(TextRun { len, font: f, color, background_color: None, underline: None, strikethrough: None }),
            }
        }
        if text.trim().is_empty() {
            continue;
        }
        let shaped = window.text_system().shape_line(text.into(), font_size, &runs, Some(cell.width));
        let _ = shaped.paint(point(origin.x, y), cell.height, window, cx);
    }
    let _ = (Column(0), Line(0), GridPoint::new(Line(0), Column(0)));
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_other_process_env() {
        let Ok(pid) = std::env::var("VELVET_TEST_PID") else { return };
        let (args, env) = super::proc_args_env(pid.parse().unwrap()).expect("procargs");
        let dir = env.iter().find(|e| e.0 == "CLAUDE_CONFIG_DIR").map(|e| e.1.clone());
        println!("args0={:?} config_dir={:?} nenv={}", args.first(), dir, env.len());
    }
}
