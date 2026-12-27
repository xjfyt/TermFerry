//! Mirror ui/src/model.ts at the native write boundary. Remote entries that
//! cannot round-trip through that model are deliberately absent from the diff.
use super::{MobileHost, MobileSnippet, Profile, Unsupported};
use anyhow::{Result, ensure};
use regex::Regex;
use std::{collections::BTreeSet, net::Ipv6Addr, sync::LazyLock};

fn printable(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub(super) fn clean(value: &str, max: usize) -> bool {
    value.encode_utf16().count() <= max && value.chars().all(printable)
}

pub(super) fn note(value: &str) -> bool {
    value.encode_utf16().count() <= 4096
        && value
            .chars()
            .all(|c| printable(c) || matches!(c, '\r' | '\n' | '\t'))
}

pub(super) fn tags(tags: &[String]) -> bool {
    tags.len() <= 64 && tags.iter().all(|tag| display_label(tag, 96))
}

fn blank(value: &str) -> bool {
    // WebView's String.trim() treats a byte-order mark as whitespace too.
    value.chars().all(|c| c.is_whitespace() || c == '\u{feff}')
}

pub(super) fn display_label(value: &str, max: usize) -> bool {
    clean(value, max) && !blank(value)
}

pub(super) fn safe_alias(value: &str) -> bool {
    display_label(value, 96)
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || " .-_·()[]（）【】".contains(c))
}

pub(super) fn normalized(host: &str) -> Option<String> {
    static DNS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{M}\p{N}._-]+$").unwrap());
    if host.contains(':') {
        let bare = host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(host);
        let ip = bare.parse::<Ipv6Addr>().ok()?;
        // URL.hostname formats IPv4-mapped addresses as hexadecimal groups.
        return Some(if ip.to_ipv4_mapped().is_some() {
            format!("::ffff:{:x}:{:x}", ip.segments()[6], ip.segments()[7])
        } else {
            ip.to_string()
        });
    }
    let host = host.to_lowercase();
    (clean(&host, 253) && DNS.is_match(&host)).then_some(host)
}

pub(super) fn endpoint(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

impl MobileHost {
    pub(super) fn endpoint(&self) -> String {
        endpoint(&self.host, self.port)
    }
    pub(super) fn check(&self) -> Result<(), Unsupported> {
        if self.port == 0 {
            return Err(Unsupported::Port);
        }
        if !self.username.is_empty() && !display_label(&self.username, 128) {
            return Err(Unsupported::Username);
        }
        if !clean(&self.label, 96) || !clean(&self.group, 64) {
            return Err(Unsupported::Label);
        }
        if normalized(&self.host).as_deref() != Some(self.host.as_str()) {
            return Err(Unsupported::Address);
        }
        Ok(())
    }
}

impl MobileSnippet {
    pub(super) fn valid(&self) -> bool {
        clean(&self.name, 96)
            && !blank(&self.name)
            && clean(&self.command, 4096)
            && !blank(&self.command)
            && !self
                .command
                .contains(['\u{2028}', '\u{2029}', '\u{200e}', '\u{200f}', '\u{061c}'])
    }
}

pub(super) fn jump(key: &str) -> Option<&str> {
    key.strip_prefix("via/")?.split_once('/').map(|(id, _)| id)
}

fn valid_pin(key: &str, fingerprint: &str, direct: &BTreeSet<&str>) -> bool {
    let Some(digest) = fingerprint.strip_prefix("SHA256:") else {
        return false;
    };
    if digest.len() != 43
        || !digest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
    {
        return false;
    }
    let addr = if let Some(route) = key.strip_prefix("via/") {
        let Some((id, addr)) = route.split_once('/') else {
            return false;
        };
        if !direct.contains(id) {
            return false;
        }
        addr
    } else {
        key
    };
    let Some((host, port)) = addr.rsplit_once(':') else {
        return false;
    };
    let host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    let (Some(host), Ok(port)) = (normalized(host), port.parse::<u16>()) else {
        return false;
    };
    port > 0 && endpoint(&host, port) == addr
}

impl Profile {
    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1
                && (10..=28).contains(&self.font)
                && matches!(self.language.as_str(), "system" | "zh" | "en"),
            "Invalid profile"
        );
        let mut all = BTreeSet::new();
        let mut direct = BTreeSet::new();
        for h in &self.hosts {
            ensure!(h.check().is_ok() && all.insert(&h.id), "Invalid host");
            if h.jump_id.is_none() {
                direct.insert(h.id.as_str());
            }
        }
        for h in &self.hosts {
            if let Some(id) = &h.jump_id {
                ensure!(direct.contains(id.as_str()), "Invalid jump");
            }
        }
        let mut seen = BTreeSet::new();
        ensure!(
            self.resume.len() <= 8
                && self
                    .resume
                    .iter()
                    .all(|id| all.contains(id) && seen.insert(id)),
            "Invalid recent hosts"
        );
        for s in &self.snippets {
            ensure!(s.valid() && all.insert(&s.id), "Invalid snippet");
        }
        for (key, fp) in &self.pins {
            ensure!(valid_pin(key, fp, &direct), "Invalid fingerprint");
        }
        Ok(())
    }
}
