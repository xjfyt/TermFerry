//! Parse a safe, explicit subset of quick-connect syntax and ssh_config.
//! No expansion, file access, local command execution or credential handling.
use super::Host;
use std::collections::HashSet;
use std::net::Ipv6Addr;

fn port(value: &str) -> Result<u16, String> {
    value
        .parse()
        .ok()
        .filter(|p: &u16| *p > 0 && value.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| "Invalid SSH port (1–65535)".into())
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.len() <= 255
        && s.chars().all(|c| c.is_alphanumeric() || "-._".contains(c))
}

/// Accept a DNS name, IP literal, user@host, ssh://user@host:port, or ssh -p PORT user@host.
pub fn parse_target(input: &str) -> Result<Host, String> {
    let mut args = input.split_whitespace().peekable();
    if args.peek() == Some(&"ssh") {
        args.next();
    }
    let mut selected_port = None;
    let mut user = None;
    let mut dest = None;
    while let Some(a) = args.next() {
        match a {
            "-p" if selected_port.is_none() => {
                selected_port = Some(port(args.next().ok_or("Missing port")?)?)
            }
            "-l" if user.is_none() => user = Some(args.next().ok_or("Missing username")?),
            _ if a.starts_with("-p") && selected_port.is_none() => {
                selected_port = Some(port(&a[2..])?)
            }
            _ if !a.starts_with('-') && dest.is_none() => dest = Some(a),
            _ => return Err("Use ssh [-p port] [user@]host".into()),
        }
    }
    let dest = dest.ok_or("Missing host")?;
    let dest = dest.strip_prefix("ssh://").unwrap_or(dest);
    let host = if let Some((name, h)) = dest.split_once('@') {
        if user.replace(name).is_some() {
            return Err("Duplicate username".into());
        }
        h
    } else {
        dest
    };
    if user.is_some_and(|s| !valid_name(s)) {
        return Err("Invalid username".into());
    }
    let (addr, extra_port) = if let Some(rest) = host.strip_prefix('[') {
        let (ip, tail) = rest.split_once(']').ok_or("Invalid IPv6 literal")?;
        ip.parse::<Ipv6Addr>().map_err(|_| "Invalid IPv6 literal")?;
        (
            ip,
            if tail.is_empty() {
                None
            } else {
                Some(port(tail.strip_prefix(':').ok_or("Invalid port")?)?)
            },
        )
    } else if host.parse::<Ipv6Addr>().is_ok() {
        (host, None)
    } else {
        let (h, p) = match host.split_once(':') {
            Some((h, p)) => (h, Some(port(p)?)),
            None => (host, None),
        };
        if !valid_name(h) {
            return Err("Invalid host".into());
        }
        (h, p)
    };
    if extra_port.is_some() && selected_port.is_some() {
        return Err("Duplicate port".into());
    }
    Ok(Host {
        host: addr.to_string(),
        port: extra_port.or(selected_port).unwrap_or(22),
        username: user.unwrap_or_default().into(),
        ..Host::default()
    })
}

#[derive(Default)]
pub struct ImportReport {
    pub hosts: Vec<Host>,
    pub key_paths: Vec<Option<String>>,
    pub warnings: Vec<String>,
}

#[derive(Default)]
struct Entry {
    names: Vec<String>,
    addr: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    key: Option<String>,
    invalid: bool,
}
impl Entry {
    fn finish(self, out: &mut ImportReport, seen: &mut HashSet<String>) {
        if self.invalid {
            return;
        }
        for name in self.names {
            if !seen.insert(name.to_lowercase()) {
                out.warnings.push(format!("Duplicate Host: {name}"));
                continue;
            }
            out.hosts.push(Host {
                host: self.addr.clone().unwrap_or_else(|| name.clone()),
                label: name,
                username: self.user.clone().unwrap_or_default(),
                port: self.port.unwrap_or(22),
                ..Host::default()
            });
            out.key_paths.push(self.key.clone());
        }
    }
}

fn split_values(line: &str) -> Option<Vec<String>> {
    let mut quote = false;
    let mut fields = Vec::new();
    let mut value = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '#' if !quote => break,
            '"' => quote = !quote,
            '\\' if chars.peek().is_some_and(|c| matches!(c, '"' | '#' | ' ')) => {
                value.push(chars.next()?)
            }
            _ if !quote && c.is_whitespace() => {
                if !value.is_empty() {
                    fields.push(std::mem::take(&mut value))
                }
            }
            _ => value.push(c),
        }
    }
    if quote {
        return None;
    }
    if !value.is_empty() {
        fields.push(value)
    }
    Some(fields)
}

/// Only literal Host blocks are imported. Invalid routing fields cause the entire block to be skipped.
pub fn import_ssh_config(input: &str) -> ImportReport {
    let mut out = ImportReport::default();
    let mut entry = Entry::default();
    let mut seen = HashSet::new();
    for (index, line) in input.lines().enumerate() {
        let n = index + 1;
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, rest) = line.split_at(
            line.find(|c: char| c.is_whitespace() || c == '=')
                .unwrap_or(line.len()),
        );
        let key = key.to_ascii_lowercase();
        let values = split_values(rest.trim_start().trim_start_matches('=').trim_start())
            .unwrap_or_default();
        if matches!(key.as_str(), "host" | "match") {
            std::mem::take(&mut entry).finish(&mut out, &mut seen);
            if key == "match" || values.is_empty() {
                out.warnings.push(format!("L{n}: unsupported block"));
                continue;
            }
            if values.iter().any(|s| s.starts_with('!')) {
                out.warnings.push(format!("L{n}: negated pattern skipped"));
                continue;
            }
            for v in values {
                if valid_name(&v) || v.parse::<Ipv6Addr>().is_ok() {
                    entry.names.push(v)
                } else {
                    out.warnings.push(format!("L{n}: unsupported host pattern"))
                }
            }
            continue;
        }
        if entry.names.is_empty() {
            out.warnings.push(format!("L{n}: outside literal Host"));
            continue;
        }
        let value = values.first().map(String::as_str).unwrap_or("");
        match key.as_str() {
            "hostname"
                if values.len() == 1
                    && (valid_name(value) || value.parse::<Ipv6Addr>().is_ok()) =>
            {
                entry.addr.get_or_insert_with(|| value.to_owned());
            }
            "user" if values.len() == 1 && valid_name(value) => {
                entry.user.get_or_insert_with(|| value.to_owned());
            }
            "port" if values.len() == 1 && port(value).is_ok() => {
                entry.port.get_or_insert(port(value).unwrap());
            }
            "identityfile" if values.len() == 1 && !value.contains(['%', '$', '\0']) => {
                if entry.key.is_none() && value != "none" {
                    entry.key = Some(value.into());
                }
            }
            "hostname" | "user" | "port" | "proxyjump" | "proxycommand" => {
                entry.invalid = true;
                out.warnings
                    .push(format!("L{n}: unsafe or unsupported route, Host skipped"));
            }
            _ => out.warnings.push(format!("L{n}: directive skipped")),
        }
    }
    entry.finish(&mut out, &mut seen);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quick_connect() {
        for s in [
            "ssh -p 2202 dev@host",
            "ssh -l dev host:2202",
            "ssh://dev@host:2202",
        ] {
            let h = parse_target(s).unwrap();
            assert_eq!(
                (h.username.as_str(), h.host.as_str(), h.port),
                ("dev", "host", 2202)
            );
        }
        assert_eq!(parse_target("ssh dev@[::1]:2222").unwrap().port, 2222);
        assert_eq!(parse_target("::1").unwrap().host, "::1");
        for s in [
            "",
            "ssh",
            "a b",
            "x:0",
            "-F config",
            "me:p@x",
            "x:65536",
            "a@b@c",
            "ssh -p22 x:33",
            "a;echo",
        ] {
            assert!(parse_target(s).is_err(), "{s}");
        }
    }
    #[test]
    fn safe_subset() {
        let report = import_ssh_config(
            "Host dev build\nHostName=example.org\nPort 2200\nUser dev\nIdentityFile \"~/test dir/key\" # key\nHost *\n Port 21\nHost blocked\nProxyCommand echo abc\nHost other\nPort 70000\nHost simple\n  Include ignored\nHost dev",
        );
        assert_eq!(report.hosts.len(), 3);
        assert_eq!(report.hosts[0].port, 2200);
        assert_eq!(report.key_paths[1].as_deref(), Some("~/test dir/key"));
        assert_eq!(report.hosts[2].port, 22);
        assert!(!report.warnings.is_empty());
    }
}
