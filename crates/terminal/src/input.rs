//! Keyboard escape sequences, native composition and selection routing.
use super::*;
use alacritty_terminal::{index::Line, term::cell::Flags};
use std::ops::Range;
use unicode_width::UnicodeWidthStr;

fn key_sequence(key: &str, m: Modifiers, app: bool, backspace: Option<u8>) -> Option<Vec<u8>> {
    if m.platform {
        return None;
    }
    let code = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.control);
    let value = match key {
        "enter" | "return" => "\r",
        "escape" => "\x1b",
        "tab" if m.shift => "\x1b[Z",
        "tab" => "\t",
        "backspace" => {
            let byte = backspace.unwrap_or(if m.control { 8 } else { 127 });
            return Some(if m.alt { vec![27, byte] } else { vec![byte] });
        }
        "up" | "down" | "right" | "left" | "home" | "end" | "f1" | "f2" | "f3" | "f4" => {
            let letter = match key {
                "up" => 'A',
                "down" => 'B',
                "right" => 'C',
                "left" => 'D',
                "home" => 'H',
                "end" => 'F',
                "f1" => 'P',
                "f2" => 'Q',
                "f3" => 'R',
                _ => 'S',
            };
            return Some(
                if code != 1 {
                    format!("\x1b[1;{code}{letter}")
                } else if app || key.starts_with('f') {
                    format!("\x1bO{letter}")
                } else {
                    format!("\x1b[{letter}")
                }
                .into_bytes(),
            );
        }
        "insert" | "delete" | "pageup" | "pagedown" | "f5" | "f6" | "f7" | "f8" | "f9" | "f10"
        | "f11" | "f12" => {
            let n = match key {
                "insert" => 2,
                "delete" => 3,
                "pageup" => 5,
                "pagedown" => 6,
                "f5" => 15,
                "f6" => 17,
                "f7" => 18,
                "f8" => 19,
                "f9" => 20,
                "f10" => 21,
                "f11" => 23,
                _ => 24,
            };
            return Some(
                if code == 1 {
                    format!("\x1b[{n}~")
                } else {
                    format!("\x1b[{n};{code}~")
                }
                .into_bytes(),
            );
        }
        _ if m.control => {
            let byte = match key {
                "space" | "@" | "2" => 0,
                "[" | "3" => 27,
                "\\" | "4" => 28,
                "]" | "5" => 29,
                "^" | "6" => 30,
                "_" | "-" | "7" => 31,
                "?" | "8" => 127,
                value if value.len() == 1 && value.as_bytes()[0].is_ascii_alphabetic() => {
                    value.as_bytes()[0] & 31
                }
                _ => return None,
            };
            return Some(if m.alt { vec![27, byte] } else { vec![byte] });
        }
        "space" if m.alt => " ",
        _ if m.alt && key.len() == 1 && m.shift => {
            return Some(vec![27, key.as_bytes()[0].to_ascii_uppercase()]);
        }
        _ if m.alt && key.len() == 1 => key,
        _ => return None,
    };
    let mut out = Vec::new();
    if m.alt {
        out.push(27)
    }
    out.extend_from_slice(value.as_bytes());
    Some(out)
}

fn click_selection(
    term: &Term<Responses>,
    point: GridPoint,
    side: Side,
    count: usize,
    block: bool,
) -> Selection {
    let kind = match count {
        2 => SelectionType::Semantic,
        3.. => SelectionType::Lines,
        _ if block => SelectionType::Block,
        _ => SelectionType::Simple,
    };
    let mut point = point;
    if kind == SelectionType::Semantic
        && point.column.0 > 0
        && term.grid()[point].flags.contains(Flags::WIDE_CHAR_SPACER)
    {
        point.column -= 1;
    }
    let cell = &term.grid()[point];
    // Searching from a separator would span both adjacent words. Keep
    // Alacritty's matching-pair behavior when clicking a bracket.
    if kind == SelectionType::Semantic
        && term.semantic_escape_chars().contains(cell.c)
        && !"()[]{}<>".contains(cell.c)
        && !cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)
    {
        let mut selection = Selection::new(SelectionType::Simple, point, Side::Left);
        selection.include_all();
        return selection;
    }
    Selection::new(kind, point, side)
}

impl Terminal {
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let start = GridPoint::new(self.term.topmost_line(), Column(0));
        let end = GridPoint::new(self.term.bottommost_line(), self.term.last_column());
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        self.term.selection = Some(selection);
        cx.notify();
        if self.copy_on_select {
            self.copy_selection(cx);
        }
    }

    pub fn copy_selection(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.term.selection_to_string().filter(|s| !s.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn read_paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.paste(&text, cx);
        }
    }

    pub(super) fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        let key = e.keystroke.key.to_ascii_lowercase();
        if self.pending_paste.is_some() {
            if key == "escape" {
                self.pending_paste = None;
                cx.notify()
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // Only the native input handler commits composed or printable text.
        let option_text = m.alt
            && !m.control
            && !m.platform
            && (key.len() == 1
                || key == "space"
                || e.keystroke
                    .key_char
                    .as_ref()
                    .is_some_and(|s| s.chars().any(|c| !c.is_control())));
        if !self.marked.is_empty()
            || (option_text && !self.option_as_meta)
            || (e.prefer_character_input && !option_text)
        {
            return;
        }
        let shortcut = (m.platform || (m.control && m.shift)) && !m.alt;
        match key.as_str() {
            "c" if shortcut => self.copy_selection(cx),
            "v" if shortcut => self.read_paste(cx),
            "a" if shortcut => self.select_all(cx),
            "k" if shortcut => self.clear_buffer(cx),
            "pageup" | "pagedown" if m.shift => {
                self.term.scroll_display(if key == "pageup" {
                    Scroll::PageUp
                } else {
                    Scroll::PageDown
                });
                cx.notify();
            }
            _ => {
                let Some(bytes) = key_sequence(
                    &key,
                    m,
                    self.term.mode().contains(TermMode::APP_CURSOR),
                    self.backspace,
                ) else {
                    return;
                };
                self.type_bytes(bytes, cx)
            }
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    fn location(&self, p: Point<Pixels>) -> (usize, usize, Side) {
        let x = f32::from(p.x - self.surface.left()) / self.cell_w;
        let y = f32::from(p.y - self.surface.top()) / self.cell_h;
        let side = if x >= self.term.columns() as f32 || x.fract() >= 0.5 {
            Side::Right
        } else {
            Side::Left
        };
        (
            (x as usize).min(self.term.columns() - 1),
            (y as usize).min(self.term.screen_lines() - 1),
            side,
        )
    }

    fn grid_location(&self, p: Point<Pixels>) -> (GridPoint, Side) {
        let (x, y, side) = self.location(p);
        let point = GridPoint::new(
            Line(y as i32 - self.term.grid().display_offset() as i32),
            Column(x),
        );
        // The two cells of a wide character form one selectable glyph.
        let flags = self.term.grid()[point].flags;
        let side = if flags.contains(Flags::WIDE_CHAR) {
            Side::Left
        } else if flags.contains(Flags::WIDE_CHAR_SPACER) {
            Side::Right
        } else {
            side
        };
        (point, side)
    }

    fn extend_selection(&mut self, position: Point<Pixels>) {
        let (point, side) = self.grid_location(position);
        if let Some(selection) = &mut self.term.selection {
            selection.update(point, side);
        }
    }

    // The div only receives mouse moves inside its hitbox. While dragging,
    // continue selecting history when the pointer rests above/below the grid.
    fn drag_edge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = window.mouse_position();
        if self.viewport.contains(&p) || self.term.selection.is_none() {
            return;
        }
        let distance = if p.y < self.viewport.top() {
            self.viewport.top() - p.y
        } else if p.y > self.viewport.bottom() {
            self.viewport.bottom() - p.y
        } else {
            px(0.)
        };
        if distance != px(0.) {
            let lines = (f32::from(distance) / self.cell_h).clamp(-6., 6.);
            self.term
                .scroll_display(Scroll::Delta((lines.signum() + lines.trunc()) as i32));
        }
        self.extend_selection(p);
        cx.notify();
    }

    fn mouse_mode(&self, m: Modifiers) -> bool {
        !m.shift && self.term.mode().intersects(TermMode::MOUSE_MODE)
    }

    fn report_mouse(&mut self, code: u8, p: Point<Pixels>, m: Modifiers, release: bool) {
        let (x, y, _) = self.location(p);
        let flags = 8 * u8::from(m.alt) + 16 * u8::from(m.control);
        let bytes = if self.term.mode().contains(TermMode::SGR_MOUSE) {
            let suffix = if release { 'm' } else { 'M' };
            format!("\x1b[<{};{};{}{suffix}", code + flags, x + 1, y + 1).into_bytes()
        } else if x < 223 && y < 223 {
            vec![
                27,
                b'[',
                b'M',
                32 + flags + if release { 3 } else { code },
                x as u8 + 33,
                y as u8 + 33,
            ]
        } else {
            return;
        };
        self.send(bytes);
    }

    pub(super) fn press(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        if self.pending_paste.is_some() {
            return;
        }
        if self.mouse_mode(e.modifiers) {
            let button = match e.button {
                MouseButton::Left => 0,
                MouseButton::Middle => 1,
                _ => 2,
            };
            self.mouse_button = Some(button);
            self.last_motion = None;
            self.report_mouse(button, e.position, e.modifiers, false);
        } else if e.button == MouseButton::Left {
            let (point, side) = self.grid_location(e.position);
            self.term.selection = Some(click_selection(
                &self.term,
                point,
                side,
                e.click_count,
                e.modifiers.alt,
            ));
            self.selection_drag = Some(cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                    if this.update_in(cx, Self::drag_edge).is_err() {
                        break;
                    }
                }
            }));
        } else if e.button == MouseButton::Right && self.copy_on_select {
            self.read_paste(cx);
        }
        cx.notify();
    }

    pub(super) fn release(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if e.button == MouseButton::Left && self.selection_drag.take().is_some() {
            if !self.viewport.contains(&e.position) {
                self.extend_selection(e.position);
            }
            if self.copy_on_select {
                self.copy_selection(cx);
            }
            cx.notify();
        }
        if let Some(button) = self.mouse_button
            && matches!(
                (e.button, button),
                (MouseButton::Left, 0) | (MouseButton::Middle, 1) | (MouseButton::Right, 2)
            )
        {
            self.mouse_button = None;
            self.last_motion = None;
            self.report_mouse(button, e.position, e.modifiers, true);
        }
    }

    pub(super) fn motion(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selection_drag.is_some() && e.dragging() {
            self.extend_selection(e.position);
            cx.notify();
        } else if self.mouse_mode(e.modifiers)
            && (self.term.mode().contains(TermMode::MOUSE_MOTION)
                || (self.mouse_button.is_some() && self.term.mode().contains(TermMode::MOUSE_DRAG)))
        {
            let (x, y, _) = self.location(e.position);
            if self.last_motion.replace((x, y)) != Some((x, y)) {
                self.report_mouse(
                    self.mouse_button.unwrap_or(3) + 32,
                    e.position,
                    e.modifiers,
                    false,
                );
            }
        }
    }

    pub(super) fn wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_fraction += f32::from(e.delta.pixel_delta(px(self.cell_h)).y) / self.cell_h;
        let delta = (self.scroll_fraction as i32).clamp(-48, 48);
        self.scroll_fraction = self.scroll_fraction.fract();
        if delta == 0 {
            return;
        }
        if self.mouse_mode(e.modifiers) {
            for _ in 0..delta.unsigned_abs() {
                self.report_mouse(
                    if delta > 0 { 64 } else { 65 },
                    e.position,
                    e.modifiers,
                    false,
                );
            }
        } else if self
            .term
            .mode()
            .contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL)
            && !e.modifiers.shift
        {
            let key = if delta > 0 { "up" } else { "down" };
            if let Some(bytes) = key_sequence(
                key,
                Modifiers::default(),
                self.term.mode().contains(TermMode::APP_CURSOR),
                self.backspace,
            ) {
                self.send(bytes.repeat(delta.unsigned_abs() as usize));
            }
        } else {
            self.term.scroll_display(Scroll::Delta(delta));
            if self.selection_drag.is_some() {
                self.extend_selection(e.position);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

// Native text services count UTF-16 code units. Never slice UTF-8 by that index.
fn utf8_index(s: &str, offset: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > offset {
            return i;
        }
    }
    s.len()
}

impl EntityInputHandler for Terminal {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let start = utf8_index(&self.marked, range.start);
        let end = utf8_index(&self.marked, range.end).max(start);
        *actual = Some(
            self.marked[..start].encode_utf16().count()..self.marked[..end].encode_utf16().count(),
        );
        Some(self.marked[start..end].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.ime_selection.clone(),
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        self.ime_selection = 0..0;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.unwrap_or(0..usize::MAX);
        let start = utf8_index(&self.marked, range.start);
        let end = utf8_index(&self.marked, range.end).max(start);
        let clean: String = text.chars().filter(|ch| !ch.is_control()).collect();
        self.marked.replace_range(start..end, &clean);
        let len = self.marked.encode_utf16().count();
        self.ime_selection = selection
            .map(|r| r.start.min(len)..r.end.min(len))
            .unwrap_or(len..len);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.unmark_text(window, cx);
        if text.contains(['\n', '\r']) {
            Terminal::paste(self, text, cx)
        } else if !text.is_empty() {
            self.type_bytes(text.as_bytes().to_vec(), cx)
        }
    }
    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = item.text() {
            Terminal::paste(self, &text, cx)
        }
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let before = &self.marked[..utf8_index(&self.marked, range.start)];
        let mut origin = self.cursor_position();
        origin.x = (origin.x + px(before.width() as f32 * self.cell_w))
            .min(self.surface.right() - px(self.cell_w));
        Some(Bounds::new(origin, size(px(self.cell_w), px(self.cell_h))))
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.ime_selection.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn select_words_and_wrapped_logical_lines() {
        let (mut term, _) =
            super::super::grid_tests::replay("状态：db-01.local\r\nnext".as_bytes(), 10);
        let mut select = |line, col, clicks| {
            term.selection = Some(click_selection(
                &term,
                GridPoint::new(Line(line), Column(col)),
                Side::Left,
                clicks,
                false,
            ));
            term.selection_to_string().unwrap()
        };
        assert_eq!(select(0, 1, 2), "状态");
        assert_eq!(select(0, 4, 2), "：");
        assert_eq!(select(0, 5, 2), "：");
        assert_eq!(select(1, 1, 2), "db-01.local");
        assert_eq!(select(1, 1, 3), "状态：db-01.local\n");
    }
    #[::core::prelude::v1::test]
    fn unicode_offsets_preserve_surrogates() {
        let s = "中😃A";
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(|i| utf8_index(s, i)),
            [0, 3, 3, 7, 8, 8]
        );
    }
    #[::core::prelude::v1::test]
    fn modifier_and_application_sequences() {
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        assert_eq!(key_sequence("c", ctrl, false, None).unwrap(), vec![3]);
        assert_eq!(
            key_sequence("up", Modifiers::default(), true, None).unwrap(),
            b"\x1bOA"
        );
        assert_eq!(
            key_sequence("left", ctrl, false, None).unwrap(),
            b"\x1b[1;5D"
        );
        assert_eq!(key_sequence("a", Modifiers::default(), false, None), None);
    }
    #[::core::prelude::v1::test]
    fn option_and_host_backspace_modes() {
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        assert_eq!(key_sequence("b", alt, false, None).unwrap(), b"\x1bb");
        assert_eq!(
            key_sequence("backspace", alt, false, Some(8)).unwrap(),
            [27, 8]
        );
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        assert_eq!(key_sequence("backspace", ctrl, false, None).unwrap(), [8]);
        assert_eq!(
            key_sequence("backspace", ctrl, false, Some(127)).unwrap(),
            [127]
        );
    }
    #[::core::prelude::v1::test]
    fn cannot_inject_paste_terminator() {
        assert_eq!(sanitize("abc\x1b[201~\r\nnext\x03"), "abc[201~\nnext");
    }
}
