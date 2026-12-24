//! Each tab owns exactly one listener. Never interpret a remote loopback URL
//! as a request to the user's machine, even on engines with proxy exceptions.
use std::net::{Ipv4Addr, SocketAddr};
use termferry_ssh as ssh;
use url::Host as UrlHost;
use url::Url;

pub fn parse(text: &str) -> Option<Url> {
    let text = text.trim();
    if text.is_empty()
        || text.len() > 8192
        || text.contains(['\\', '\r', '\n', '\t'])
        || text.starts_with('/')
    {
        return None;
    }
    let url = if text
        .split_once("://")
        .is_some_and(|(scheme, _)| !scheme.contains(['/', '?', '#']))
    {
        Url::parse(text).ok()?
    } else if text.bytes().all(|c| c.is_ascii_digit()) {
        Url::parse(&format!("http://127.0.0.1:{text}")).ok()?
    } else {
        let mut url = Url::parse(&format!("http://{text}")).ok()?;
        // Use TLS for bare internet names. Keep HTTP for development
        // ports, IP literals and short names unless HTTPS is requested.
        let host = url.host()?;
        let bare_domain = match host {
            UrlHost::Domain(name) => {
                let name = name.trim_end_matches('.');
                name.contains('.')
                    && ![".local", ".lan", ".internal", ".localhost", ".home.arpa"]
                        .iter()
                        .any(|suffix| name.ends_with(suffix))
            }
            _ => false,
        };
        let explicit_port = text
            .split(['/', '?', '#'])
            .next()?
            .rsplit_once(':')
            .is_some_and(|(_, value)| {
                !value.is_empty() && value.bytes().all(|c| c.is_ascii_digit())
            });
        if url.port() == Some(443) || (bare_domain && !explicit_port) {
            url.set_scheme("https").ok()?;
        }
        url
    };
    allowed(&url).then_some(url)
}

fn allowed(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.password().is_none()
        && url.username().is_empty()
        && url.port_or_known_default().is_some_and(|port| port != 0)
}

// The dynamic tunnel preserves the actual origin and the WebView cookie
// jar through SSO redirects. Fixed port mappings only serve one origin.
pub fn permits(engine: &Url, proxy: bool, destination: &Url) -> bool {
    allowed(destination)
        && if proxy {
            !loopback(destination)
        } else {
            engine.origin() == destination.origin()
        }
}

fn loopback(url: &Url) -> bool {
    match url.host() {
        Some(UrlHost::Domain(name)) => {
            let name = name.trim_end_matches('.');
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(UrlHost::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(UrlHost::Ipv6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|ip| ip.is_loopback() || ip.is_unspecified())
        }
        None => false,
    }
}

fn proxy_supported() -> bool {
    #[cfg(target_os = "macos")]
    return objc2::available!(macos = 14.0);
    #[cfg(not(target_os = "macos"))]
    cfg!(windows)
}

fn direct(url: &Url, addr: SocketAddr) -> Url {
    let mut target = url.clone();
    target.set_ip_host(addr.ip()).expect("validated HTTP URL");
    target
        .set_port(Some(addr.port()))
        .expect("validated HTTP URL");
    target
}

pub struct Link {
    pub remote: Url,
    pub engine: Url,
    pub tunnel: ssh::Tunnel,
    pub proxy: bool,
}

impl Link {
    pub async fn open(session: &ssh::Session, url: Url, external: bool) -> anyhow::Result<Self> {
        anyhow::ensure!(allowed(&url), "Invalid HTTP address");
        let bind = (Ipv4Addr::LOCALHOST, 0).into();
        let proxy = !external && !loopback(&url) && proxy_supported();
        let rule = if proxy {
            ssh::Forward::Dynamic { bind }
        } else {
            ssh::Forward::Local {
                bind,
                host: url
                    .host()
                    .unwrap()
                    .to_string()
                    .trim_matches(['[', ']'])
                    .to_owned(),
                port: url.port_or_known_default().unwrap(),
            }
        };
        let tunnel = session.forward(rule).await?;
        let engine = if proxy {
            url.clone()
        } else {
            direct(&url, tunnel.addr())
        };
        Ok(Self {
            remote: url,
            engine,
            tunnel,
            proxy,
        })
    }

    pub fn resolve(&self, remote: &Url) -> Option<Url> {
        permits(&self.remote, self.proxy, remote).then(|| {
            if self.proxy {
                remote.clone()
            } else {
                direct(remote, self.tunnel.addr())
            }
        })
    }
}

#[cfg(any(target_os = "macos", windows, test))]
pub fn display_address(engine: &Url, remote: &Url, proxy: bool, actual: &str) -> Option<Url> {
    let actual = Url::parse(actual).ok()?;
    if !permits(engine, proxy, &actual) {
        return None;
    }
    if proxy {
        return Some(actual);
    }
    let mut result = remote.clone();
    result.set_path(actual.path());
    result.set_query(actual.query());
    result.set_fragment(actual.fragment());
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scheme_defaults_preserve_service_ports_and_explicit_http() {
        for (text, expected) in [
            ("example.org", "https://example.org/"),
            ("example.org:80", "http://example.org/"),
            ("example.org:443", "https://example.org/"),
            ("portal.internal", "http://portal.internal/"),
            (
                "example.org/login?to=https://id.example.org",
                "https://example.org/login?to=https://id.example.org",
            ),
            ("192.0.2.2:8000", "http://192.0.2.2:8000/"),
            ("http://example.org", "http://example.org/"),
            ("[::1]", "http://[::1]/"),
        ] {
            assert_eq!(parse(text).unwrap().as_str(), expected);
        }
    }

    #[test]
    fn proxy_keeps_redirect_origins_and_refuses_local_escape() {
        let initial = parse("http://app.example.org").unwrap();
        for target in [
            "https://app.example.org/",
            "https://id.example.org/sign-in?state=test",
            "https://app.example.org/#done",
            "http://portal.internal:9000/",
        ] {
            assert_eq!(
                display_address(&initial, &initial, true, target)
                    .unwrap()
                    .as_str(),
                target
            );
            assert!(!permits(&initial, false, &Url::parse(target).unwrap()));
        }
        for target in [
            "file:///tmp",
            "javascript:void(0)",
            "http://127.1",
            "http://[::1]",
            "http://0.0.0.0",
            "http://api.localhost",
            "http://user:secret@example.org",
        ] {
            assert!(display_address(&initial, &initial, true, target).is_none());
        }
    }

    #[test]
    fn only_http_and_explicit_destinations() {
        assert_eq!(parse("8080").unwrap().as_str(), "http://127.0.0.1:8080/");
        assert_eq!(parse("example.org:8080/app").unwrap().path(), "/app");
        for text in [
            "",
            "//site",
            "javascript:alert(1)",
            "data:text/html,test",
            "file:///home",
            "ftp://example.org",
            "http://user:secret@example.org",
            "http://[::1]:0",
            "99999",
            "example.org\n/",
        ] {
            assert!(parse(text).is_none(), "{text}");
        }
    }
    #[test]
    fn server_loopback_is_never_passed_to_the_proxy() {
        for target in [
            "localhost:8080",
            "http://127.1",
            "http://[::1]:9090",
            "http://[::ffff:7f00:1]",
            "http://test.localhost.",
        ] {
            assert!(loopback(&parse(target).unwrap()));
        }
        assert!(!loopback(&parse("https://localhost.example.org/").unwrap()));
    }
    #[test]
    fn local_mapping_never_changes_the_destination() {
        let remote = parse("https://[::1]:4443/one?x=2#ok").unwrap();
        let engine = direct(&remote, (Ipv4Addr::LOCALHOST, 18080).into());
        assert_eq!(engine.as_str(), "https://127.0.0.1:18080/one?x=2#ok");
        assert_eq!(
            display_address(
                &engine,
                &remote,
                false,
                "https://127.0.0.1:18080/t%20wo?q=1#b"
            )
            .unwrap()
            .as_str(),
            "https://[::1]:4443/t%20wo?q=1#b"
        );
        for s in [
            "https://127.0.0.1:18081/",
            "http://127.0.0.1:18080/",
            "file:///home",
            "https://user@127.0.0.1:18080/",
        ] {
            assert!(display_address(&engine, &remote, false, s).is_none());
        }
    }
}
