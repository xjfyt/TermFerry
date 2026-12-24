//! A browser tab owns the native surface and its SSH lease together. The
//! connection worker only transfers a tunnel; all UI work stays on this thread.
use super::*;
pub(super) use route::Link;
#[cfg(any(target_os = "macos", windows))]
use termferry_browser::native;
use termferry_browser::{Navigation, route};
mod view;

const BAR: f32 = 56.;
const STATUS: f32 = 32.;
const EMBEDDED: bool = cfg!(any(target_os = "macos", windows));

pub(super) struct Tab {
    pub id: usize,
    pub host: String,
    address: Field,
    filter: Field,
    picking: bool,
    failed: bool,
    loading: bool,
    history: (bool, bool),
    popup: Option<url::Url>,
    pub location: Option<url::Url>,
    notice: Option<&'static str>,
    #[cfg(any(target_os = "macos", windows))]
    native: Option<native::Native>,
    pub link: Option<Link>,
    external: bool,
}

impl Tab {
    fn stop(&mut self) {
        #[cfg(any(target_os = "macos", windows))]
        {
            self.native = None;
        }
        self.link = None;
        self.external = false;
        self.failed = false;
        self.loading = false;
        self.history = (false, false);
        self.popup = None;
        self.location = None;
    }
    fn navigate(&mut self, op: Navigation) -> bool {
        self.failed = false;
        self.popup = None;
        #[cfg(any(target_os = "macos", windows))]
        {
            self.loading = self.native.as_ref().is_some_and(|n| n.navigate(op));
            self.loading
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            if let Navigation::Load(url) = op {
                drop(url)
            }
            false
        }
    }

    fn set_address(&self, value: &str, w: &mut Window, cx: &mut Cx) {
        self.address
            .update(cx, |s, cx| s.set_value(value.to_owned(), w, cx));
    }
    fn favorite_key(&self) -> String {
        format!("browser.favorite.{}", self.host)
    }
    fn favorites(&self, store: &Store) -> Vec<String> {
        store
            .preference(&self.favorite_key())
            .ok()
            .flatten()
            .unwrap_or_default()
            .lines()
            .filter(|v| route::parse(v).is_some())
            .take(32)
            .map(String::from)
            .collect()
    }
    fn toggle_favorite(&mut self, store: &Store, zh: bool, cx: &mut Cx) {
        let Some(url) = favorite(&self.address.read(cx).value()) else {
            self.notice = Some(invalid(zh));
            cx.notify();
            return;
        };
        let mut saved = self.favorites(store);
        if saved.contains(&url) {
            saved.retain(|s| s != &url)
        } else {
            saved.insert(0, url);
            saved.truncate(32);
        }
        self.notice = store
            .set_preference(&self.favorite_key(), &saved.join("\n"))
            .err()
            .map(|_| tr(zh, "收藏保存失败", "Could not save bookmarks"));
        cx.notify();
    }
}

fn favorite(value: &str) -> Option<String> {
    let mut url = route::parse(value)?;
    url.set_query(None);
    url.set_fragment(None);
    Some(url.into())
}

fn invalid(zh: bool) -> &'static str {
    tr(
        zh,
        "请输入端口或 HTTP(S) 地址，请勿包含账号密码",
        "Enter a port or HTTP(S) URL without credentials",
    )
}

impl Desktop {
    pub(super) fn show_browser(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        self.select(View::Vault, w, cx);
        self.side = Side::Browser;
        let search = self.browser_search.get_or_insert_with(|| {
            let field = cx.new(|cx| {
                InputState::new(w, cx).placeholder(tr(
                    self.prefs.zh,
                    "搜索主机、地址或分组",
                    "Search hosts, addresses or groups",
                ))
            });
            cx.subscribe(&field, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
            field
        });
        search.update(cx, |f, cx| {
            f.focus(w, cx);
            f.select_all(w, cx)
        });
        cx.notify()
    }

    pub(super) fn new_browser(&mut self, rule: Option<&str>, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        let mut host = String::new();
        let mut address = String::new();
        if let Some(id) = rule
            && let Some(r) = self.records.iter().find(|r| r.id == id)
            && let Data::Forward(f) = &r.data
            && f.kind == termferry_model::ForwardKind::Local
        {
            host = f.host_id.clone();
            let scheme = if matches!(f.target_port, 443 | 8443) {
                "https"
            } else {
                "http"
            };
            let target = if f.target_host.contains(':') && !f.target_host.starts_with('[') {
                format!("[{}]", f.target_host)
            } else {
                f.target_host.clone()
            };
            address = format!("{scheme}://{target}:{}/", f.target_port);
        }
        self.next_attempt += 1;
        let id = self.next_attempt;
        let address = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(address)
                .placeholder(self.t(
                    "输入端口或网址，如 8080 或 example.org",
                    "Enter a port or website, e.g. 8080 or example.org",
                ))
        });
        let filter = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(self.t("搜索主机、地址或分组", "Search hosts, addresses or groups"))
        });
        cx.subscribe_in(&address, w, move |s, field, event: &InputEvent, w, cx| {
            if s.view == View::Browser(id)
                && matches!(event, InputEvent::PressEnter { .. })
                && !field.read(cx).is_composing()
            {
                s.browse(id, false, w, cx);
            }
        })
        .detach();
        cx.subscribe(&filter, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let picking = host.is_empty();
        let focus = if picking {
            filter.focus_handle(cx)
        } else {
            address.focus_handle(cx)
        };
        self.browsers.push(Tab {
            id,
            host,
            address,
            filter,
            picking,
            failed: false,
            loading: false,
            history: (false, false),
            popup: None,
            location: None,
            notice: None,
            link: None,
            external: false,
            #[cfg(any(target_os = "macos", windows))]
            native: None,
        });
        self.select(View::Browser(id), w, cx);
        w.focus(&focus, cx);
    }
    pub(super) fn close_browser(&mut self, id: usize, w: &mut Window, cx: &mut Cx) {
        let views = self.tab_views();
        self.browsers.retain(|b| b.id != id);
        if self.view == View::Browser(id) {
            let idx = views
                .iter()
                .position(|v| *v == self.view)
                .unwrap_or_default();
            if let Some(view) = views
                .get(idx + 1)
                .or_else(|| idx.checked_sub(1).and_then(|n| views.get(n)))
            {
                self.select(*view, w, cx);
            } else {
                self.show_browser(w, cx)
            }
        }
        if self.return_view == View::Browser(id) {
            self.return_view = View::Vault
        }
        cx.notify();
    }
    fn browse(&mut self, id: usize, external: bool, w: &mut Window, cx: &mut Cx) {
        let zh = self.prefs.zh;
        let Some(b) = self.browsers.iter_mut().find(|b| b.id == id) else {
            return;
        };
        cx.notify();
        b.notice = None;
        if b.host.is_empty() {
            b.picking = true;
            w.focus(&b.filter.focus_handle(cx), cx);
            return;
        }
        let Some(url) = route::parse(&b.address.read(cx).value()) else {
            b.notice = Some(invalid(zh));
            return;
        };
        b.picking = false;
        w.focus(&self.root, cx);
        b.set_address(url.as_str(), w, cx);
        if let Some(link) = &b.link
            && let Some(actual) = link.resolve(&url)
        {
            if (external || !EMBEDDED) && !link.proxy {
                cx.open_url(actual.as_str());
                return;
            }
            if !external && b.navigate(Navigation::Load(actual)) {
                return;
            }
        }
        let host = b.host.clone();
        b.stop();
        self.connect_id(
            &host,
            Placement::Browser(id, Box::new(url), external),
            w,
            cx,
        );
    }

    pub(super) fn browser_ready(
        &mut self,
        id: usize,
        pending: &Pending,
        link: Link,
        external: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let Some(b) = self.browsers.iter_mut().find(|b| b.id == id) else {
            return;
        };
        b.stop();
        b.host = pending.id.clone();
        b.external = external;
        b.loading = EMBEDDED && !external;
        b.set_address(link.remote.as_str(), w, cx);
        b.link = Some(link);
        if self.view == View::Connecting(pending.attempt) {
            if external || !EMBEDDED {
                cx.open_url(b.link.as_ref().unwrap().engine.as_str());
            }
            self.view = View::Browser(id);
            self.restore_focus(w, cx);
        }
        cx.notify();
    }

    pub(super) fn browser_key(
        &mut self,
        id: usize,
        key: &str,
        cmd: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        let Some(b) = self.browsers.iter_mut().find(|b| b.id == id) else {
            return false;
        };
        if b.address.read(cx).is_composing() || b.filter.read(cx).is_composing() {
            return false;
        }
        match (cmd, key) {
            (true, "l") => {
                b.picking = false;
                b.address.update(cx, |a, cx| {
                    a.focus(w, cx);
                    a.select_all(w, cx)
                });
            }
            (true, "d") if !b.host.is_empty() => b.toggle_favorite(&self.store, self.prefs.zh, cx),
            (true, "r") if b.failed => self.browse(id, false, w, cx),
            (true, "r" | "[" | "]") if !b.external && b.link.is_some() && EMBEDDED => {
                let action = match key {
                    "[" if b.history.0 => Navigation::Back,
                    "]" if b.history.1 => Navigation::Forward,
                    "r" => Navigation::Refresh,
                    _ => return false,
                };
                b.picking = false;
                b.notice = None;
                w.focus(&self.root, cx);
                b.navigate(action);
            }
            (false, "escape") => {
                if b.picking && !b.host.is_empty() {
                    b.picking = false;
                } else if b.popup.is_some() {
                    b.popup = None;
                } else if let Some(url) = &b.location {
                    b.set_address(url.as_str(), w, cx);
                } else {
                    return false;
                }
                b.notice = None;
                w.focus(&self.root, cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn tick_browsers(&mut self, w: &mut Window, cx: &mut Cx) {
        let zh = self.prefs.zh;
        for b in &mut self.browsers {
            if b.link
                .as_ref()
                .is_some_and(|link| link.tunnel.is_finished())
            {
                b.stop();
                b.notice = Some(tr(
                    zh,
                    "SSH 隧道已断开，请重新打开",
                    "SSH tunnel closed. Open again.",
                ));
                cx.notify();
                continue;
            }
            #[cfg(any(target_os = "macos", windows))]
            if let (Some(n), Some(link)) = (&mut b.native, &b.link) {
                let update = n.poll();
                if b.loading != update.loading {
                    b.loading = update.loading;
                    cx.notify();
                }
                if let Some(history) = update.history
                    && b.history != history
                {
                    b.history = history;
                    cx.notify();
                }
                if let Some(raw) = update.location
                    && let Some(url) =
                        route::display_address(&link.engine, &link.remote, link.proxy, &raw)
                {
                    b.failed = false;
                    b.location = Some(url.clone());
                    b.popup = None;
                    if !b.address.focus_handle(cx).is_focused(w) {
                        b.set_address(url.as_str(), w, cx);
                    }
                    b.notice = None;
                    cx.notify();
                }
                if let Some(popup) = update.popup {
                    b.popup = Some(popup);
                    cx.notify();
                }
                if let Some(notice) = update.notice {
                    if matches!(notice, native::Notice::Timeout) {
                        b.failed = b.location.is_none();
                        if let Some(current) = &b.location
                            && !b.address.focus_handle(cx).is_focused(w)
                        {
                            b.set_address(current.as_str(), w, cx);
                        }
                    }
                    b.notice = Some(match notice {
                        native::Notice::Blocked => {
                            tr(zh, "已阻止不受支持的跳转", "Unsupported navigation blocked")
                        }
                        native::Notice::Timeout => tr(
                            zh,
                            "加载未完成，请检查远端网络或网址",
                            "Check the remote network or URL",
                        ),
                    });
                    cx.notify();
                }
            }
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        let _ = w;
    }

    pub(super) fn show_browser_surface(&mut self, visible: View, w: &Window) {
        #[cfg(any(target_os = "macos", windows))]
        {
            let top = chrome::HEADER_HEIGHT + BAR;
            let size = native::Bounds {
                top,
                width: w.viewport_size().width.into(),
                height: f32::from(w.viewport_size().height) - top - STATUS,
            };
            let free = self.closing.is_none()
                && self.tab_menu.is_none()
                && matches!(self.overlay, Overlay::None);
            for b in &mut self.browsers {
                let show = free && visible == View::Browser(b.id) && !b.picking && !b.failed;
                if show
                    && b.native.is_none()
                    && !b.external
                    && let Some(link) = &b.link
                {
                    match native::Native::build(w, link, size) {
                        Ok(native) => b.native = Some(native),
                        Err(_) => {
                            b.external = true;
                            b.loading = false;
                            b.notice = Some(tr(
                                self.prefs.zh,
                                "网页引擎不可用，可使用系统浏览器",
                                "WebView unavailable. Use the system browser.",
                            ));
                        }
                    }
                }
                if let Some(native) = &mut b.native {
                    native.display(show, size);
                }
            }
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        let _ = (visible, w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn bookmarks_omit_query_and_fragment() {
        assert_eq!(
            favorite("https://example.org/app?example=1#section").as_deref(),
            Some("https://example.org/app")
        );
        assert!(favorite("https://user@example.org").is_none());
    }
}
