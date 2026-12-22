//! Local preferences, device trust, vault recovery and opt-in Web SSH.
mod account;
mod publication;
mod web;

use anyhow::Result;
use gpui_kit::{
    Animation, AnimationExt, Context, Div, Entity, EventEmitter, FontWeight, Stateful, Window,
    assets::IconName as Icon,
    component::input::{Input, InputContentType, InputState},
    div,
    prelude::*,
    px, rgb, svg,
};
use std::time::Duration;
use termferry_model::{Preferences as LocalPrefs, Record, RecordData};
use termferry_vault::{Device, Status, Store};
use web::Target;
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct Preferences {
    pub zh: bool,
    pub font: String,
    pub font_size: f32,
    pub reconnect: bool,
    pub theme: String,
}

fn default_font() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    }
}

fn local_preferences(store: &Store) -> LocalPrefs {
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
    if prefs.font.trim().is_empty() {
        prefs.font = default_font().to_owned();
    }
    prefs
}

pub fn prefs(store: &Store) -> Preferences {
    let p = local_preferences(store);
    Preferences {
        zh: p.zh,
        font: p.font,
        font_size: p.font_size.into(),
        reconnect: p.reconnect,
        theme: p.theme,
    }
}

#[derive(Clone, Copy)]
pub enum Event {
    Close,
    Changed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Sync,
    Devices,
    Web,
}

enum Output {
    Updated,
    Devices(Vec<Device>),
    Targets(Vec<Target>),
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
}

pub struct Settings {
    store: Store,
    tab: Tab,
    zh: bool,
    server: Entity<InputState>,
    name: Entity<InputState>,
    recovery: Entity<InputState>,
    alias: Entity<InputState>,
    font: Entity<InputState>,
    size: u16,
    reconnect: bool,
    theme: String,
    devices: Vec<Device>,
    targets: Option<Vec<Target>>,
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

const BG: u32 = 0x151821;
const SIDE: u32 = 0x1c202c;
const CARD: u32 = 0x242a39;
const EDGE: u32 = 0x303747;
const TEXT: u32 = 0xe8edf7;
const MUTED: u32 = 0x99a6bf;
const SUCCESS: u32 = 0x80e1c6;
const DANGER: u32 = 0xff9ca6;
const RAISED: u32 = 0x343d50;
const PRIMARY: u32 = 0x307cf3;
const ALERT: u32 = 0x873747;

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
        .border_1()
        .border_color(rgb(EDGE))
        .p(px(20.))
        .gap(px(14.))
        .rounded(px(13.))
}

fn caption(text: impl Into<String>) -> Div {
    let text: String = text.into();
    div().text_size(px(13.)).text_color(rgb(MUTED)).child(text)
}

fn title(text: impl Into<String>) -> Div {
    let text: String = text.into();
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(16.))
        .child(text)
}

fn field(label: &'static str, state: &Entity<InputState>) -> Div {
    column()
        .gap_1()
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
    let hovered = match color {
        PRIMARY => 0x468bfa,
        ALERT => 0xa44352,
        _ => 0x414c65,
    };
    let id: String = id.into();
    div()
        .id(id)
        .bg(rgb(color))
        .text_color(rgb(if color == PRIMARY { 0xffffff } else { TEXT }))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .px_3()
        .py(px(7.))
        .rounded(px(8.))
        .flex_shrink_0()
        .hover(move |s| s.bg(rgb(hovered)))
        .child(label)
        .on_click(cx.listener(move |s, _, window, cx| {
            action(s, window, cx);
            cx.notify();
        }))
}

impl Settings {
    pub fn new(store: Store, zh: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let p = local_preferences(&store);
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
            zh,
            store,
            tab: Tab::General,
            server: input(status.server, false),
            name: input(name, false),
            recovery: input(String::new(), true),
            alias: input("default".into(), false),
            font: input(p.font, false),
            size: p.font_size,
            reconnect: p.reconnect,
            theme: p.theme,
            devices: vec![],
            targets: None,
            to_confirm: None,
            revealed: None,
            reveal_generation: 0,
            abort: None,
            busy: None,
            message: None,
        };
        // Approval can arrive through the background synchronizer on another device.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                if this
                    .update(cx, |s, cx| {
                        if s.tab != Tab::General {
                            let status = s.store.status();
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

    fn switch(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.tab = tab;
        self.message = None;
        self.revealed = None;
        self.to_confirm = None;
        self.recovery
            .update(cx, |r, cx| r.set_value("", window, cx));
        let status = self.store.status();
        if status.logged_in && status.approved {
            match tab {
                Tab::Devices => self.fetch_devices(cx),
                Tab::Web => self.web_request(web::Request::List, cx),
                _ => {}
            }
        }
    }

    fn save(&mut self, zh: bool, cx: &mut Context<Self>) {
        let font = self.font.read(cx).value().trim().to_owned();
        let data = LocalPrefs {
            zh,
            font: if font.is_empty() {
                default_font().to_owned()
            } else {
                font
            },
            font_size: self.size,
            reconnect: self.reconnect,
            theme: self.theme.clone(),
        };
        let result = self.store.put(&Record::new(RecordData::Preferences(data)));
        if result.is_ok() {
            self.zh = zh;
        }
        self.update_local(result, cx);
    }

    fn general(&self, cx: &Context<Self>) -> Div {
        let zh = self.zh;
        let r = self.reconnect;
        let language = card().child(
            row()
                .justify_between()
                .child(title(self.t("界面语言", "Language")))
                .child(
                    row()
                        .bg(rgb(SIDE))
                        .p(px(3.))
                        .rounded(px(10.))
                        .gap(px(2.))
                        .child(button(
                            cx,
                            "lang-zh",
                            "简体中文",
                            if zh { RAISED } else { SIDE },
                            |s, _, cx| s.save(true, cx),
                        ))
                        .child(button(
                            cx,
                            "lang-en",
                            "English",
                            if zh { SIDE } else { RAISED },
                            |s, _, cx| s.save(false, cx),
                        )),
                ),
        );
        let mut choices = row().gap_3();
        for (name, label, paper, ink, accent) in [
            (
                "dark",
                self.t("深夜", "Midnight"),
                0x161a29,
                0xdfe6f5,
                0x94dba5,
            ),
            (
                "forest",
                self.t("森林", "Forest"),
                0x101f20,
                0xd4eee1,
                0x7dd595,
            ),
            (
                "paper",
                self.t("纸张", "Paper"),
                0xfaf7ef,
                0x292e3b,
                0x286a48,
            ),
        ] {
            let selected = self.theme == name;
            choices = choices.child(
                column()
                    .id(name)
                    .flex_1()
                    .cursor_pointer()
                    .rounded(px(10.))
                    .p_2()
                    .gap_2()
                    .bg(rgb(SIDE))
                    .border_1()
                    .border_color(rgb(if selected { PRIMARY } else { EDGE }))
                    .hover(|el| el.border_color(rgb(0x629cfc)))
                    .child(
                        column()
                            .p_2()
                            .gap_1()
                            .bg(rgb(paper))
                            .rounded(px(6.))
                            .font_family(default_font())
                            .text_size(px(12.))
                            .child(div().text_color(rgb(accent)).child("$ pwd"))
                            .child(div().text_color(rgb(ink)).truncate().child("/home/dev")),
                    )
                    .child(
                        row()
                            .px_1()
                            .justify_between()
                            .child(div().text_size(px(13.)).child(label))
                            .when(selected, |el| {
                                el.child(
                                    svg()
                                        .path(Icon::CircleCheck.path())
                                        .size(px(15.))
                                        .text_color(rgb(0x73adff)),
                                )
                            }),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.theme = name.to_owned();
                        cx.notify();
                    })),
            );
        }
        let (bg, fg) = match self.theme.as_str() {
            "forest" => (0x101f20, 0x7dd595),
            "paper" => (0xfaf7ef, 0x286a48),
            _ => (0x161a29, 0x94dba5),
        };
        let terminal = card()
            .child(title(self.t("终端", "Terminal")))
            .child(choices)
            .child(
                row()
                    .items_end()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(field(self.t("等宽字体", "Monospace font"), &self.font)),
                    )
                    .child(
                        column()
                            .gap_1()
                            .child(caption(self.t("字号", "Font size")))
                            .child(
                                row()
                                    .child(button(cx, "smaller", "−", RAISED, |s, _, _| {
                                        s.size = (s.size - 1).max(9)
                                    }))
                                    .child(self.size.to_string())
                                    .child(button(cx, "larger", "＋", RAISED, |s, _, _| {
                                        s.size = (s.size + 1).min(36)
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(bg))
                    .text_color(rgb(fg))
                    .font_family(self.font.read(cx).value())
                    .text_size(px(f32::from(self.size)))
                    .truncate()
                    .child("dev@TermFerry ~ $ pwd")
                    .with_animation(
                        (
                            "palette",
                            self.theme.bytes().next().unwrap_or_default() as usize,
                        ),
                        Animation::new(Duration::from_millis(140)),
                        |el, t| el.opacity(0.6 + 0.4 * t),
                    ),
            )
            .child(
                row()
                    .pt_3()
                    .border_t_1()
                    .border_color(rgb(RAISED))
                    .justify_between()
                    .child(self.t("网络中断后自动重连", "Reconnect after network loss"))
                    .child(button(
                        cx,
                        "reconnect",
                        if r {
                            self.t("已开启", "On")
                        } else {
                            self.t("已关闭", "Off")
                        },
                        if r { PRIMARY } else { RAISED },
                        |s, _, _| s.reconnect = !s.reconnect,
                    )),
            )
            .child(caption(self.t(
                "终端偏好仅保存在当前设备。",
                "Terminal preferences are saved on this device only.",
            )))
            .child(
                row()
                    .justify_end()
                    .child(button(
                        cx,
                        "save-pref",
                        self.t("保存偏好", "Save preferences"),
                        PRIMARY,
                        |s, _, cx| s.save(s.zh, cx),
                    ))
                    .child(button(
                        cx,
                        "default-font",
                        self.t("恢复默认", "Defaults"),
                        RAISED,
                        |s, w, cx| {
                            s.font
                                .update(cx, |f, cx| f.set_value(default_font(), w, cx));
                            s.size = 14;
                            s.reconnect = false;
                            s.theme = "dark".into();
                        },
                    )),
            );
        column().child(language).child(terminal)
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.store.status();
        let mut bar = row().flex_wrap().gap_2().flex_shrink_0();
        for (id, tab, icon, label) in [
            (
                "general",
                Tab::General,
                Icon::SlidersHorizontal,
                self.t("常规", "General"),
            ),
            (
                "account",
                Tab::Sync,
                Icon::Cloud,
                self.t("账户与同步", "Account & sync"),
            ),
            (
                "devices",
                Tab::Devices,
                Icon::Monitor,
                self.t("设备", "Devices"),
            ),
            ("web", Tab::Web, Icon::Globe, "Web SSH"),
        ] {
            let selected = self.tab == tab;
            let ink = if selected { 0x8abdff } else { MUTED };
            bar = bar.child(
                row()
                    .id(id)
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .rounded(px(8.))
                    .text_color(rgb(ink))
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.))
                    .bg(rgb(if selected { 0x233958 } else { SIDE }))
                    .hover(|el| el.bg(rgb(0x2b3c54)).text_color(rgb(TEXT)))
                    .child(svg().path(icon.path()).size(px(16.)).text_color(rgb(ink)))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.switch(tab, w, cx);
                        cx.notify();
                    })),
            );
        }
        let header = column()
            .w_full()
            .bg(rgb(SIDE))
            .flex_shrink_0()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(rgb(EDGE))
            .child(
                row()
                    .w_full()
                    .mx_auto()
                    .max_w(px(760.))
                    .justify_between()
                    .child(bar)
                    .child(
                        row()
                            .id("settings-close")
                            .p_2()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|el| el.bg(rgb(RAISED)))
                            .child(
                                svg()
                                    .path(Icon::X.path())
                                    .size(px(17.))
                                    .text_color(rgb(TEXT)),
                            )
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Close))),
                    ),
            );
        let page = column()
            .size_full()
            .gap_0()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .text_size(px(14.))
            .child(header);
        let mut content = column()
            .w_full()
            .mx_auto()
            .max_w(px(760.))
            .py_5()
            .gap_4()
            .child(
                div()
                    .text_size(px(21.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(match self.tab {
                        Tab::General => self.t("常规设置", "General settings"),
                        Tab::Sync => self.t("账户与同步", "Account & sync"),
                        Tab::Devices => self.t("设备管理", "Device management"),
                        Tab::Web => self.t("网页连接", "Web SSH access"),
                    }),
            );
        if let Some((text, err)) = &self.message {
            content = content.child(
                caption(text.clone())
                    .p_3()
                    .rounded_md()
                    .bg(rgb(if *err { 0x392831 } else { 0x1c3537 }))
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
        } else if self.tab == Tab::General {
            self.general(cx)
        } else if self.tab == Tab::Sync {
            self.account(&status, cx)
        } else if !status.logged_in || !status.approved {
            card()
                .child(self.t(
                    "请先完成登录和设备授权。",
                    "Sign in and approve this device first.",
                ))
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
            self.publication(cx)
        };
        page.child(
            div()
                .id(("settings-scroll", self.tab as usize))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_4()
                .child(content.child(body).with_animation(
                    ("settings-tab", self.tab as usize),
                    Animation::new(Duration::from_millis(160)),
                    |el, t| el.opacity(0.5 + 0.5 * t).top(px(5. * (1. - t) * (1. - t))),
                )),
        )
    }
}
