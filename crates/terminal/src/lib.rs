//! Native terminal view shared by local shells and remote SSH sessions.
mod cwd;
mod input;
mod paint;
mod transport;

use std::time::{Duration, Instant};
use std::{cell::Cell, rc::Rc};

use alacritty_terminal::{
    event::{Event, EventListener, WindowSize},
    grid::{Dimensions, Scroll},
    index::{Boundary, Column, Direction, Point as GridPoint, Side},
    selection::{Selection, SelectionType},
    term::{Config, Osc52, Term, TermMode, search::RegexSearch, test::TermSize},
    vte::ansi,
};
use async_channel::{Receiver, Sender};
use gpui_kit::{prelude::*, *};
use termferry_ssh::Pty;
use transport::{Command, Connection, Output};

struct Responses {
    tx: Sender<Command>,
    area: Rc<Cell<WindowSize>>,
    theme: Rc<Cell<paint::Theme>>,
    bell_pending: Rc<Cell<bool>>,
}

impl EventListener for Responses {
    fn send_event(&self, event: Event) {
        let bytes = match event {
            Event::Bell => return self.bell_pending.set(true),
            Event::PtyWrite(text) => text,
            Event::TextAreaSizeRequest(reply) => reply(self.area.get()),
            Event::ColorRequest(index, reply) => reply(paint::palette(&self.theme.get(), index)),
            _ => return,
        };
        let _ = self.tx.try_send(Command::Input(bytes.into_bytes()));
    }
}

pub struct Terminal {
    term: Term<Responses>,
    parser: ansi::Processor,
    connection: Connection,
    cwd: Option<cwd::Tracker>,
    area: Rc<Cell<WindowSize>>,
    theme: Rc<Cell<paint::Theme>>,
    bell_pending: Rc<Cell<bool>>,
    focus: FocusHandle,
    focus_subscriptions: Vec<Subscription>,
    family: SharedString,
    font_size: f32,
    viewport: Bounds<Pixels>,
    surface: Bounds<Pixels>,
    cell_w: f32,
    cell_h: f32,
    marked: String,
    ime_selection: std::ops::Range<usize>,
    selection_drag: Option<Task<()>>,
    corner_radius: f32,
    mouse_button: Option<u8>,
    last_motion: Option<(usize, usize)>,
    scroll_fraction: f32,
    pending_paste: Option<String>,
    busy: bool,
    exited: bool,
    failed: bool,
    zh: bool,
    copy_on_select: bool,
    bell: bool,
    option_as_meta: bool,
    backspace: Option<u8>,
    bright_bold: bool,
    keyword_highlight: bool,
    highlight_colors: [u32; 6],
}

impl Terminal {
    pub fn local(cx: &mut Context<Self>) -> Self {
        Self::local_with_options("", "xterm-256color", cx)
    }

    pub fn local_with_options(shell: &str, term: &str, cx: &mut Context<Self>) -> Self {
        Self::new(Connection::local(shell, term), cx)
    }

    /// Open the SSH channel using 80 columns, 24 rows before attaching it.
    pub fn ssh(pty: Pty, cx: &mut Context<Self>) -> Self {
        Self::new(Connection::ssh(pty), cx)
    }

    fn new((connection, output): (Connection, Receiver<Output>), cx: &mut Context<Self>) -> Self {
        let area = Rc::new(Cell::new(WindowSize {
            num_lines: 24,
            num_cols: 80,
            cell_width: 8,
            cell_height: 20,
        }));
        let prefs = termferry_model::Preferences::default();
        let theme = Rc::new(Cell::new(paint::theme(&prefs.theme)));
        let bell_pending = Rc::new(Cell::new(false));
        let term = Term::new(
            terminal_config(prefs.scrollback),
            &TermSize::new(80, 24),
            Responses {
                tx: connection.input.clone(),
                theme: theme.clone(),
                bell_pending: bell_pending.clone(),
                area: area.clone(),
            },
        );

        // Drain at most one batch per frame. Never coalesce or decode the bytes
        // themselves: VTE must see the original stream, including partial UTF-8.
        cx.spawn(async move |this, cx| {
            while let Ok(first) = output.recv().await {
                let result = this.update(cx, |view, cx| {
                    let mut bytes = 0;
                    let mut packet = Some(first);
                    while let Some(event) = packet {
                        match event {
                            Output::Failure => view.failed = true,
                            Output::Bytes(v) => {
                                bytes += v.len();
                                view.parser.advance(&mut view.term, &v);
                                if let Some(cwd) = &mut view.cwd {
                                    cwd.advance(&v);
                                }
                            }
                        }
                        if bytes >= 128 * 1024 {
                            break;
                        }
                        packet = output.try_recv().ok();
                    }
                    if let Some(cwd) = &mut view.cwd {
                        cwd.observe_prompt(&view.term);
                    }
                    cx.notify();
                    view.parser.sync_timeout().sync_timeout()
                });
                let Ok(deadline) = result else { return };
                if let Some(deadline) = deadline {
                    let this = this.clone();
                    cx.spawn(async move |cx| {
                        cx.background_executor()
                            .timer(deadline.saturating_duration_since(Instant::now()))
                            .await;
                        let _ = this.update(cx, |view, cx| {
                            if view
                                .parser
                                .sync_timeout()
                                .sync_timeout()
                                .is_some_and(|t| t <= Instant::now())
                            {
                                view.parser.stop_sync(&mut view.term);
                                cx.notify()
                            }
                        });
                    })
                    .detach();
                }
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
            }
            let _ = this.update(cx, |view, cx| {
                if view.parser.sync_timeout().sync_timeout().is_some() {
                    view.parser.stop_sync(&mut view.term);
                }
                view.exited = true;
                view.pending_paste = None;
                cx.notify();
            });
        })
        .detach();

        Self {
            term,
            parser: ansi::Processor::new(),
            cwd: connection.is_remote().then(cwd::Tracker::default),
            connection,
            area,
            theme,
            focus: cx.focus_handle(),
            focus_subscriptions: Vec::new(),
            family: prefs.font.into(),
            font_size: f32::from(prefs.font_size),
            viewport: Bounds::default(),
            surface: Bounds::default(),
            cell_w: 8.,
            cell_h: 20.,
            marked: String::new(),
            ime_selection: 0..0,
            selection_drag: None,
            corner_radius: 0.,
            mouse_button: None,
            last_motion: None,
            scroll_fraction: 0.,
            pending_paste: None,
            busy: false,
            exited: false,
            failed: false,
            zh: prefs.zh,
            copy_on_select: prefs.copy_on_select,
            option_as_meta: prefs.option_as_meta,
            backspace: None,
            bright_bold: prefs.bright_bold,
            bell_pending,
            bell: prefs.bell,
            keyword_highlight: prefs.keyword_highlight,
            highlight_colors: prefs.highlight_colors,
        }
    }

    pub fn apply_preferences(&mut self, p: &termferry_model::Preferences, cx: &mut Context<Self>) {
        self.term.set_options(terminal_config(p.scrollback));
        self.zh = p.zh;
        self.copy_on_select = p.copy_on_select;
        self.option_as_meta = p.option_as_meta;
        self.bright_bold = p.bright_bold;
        self.bell = p.bell;
        self.keyword_highlight = p.keyword_highlight;
        self.highlight_colors = p.highlight_colors;
        self.theme.set(paint::theme(&p.theme));
        self.set_font(&p.font, f32::from(p.font_size), cx);
    }

    pub fn set_backspace(&mut self, mode: &str) {
        self.backspace = match mode {
            "bs" => Some(8),
            "del" => Some(127),
            _ => None,
        };
    }

    /// Local display operation only. Never send shell commands or keyboard input.
    pub fn clear_buffer(&mut self, cx: &mut Context<Self>) {
        clear_grid(&mut self.term);
        self.selection_drag = None;
        self.scroll_fraction = 0.;
        cx.notify();
    }

    /// GPUI content masks are rectangular. Match the enclosing panel's radius
    /// on the terminal background and the two optional bottom bars as well.
    pub fn set_corner_radius(&mut self, radius: f32, cx: &mut Context<Self>) {
        let radius = radius.max(0.);
        if self.corner_radius != radius {
            self.corner_radius = radius;
            cx.notify();
        }
    }

    pub fn set_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        self.theme.set(paint::theme(name));
        cx.notify();
    }

    pub fn set_language(&mut self, zh: bool, cx: &mut Context<Self>) {
        self.zh = zh;
        cx.notify();
    }

    pub fn set_font(&mut self, family: &str, size: f32, cx: &mut Context<Self>) {
        if !family.trim().is_empty() {
            self.family = family.to_owned().into()
        }
        if size.is_finite() {
            self.font_size = size.clamp(9., 48.);
        }
        cx.notify();
    }

    /// Last SSH directory (absolute or relative to ~). Treat it as untrusted data
    /// for this connection only, never as a command or local filesystem path.
    pub fn remote_cwd(&self) -> Option<&str> {
        self.cwd.as_ref()?.path.as_deref()
    }

    /// Per-terminal revision. Zero until the first report, stable on repeats.
    pub fn cwd_revision(&self) -> u64 {
        self.cwd.as_ref().map_or(0, |cwd| cwd.revision)
    }

    pub fn exited(&self) -> bool {
        self.exited
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn search(&mut self, query: &str, backwards: bool, cx: &mut Context<Self>) -> bool {
        let t = &mut self.term;
        let previous = t.selection.take().and_then(|s| s.to_range(t));
        cx.notify();
        if query.is_empty() || query.len() > 4096 {
            return false;
        }
        let Ok(mut regex) = RegexSearch::new(&regex::escape(query)) else {
            return false;
        };
        let (origin, dir) = if backwards {
            (
                previous
                    .map(|s| s.start.sub(t, Boundary::None, 1))
                    .unwrap_or_else(|| GridPoint::new(t.bottommost_line(), t.last_column())),
                Direction::Left,
            )
        } else {
            (
                previous
                    .map(|s| s.end.add(t, Boundary::None, 1))
                    .unwrap_or_else(|| GridPoint::new(t.topmost_line(), Column(0))),
                Direction::Right,
            )
        };
        let Some(range) = t.search_next(&mut regex, origin, dir, dir.opposite(), None) else {
            return false;
        };
        t.scroll_to_point(*range.start());
        let mut selection = Selection::new(SelectionType::Simple, *range.start(), Side::Left);
        selection.update(*range.end(), Side::Right);
        t.selection = Some(selection);
        true
    }

    fn send(&mut self, bytes: Vec<u8>) {
        if bytes.is_empty() || self.exited {
            return;
        }
        self.busy = self
            .connection
            .input
            .try_send(Command::Input(bytes))
            .is_err();
    }

    fn type_bytes(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if self.exited || self.pending_paste.is_some() {
            return;
        }
        self.term.selection = None;
        if self.term.grid().display_offset() != 0 {
            self.term.scroll_display(Scroll::Bottom);
        }
        self.send(bytes);
        cx.notify()
    }

    pub fn paste(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.exited || self.pending_paste.is_some() {
            return;
        }
        if text.len() > 1024 * 1024 {
            self.busy = true;
            cx.notify();
            return;
        }
        let text = sanitize(text);
        if text.contains('\n') {
            self.pending_paste = Some(text);
            cx.notify();
        } else {
            self.paste_confirmed(text, cx)
        }
    }

    fn paste_confirmed(&mut self, text: String, cx: &mut Context<Self>) {
        let text = if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
            format!("\x1b[200~{text}\x1b[201~")
        } else {
            text.replace('\n', "\r")
        };
        self.type_bytes(text.into_bytes(), cx)
    }

    fn watch_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_subscriptions.is_empty() {
            return;
        }
        self.focus_subscriptions
            .push(cx.observe_window_activation(window, |this, w, cx| {
                if this.focus.is_focused(w) {
                    if !w.is_window_active() {
                        this.selection_drag = None;
                        this.mouse_button = None;
                    }
                    cx.notify();
                }
            }));
        self.focus_subscriptions
            .push(cx.on_blur(&self.focus, window, |this, _, cx| {
                this.marked.clear();
                this.ime_selection = 0..0;
                this.selection_drag = None;
                this.mouse_button = None;
                if this.term.mode().contains(TermMode::FOCUS_IN_OUT) {
                    this.send(b"\x1b[O".to_vec())
                }
                cx.notify();
            }));
        self.focus_subscriptions
            .push(cx.on_focus(&self.focus, window, |this, _, cx| {
                if this.term.mode().contains(TermMode::FOCUS_IN_OUT) {
                    this.send(b"\x1b[I".to_vec())
                }
                cx.notify();
            }));
    }

    fn status(&self) -> Option<&'static str> {
        match (self.failed, self.exited, self.busy, self.zh) {
            (true, _, _, true) => Some("连接中断或无法打开终端"),
            (true, _, _, false) => Some("Connection lost or shell unavailable"),
            (_, true, _, true) => Some("会话已结束"),
            (_, true, _, false) => Some("Session closed"),
            (_, _, true, true) => Some("输入未发送，请稍后重试或减少粘贴内容"),
            (_, _, true, false) => Some("Input not sent. Retry or paste less text."),
            _ => None,
        }
    }
}

fn terminal_config(scrollback: usize) -> Config {
    // Keep dots, slashes, underscores and hyphens inside hostnames and paths.
    let mut config = Config {
        scrolling_history: scrollback.min(1_000_000),
        osc52: Osc52::Disabled,
        ..Default::default()
    };
    config
        .semantic_escape_chars
        .push_str("=;，。；：！？、（）【】《》“”‘’");
    config
}

fn clear_grid(t: &mut Term<Responses>) {
    use ansi::Handler;
    t.selection = None;
    t.scroll_display(Scroll::Bottom);
    t.clear_screen(ansi::ClearMode::All);
    t.clear_screen(ansi::ClearMode::Saved);
    t.goto(0, 0);
}

fn sanitize(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.watch_focus(window, cx);
        if self.bell_pending.replace(false) && self.bell {
            window.play_system_bell();
        }
        let entity = cx.entity();
        let viewer = entity.clone();
        let zh = self.zh;
        let mut view = div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .key_context("Terminal")
            .track_focus(&self.focus)
            .rounded(px(self.corner_radius))
            .bg(rgb(self.theme.get().background))
            .on_key_down(cx.listener(Self::on_key))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .cursor(CursorStyle::IBeam)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::press))
                    .on_mouse_down(MouseButton::Middle, cx.listener(Self::press))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
                    .on_mouse_up(MouseButton::Right, cx.listener(Self::release))
                    .on_mouse_up(MouseButton::Middle, cx.listener(Self::release))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
                    .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::release))
                    .on_mouse_up_out(MouseButton::Right, cx.listener(Self::release))
                    .on_mouse_move(cx.listener(Self::motion))
                    .on_scroll(cx.listener(Self::wheel))
                    .child(
                        canvas(
                            move |bounds, window, cx| {
                                entity.update(cx, |view, _| view.measure(bounds, window));
                            },
                            move |bounds, _, window, cx| {
                                let view = viewer.read(cx);
                                let focus = view.focus.clone();
                                if focus.is_focused(window) {
                                    window.handle_input(
                                        &focus,
                                        ElementInputHandler::new(bounds, viewer.clone()),
                                        cx,
                                    );
                                }
                                viewer.update(cx, |view, cx| view.paint(window, cx));
                            },
                        )
                        .size_full(),
                    ),
            );
        if let Some(text) = &self.pending_paste {
            let count = text.split('\n').count();
            let hint = if zh {
                format!("粘贴 {count} 行可能执行命令")
            } else {
                format!("Pasting {count} lines can run commands")
            };
            view = view.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .rounded_b(px(self.corner_radius))
                    .bg(rgb(0x2e3246))
                    .text_color(rgb(0xf6d195))
                    .text_sm()
                    .child(hint)
                    .child(
                        div()
                            .id("cancel-paste")
                            .cursor_pointer()
                            .px_2()
                            .child(if zh { "取消" } else { "Cancel" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pending_paste = None;
                                window.focus(&this.focus, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("accept-paste")
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(0x2868c8))
                            .text_color(rgb(0xffffff))
                            .child(if zh { "确认粘贴" } else { "Paste" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(text) = this.pending_paste.take() {
                                    this.paste_confirmed(text, cx)
                                }
                                window.focus(&this.focus, cx);
                            })),
                    ),
            );
        } else if let Some(status) = self.status() {
            view = view.child(
                div()
                    .p_2()
                    .text_sm()
                    .rounded_b(px(self.corner_radius))
                    .bg(rgb(0x252a3a))
                    .text_color(rgb(0xd2d8e8))
                    .child(status),
            );
        }
        view
    }
}

#[cfg(test)]
mod grid_tests {
    use super::*;
    use alacritty_terminal::{
        index::Line,
        term::cell::Flags,
        vte::ansi::{Color, NamedColor},
    };

    pub(super) fn replay(bytes: &[u8], cols: usize) -> (Term<Responses>, Receiver<Command>) {
        let (tx, rx) = async_channel::bounded(8);
        let mut t = Term::new(
            terminal_config(40_000),
            &TermSize::new(cols, 4),
            Responses {
                tx,
                bell_pending: Rc::new(Cell::new(false)),
                theme: Rc::new(Cell::new(paint::theme("dark"))),
                area: Rc::new(Cell::new(WindowSize {
                    num_cols: cols as u16,
                    num_lines: 4,
                    cell_width: 9,
                    cell_height: 18,
                })),
            },
        );
        let mut parser: ansi::Processor = ansi::Processor::new();
        for b in bytes.chunks(1) {
            parser.advance(&mut t, b)
        }
        (t, rx)
    }

    #[::core::prelude::v1::test]
    fn utf8_and_rendition_survive_fragmented_packets() {
        let (term, _) = replay("A\x1b[32m中文\x1b[0mB".as_bytes(), 12);
        let first = &term.grid()[Line(0)];
        assert_eq!(first[Column(1)].c, '中');
        assert_eq!(first[Column(1)].fg, Color::Named(NamedColor::Green));
        assert!(first[Column(2)].flags.contains(Flags::WIDE_CHAR_SPACER));
        assert_eq!(first[Column(3)].c, '文');
        assert_eq!(first[Column(5)].c, 'B');
        assert_eq!(first[Column(5)].fg, Color::Named(NamedColor::Foreground));
    }

    #[::core::prelude::v1::test]
    fn wide_char_at_margin_wraps_without_copying_the_spacer() {
        let (mut term, _) = replay("abc中X".as_bytes(), 4);
        let mut selection = Selection::new(
            SelectionType::Simple,
            GridPoint::new(Line(1), Column(0)),
            Side::Left,
        );
        selection.update(GridPoint::new(Line(1), Column(2)), Side::Right);
        term.selection = Some(selection);
        assert_eq!(term.selection_to_string().as_deref(), Some("中X"));
    }

    #[::core::prelude::v1::test]
    fn alternate_screen_returns_to_shell_after_resize() {
        let (mut term, _) = replay("主屏\x1b[?1049h\x1b[H编辑器\x1b[?1049l".as_bytes(), 14);
        term.resize(TermSize::new(30, 4));
        assert_eq!(term.grid()[Line(0)][Column(0)].c, '主');
        assert_eq!(term.grid()[Line(0)][Column(2)].c, '屏');
        assert!(!term.mode().contains(TermMode::ALT_SCREEN));
    }

    #[::core::prelude::v1::test]
    fn clear_erases_history_without_typing_into_the_pty() {
        let (mut term, rx) = replay(b"1\r\n2\r\n3\r\n4\r\n5", 12);
        assert!(term.history_size() > 0);
        clear_grid(&mut term);
        assert_eq!(term.history_size(), 0);
        assert!(term.grid().display_iter().all(|item| item.cell.c == ' '));
        assert_eq!(term.grid().cursor.point, GridPoint::new(Line(0), Column(0)));
        assert!(rx.is_empty());
    }

    #[::core::prelude::v1::test]
    fn answer_cursor_request_but_never_read_clipboard() {
        let (_, rx) = replay(b"\x1b]52;c;?\x07\x1b[6n", 80);
        let Command::Input(bytes) = rx.try_recv().unwrap() else {
            panic!("expected response")
        };
        assert_eq!(bytes, b"\x1b[1;1R");
        assert!(rx.is_empty());
    }
}
