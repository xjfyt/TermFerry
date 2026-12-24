//! Local preferences, device trust, vault recovery and Web SSH access.
mod account;
mod preferences;
mod publication;
mod web;

use anyhow::Result;
use gpui_kit::assets::IconName as I;
use gpui_kit::{
    Animation, AnimationExt, Context, Div, Entity, EventEmitter, FontWeight, ScrollHandle,
    SpringAnimation, SpringConfig, Stateful, Window,
    component::input::{Input, InputContentType, InputEvent, InputState},
    div,
    prelude::*,
    px,
};
use std::{collections::HashMap, time::Duration};
use termferry_model::{Record, RecordData};
use termferry_vault::{Device, Status, Store};
use web::Target;
use zeroize::Zeroizing;

pub type Preferences = termferry_model::Preferences;

fn default_font() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    }
}

pub fn prefs(store: &Store) -> Preferences {
    let mut prefs = store
        .list()
        .unwrap_or_default()
        .into_iter()
        .find_map(|r| {
            if let RecordData::Preferences(p) = r.data {
                Some(p)
            } else {
                None
            }
        })
        .unwrap_or_default();
    prefs.font_size = prefs.font_size.clamp(9, 36);
    prefs.scrollback = prefs.scrollback.min(1_000_000);
    prefs.keepalive = prefs.keepalive.min(86_400);
    if prefs.font.trim().is_empty() {
        prefs.font = default_font().to_owned();
    }
    prefs
}

#[derive(Clone, Copy)]
pub enum Event {
    Close,
    Changed,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Tab {
    Terminal,
    Sftp,
    Logs,
    Shortcuts,
    Appearance,
    Sync,
    Devices,
    Web,
}

enum Output {
    Updated,
    Devices(Vec<Device>),
    Targets(web::Listing),
}

enum Action {
    Approve(Device),
    Revoke(Device),
    Reveal,
    ToggleSecrets(bool),
    Resolve(String, bool, u64),
    Logout,
    Publish(Target),
    Withdraw(Target),
    ManagedAccess { target: Target, enable: bool },
}

pub struct Settings {
    focus: gpui_kit::FocusHandle,
    store: Store,
    tab: Tab,
    scroll: HashMap<Tab, ScrollHandle>,
    zh: bool,
    server: Entity<InputState>,
    name: Entity<InputState>,
    recovery: Entity<InputState>,
    alias: Entity<InputState>,
    font: Entity<InputState>,
    pref: Preferences,
    shell: Entity<InputState>,
    term: Entity<InputState>,
    keepalive: Entity<InputState>,
    scrollback: Entity<InputState>,
    search: Entity<InputState>,
    theme_filter: Entity<InputState>,
    web_filter: Entity<InputState>,
    suffix: Entity<InputState>,
    app: Entity<InputState>,
    shortcut_mac: bool,
    highlight: Option<usize>,
    devices: Vec<Device>,
    targets: Option<web::Listing>,
    to_confirm: Option<Action>,
    revealed: Option<Zeroizing<String>>,
    reveal_generation: u64,
    message: Option<(String, bool)>,
    abort: Option<tokio::task::AbortHandle>,
    busy: Option<&'static str>,
}
impl EventEmitter<Event> for Settings {}

impl Drop for Settings {
    fn drop(&mut self) {
        if let Some(job) = self.abort.take() {
            job.abort();
        }
    }
}

const BG: u32 = 0x1c2031;
const SIDE: u32 = 0x282c3e;
const CARD: u32 = SIDE;
const TEXT: u32 = 0xffffff;
const MUTED: u32 = 0x999eb1;
const SUCCESS: u32 = 0x80e1c6;
const DANGER: u32 = 0xff9ca6;
const RAISED: u32 = 0x3c4256;
const HOVER: u32 = 0x32384d;
const PRESSED: u32 = 0x535763;
const ACCENT_TEXT: u32 = 0x84b7ff;
const PRIMARY: u32 = 0x2196f3;
const CONTROL_RADIUS: f32 = 8.;
const ALERT: u32 = 0x873747;

fn enter(ms: u64) -> Animation {
    Animation::new(Duration::from_millis(ms)).with_easing(|t| 1. - (1. - t).powi(3))
}

// Start mounted controls at the saved value. Only a change of target starts motion.
fn selection(active: bool) -> SpringAnimation<f32> {
    SpringAnimation::new(SpringConfig::new(1600., 80., 1.))
        .to(if active { 1. } else { 0. })
        .with_epsilon(0.005)
}

fn tint(from: u32, to: u32, amount: f32) -> gpui_kit::Rgba {
    rgb(from).blend(rgb(to).alpha(amount.clamp(0., 1.)))
}

fn row() -> Div {
    div().flex().items_center().gap_2().min_w_0()
}

fn column() -> Div {
    div().flex().flex_col().gap_3().min_w_0()
}

fn card() -> Div {
    column()
        .w_full()
        .flex_shrink_0()
        .bg(rgb(CARD))
        .p(px(20.))
        .gap(px(14.))
        .rounded(px(10.))
}

fn caption(text: impl Into<String>) -> Div {
    let text: String = text.into();
    div()
        .min_w_0()
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(rgb(MUTED))
        .child(text)
}

fn title(text: impl Into<String>) -> Div {
    let text: String = text.into();
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(14.))
        .child(text)
}

fn field(label: &'static str, state: &Entity<InputState>) -> Div {
    column()
        .gap(px(6.))
        .child(caption(label))
        .child(Input::new(state))
}

fn button(
    cx: &Context<Settings>,
    id: impl Into<String>,
    label: &'static str,
    color: u32,
    action: impl Fn(&mut Settings, &mut Window, &mut Context<Settings>) + 'static,
) -> Stateful<Div> {
    // Solid action buttons keep white lettering even in the light interface.
    let (normal, hovered, pressed, ink) = match color {
        PRIMARY => (0x1468c8, 0x1974d1, 0x1054a5, gpui_kit::rgb(0xffffff)),
        ALERT => (ALERT, 0xa44352, 0x762d3c, gpui_kit::rgb(0xffffff)),
        BG => (BG, HOVER, PRESSED, rgb(MUTED)),
        _ => (color, 0x474b59, PRESSED, rgb(TEXT)),
    };
    let id: String = id.into();
    div()
        .id(id)
        .group("settings-button")
        .bg(rgb(normal))
        .text_color(ink)
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .px_3()
        .py(px(7.))
        .rounded(px(CONTROL_RADIUS))
        .flex_shrink_0()
        .whitespace_nowrap()
        .hover(move |s| {
            s.bg(rgb(hovered))
                .text_color(if color == BG { rgb(TEXT) } else { ink })
        })
        .active(move |s| s.bg(rgb(pressed)))
        .child(
            div()
                .id("label")
                .relative()
                .group_active("settings-button", |el| el.top(px(1.)).opacity(0.9))
                .child(label),
        )
        .on_click(cx.listener(move |s, _, window, cx| {
            action(s, window, cx);
            cx.notify();
        }))
}

impl Settings {
    pub fn new(store: Store, zh: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let p = prefs(&store);
        let status = store.status();
        let mut input = |s: String, masked: bool| {
            cx.new(|cx| InputState::new(window, cx).default_value(s).masked(masked))
        };
        let name = if status.name.trim().is_empty() {
            std::env::consts::OS.to_owned()
        } else {
            status.name
        };
        let settings = Self {
            focus,
            zh,
            store,
            tab: Tab::Sync,
            scroll: HashMap::new(),
            server: input(account::sign_in_server(&status.server).to_owned(), false),
            name: input(name, false),
            recovery: input(String::new(), true),
            alias: input("default".into(), false),
            font: input(p.font.clone(), false),
            shell: input(p.shell.clone(), false),
            term: input(p.term.clone(), false),
            keepalive: input(p.keepalive.to_string(), false),
            scrollback: input(p.scrollback.to_string(), false),
            search: input(String::new(), false),
            theme_filter: input(String::new(), false),
            web_filter: input(String::new(), false),
            suffix: input(String::new(), false),
            app: input(String::new(), false),
            shortcut_mac: cfg!(target_os = "macos"),
            highlight: None,
            pref: p,
            devices: vec![],
            targets: None,
            to_confirm: None,
            revealed: None,
            reveal_generation: 0,
            abort: None,
            busy: None,
            message: None,
        };
        settings.watch_inputs(window, cx);
        // Approval can arrive through the background synchronizer on another device.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                if this
                    .update(cx, |s, cx| {
                        if matches!(s.tab, Tab::Sync | Tab::Devices | Tab::Web) {
                            let status = s.store.status();
                            if status.delegated {
                                s.revealed = None;
                            }
                            let stale = match &s.to_confirm {
                                Some(Action::Approve(_)) => status.managed || status.delegated,
                                Some(Action::Reveal) => status.delegated,
                                Some(Action::Publish(_) | Action::Withdraw(_)) => status.managed,
                                Some(Action::ManagedAccess { .. }) => !status.managed,
                                _ => false,
                            };
                            if stale {
                                s.to_confirm = None;
                            }
                            if !(status.approved && status.logged_in) {
                                s.revealed = None;
                                s.devices.clear();
                                s.targets = None;
                                if !matches!(s.to_confirm, None | Some(Action::Logout)) {
                                    s.to_confirm = None;
                                }
                            }
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        settings
    }

    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.zh { zh } else { en }
    }

    fn show(&mut self, message: impl Into<String>, error: bool) {
        self.message = Some((message.into(), error));
    }

    fn update_local(&mut self, result: Result<()>, cx: &mut Context<Self>) {
        if result.is_ok() {
            cx.emit(Event::Changed);
            self.show(self.t("已保存", "Saved"), false);
        } else {
            self.show(
                self.t(
                    "保存失败，请检查本地数据。",
                    "Could not save. Check local storage.",
                ),
                true,
            );
        }
    }

    fn run(
        &mut self,
        cx: &mut Context<Self>,
        label: &'static str,
        task: impl std::future::Future<Output = Result<Output>> + Send + 'static,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.message = None;
        self.busy = Some(label);
        let job = tokio::spawn(task);
        self.abort = Some(job.abort_handle());
        cx.spawn(async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, move |s, cx| {
                s.abort = None;
                s.busy = None;
                match result {
                    Err(e) if e.is_cancelled() => s.show(
                        s.t(
                            "已停止等待，请刷新以核对服务器状态。",
                            "Stopped waiting. Refresh to check server state.",
                        ),
                        false,
                    ),
                    Ok(Ok(Output::Devices(list))) => s.devices = list,
                    Ok(Ok(Output::Targets(list))) => s.targets = Some(list),
                    Ok(Ok(Output::Updated)) => {
                        cx.emit(Event::Changed);
                        s.show(s.t("操作完成", "Done"), false);
                    }
                    _ => {
                        // Do not surface authentication payloads or raw request URLs.
                        let hint = match s.tab {
                            Tab::Sync => s.t(
                                "请检查服务器地址、登录授权或设备状态。",
                                "Check the server address, sign-in and device approval.",
                            ),
                            Tab::Web if s.store.status().managed => s.t(
                                "请检查同步状态和服务连接，刷新后核对主机访问状态。",
                                "Check sync and server connectivity, then refresh to verify access.",
                            ),
                            Tab::Web => s.t(
                                "请刷新授权列表，并检查网关配置及身份名称。",
                                "Refresh the list and check gateway and identity settings.",
                            ),
                            _ => s.t(
                                "请检查网络和登录状态。",
                                "Check your connection and sign-in.",
                            ),
                        };
                        s.show(format!("{label}  ·  {hint}"), true);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn close(&self, w: &mut Window, cx: &mut Context<Self>) {
        // Commit the active preference field through its normal blur handler.
        w.focus(&self.focus, cx);
        cx.emit(Event::Close);
    }

    fn switch(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.tab == tab {
            return;
        }
        // Release the outgoing editor once, before its blur handler leaves the tree.
        window.focus(&self.focus, cx);
        self.tab = tab;
        self.highlight = None;
        self.message = None;
        self.revealed = None;
        self.to_confirm = None;
        self.recovery
            .update(cx, |r, cx| r.set_value("", window, cx));
        if matches!(tab, Tab::Devices | Tab::Web) {
            let status = self.store.status();
            if status.logged_in && status.approved {
                if tab == Tab::Devices {
                    self.fetch_devices(cx);
                } else {
                    self.web_request(web::Request::List, cx);
                }
            }
        }
    }
}

fn section() -> Div {
    column().w_full().flex_shrink_0().gap(px(30.))
}

fn nav_link(id: &'static str, label: &'static str, icon: I, selected: bool) -> Stateful<Div> {
    row()
        .id(id)
        .role(gpui_kit::Role::Button)
        .aria_label(label)
        .w_full()
        .flex_shrink_0()
        .h(px(36.))
        .px(px(12.))
        .rounded(px(10.))
        .cursor_pointer()
        .when(!selected, |el| el.hover(|style| style.bg(rgb(HOVER))))
        .active(|el| el.bg(rgb(PRESSED)))
        .gap(px(11.))
        .text_color(rgb(if selected { TEXT } else { MUTED }))
        .child(termferry_icons::glyph(
            icon,
            rgb(if selected { TEXT } else { MUTED }),
            17.,
        ))
        .child(div().min_w_0().truncate().child(label))
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let room = ((f32::from(window.viewport_size().height) - 540.) / 40.).clamp(0., 1.);
        let gap = 5. + room * 3.;
        let mut bar = column()
            .id("settings-nav")
            .w(px(220.))
            .h_full()
            .flex_shrink_0()
            .overflow_y_scroll()
            .p(px(10.))
            .pr(px(18.))
            .gap(px(gap))
            .relative()
            .bg(rgb(SIDE));
        let links = [
            (
                "account",
                Tab::Sync,
                I::CircleUserRound,
                self.t("账户与同步", "Account & sync"),
            ),
            (
                "devices",
                Tab::Devices,
                I::MonitorSmartphone,
                self.t("设备", "Devices"),
            ),
            (
                "terminal",
                Tab::Terminal,
                I::SquareTerminal,
                self.t("终端", "Terminal"),
            ),
            ("sftp", Tab::Sftp, I::FolderOpen, "SFTP"),
            ("logs", Tab::Logs, I::Clock, self.t("日志", "Logs")),
            (
                "keys",
                Tab::Shortcuts,
                I::Keyboard,
                self.t("快捷键", "Shortcuts"),
            ),
            (
                "appearance",
                Tab::Appearance,
                I::Palette,
                self.t("外观与语言", "Appearance"),
            ),
            ("web", Tab::Web, I::Globe, "Web SSH"),
        ];
        // Animate in row units so a resize changes the geometry without retargeting the spring.
        if let Some(index) = links.iter().position(|(_, tab, _, _)| *tab == self.tab) {
            bar = bar.child(
                div()
                    .absolute()
                    .left(px(10.))
                    .right(px(18.))
                    .h(px(36.))
                    .bg(rgb(RAISED))
                    .rounded(px(10.))
                    .with_spring(
                        "settings-selection",
                        SpringAnimation::new(SpringConfig::new(900., 60., 1.)).to(index as f32),
                        move |el, row| el.top(px(10. + (36. + gap) * row)),
                    ),
            );
        }
        for (id, tab, icon, label) in links {
            bar = bar.child(
                nav_link(id, label, icon, self.tab == tab)
                    .when(tab == Tab::Appearance, |el| {
                        el.child(div().flex_1()).child(caption(
                            match self.pref.app_theme.as_str() {
                                "light" => self.t("浅色", "Light"),
                                "system" => self.t("系统", "System"),
                                _ => self.t("深色", "Dark"),
                            },
                        ))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.switch(tab, w, cx);
                        cx.notify();
                    })),
            );
        }
        bar = bar.child(
            div()
                .my(px(5.))
                .mx_2()
                .h(px(1.))
                .flex_shrink_0()
                .bg(rgb(RAISED)),
        );
        for (id, icon, label, url) in [
            (
                "docs",
                I::BookOpen,
                self.t("文档", "Documentation"),
                "https://github.com/xjfyt/TermFerry/tree/main/docs",
            ),
            (
                "feature",
                I::Lightbulb,
                self.t("建议新功能", "Request a feature"),
                "https://github.com/xjfyt/TermFerry/issues/new?title=Feature%3A%20",
            ),
            (
                "feedback",
                I::Bug,
                self.t("反馈问题", "Report a bug"),
                "https://github.com/xjfyt/TermFerry/issues/new",
            ),
            (
                "releases",
                I::ScrollText,
                self.t("更新记录", "Changelog"),
                "https://github.com/xjfyt/TermFerry/releases",
            ),
        ] {
            bar = bar.child(
                nav_link(id, label, icon, false)
                    .child(div().flex_1())
                    .child(caption("↗").text_size(px(16.)))
                    .on_click(move |_, _, cx| cx.open_url(url)),
            );
        }
        bar = bar.child(
            row()
                .px(px(12.))
                .h(px(36.))
                .flex_shrink_0()
                .gap(px(11.))
                .child(termferry_icons::glyph(I::Info, rgb(MUTED), 17.))
                .child(caption(self.t("版本", "Version")))
                .child(div().flex_1())
                .child(caption(env!("CARGO_PKG_VERSION"))),
        );
        let page = column()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|s, event: &gpui_kit::KeyDownEvent, w, cx| {
                let key = &event.keystroke;
                let close = key.key == "w"
                    && if cfg!(target_os = "macos") {
                        key.modifiers.platform
                    } else {
                        key.modifiers.control
                    };
                let esc = key.key == "escape";
                if !close && !esc {
                    return;
                }
                if esc
                    && [
                        &s.font,
                        &s.shell,
                        &s.term,
                        &s.keepalive,
                        &s.scrollback,
                        &s.app,
                        &s.suffix,
                        &s.search,
                        &s.theme_filter,
                        &s.web_filter,
                        &s.server,
                        &s.name,
                        &s.recovery,
                        &s.alias,
                    ]
                    .iter()
                    .any(|f| f.read(cx).is_composing())
                {
                    return;
                }
                cx.stop_propagation();
                w.prevent_default();
                if esc
                    && (s.to_confirm.take().is_some()
                        || s.revealed.take().is_some()
                        || s.highlight.take().is_some())
                {
                    cx.notify();
                } else {
                    s.close(w, cx);
                }
            }))
            .size_full()
            .gap_0()
            .bg(rgb(SIDE))
            .text_color(rgb(TEXT))
            .text_size(px(14.));
        let max_width = if self.tab == Tab::Devices { 680. } else { 600. };
        let mut content = section()
            .mx_auto()
            .max_w(px(max_width))
            .py(px(18. + 12. * room));
        if let Some((text, err)) = &self.message {
            content = content.child(
                caption(text.clone())
                    .p_3()
                    .rounded(px(CONTROL_RADIUS))
                    .bg(rgb(CARD))
                    .text_color(rgb(if *err { DANGER } else { SUCCESS })),
            );
        }
        let body = if let Some(label) = self.busy {
            card()
                .child(
                    row()
                        .child(
                            div()
                                .size(px(9.))
                                .rounded_full()
                                .bg(rgb(PRIMARY))
                                .with_animation(
                                    "waiting",
                                    Animation::new(Duration::from_millis(1100)).repeat(),
                                    |el, t| {
                                        el.opacity(0.45 + 0.55 * (t * std::f32::consts::PI).sin())
                                    },
                                ),
                        )
                        .child(label),
                )
                .child(row().child(button(
                    cx,
                    "abort",
                    self.t("取消等待", "Stop waiting"),
                    RAISED,
                    |s, _, _| {
                        if let Some(handle) = &s.abort {
                            handle.abort();
                        }
                    },
                )))
        } else if let Some(next) = &self.to_confirm {
            self.confirmation(next, cx)
        } else if let Some(code) = &self.revealed {
            self.show_code(code, cx)
        } else if self.tab == Tab::Terminal {
            self.terminal(cx)
        } else if self.tab == Tab::Appearance {
            self.appearance(cx)
        } else if self.tab == Tab::Sftp {
            self.sftp(cx)
        } else if self.tab == Tab::Logs {
            self.logs(cx)
        } else if self.tab == Tab::Shortcuts {
            self.shortcuts(cx)
        } else {
            let status = self.store.status();
            if self.tab == Tab::Sync {
                self.account(&status, cx)
            } else if !status.logged_in || !status.approved {
                let web = self.tab == Tab::Web;
                card()
                    .child(title(if web {"Web SSH"}else{self.t("登录设备","Devices")}))
                    .child(caption(if web {
                        self.t("登录后管理主机的网页连接。托管模式下，已同步的主机默认可从网页连接。", "Sign in to manage browser access. Managed servers enable Web SSH for synced hosts by default.")
                    } else {
                        self.t("登录后查看和撤销设备。托管账户可在网页端管理新设备自动授权。", "Sign in to review and revoke devices. Managed accounts can control automatic approval on the web.")
                    }))
                    .child(row().child(button(
                        cx,
                        "go-login",
                        self.t("账户与同步", "Account & sync"),
                        PRIMARY,
                        |s, w, cx| s.switch(Tab::Sync, w, cx),
                    )))
            } else if self.tab == Tab::Devices {
                self.devices(&status, cx)
            } else {
                self.publication(status.managed, cx)
            }
        };
        // Transient pages must not clamp the offset of the underlying, longer page.
        let transient = self.busy.is_some() || self.to_confirm.is_some() || self.revealed.is_some();
        let scroll = self.scroll.entry(self.tab).or_default();
        page.child(
            div()
                .flex()
                .gap_0()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(bar)
                .child(
                    div()
                        .id((
                            if transient {
                                "settings-overlay"
                            } else {
                                "settings-scroll"
                            },
                            self.tab as usize,
                        ))
                        .when(!transient, |el| el.track_scroll(scroll))
                        .rounded_tl(px(16.))
                        .bg(rgb(BG))
                        .min_w_0()
                        .h_full()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(20.))
                        .child(content.child(body).with_animation(
                            ("settings-tab", self.tab as usize),
                            enter(145),
                            |el, t| el.opacity(0.64 + 0.36 * t),
                        )),
                ),
        )
        .with_animation("settings-open", enter(185), |el, t| {
            el.opacity(0.76 + 0.24 * t)
        })
    }
}

use termferry_icons::palette::ui_rgb as rgb;
