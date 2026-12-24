//! Passive observer of SSH output. Prefer structured reports. Never send probes.
//! Any program on the PTY can emit these sequences, including a nested shell.
const OSC7: &[u8] = b"7;";
const ITERM: &[u8] = b"1337;CurrentDir=";
const MAX_PATH: usize = 4096;
// Allow percent-encoding every path byte, plus the URI and hostname.
const MAX_REPORT: usize = MAX_PATH * 3 + 512;

#[derive(Default)]
pub(super) struct Tracker {
    pub(super) path: Option<String>,
    pub(super) revision: u64,
    explicit: bool,
    state: State,
    report: Vec<u8>,
}

#[derive(Default, Clone, Copy)]
enum State {
    #[default]
    Ground,
    Escape,
    Osc,
    OscEscape,
    IgnoreOsc,
    Opaque,
    OpaqueEscape,
}

impl Tracker {
    pub(super) fn advance(&mut self, mut bytes: &[u8]) {
        use State::*;
        while let Some((&byte, rest)) = bytes.split_first() {
            bytes = rest;
            self.state = match (self.state, byte) {
                (_, 0x18 | 0x1a) => Ground, // CAN, SUB
                (Ground, 0x1b) => Escape,
                (Ground, _) => {
                    let Some(i) = rest.iter().position(|&b| b == 0x1b) else {
                        return;
                    };
                    bytes = &rest[i + 1..];
                    Escape
                }
                (Escape | OscEscape, b']') => {
                    self.report.clear();
                    Osc
                }
                // Do not interpret an OSC embedded in graphics or DCS payloads.
                (Escape | OscEscape, b'P' | b'X' | b'^' | b'_') => Opaque,
                (Opaque | OpaqueEscape, 0x1b) => OpaqueEscape,
                (OpaqueEscape, b'\\') => Ground,
                (Opaque | OpaqueEscape, _) => Opaque,
                (Osc, 7) | (OscEscape, b'\\') => {
                    self.finish();
                    Ground
                }
                (Osc, 0x1b) => OscEscape,
                (IgnoreOsc, 7) => Ground,
                (_, 0x1b) => Escape,
                (Escape | OscEscape, _) => Ground,
                (IgnoreOsc, _) => IgnoreOsc,
                (Osc, 0..=31 | 127) => IgnoreOsc,
                (Osc, _) if self.report.len() >= MAX_REPORT => IgnoreOsc,
                (Osc, _) => {
                    self.report.push(byte);
                    // Skip titles, clipboard payloads and other OSC codes early.
                    if self.report.len() <= ITERM.len()
                        && !self.report.starts_with(OSC7)
                        && !OSC7.starts_with(&self.report)
                        && !ITERM.starts_with(&self.report)
                    {
                        IgnoreOsc
                    } else {
                        Osc
                    }
                }
            };
        }
    }

    fn finish(&mut self) {
        if let Some(path) = parse_report(&self.report) {
            self.explicit = true;
            self.set(path);
        }
    }

    // Read the completed prompt from the rendered grid, after ANSI, edits
    // and split UTF-8 have been applied. Never guess from typed commands.
    pub(super) fn observe_prompt(&mut self, term: &super::Term<super::Responses>) {
        use super::{Column, Dimensions, GridPoint, TermMode};
        use alacritty_terminal::term::cell::Flags;
        if self.explicit || term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let grid = term.grid();
        let mut end = grid.cursor.point;
        if end.column.0 < 2 || grid[end].c != ' ' {
            return;
        }
        end.column.0 -= 1;
        if grid[end].c != ' ' {
            return;
        }
        end.column.0 -= 1;
        if !matches!(grid[end].c, '#' | '$' | '%') {
            return;
        }
        let mut first = end.line;
        while first > grid.topmost_line()
            && grid[first - 1i32][grid.last_column()]
                .flags
                .contains(Flags::WRAPLINE)
        {
            first -= 1i32;
            if (end.line - first).0 as usize * grid.columns() > MAX_PATH + 512 {
                return;
            }
        }
        let line = term.bounds_to_string(GridPoint::new(first, Column(0)), end);
        if let Some(path) = prompt_path(&line) {
            self.set(path.to_owned());
        }
    }

    fn set(&mut self, path: String) {
        if self.path.as_ref() != Some(&path) {
            self.path = Some(path);
            self.revision = self.revision.saturating_add(1);
        }
    }
}

fn prompt_path(line: &str) -> Option<&str> {
    let line = line.strip_suffix(['#', '$', '%'])?;
    let line = line
        .strip_suffix(']')
        .and_then(|s| s.strip_prefix('['))
        .unwrap_or(line);
    let (login, path) = line.split_once(':').or_else(|| line.split_once(' '))?;
    let (user, host) = login.split_once('@')?;
    if [user, host]
        .iter()
        .any(|s| s.is_empty() || !s.chars().all(|c| c.is_alphanumeric() || "._-".contains(c)))
    {
        return None;
    }
    let absolute = path.strip_prefix('~').unwrap_or(path);
    (path == "~" || valid_absolute(absolute)).then_some(path)
}

fn parse_report(report: &[u8]) -> Option<String> {
    // CurrentDir and plain absolute OSC 7 paths are literal, including '%'.
    let path = if let Some(raw) = report.strip_prefix(ITERM) {
        str::from_utf8(raw).ok()?.to_owned()
    } else {
        let value = str::from_utf8(report.strip_prefix(OSC7)?).ok()?;
        if let Some(uri) = value.strip_prefix("file:") {
            decode_file_path(uri)?
        } else {
            value.to_owned()
        }
    };
    valid_absolute(&path).then_some(path)
}

fn valid_absolute(path: &str) -> bool {
    !(path.len() > MAX_PATH
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.split('/').any(|s| matches!(s, "." | ".."))
        || path.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }))
}

fn decode_file_path(uri: &str) -> Option<String> {
    // A reported hostname is metadata, never a new connection target.
    let path = if let Some(remote) = uri.strip_prefix("//") {
        let (authority, path) = remote.split_at(remote.find('/')?);
        if authority.len() > 255
            || !authority.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'[' | b']' | b':')
            })
        {
            return None;
        }
        path
    } else {
        uri
    };
    if !path.starts_with('/') || path.contains(['?', '#']) {
        return None;
    }
    let mut decoded = Vec::with_capacity(path.len().min(MAX_PATH));
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        if decoded.len() == MAX_PATH {
            return None;
        }
        decoded.push(if byte == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            byte
        });
    }
    String::from_utf8(decoded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_prompt_follows_confirmed_directory_only() {
        let mut tracker = Tracker::default();
        for (line, expected) in [
            ("root@lab:~# ", "~"),
            ("root@lab:~# cd /\r\nroot@lab:/# ", "/"),
            (
                "root@lab:/# cd /bad\r\nno such directory\r\nroot@lab:/# ",
                "/",
            ),
            ("\x1b[32mroot@lab\x1b[0m:/home# ", "/home"),
            ("dev@lab:~/工作 目录$ ", "~/工作 目录"),
            ("dev@lab:~/工作 目录$ cd /bad", "~/工作 目录"),
            ("[dev@lab /var]$ ", "/var"),
            ("\x1b[?1049hdev@lab:/tmp$ ", "/var"),
            ("dev@lab:/../tmp$ ", "/var"),
        ] {
            let (term, _) = super::super::grid_tests::replay(line.as_bytes(), 60);
            tracker.observe_prompt(&term);
            assert_eq!(tracker.path.as_deref(), Some(expected), "{line}");
        }
        tracker.advance(b"\x1b]7;/actual\x07");
        tracker.observe_prompt(&super::super::grid_tests::replay(b"root@lab:/tmp# ", 40).0);
        assert_eq!(tracker.path.as_deref(), Some("/actual"));
    }

    #[test]
    fn report_survives_every_packet_boundary() {
        for (stream, path) in [
            (
                "\x1b[32muser\x1b[0m\x1b]7;file://dev.example.org/a%20b/%E4%B8%AD+%23\x1b\\$ ",
                "/a b/中+#",
            ),
            ("\x1b]7;file:///foo%2520bar\x07", "/foo%20bar"),
            ("\x1b]7;file:/home/user\x07", "/home/user"),
            ("\x1b]7;/project/100%20\x07", "/project/100%20"),
            ("\x1b]1337;CurrentDir=/目录/a;b%20\x1b\\", "/目录/a;b%20"),
        ] {
            let bytes = stream.as_bytes();
            for split in 0..=bytes.len() {
                let mut tracker = Tracker::default();
                tracker.advance(&bytes[..split]);
                tracker.advance(&bytes[split..]);
                assert_eq!(tracker.path.as_deref(), Some(path));
                assert_eq!(tracker.revision, 1);
            }
        }
    }

    #[test]
    fn commit_only_completed_changes() {
        let mut tracker = Tracker::default();
        tracker.advance(b"$ cd /home\r\n\x1b]0;user@host:/home\x07\x1b]7;file:///\x1b");
        assert_eq!(tracker.path, None);
        assert_eq!(tracker.revision, 0);
        tracker.advance(b"\\\x1b]1337;CurrentDir=/\x07");
        assert_eq!(tracker.path.as_deref(), Some("/"));
        assert_eq!(tracker.revision, 1);
        tracker.advance(b"\x1b]7;/home\x07\x1b]7;file://host/tmp\x07");
        assert_eq!(tracker.path.as_deref(), Some("/tmp"));
        assert_eq!(tracker.revision, 3);
    }

    #[test]
    fn malformed_reports_do_not_replace_valid_path() {
        let mut tracker = Tracker::default();
        tracker.advance(b"\x1b]7;/safe\x07");
        for report in [
            "1337;CurrentDir=relative",
            "1337;CurrentDir=//host/share",
            "1337;CurrentDir=/a\rhidden",
            "7;~",
            "7;https://example.org/",
            "7;file://host",
            "7;file://user@host/path",
            "7;file:///tmp?a",
            "7;file:///tmp#fragment",
            "7;file:///a/%2e%2E/b",
            "7;file:///a%0Ab",
            "7;file:///a%00",
            "7;file:///a%1b",
            "7;file:///a%C2%9B",
            "7;file:///a%E2%80%AE",
            "7;file:///a%ff",
            "7;file:///a%0",
            "7;file:///a%GG",
        ] {
            tracker.advance(format!("\x1b]{report}\x07").as_bytes());
        }
        tracker.advance(b"\x1b]7;/bad\xff\x07\x1b]7;/aborted\x18\x07\x1b]7;/cancel\x1a\x07");
        tracker.advance(b"\x1bPdata\x1b]7;/nested\x07\x1b\\");
        assert_eq!(tracker.path.as_deref(), Some("/safe"));
        assert_eq!(tracker.revision, 1);
    }

    #[test]
    fn bounded_reports_recover_after_overflow() {
        let mut tracker = Tracker::default();
        for len in [MAX_PATH, MAX_REPORT * 2] {
            tracker.advance(b"\x1b]7;file:///");
            tracker.advance(&vec![b'a'; len]);
            tracker.advance(b"\x1b\\");
            assert!(tracker.report.len() <= MAX_REPORT);
            assert_eq!(tracker.path, None);
        }
        let stream = format!("\x1b]7;file:///{}\x07", "%61".repeat(MAX_PATH - 1));
        for byte in stream.as_bytes() {
            tracker.advance(std::slice::from_ref(byte));
        }
        assert_eq!(tracker.path.as_deref().map(str::len), Some(MAX_PATH));
        assert_eq!(tracker.revision, 1);
    }
}
