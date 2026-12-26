use super::{ClipboardItem, Cx, Data, Desktop, Host, Overlay, Record};
use std::net::Ipv6Addr;

#[derive(Debug, PartialEq)]
enum ConfigError {
    RequiresRouteOrCommand,
    Username,
    Address,
    Alias,
}

// Match the literal subset accepted by both importers. The Rust parser limits
// bytes, while the mobile editor also limits UTF-16 code units.
fn literal(value: &str, limit: usize, allow_ipv6: bool) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value.len() <= 255
        && value.encode_utf16().count() <= limit
        && (value
            .chars()
            .all(|c| c.is_alphanumeric() || "-._".contains(c))
            || (allow_ipv6 && value.parse::<Ipv6Addr>().is_ok()))
}

// Export only explicit fields on the selected host. Never look up the linked
// identity, even if it would supply a missing username during authentication.
fn ssh_config(host: &Host) -> Result<String, ConfigError> {
    if host.jump_id.is_some() || host.startup_snippet_id.is_some() {
        return Err(ConfigError::RequiresRouteOrCommand);
    }
    if !literal(&host.username, 128, false) {
        return Err(ConfigError::Username);
    }
    // Mobile normalizes hostnames before indexing. Some Unicode characters
    // expand on case conversion, so the normalized form must fit as well.
    if host.port == 0
        || !literal(&host.host, 253, true)
        || !literal(&host.host.to_lowercase(), 253, true)
    {
        return Err(ConfigError::Address);
    }
    let alias = if host.label.is_empty() {
        &host.host
    } else {
        &host.label
    };
    if !literal(alias, 96, true) {
        return Err(ConfigError::Alias);
    }
    Ok(format!(
        "Host {alias}\n    HostName {}\n    User {}\n    Port {}\n",
        host.host, host.username, host.port
    ))
}

impl Desktop {
    pub(super) fn copy_ssh_config(&mut self, id: &str, cx: &mut Cx) {
        let Some(Record {
            data: Data::Host(host),
            ..
        }) = self.records.iter().find(|r| r.id == id)
        else {
            return;
        };
        match ssh_config(host) {
            Ok(config) => cx.write_to_clipboard(ClipboardItem::new_string(config)),
            Err(error) => {
                let message = match error {
                    ConfigError::RequiresRouteOrCommand => self.t(
                        "仅支持复制未设置跳板机和启动片段的直连主机。",
                        "Copy requires a direct host without a jump host or startup snippet.",
                    ),
                    ConfigError::Username => self.t(
                        "请在主机中填写有效的 SSH 用户名。复制配置时不会读取关联身份。",
                        "Enter a valid SSH username on the host. Copying does not read linked identities.",
                    ),
                    ConfigError::Address => self.t(
                        "请检查主机地址和 SSH 端口。",
                        "Check the host address and SSH port.",
                    ),
                    ConfigError::Alias => self.t(
                        "请使用简短的主机名称，可包含字母、汉字、数字、点、下划线和非开头的连字符。",
                        "Use a short host name with letters, numbers, dots, underscores or non-leading hyphens.",
                    ),
                };
                self.overlay = Overlay::Error(message.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Host {
        Host {
            label: "开发机".into(),
            host: "2001:db8::5".into(),
            port: 2222,
            username: "demo".into(),
            identity_id: Some("fixture-id".into()),
            group_id: Some("fixture-group".into()),
            note: "fixture-note".into(),
            tags: vec!["fixture-tag".into()],
            ..Host::default()
        }
    }

    #[test]
    fn copies_only_the_four_fields_and_round_trips_through_desktop() {
        let config = ssh_config(&sample()).unwrap();
        assert_eq!(
            config,
            "Host 开发机\n    HostName 2001:db8::5\n    User demo\n    Port 2222\n"
        );
        let report = termferry_model::import_ssh_config(&config);
        assert!(report.warnings.is_empty());
        assert_eq!(report.key_paths, [None]);
        assert_eq!(
            report.hosts,
            [Host {
                label: "开发机".into(),
                host: "2001:db8::5".into(),
                port: 2222,
                username: "demo".into(),
                ..Host::default()
            }]
        );
        let host = Host {
            label: String::new(),
            host: "demo.example".into(),
            ..sample()
        };
        assert!(
            ssh_config(&host)
                .unwrap()
                .starts_with("Host demo.example\n")
        );
    }

    #[test]
    fn rejects_unsafe_tokens_and_nonportable_hosts() {
        use ConfigError::*;

        fn rejected(reason: ConfigError, edit: impl FnOnce(&mut Host)) {
            let mut host = sample();
            edit(&mut host);
            assert_eq!(ssh_config(&host), Err(reason));
        }
        for value in [
            "*",
            "-x",
            "host name",
            "demo\nHost other",
            "a#b",
            "%h",
            "a\u{202e}b",
        ] {
            rejected(Alias, |h| h.label = value.into());
            rejected(Address, |h| h.host = value.into());
            rejected(Username, |h| h.username = value.into());
        }
        rejected(Alias, |h| h.label = "a".repeat(97));
        rejected(Alias, |h| h.label = "名".repeat(86));
        rejected(Address, |h| h.host = "a".repeat(254));
        rejected(Address, |h| h.host = "İ.example".into());
        rejected(Username, |h| h.username.clear());
        rejected(Username, |h| h.username = "a".repeat(129));
        rejected(Address, |h| h.port = 0);
        rejected(RequiresRouteOrCommand, |h| h.jump_id = Some("jump".into()));
        rejected(RequiresRouteOrCommand, |h| {
            h.startup_snippet_id = Some("startup".into())
        });
    }
}
