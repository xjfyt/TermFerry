//! A deployment operator grants an exact SSH route. User input can select
//! one of these routes, never supply a socket address or a key file.
use anyhow::{Result, ensure};
use serde::Deserialize;
use std::{
    net::{IpAddr, SocketAddr},
    path::PathBuf,
};
use termferry_ssh::{Auth, Config};
use termferry_web::Target;
use tokio::fs;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    identity: String,
    host: String,
    address: IpAddr,
    port: u16,
    username: String,
    fingerprint: String,
    key_file: PathBuf,
    passphrase_file: Option<PathBuf>,
}

/// Shared by operator-pinned routes and every address returned for a managed
/// route. RFC 1918 and ordinary IPv6 private networks are valid SSH targets.
pub(crate) fn permitted(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => !matches!(
            ip.octets(),
            [0 | 127 | 224..=255, ..]
                | [100, 64..=127, ..] // shared space, including cloud metadata
                | [168, 63, 129, 16]
                | [169, 254, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(ip) => {
            // Exclude metadata endpoints from ULA. Neither IPv4-mapped nor
            // link-local, NAT64, multicast or transition addresses qualify.
            let [a, b, ..] = ip.segments();
            if (0xfc00..=0xfdff).contains(&a) {
                return !matches!((a, b), (0xfd00, 0xec2) | (0xfd20, 0xce));
            }
            (0x2000..=0x3fff).contains(&a)
                && !matches!(
                    (a, b),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}

impl Route {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            permitted(self.address) && self.port > 0,
            "forbidden gateway destination"
        );
        ensure!(
            self.key_file.is_absolute() && self.key_file.is_file(),
            "gateway key file unavailable"
        );
        if let Some(p) = &self.passphrase_file {
            ensure!(
                p.is_absolute() && p.is_file(),
                "passphrase file unavailable"
            );
        }
        if let Ok(ip) = self.host.parse::<IpAddr>() {
            ensure!(ip == self.address, "literal host must match pinned address");
        }
        Ok(())
    }

    pub fn matches(&self, target: &Target) -> bool {
        target.valid()
            && self.host.eq_ignore_ascii_case(&target.host)
            && i32::from(self.port) == target.port
            && self.username == target.username
            && self.identity == target.identity
            && self.fingerprint == target.fingerprint
    }

    pub fn addr(&self) -> SocketAddr {
        SocketAddr::new(self.address, self.port)
    }

    pub async fn config(&self) -> Result<Config> {
        let passphrase = match &self.passphrase_file {
            Some(file) => Some(
                fs::read_to_string(file)
                    .await?
                    .trim_end_matches(['\r', '\n'])
                    .to_owned(),
            ),
            None => None,
        };
        Ok(Config {
            host: self.host.clone(),
            port: self.port,
            username: self.username.clone(),
            fingerprint: self.fingerprint.clone(),
            auth: Auth::KeyFile {
                path: self.key_file.clone(),
                passphrase,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deny_special_addresses() {
        for ip in [
            "127.0.0.1",
            "169.254.169.254",
            "100.100.100.200",
            "0.0.0.0",
            "::ffff:127.0.0.1",
            "::1",
            "fe80::42",
            "ff02::1",
            "255.255.255.255",
            "192.0.2.1",
            "198.18.2.3",
            "198.51.100.2",
            "203.0.113.1",
            "168.63.129.16",
            "224.0.0.1",
            "fd00:ec2::254",
            "fd20:ce::254",
            "2001:db8::1",
            "2002:7f00:1::",
            "64:ff9b::7f00:1",
        ] {
            assert!(!permitted(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "10.2.0.1",
            "172.16.4.8",
            "192.168.0.2",
            "fd12:3456::1",
            "1.1.1.1",
            "2606:4700::1",
        ] {
            assert!(permitted(ip.parse().unwrap()), "{ip}");
        }
    }
    #[test]
    fn all_authorization_fields_must_match() {
        let mut target = Target {
            id: "d".into(),
            host: "ssh.example.org".into(),
            port: 22,
            label: "demo".into(),
            group_name: String::new(),
            username: "dev".into(),
            identity: "default".into(),
            fingerprint: format!("SHA256:{}", "A".repeat(43)),
        };
        let route = Route {
            identity: target.identity.clone(),
            host: target.host.clone(),
            address: "10.2.0.1".parse().unwrap(),
            port: 22,
            username: target.username.clone(),
            fingerprint: target.fingerprint.clone(),
            key_file: "/run/secrets/key".into(),
            passphrase_file: None,
        };
        assert!(route.matches(&target));
        target.username = "other".into();
        assert!(!route.matches(&target));
        target.username = route.username.clone();
        target.port = 2200;
        assert!(!route.matches(&target));
        target.port = 22;
        target.host = "elsewhere.example.org".into();
        assert!(!route.matches(&target));
    }
}
