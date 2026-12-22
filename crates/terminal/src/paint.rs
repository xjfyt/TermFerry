//! Grid renderer. Draw rectangular backgrounds first, then contiguous ASCII runs.
//! Fallback glyphs and wide cells get their own origin to avoid column drift.
use super::*;
use alacritty_terminal::term::{cell::Flags, color::Colors};
use ansi::{Color, CursorShape, Rgb};
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy)]
pub(super) struct Theme {
    pub background: u32,
    foreground: u32,
    cursor: u32,
    ansi: [u32; 16],
}

static DARK: Theme = Theme {
    background: 0x161a29,
    foreground: 0xdfe6f5,
    cursor: 0x8fcaff,
    ansi: [
        0x242839, 0xf47d95, 0x94dba5, 0xffce80, 0x75afff, 0xc9a0f5, 0x75d5dd, 0xcdd4e2, 0x69748c,
        0xff99ab, 0xbaf3bf, 0xffdf98, 0x98caff, 0xe3b4ff, 0x98f3e6, 0xffffff,
    ],
};
static FOREST: Theme = Theme {
    background: 0x101f20,
    foreground: 0xd4eee1,
    cursor: 0x86e8bd,
    ansi: [
        0x253b3c, 0xf88280, 0x7dd595, 0xe7cc89, 0x7cbad9, 0xd7a3e8, 0x68cdc3, 0xc7dcd7, 0x648381,
        0xffa39b, 0xa9ecb3, 0xffe4aa, 0x9cd8f7, 0xecc1f6, 0x87efda, 0xf8fff9,
    ],
};
static PAPER: Theme = Theme {
    background: 0xfaf7ef,
    foreground: 0x292e3b,
    cursor: 0x2264a1,
    ansi: [
        0x232a30, 0x9e324a, 0x286a48, 0x8c5e0f, 0x2859a8, 0x733e8a, 0x006765, 0xc8c6c0, 0x656a74,
        0xbe3549, 0x12794f, 0xb06012, 0x146bc3, 0x97499a, 0x007a80, 0xffffff,
    ],
};

pub(super) fn theme(name: &str) -> Theme {
    let (background, foreground, cursor) = termferry_model::terminal_palette(name);
    let ansi = match name {
        "forest" => FOREST.ansi,
        "paper" | "light" | "tokyo-day" | "solarized-light" | "nord-light" | "gruvbox-light"
        | "latte" => PAPER.ansi,
        "homebrew" | "Homebrew" => [
            0x000000, 0xbb0000, 0x00bb00, 0xbbbb00, 0x0000bb, 0xbb00bb, 0x00bbbb, 0xbbbbbb,
            0x555555, 0xff5555, 0x55ff55, 0xffff55, 0x5555ff, 0xff55ff, 0x55ffff, 0xffffff,
        ],
        _ => DARK.ansi,
    };
    Theme {
        background,
        foreground,
        cursor,
        ansi,
    }
}

fn dim(c: u32) -> u32 {
    ((c & 0xfefefe) >> 1) + ((c & 0xfcfcfc) >> 2)
}

pub(super) fn palette(theme: &Theme, index: usize) -> Rgb {
    let color = match index {
        0..=15 => theme.ansi[index],
        16..=231 => {
            let n = index - 16;
            let level = |u: usize| [0, 95, 135, 175, 215, 255][u % 6];
            return Rgb {
                r: level(n / 36),
                g: level(n / 6),
                b: level(n),
            };
        }
        232..=255 => ((index - 232) as u32 * 10 + 8) * 0x010101,
        257 => theme.background,
        258 => theme.cursor,
        259..=266 => dim(theme.ansi[index - 259]),
        267 => 0xffffff,
        268 => dim(theme.foreground),
        _ => theme.foreground,
    };
    Rgb {
        r: (color >> 16) as u8,
        g: (color >> 8) as u8,
        b: color as u8,
    }
}

fn resolve(theme: &Theme, colors: &Colors, color: Color) -> u32 {
    let get = |i: usize| colors[i].unwrap_or_else(|| palette(theme, i));
    let c = match color {
        Color::Named(named) => get(named as usize),
        Color::Indexed(n) => get(n as usize),
        Color::Spec(c) => c,
    };
    u32::from_be_bytes([0, c.r, c.g, c.b])
}

fn bright(color: Color) -> Color {
    match color {
        Color::Named(c) if (c as usize) < 8 => Color::Indexed(c as u8 + 8),
        Color::Indexed(i @ 0..=7) => Color::Indexed(i + 8),
        other => other,
    }
}

// One ASCII byte per *physical* cell keeps matching independent of UTF-8 length,
// combining marks and wide glyphs. Soft-wrapped rows form one logical line.
// The resulting color slots are a paint overlay; selection still reads the grid.
fn overlay(term: &Term<Responses>) -> Vec<u8> {
    let mut slots = vec![0; term.columns() * term.screen_lines()];
    let mut line = String::with_capacity(term.columns());
    let mut offset = 0;
    for cell in term.grid().display_iter() {
        let c = cell.cell.c;
        line.push(if c.is_ascii() { c } else { ' ' });
        if cell.point.column == term.last_column() && !cell.cell.flags.contains(Flags::WRAPLINE) {
            highlight(&line, &mut slots[offset..]);
            offset += line.len();
            line.clear();
        }
    }
    if !line.is_empty() {
        highlight(&line, &mut slots[offset..]);
    }
    slots
}

fn highlight(line: &str, slots: &mut [u8]) {
    use std::sync::LazyLock;
    static WORDS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?i-u)\b(?:(error|err)|(warning|warn)|(ok)|(info)|(debug)|",
            r"((?:[0-9a-f]{2}:){5}[0-9a-f]{2}|(?:[0-9a-f]{2}-){5}[0-9a-f]{2})|",
            r"((?:[0-9]{1,3}\.){3}[0-9]{1,3}))\b"
        ))
        .expect("static highlight pattern")
    });
    for caps in WORDS.captures_iter(line) {
        let word = caps.get(0).unwrap();
        if caps.get(7).is_some() && word.as_str().parse::<std::net::Ipv4Addr>().is_err() {
            continue;
        }
        let slot = (1..=5).find(|&i| caps.get(i).is_some()).unwrap_or(6);
        slots[word.range()].fill(slot as u8);
    }
    if line.contains(':') {
        static V6: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"(?i-u)[0-9a-f:]*:[0-9a-f:]*:[0-9a-f:]+").expect("IPv6 candidate")
        });
        for candidate in V6.find_iter(line) {
            if candidate.as_str().parse::<std::net::Ipv6Addr>().is_ok() {
                slots[candidate.range()].fill(6);
            }
        }
    }
}

fn overlay_color(
    cell: &alacritty_terminal::term::cell::Cell,
    slot: u8,
    colors: &[u32; 6],
) -> Option<u32> {
    if slot != 0
        && cell.fg == Color::Named(ansi::NamedColor::Foreground)
        && cell.bg == Color::Named(ansi::NamedColor::Background)
        && !cell.flags.intersects(Flags::INVERSE | Flags::HIDDEN)
    {
        Some(colors[slot as usize - 1])
    } else {
        None
    }
}

struct Span {
    x: usize,
    row: usize,
    fg: u32,
    style: Flags,
    text: String,
}

impl Terminal {
    pub(super) fn measure(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        const INSET_X: f32 = 12.;
        const INSET_Y: f32 = 6.;
        self.viewport = bounds;
        if bounds.size.width <= px(2. * INSET_X) || bounds.size.height <= px(2. * INSET_Y) {
            return;
        }
        let font = font(self.family.clone());
        let sys = window.text_system();
        self.cell_w = sys
            .em_advance(sys.resolve_font(&font), px(self.font_size))
            .map(f32::from)
            .unwrap_or(self.font_size * 0.62)
            .max(4.);
        // Preserve fractional line height in the grid, pointer and IME geometry.
        // Only the PTY's window-size response needs whole physical dimensions.
        self.cell_h = self.font_size * 1.26;
        let cols = ((f32::from(bounds.size.width) - 2. * INSET_X) / self.cell_w)
            .floor()
            .clamp(2., 1000.) as usize;
        let rows = ((f32::from(bounds.size.height) - 2. * INSET_Y) / self.cell_h)
            .floor()
            .clamp(1., 800.) as usize;
        self.surface = Bounds::new(
            point(bounds.left() + px(INSET_X), bounds.top() + px(INSET_Y)),
            size(px(cols as f32 * self.cell_w), px(rows as f32 * self.cell_h)),
        );
        self.area.set(WindowSize {
            num_lines: rows as u16,
            num_cols: cols as u16,
            cell_width: self.cell_w.round() as u16,
            cell_height: self.cell_h.round() as u16,
        });
        if cols != self.term.columns() || rows != self.term.screen_lines() {
            self.term.resize(TermSize::new(cols, rows));
            let _ = self
                .connection
                .input
                .try_send(Command::Resize(cols as u16, rows as u16));
        }
    }

    fn origin(&self, col: usize, row: usize) -> Point<Pixels> {
        point(
            self.surface.left() + px(col as f32 * self.cell_w),
            self.surface.top() + px(row as f32 * self.cell_h),
        )
    }

    pub(super) fn cursor_position(&self) -> Point<Pixels> {
        let p = self.term.grid().cursor.point;
        let row = (p.line.0 as usize + self.term.grid().display_offset())
            .min(self.term.screen_lines() - 1);
        self.origin(p.column.0, row)
    }

    fn text(&self, span: Span, window: &mut Window, cx: &mut App) {
        let mut face = font(self.family.clone());
        if span.style.contains(Flags::BOLD) {
            face = face.bold()
        }
        if span.style.contains(Flags::ITALIC) {
            face = face.italic()
        }
        let run = TextRun {
            len: span.text.len(),
            font: face,
            color: rgb(span.fg).into(),
            ..Default::default()
        };
        let width = span.text.is_ascii().then_some(px(self.cell_w));
        let line =
            window
                .text_system()
                .shape_line(span.text.into(), px(self.font_size), &[run], width);
        let _ = line.paint(
            self.origin(span.x, span.row),
            px(self.cell_h),
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }

    pub(super) fn paint(&self, window: &mut Window, cx: &mut App) {
        let theme = self.theme.get();
        let content = self.term.renderable_content();
        let marks = self.keyword_highlight.then(|| overlay(&self.term));
        let cols = self.term.columns();
        let mut spans: Vec<Span> = Vec::new();
        let mut backgrounds: Vec<(usize, usize, usize, u32)> = Vec::new();
        let mut lines = Vec::new();
        let focus = self.focus.is_focused(window) && window.is_window_active();
        let mut cursor_quad = None;
        for item in content.display_iter {
            let f = item.cell.flags;
            if f.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let x = item.point.column.0;
            let row = (item.point.line.0 + content.display_offset as i32) as usize;
            let width = if f.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            let color = if self.bright_bold && f.contains(Flags::BOLD) {
                bright(item.cell.fg)
            } else {
                item.cell.fg
            };
            let mut fg = marks
                .as_ref()
                .and_then(|marks| {
                    overlay_color(item.cell, marks[row * cols + x], &self.highlight_colors)
                })
                .unwrap_or_else(|| resolve(&theme, content.colors, color));
            let mut bg = resolve(&theme, content.colors, item.cell.bg);
            if f.contains(Flags::DIM) {
                fg = dim(fg)
            }
            if f.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg)
            }
            if content.selection.is_some_and(|sel| {
                sel.contains_cell(&item, content.cursor.point, CursorShape::Hidden)
            }) {
                bg = 0x355e97;
                fg = 0xffffff;
            }
            let bounds = Bounds::new(
                self.origin(x, row),
                size(px(width as f32 * self.cell_w), px(self.cell_h)),
            );
            if item.point == content.cursor.point && !self.exited && self.marked.is_empty() {
                match content.cursor.shape {
                    CursorShape::Hidden => {}
                    _ if !focus => {
                        cursor_quad = Some(outline(bounds, rgb(theme.cursor), Default::default()));
                    }
                    CursorShape::Block => {
                        fg = theme.background;
                        bg = theme.cursor;
                    }
                    CursorShape::Beam => {
                        cursor_quad = Some(fill(
                            Bounds::new(bounds.origin, size(px(2.), bounds.size.height)),
                            rgb(theme.cursor),
                        ));
                    }
                    _ => {
                        cursor_quad = Some(fill(
                            Bounds::new(
                                point(bounds.left(), bounds.bottom() - px(2.)),
                                size(bounds.size.width, px(2.)),
                            ),
                            rgb(theme.cursor),
                        ));
                    }
                }
            }
            if bg != theme.background {
                if let Some((start, r, count, c)) = backgrounds.last_mut()
                    && *r == row
                    && *c == bg
                    && *start + *count == x
                {
                    *count += width;
                } else {
                    backgrounds.push((x, row, width, bg))
                }
            }
            if f.contains(Flags::HIDDEN) {
                continue;
            }
            if f.intersects(Flags::ALL_UNDERLINES) {
                lines.push((
                    Bounds::new(
                        point(bounds.left(), bounds.bottom() - px(2.)),
                        size(bounds.size.width, px(1.)),
                    ),
                    fg,
                ));
            }
            if f.contains(Flags::STRIKEOUT) {
                lines.push((
                    Bounds::new(
                        point(bounds.left(), bounds.top() + px(self.cell_h * 0.55)),
                        size(bounds.size.width, px(1.)),
                    ),
                    fg,
                ));
            }
            let c = if item.cell.c.is_control() {
                ' '
            } else {
                item.cell.c
            };
            let marks = item.cell.zerowidth().unwrap_or_default();
            let style = f & Flags::BOLD_ITALIC;
            if c.is_ascii()
                && marks.is_empty()
                && width == 1
                && let Some(span) = spans.last_mut()
                && span.row == row
                && span.x + span.text.len() == x
                && span.fg == fg
                && span.style == style
                && span.text.is_ascii()
            {
                span.text.push(c);
            } else if c != ' ' || !marks.is_empty() {
                let mut text = c.to_string();
                text.extend(marks.iter().filter(|c| !c.is_control()));
                spans.push(Span {
                    x,
                    row,
                    fg,
                    style,
                    text,
                });
            }
        }
        for (x, row, len, color) in backgrounds {
            window.paint_quad(fill(
                Bounds::new(
                    self.origin(x, row),
                    size(px(self.cell_w * len as f32), px(self.cell_h)),
                ),
                rgb(color),
            ));
        }
        for mut span in spans {
            span.text.truncate(span.text.trim_end_matches(' ').len());
            if !span.text.is_empty() {
                self.text(span, window, cx)
            }
        }
        for (bounds, color) in lines {
            window.paint_quad(fill(bounds, rgb(color)))
        }
        if let Some(quad) = cursor_quad {
            window.paint_quad(quad);
        }
        if !self.marked.is_empty() && focus {
            let p = self.cursor_position();
            let width = px(self.marked.width().max(1) as f32 * self.cell_w);
            window.paint_quad(fill(
                Bounds::new(p, size(width, px(self.cell_h))),
                rgb(0x283955),
            ));
            window.paint_quad(fill(
                Bounds::new(point(p.x, p.y + px(self.cell_h - 1.)), size(width, px(1.))),
                rgb(theme.cursor),
            ));
            let run = TextRun {
                len: self.marked.len(),
                font: font(self.family.clone()),
                color: rgb(0xffffff).into(),
                ..Default::default()
            };
            let line = window.text_system().shape_line(
                self.marked.clone().into(),
                px(self.font_size),
                &[run],
                None,
            );
            let _ = line.paint(p, px(self.cell_h), TextAlign::Left, None, window, cx);
        }
        let grid = self.term.grid();
        if grid.display_offset() > 0 {
            let ratio = self.term.screen_lines() as f32 / self.term.total_lines() as f32;
            let h = f32::from(self.surface.size.height);
            let thumb = (ratio * h).max(14.).min(h);
            let t = 1. - grid.display_offset() as f32 / self.term.history_size().max(1) as f32;
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(
                            self.viewport.right() - px(7.),
                            self.surface.top() + px(t * (h - thumb)),
                        ),
                        size(px(3.), px(thumb)),
                    ),
                    rgba((theme.foreground << 8) | if focus { 0x8c } else { 0x59 }),
                )
                .corner_radii(px(1.5)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn theme_switch_preserves_indexed_colors() {
        assert_eq!(palette(&PAPER, 196), palette(&DARK, 196));
        assert_ne!(palette(&PAPER, 257), palette(&DARK, 257));
        assert_ne!(palette(&FOREST, 2), palette(&DARK, 2));
        assert_eq!(
            theme("unknown").background,
            termferry_model::terminal_palette("unknown").0
        );
    }
    #[::core::prelude::v1::test]
    fn highlight_levels_and_network_addresses() {
        let line = "ERROR warning Ok info DEBUG 127.0.0.1:22 aa:bb:cc:dd:ee:ff [2001:db8::1] 999.1.2.3 book";
        let mut slots = vec![0; line.len()];
        highlight(line, &mut slots);
        for (word, slot) in [
            ("ERROR", 1),
            ("warning", 2),
            ("Ok", 3),
            ("info", 4),
            ("DEBUG", 5),
            ("127.0.0.1", 6),
            ("aa:bb:cc:dd:ee:ff", 6),
            ("2001:db8::1", 6),
            ("999.1.2.3", 0),
            ("book", 0),
            (":22", 0),
        ] {
            let start = line.find(word).unwrap();
            assert!(
                slots[start..start + word.len()].iter().all(|&s| s == slot),
                "{word}"
            );
        }
    }

    #[::core::prelude::v1::test]
    fn highlighting_preserves_ansi_and_grid_text() {
        let (mut term, _) = super::super::grid_tests::replay("中ERROR \x1b[31mOK".as_bytes(), 6);
        let slots = overlay(&term);
        assert_eq!(&slots[0..10], &[0, 0, 1, 1, 1, 1, 1, 0, 3, 3]);
        let ok = &term.grid()[alacritty_terminal::index::Line(1)][Column(2)];
        assert_eq!(overlay_color(ok, slots[8], &[0; 6]), None);
        assert_eq!(bright(ok.fg), Color::Indexed(9));
        let mut selection = Selection::new(
            SelectionType::Simple,
            GridPoint::new(alacritty_terminal::index::Line(0), Column(0)),
            Side::Left,
        );
        selection.update(
            GridPoint::new(alacritty_terminal::index::Line(1), Column(3)),
            Side::Right,
        );
        term.selection = Some(selection);
        assert_eq!(term.selection_to_string().as_deref(), Some("中ERROR OK"));
    }

    #[::core::prelude::v1::test]
    fn xterm_palette_boundaries() {
        assert_eq!(palette(&DARK, 16), Rgb { r: 0, g: 0, b: 0 });
        assert_eq!(palette(&DARK, 196), Rgb { r: 255, g: 0, b: 0 });
        assert_eq!(
            palette(&DARK, 255),
            Rgb {
                r: 238,
                g: 238,
                b: 238
            }
        );
    }
}
