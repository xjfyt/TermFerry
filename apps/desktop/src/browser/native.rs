//! UI-thread-only system WebView. No TermFerry IPC, filesystem protocol,
//! shared persistent cookies or automatic handoff to another browser.
use super::{
    Navigation,
    route::{self, Link},
};
use gpui_kit::Window;
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};
use wry::{
    WebView, WebViewBuilder,
    dpi::{LogicalPosition, LogicalSize},
};

use url::Url;

pub enum Notice {
    Blocked,
    Timeout,
}

#[derive(PartialEq, Clone, Copy)]
pub struct Bounds {
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

pub struct Native {
    web: WebView,
    #[cfg(windows)]
    _profile: tempfile::TempDir,
    visible: bool,
    bounds: Bounds,
    blocked: Rc<Cell<bool>>,
    loaded: Rc<Cell<Option<String>>>,
    waiting: Rc<Cell<Option<Instant>>>,
}

fn frame(Bounds { top, width, height }: Bounds) -> wry::Rect {
    wry::Rect {
        position: LogicalPosition::new(0., top).into(),
        size: LogicalSize::new(width.max(1.), height.max(1.)).into(),
    }
}

impl Native {
    pub fn build(w: &Window, link: &Link, size: Bounds) -> anyhow::Result<Self> {
        #[cfg(windows)]
        let profile = tempfile::Builder::new()
            .prefix("termferry-web-")
            .tempdir()?;
        #[cfg(windows)]
        let mut context = wry::WebContext::new(Some(profile.path().to_owned()));
        #[cfg(windows)]
        let builder = {
            use wry::WebViewBuilderExtWindows;
            // Override Wry's defaults so WebView2 keeps its normal browser protections.
            let args = if link.proxy {
                format!("--proxy-server=socks5://{}", link.tunnel.addr())
            } else {
                "--no-proxy-server".into()
            };
            WebViewBuilder::new_with_web_context(&mut context).with_additional_browser_args(args)
        };
        #[cfg(target_os = "macos")]
        let builder = {
            let mut builder = WebViewBuilder::new();
            if link.proxy {
                let addr = link.tunnel.addr();
                builder = builder.with_proxy_config(wry::ProxyConfig::Socks5(wry::ProxyEndpoint {
                    host: addr.ip().to_string(),
                    port: addr.port().to_string(),
                }));
            }
            builder
        };
        let origin = link.engine.clone();
        let blocked = Rc::new(Cell::new(false));
        let denied = blocked.clone();
        let popup = blocked.clone();
        let waiting = Rc::new(Cell::new(Some(Instant::now())));
        let timer = waiting.clone();
        let loaded = Rc::new(Cell::new(None));
        let address = loaded.clone();
        let web = builder
            .with_incognito(true)
            .with_devtools(false)
            .with_autoplay(false)
            .with_permission_handler(|_| wry::PermissionResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_navigation_handler(move |raw| {
                let allow = Url::parse(&raw).is_ok_and(|url| route::same_site(&origin, &url));
                if !allow {
                    denied.set(true)
                }
                allow
            })
            .with_new_window_req_handler(move |_, _| {
                popup.set(true);
                wry::NewWindowResponse::Deny
            })
            .with_on_page_load_handler(move |event, url| match event {
                wry::PageLoadEvent::Started => timer.set(Some(Instant::now())),
                wry::PageLoadEvent::Finished => {
                    timer.set(None);
                    address.set(Some(url));
                }
            })
            .with_bounds(frame(size))
            .with_url(link.engine.as_str())
            .build_as_child(w)?;
        #[cfg(target_os = "macos")]
        {
            // GPUI draws into a Metal-backed NSView. Place WebKit alongside that
            // layer in the same window so it can composite its own surfaces.
            use wry::WebViewExtMacOS;
            let parent = web.ns_window();
            web.reparent(objc2::rc::Retained::as_ptr(&parent).cast_mut())?;
            web.set_bounds(frame(size))?;
        }
        Ok(Self {
            web,
            #[cfg(windows)]
            _profile: profile,
            visible: true,
            bounds: size,
            blocked,
            loaded,
            waiting,
        })
    }

    pub fn display(&mut self, show: bool, size: Bounds) {
        if show && size != self.bounds {
            let _ = self.web.set_bounds(frame(size));
            self.bounds = size;
        }
        if self.visible != show {
            if !show {
                let _ = self.web.focus_parent();
            }
            let _ = self.web.set_visible(show);
            self.visible = show;
        }
    }
    pub fn navigate(&self, op: Navigation) -> bool {
        // Some failures have no Started callback, including an initial
        // network rejection. Arm a fresh deadline for a manual retry.
        if matches!(op, Navigation::Load(_) | Navigation::Refresh) {
            self.waiting.set(Some(Instant::now()));
        }
        match op {
            Navigation::Back => self.web.go_back(),
            Navigation::Forward => self.web.go_forward(),
            Navigation::Refresh => self.web.reload(),
            Navigation::Load(url) => self.web.load_url(url.as_str()),
        }
        .is_ok()
    }
    pub fn poll(&self) -> (Option<String>, Option<Notice>) {
        let notice = if self.blocked.take() {
            Some(Notice::Blocked)
        } else if self.waiting.get().is_some_and(|start| {
            let elapsed = start.elapsed();
            elapsed > Duration::from_secs(12)
                || (elapsed > Duration::from_secs(1) && self.web.url().is_err())
        }) {
            self.waiting.set(None);
            Some(Notice::Timeout)
        } else {
            None
        };
        (self.loaded.take(), notice)
    }
}
