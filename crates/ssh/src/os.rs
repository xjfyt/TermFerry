//! Best-effort, display-only OS hints for an already authenticated peer.
//! Never interpret a peer-controlled string as a command, path or resource ID.
use std::time::Duration;

use russh::ChannelMsg;
use tokio::time::timeout;

use crate::{Session, channels::PendingChannel};

const LIMIT: usize = 1024;
const DEADLINE: Duration = Duration::from_secs(3);
const COMMAND: &str = "uname -s; if [ -r /etc/os-release ]; then grep '^ID=' /etc/os-release; elif [ -r /usr/lib/os-release ]; then grep '^ID=' /usr/lib/os-release; elif [ -x /system/bin/getprop ]; then echo ID=android; fi";

pub(crate) fn banner(id: &[u8]) -> Option<&'static str> {
    let id = std::str::from_utf8(id.get(..id.len().min(255))?)
        .ok()?
        .to_ascii_lowercase();
    let parts = id.split(|c: char| !c.is_ascii_alphanumeric());
    parts.filter_map(family).next()
}

fn family(id: &str) -> Option<&'static str> {
    Some(match id {
        "ubuntu" => "ubuntu",
        "debian" => "debian",
        "centos" => "centos",
        "fedora" => "fedora",
        "rocky" => "rocky",
        "almalinux" | "alma" => "alma",
        "rhel" | "redhat" => "rhel",
        "alpine" => "alpine",
        "arch" | "archlinux" => "arch",
        "suse" | "sles" | "opensuse" | "opensuse-leap" | "opensuse-tumbleweed" => "suse",
        "darwin" | "macos" => "macos",
        "windows" | "windows_nt" => "windows",
        "freebsd" => "freebsd",
        "openbsd" => "openbsd",
        "android" => "android",
        "raspbian" => "raspbian",
        _ => return None,
    })
}

fn parse(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() > LIMIT {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?.to_ascii_lowercase();
    let mut lines = text.lines();
    let kernel = lines.next()?.trim();
    if kernel == "linux" {
        for line in lines {
            if let Some(name) = line.trim().strip_prefix("id=")
                && let Some(os) = family(name.trim().trim_matches(['\'', '"']))
            {
                return Some(os);
            }
        }
        return Some("linux");
    }
    if kernel.starts_with("cygwin_nt-")
        || kernel.starts_with("mingw64_nt-")
        || kernel.starts_with("msys_nt-")
    {
        return Some("windows");
    }
    family(kernel)
}

impl Session {
    /// Cache the first result (including unknown) on this connection. An
    /// unavailable exec subsystem must not cause the interactive shell to fail.
    pub async fn detect_os(&self) -> Option<String> {
        let os = self
            .0
            .os
            .get_or_init(|| async {
                if let Some(os) = self.0.os_hint {
                    return Some(os);
                }
                timeout(DEADLINE, self.read_os()).await.ok().flatten()
            })
            .await;
        (*os).map(str::to_owned)
    }

    async fn read_os(&self) -> Option<&'static str> {
        let mut pending = PendingChannel(Some(self.0.transport.channel_open_session().await.ok()?));
        let ch = pending.0.as_mut()?;
        ch.exec(true, COMMAND.as_bytes()).await.ok()?;
        let mut output = Vec::with_capacity(128);
        let mut seen = 0;
        let mut accepted = false;
        // Also bound empty and control packets from a misbehaving peer.
        for _ in 0..64 {
            match ch.wait().await? {
                ChannelMsg::Success => accepted = true,
                ChannelMsg::Data { data } => {
                    seen += data.len();
                    if seen > LIMIT {
                        return None;
                    }
                    output.extend_from_slice(&data);
                }
                ChannelMsg::ExtendedData { data, .. } => {
                    seen += data.len();
                    if seen > LIMIT {
                        return None;
                    }
                }
                ChannelMsg::Failure | ChannelMsg::ExitSignal { .. } => return None,
                ChannelMsg::Eof | ChannelMsg::Close => {
                    return if accepted { parse(&output) } else { None };
                }
                _ => {}
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_banners_and_unknown_fallback() {
        assert_eq!(banner(b"SSH-2.0-OpenSSH_for_Windows_9.5"), Some("windows"));
        assert_eq!(
            banner(b"SSH-2.0-OpenSSH_8.9p1 Ubuntu-3ubuntu0.10"),
            Some("ubuntu")
        );
        assert_eq!(banner(b"SSH-2.0-OpenSSH_9.4p1"), None);
        assert_eq!(banner(b"SSH-2.0-OpenSSH_9.4p1 notdebian"), None);
    }

    #[test]
    fn parses_fixed_output_without_interpreting_shell_text() {
        assert_eq!(parse(b"Linux\nID=\"opensuse-leap\"\n"), Some("suse"));
        assert_eq!(parse(b"Linux\r\nID='almalinux'\r\n"), Some("alma"));
        assert_eq!(parse(b"Linux\nID=unknown\n"), Some("linux"));
        assert_eq!(parse(b"Darwin\n"), Some("macos"));
        assert_eq!(parse(b"CYGWIN_NT-10.0"), Some("windows"));
        assert_eq!(parse(b"Linux\nID=$(x)\n"), Some("linux"));
        assert_eq!(parse(b"not a system\n"), None);
        assert_eq!(parse(&[b'A'; LIMIT + 1]), None);
    }
}
