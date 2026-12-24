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

#[derive(Default)]
pub struct PageUpdate {
    pub location: Option<String>,
    pub popup: Option<Url>,
    pub notice: Option<Notice>,
    pub loading: bool,
    pub history: Option<(bool, bool)>,
}

pub struct Native {
    web: WebView,
    #[cfg(windows)]
    _profile: tempfile::TempDir,
    visible: bool,
    bounds: Bounds,
    blocked: Rc<Cell<bool>>,
    popup: Rc<Cell<Option<Url>>>,
    last_url: Option<String>,
    last_check: Instant,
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
                format!(
                    "--proxy-server=socks5://{} --proxy-bypass-list=<-loopback>",
                    link.tunnel.addr()
                )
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
        let proxy = link.proxy;
        let popup = Rc::new(Cell::new(None));
        let request = popup.clone();
        let popup_origin = origin.clone();
        let popup_blocked = blocked.clone();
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
                let allow = Url::parse(&raw).is_ok_and(|url| route::permits(&origin, proxy, &url));
                if !allow {
                    denied.set(true)
                }
                allow
            })
            .with_new_window_req_handler(move |raw, _| {
                // Never hand an untrusted popup to the OS. Offer its destination
                // in this tab, preserving the proxy and private cookie jar.
                if let Ok(url) = Url::parse(&raw)
                    && route::permits(&popup_origin, proxy, &url)
                {
                    request.set(Some(url));
                } else {
                    popup_blocked.set(true);
                }
                wry::NewWindowResponse::Deny
            })
            .with_on_page_load_handler(move |event, url| match event {
                wry::PageLoadEvent::Started => {
                    timer.set(Some(Instant::now()));
                    address.set(Some(url));
                }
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
            popup,
            last_url: None,
            last_check: Instant::now(),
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
    pub fn poll(&mut self) -> PageUpdate {
        let mut update = PageUpdate {
            popup: self.popup.take(),
            notice: self.blocked.take().then_some(Notice::Blocked),
            ..PageUpdate::default()
        };
        let event = self.loaded.take();
        let mut busy = self.waiting.get().is_some();
        #[cfg(target_os = "macos")]
        let engine_loading = {
            use wry::WebViewExtMacOS;
            // SAFETY: this WebView and the GPUI poller live on the main thread.
            // WKWebView reports provisional redirects before Wry emits Started.
            (busy || self.visible) && unsafe { self.web.webview().isLoading() }
        };
        #[cfg(not(target_os = "macos"))]
        let engine_loading = false;
        if engine_loading && !busy {
            self.waiting.set(Some(Instant::now()));
            busy = true;
        }
        if let Some(start) = self.waiting.get() {
            let elapsed = start.elapsed();
            // A slow subresource must not replace an already committed page
            // with an error screen. Keep the current page on a failed follow-up.
            if !engine_loading
                && ((elapsed > Duration::from_secs(1) && self.web.url().is_err())
                    || elapsed > Duration::from_secs(45))
            {
                self.waiting.set(None);
                busy = false;
                update.notice = Some(Notice::Timeout);
            }
        }
        update.loading = busy;
        // History API changes don't necessarily fire a load callback.
        let periodic = self.visible && self.last_check.elapsed() >= Duration::from_secs(1);
        if event.is_some() || periodic {
            self.last_check = Instant::now();
            let committed = event.is_some();
            let address = if committed {
                event
            } else if !busy && self.last_url.is_some() {
                self.web.url().ok()
            } else {
                None
            };
            if let Some(value) = address
                && (committed || self.last_url.as_ref() != Some(&value))
            {
                self.last_url = Some(value.clone());
                update.location = Some(value);
            }
            update.history = Some((
                self.web.can_go_back().unwrap_or(false),
                self.web.can_go_forward().unwrap_or(false),
            ));
        }
        update
    }
}
