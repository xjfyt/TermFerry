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

fn permitted(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, d] = ip.octets();
            a != 0
                && a < 224
                && !ip.is_loopback()
                && !ip.is_link_local()
                && [a, b, c, d] != [100, 100, 100, 200]
                && [a, b, c, d] != [168, 63, 129, 16]
        }
        IpAddr::V6(ip) => {
            // No IPv4-mapped, local, multicast, NAT64 or transition addresses.
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a) && a != 0x2002 && (a, b) != (0x2001, 0)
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
        ] {
            assert!(!permitted(ip.parse().unwrap()), "{ip}");
        }
        assert!(permitted("192.0.2.1".parse().unwrap()));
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
            address: "192.0.2.1".parse().unwrap(),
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
