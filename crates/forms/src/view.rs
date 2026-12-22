mod host;
mod library;
use super::*;
use chrono::{DateTime, Local};
use gpui_kit::assets::IconName as I;
use gpui_kit::component::{
    IconName,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    input::{Input, InputContentType, Textarea},
};
use std::time::Duration;

const BASE: u32 = 0x1c2031;
const SURFACE: u32 = 0x3c4256;
const RAISED: u32 = 0x303747;
const TEXT: u32 = 0xffffff;
const MUTED: u32 = 0x999eb1;
const SKY: u32 = 0x89b7ff;
const SUCCESS: u32 = 0x8de2c2;
const DANGER: u32 = 0xff9caa;

const SIDE: u32 = 0x282c3e;
const BLUE: u32 = 0x2196f3;

// GPUI Kit tints custom buttons at rest. Override the resting fill as well
// as the interactive colors, and keep white independent of the UI palette.
fn accent(button: Button, cx: &App) -> Button {
    let fill = gpui_kit::rgb(0x176ad9);
    button
        .custom(
            ButtonCustomVariant::new(cx)
                .color(fill.into())
                .foreground(gpui_kit::rgb(0xffffff).into())
                .hover(gpui_kit::rgb(0x2378e6).into())
                .active(gpui_kit::rgb(0x1156b6).into()),
        )
        .bg(fill)
}

fn mode_button(button: Button, selected: bool) -> Button {
    let b = button.ghost().compact();
    if selected {
        b.bg(rgb(0x32496c)).text_color(rgb(TEXT))
    } else {
        b
    }
}

fn glyph(name: I, size: f32, color: u32) -> impl IntoElement {
    svg()
        .path(name.path())
        .size(px(size))
        .flex_shrink_0()
        .text_color(rgb(color))
}

fn reveal(id: impl Into<ElementId>, body: Div) -> impl IntoElement {
    body.with_animation(
        id,
        Animation::new(Duration::from_millis(145)).with_easing(ease_out_quint()),
        |el, v| el.opacity(v),
    )
}

fn row() -> Div {
    div().flex().items_center().gap_2()
}
fn column() -> Div {
    div().flex().flex_col().gap_2()
}
fn hint(text: impl Into<SharedString>) -> Div {
    div().text_xs().text_color(rgb(MUTED)).child(text.into())
}
fn heading(text: &'static str) -> Div {
    div()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}
fn card() -> Div {
    column()
        .bg(rgb(SIDE))
        .rounded(px(14.))
        .border_1()
        .border_color(rgb(RAISED))
        .p_4()
        .flex_shrink_0()
}

impl Panel {
    fn symbol(&self) -> I {
        match self.page {
            Page::Host(_) => I::Server,
            Page::Group(_) => I::FolderOpen,
            Page::Keys => I::KeyRound,
            Page::Forwards => I::ArrowRightLeft,
            Page::KnownHosts => I::ShieldCheck,
            Page::Snippets => I::Braces,
            Page::Logs => I::Clock,
            Page::Import => I::FileUp,
        }
    }

    fn title(&self) -> &'static str {
        match &self.page {
            Page::Host(None) => self.t("新建主机", "New host"),
            Page::Host(Some(_)) => self.t("编辑主机", "Edit host"),
            Page::Group(None) => self.t("新建分组", "New group"),
            Page::Group(Some(_)) => self.t("编辑分组", "Edit group"),
            Page::Keys => self.t("密钥与身份", "Keychain"),
            Page::KnownHosts => self.t("已知主机", "Known Hosts"),
            Page::Snippets => self.t("命令片段", "Snippets"),
            Page::Forwards => self.t("端口转发", "Port Forwarding"),
            Page::Logs => self.t("连接日志", "Logs"),
            Page::Import => self.t("导入 SSH 配置", "Import SSH config"),
        }
    }

    fn auth_name(&self, kind: AuthKind) -> &'static str {
        match kind {
            AuthKind::Password => self.t("密码", "Password"),
            AuthKind::Key => self.t("私钥", "Key"),
            AuthKind::KeyFile => self.t("密钥文件", "Key file"),
            AuthKind::Interactive => self.t("键盘交互", "Interactive"),
        }
    }

    fn forward_name(&self, kind: ForwardKind) -> &'static str {
        match kind {
            ForwardKind::Local => self.t("本地", "Local"),
            ForwardKind::Remote => self.t("远程", "Remote"),
            ForwardKind::Dynamic => self.t("动态", "Dynamic"),
        }
    }

    fn button(
        &self,
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .rounded(px(9.))
            .h(px(34.))
            .label(title)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run(action.clone(), window, cx);
            }))
    }

    fn picker(&self, d: &Draft, which: Pick, all: &[Record], cx: &Context<Self>) -> Div {
        let (label, placeholder, id, key) = match which {
            Pick::Group => (
                self.t("组", "Group"),
                self.t("未分组", "No group"),
                &d.group,
                "group",
            ),
            Pick::Identity => (
                self.t("身份", "Identity"),
                self.t("选择已有身份", "Select an identity"),
                &d.identity,
                "identity",
            ),
            Pick::Jump => (
                self.t("跳板机", "Jump host"),
                self.t("直接连接", "Direct connection"),
                &d.base.jump_id,
                "jump",
            ),
            Pick::Startup => (
                self.t("启动片段", "Startup snippet"),
                self.t("无", "None"),
                &d.base.startup_snippet_id,
                "startup",
            ),
            Pick::Os | Pick::Backspace | Pick::Theme | Pick::Menu => unreachable!(),
            Pick::Host => (
                self.t("SSH 主机", "SSH host"),
                self.t("请选择主机", "Select a host"),
                &d.host,
                "host",
            ),
        };
        let allow_jump = which == Pick::Jump && !d.is_jump_source(all);
        let options = all.iter().filter(|r| {
            matches!(
                (which, &r.data),
                (Pick::Group, Data::Group(_))
                    | (Pick::Identity, Data::Identity(_))
                    | (Pick::Startup, Data::Snippet(_))
                    | (Pick::Host, Data::Host(_))
            ) || (allow_jump && d.valid_jump(r))
        });
        let selected = id
            .as_ref()
            .map(|id| {
                options
                    .clone()
                    .find(|r| &r.id == id)
                    .map(|r| r.label())
                    .unwrap_or(self.t("当前设备不可用", "Unavailable on this device"))
            })
            .unwrap_or(placeholder);
        let open = d.picker == Some(which);
        let symbol = match which {
            Pick::Group => I::FolderOpen,
            Pick::Identity => I::KeyRound,
            Pick::Host | Pick::Jump => I::Server,
            Pick::Startup => I::Terminal,
            _ => unreachable!(),
        };
        let mut result = column().gap_1().child(hint(label)).child(
            row()
                .id(key)
                .rounded(px(9.))
                .bg(rgb(if which == Pick::Host {
                    BASE
                } else {
                    host::CARD
                }))
                .h(px(36.))
                .border_1()
                .border_color(rgb(if open { BLUE } else { host::LINE }))
                .px_3()
                .cursor_pointer()
                .hover(|s| s.border_color(rgb(SKY)).bg(rgb(0x32384d)))
                .active(|s| s.bg(rgb(0x32496c)))
                .child(glyph(symbol, 15., if open { SKY } else { MUTED }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(selected.to_owned()),
                )
                .child(glyph(
                    if open { I::ChevronUp } else { I::ChevronDown },
                    14.,
                    MUTED,
                ))
                .on_click(cx.listener(move |p, _, w, cx| p.run(Action::Pick(which), w, cx))),
        );
        if d.picker == Some(which) {
            let mut choices = column()
                .id(format!("choose-{key}"))
                .max_h(px(208.))
                .overflow_y_scroll()
                .p_1()
                .gap_1()
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(RAISED))
                .bg(rgb(SURFACE));
            choices = choices.child(
                self.button(
                    format!("none-{key}"),
                    if which == Pick::Identity {
                        self.t("使用密码或连接时询问", "Password or prompt")
                    } else {
                        placeholder
                    },
                    Action::Choose(which, None),
                    cx,
                )
                .ghost(),
            );
            for opt in options {
                let option_id = opt.id.clone();
                let mut label = opt.label().to_owned();
                match &opt.data {
                    Data::Identity(i) => {
                        label.push_str(&format!("  ·  {}  {}", i.username, self.auth_name(i.kind)))
                    }
                    Data::Host(h) => label.push_str(&format!("  ·  {}:{}", h.host, h.port)),
                    _ => {}
                }
                choices = choices.child(
                    row()
                        .id(format!("{key}-{option_id}"))
                        .flex_shrink_0()
                        .bg(rgb(if id.as_ref() == Some(&option_id) {
                            0x32496c
                        } else {
                            SURFACE
                        }))
                        .cursor_pointer()
                        .rounded(px(8.))
                        .px_2()
                        .py_1()
                        .text_color(rgb(if id.as_ref() == Some(&option_id) {
                            SKY
                        } else {
                            TEXT
                        }))
                        .hover(|s| s.bg(rgb(RAISED)))
                        .active(|s| s.bg(rgb(0x32496c)))
                        .child(div().flex_1().min_w_0().truncate().child(label))
                        .children((id.as_ref() == Some(&option_id)).then_some(IconName::Check))
                        .on_click(cx.listener(move |p, _, w, cx| {
                            p.run(Action::Choose(which, Some(option_id.clone())), w, cx)
                        })),
                );
            }
            result = result.child(reveal(format!("menu-{key}"), div().child(choices)));
        }
        result
    }

    fn auth_editor(&self, d: &Draft, cx: &Context<Self>) -> Div {
        let mut modes = row()
            .flex_wrap()
            .gap_1()
            .p_1()
            .rounded(px(12.))
            .bg(rgb(BASE));
        for (i, mode) in [
            AuthKind::Password,
            AuthKind::Key,
            AuthKind::KeyFile,
            AuthKind::Interactive,
        ]
        .into_iter()
        .enumerate()
        {
            let b = self.button(("method", i), self.auth_name(mode), Action::Auth(mode), cx);
            modes = modes.child(mode_button(b, d.auth == mode));
        }
        let mut editor = column().gap_3().child(modes);
        let old = d.old_identity();
        match d.auth {
            AuthKind::Password => {
                editor = editor.child(d.secret("password", self.t("密码", "Password")));
                if old.is_some() {
                    editor = editor.child(hint(self.t(
                        "留空保留现有密码。",
                        "Leave blank to keep the existing password.",
                    )));
                }
            }
            AuthKind::Key | AuthKind::KeyFile => {
                if d.auth == AuthKind::KeyFile {
                    editor = editor
                        .child(
                            d.field("key-path", self.t("本地私钥路径", "Local private key path")),
                        )
                        .child(self.button(
                            "path",
                            self.t("选择文件", "Browse…"),
                            Action::SelectFile(FileUse::KeyPath),
                            cx,
                        ));
                } else {
                    editor = editor.child(
                        row()
                            .flex_wrap()
                            .child(self.button(
                                "import-key",
                                self.t("导入私钥文件", "Import key file"),
                                Action::SelectFile(FileUse::Identity),
                                cx,
                            ))
                            .child(
                                self.button(
                                    "paste-key",
                                    self.t("从剪贴板粘贴", "Paste key"),
                                    Action::PasteKey,
                                    cx,
                                )
                                .ghost(),
                            ),
                    );
                    let state = if !d.key.is_empty() {
                        self.t(
                            "已读取私钥。如使用剪贴板，请及时清空。",
                            "Key loaded. If pasted, clear your clipboard.",
                        )
                    } else if old.is_some() {
                        self.t(
                            "已保存私钥。导入将替换原私钥。",
                            "A key is saved. Importing will replace it.",
                        )
                    } else {
                        self.t(
                            "支持 OpenSSH 或 PEM 私钥，内容不会显示。",
                            "OpenSSH or PEM. The contents stay hidden.",
                        )
                    };
                    editor = editor.child(hint(state));
                }
                editor = editor.child(d.secret(
                    "passphrase",
                    self.t("私钥口令（可选）", "Passphrase (optional)"),
                ));
                if old.is_some_and(|i| !i.passphrase.is_empty()) && d.key.is_empty() {
                    editor = editor.child(hint(self.t(
                        "原密钥未变时，留空保留原口令。",
                        "Blank keeps the passphrase for the same key.",
                    )));
                }
            }
            AuthKind::Interactive => {
                editor = editor.child(hint(
                    self.t("认证时显示服务器提示。", "Show challenges during login."),
                ));
            }
        }
        editor.child(hint(self.credential_status(d.auth)))
    }

    fn credential_status(&self, kind: AuthKind) -> &'static str {
        if kind == AuthKind::KeyFile || !self.store.status().sync_secrets {
            self.t(
                "该身份仅保存在此设备。",
                "This identity stays on this device.",
            )
        } else {
            self.t(
                "已启用凭据加密同步。",
                "Encrypted credential sync is enabled.",
            )
        }
    }

    fn editor(&self, d: &Draft, all: &[Record], cx: &Context<Self>) -> Div {
        let mut body = card().gap_4().w_full();
        let label = self.t("名称", "Label");
        match self.page {
            Page::Host(_) => return self.host_editor(d, all, cx),
            Page::Group(_) => {
                body = body.child(d.field("label", self.t("分组名称", "Group name")));
            }
            Page::Keys => {
                body = body
                    .child(d.field("label", label))
                    .child(d.field("username", self.t("用户名", "Username")))
                    .child(self.auth_editor(d, cx));
            }
            Page::Snippets => {
                body = body
                    .child(d.field("label", label))
                    .child(d.multiline(self.t("命令", "Command"), 180.))
                    .child(hint(self.t(
                        "片段可跨设备同步，请勿写入口令。",
                        "Snippets can sync across devices. Avoid embedding passwords.",
                    )));
            }
            Page::Forwards => {
                let mut modes = row()
                    .flex_wrap()
                    .gap_1()
                    .p_1()
                    .rounded(px(12.))
                    .bg(rgb(BASE));
                for (i, kind) in [
                    ForwardKind::Local,
                    ForwardKind::Remote,
                    ForwardKind::Dynamic,
                ]
                .into_iter()
                .enumerate()
                {
                    let b =
                        self.button(("mode", i), self.forward_name(kind), Action::Kind(kind), cx);
                    modes = modes.child(mode_button(b, d.kind == kind));
                }
                let help = match d.kind {
                    ForwardKind::Local => self.t(
                        "本机监听，经 SSH 服务器访问目标。",
                        "Listen here and reach the target via SSH.",
                    ),
                    ForwardKind::Remote => self.t(
                        "服务器监听，由本机访问目标。",
                        "Listen on the server and reach the target from here.",
                    ),
                    ForwardKind::Dynamic => self.t(
                        "本机监听，提供 SOCKS5 代理。",
                        "Run a local SOCKS5 proxy over SSH.",
                    ),
                };
                body = body
                    .child(modes)
                    .child(hint(help))
                    .child(d.field("label", label))
                    .child(self.picker(d, Pick::Host, all, cx))
                    .child(
                        row()
                            .child(
                                d.field("bind", self.t("监听 IP（回环）", "Listen IP (loopback)"))
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(d.field("bind-port", self.t("端口", "Port")).w(px(100.))),
                    );
                if d.kind != ForwardKind::Dynamic {
                    body = body.child(
                        row()
                            .child(
                                d.field("target", self.t("目标地址", "Destination"))
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(d.field("target-port", self.t("端口", "Port")).w(px(100.))),
                    );
                }
            }
            Page::Import => {
                body=body.child(hint(self.t("粘贴 SSH Config。仅导入明确指定的主机，跳过重名，不读取私钥或执行命令。",
                    "Paste SSH config. Only explicit hosts are imported. Duplicate names are skipped. No keys are loaded or commands run.")))
                    .child(self.button("open-config",self.t("打开 SSH 配置文件","Open SSH config file"),Action::SelectFile(FileUse::Config),cx))
                    .child(d.multiline("SSH Config",175.));
                if let Some(preview) = &d.preview {
                    let chosen = preview.selection(all);
                    let count = chosen.iter().filter(|ok| **ok).count();
                    body = body
                        .child(heading(self.t("预览", "Preview")))
                        .child(hint(format!("{count} / {}", chosen.len())));
                    for (n, h) in preview.report.hosts.iter().enumerate() {
                        let mut item = card()
                            .child(
                                row()
                                    .justify_between()
                                    .child(h.display_name().to_owned())
                                    .child(if chosen[n] {
                                        hint(self.t("新增", "New")).text_color(rgb(SUCCESS))
                                    } else {
                                        hint(self.t("跳过", "Skipped"))
                                    }),
                            )
                            .child(hint(format!("{}  {}:{}", h.username, h.host, h.port)));
                        if let Some(Some(path)) = preview.report.key_paths.get(n) {
                            item = item.child(hint(format!(
                                "{}   {}",
                                self.t("请另行关联密钥", "Link key separately"),
                                path
                            )));
                        }
                        body = body.child(item);
                    }
                    for warning in &preview.report.warnings {
                        body = body.child(hint(warning.clone()).text_color(rgb(0xf8bd7a)));
                    }
                }
            }
            _ => {}
        }
        div().p_4().w_full().max_w(px(752.)).child(body)
    }

    fn footer(&self, d: &Draft, cx: &Context<Self>) -> Div {
        let mut buttons = row()
            .gap_1()
            .bg(rgb(SIDE))
            .p_3()
            .border_t_1()
            .border_color(rgb(RAISED))
            .flex_shrink_0();
        if matches!(self.page, Page::Host(_)) {
            buttons = buttons
                .bg(rgb(host::CARD))
                .border_color(rgb(host::LINE))
                .p(px(15.))
                .gap_2();
        } else if let Some(old) = &d.original {
            buttons = buttons.child(
                self.button(
                    "delete",
                    self.t("删除", "Delete"),
                    Action::Remove(old.id.clone()),
                    cx,
                )
                .ghost()
                .text_color(rgb(DANGER)),
            );
        }
        buttons = buttons.child(div().flex_1()).child(
            self.button("cancel", self.t("取消", "Cancel"), Action::Back, cx)
                .ghost(),
        );
        if self.page == Page::Import {
            buttons = buttons.child(self.button(
                "preview",
                self.t("预览", "Preview"),
                Action::Preview,
                cx,
            ));
            if d.preview.is_some() {
                buttons = buttons.child(accent(
                    self.button("import", self.t("确认导入", "Import"), Action::Commit, cx),
                    cx,
                ));
            }
            return buttons;
        }
        let save = self.button("save", self.t("保存", "Save"), Action::Save(false), cx);
        if matches!(self.page, Page::Host(_)) {
            buttons.child(save.secondary().h(px(36.)).px_4()).child(
                accent(
                    self.button("connect", self.t("连接", "Connect"), Action::Save(true), cx),
                    cx,
                )
                .w(px(108.))
                .h(px(36.))
                .rounded(px(9.)),
            )
        } else {
            buttons.child(accent(save, cx))
        }
    }
}

impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = column()
            .size_full()
            .min_h_0()
            .gap_0()
            .bg(rgb(BASE))
            .text_color(rgb(TEXT))
            .text_sm();
        let area = (f32::from(w.viewport_size().width) - 185.).max(0.);
        let library = matches!(
            self.page,
            Page::Keys | Page::Forwards | Page::Snippets | Page::KnownHosts | Page::Logs
        );
        let split = library && self.draft.is_some() && area >= 674.;
        let drawer = matches!(self.page, Page::Host(_) | Page::Group(_));
        if drawer {
            root = root.bg(rgb(BASE)).border_l_1().border_color(rgb(RAISED));
        }
        let header = row()
            .h(px(57.))
            .bg(rgb(SIDE))
            .px_4()
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgb(if drawer { RAISED } else { BASE }))
            .child(
                row()
                    .size(px(32.))
                    .rounded(px(10.))
                    .justify_center()
                    .bg(rgb(0x30394d))
                    .child(glyph(self.symbol(), 17., SKY)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if library && self.draft.is_some() {
                        self.edit_title()
                    } else {
                        self.title()
                    }),
            )
            .children(
                self.has_pending_edits()
                    .then(|| hint(self.t("未保存", "Unsaved")).text_color(rgb(0xf8bd7a))),
            )
            .child(
                row()
                    .id("dismiss")
                    .size(px(28.))
                    .rounded(px(8.))
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(RAISED)))
                    .active(|s| s.bg(rgb(0x32496c)))
                    .child(glyph(I::X, 16., MUTED))
                    .on_click(cx.listener(|p, _, w, cx| {
                        let action = if p.draft.is_some() {
                            Action::Back
                        } else {
                            Action::Emit(Event::Close)
                        };
                        p.run(action, w, cx);
                    })),
            );
        root = if matches!(self.page, Page::Host(_)) {
            root.bg(rgb(0x1c2031))
                .border_color(rgb(0x1c2031))
                .text_size(px(14.))
                .text_color(rgb(0xffffff))
                .child(self.host_header(cx))
        } else if library && self.draft.is_none() {
            root
        } else {
            root.child(header)
        };
        let mut all = match self.records() {
            Ok(v) => v,
            Err(message) => return root.child(hint(message).p_4().text_color(rgb(DANGER))),
        };
        if self.page == Page::Logs {
            all.sort_by_key(|r| {
                std::cmp::Reverse(if let Data::Log(log) = &r.data {
                    log.at
                } else {
                    0
                })
            });
        } else {
            all.sort_by_cached_key(|r| r.label().to_lowercase());
        }
        if let Some(d) = &self.draft {
            root = root.child(
                div()
                    .id("edit-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(self.editor(d, &all, cx)),
            );
        } else if library {
            root = root.child(self.library(&all, area, cx));
        }
        if let Some((message, error)) = &self.feedback {
            root = root.child(
                hint(message.clone())
                    .text_color(rgb(if *error { DANGER } else { SUCCESS }))
                    .px_4()
                    .py_2(),
            );
        }
        if self.discard {
            root = root.child(
                card()
                    .m_3()
                    .gap_3()
                    .child(heading(
                        self.t("放弃未保存的更改？", "Discard unsaved changes?"),
                    ))
                    .child(
                        row()
                            .justify_end()
                            .child(
                                Button::new("keep")
                                    .rounded(px(9.))
                                    .label(self.t("继续编辑", "Keep editing"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.discard = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                self.button(
                                    "discard",
                                    self.t("放弃", "Discard"),
                                    Action::Discard,
                                    cx,
                                )
                                .danger(),
                            ),
                    ),
            );
        } else if let Some(record) = &self.confirm {
            let detail = match &record.data {
                Data::KnownHost(_) => self.t(
                    "删除后，下次连接需重新核对指纹。",
                    "Verify the fingerprint again on the next connection.",
                ),
                Data::Host(_) => self.t(
                    "已发布的 Web 授权需在设置中单独撤销。",
                    "Revoke any published Web access separately in Settings.",
                ),
                _ => self.t("此操作无法撤销。", "This action cannot be undone."),
            };
            root = root.child(
                card()
                    .m_3()
                    .gap_3()
                    .child(heading(self.t("确认删除？", "Confirm deletion?")))
                    .child(div().truncate().child(record.label().to_owned()))
                    .child(hint(detail))
                    .child(
                        row()
                            .justify_end()
                            .child(
                                Button::new("cancel-remove")
                                    .rounded(px(9.))
                                    .label(self.t("取消", "Cancel"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                self.button(
                                    "confirm-remove",
                                    self.t("删除", "Delete"),
                                    Action::ConfirmRemove(record.id.clone()),
                                    cx,
                                )
                                .danger(),
                            ),
                    ),
            );
        } else if let Some(d) = &self.draft {
            root = root.child(self.footer(d, cx));
        }
        if split {
            row()
                .size_full()
                .gap_0()
                .bg(rgb(BASE))
                .text_color(rgb(TEXT))
                .text_sm()
                .child(self.library(&all, area - 340., cx))
                .child(
                    root.w(px(340.))
                        .flex_shrink_0()
                        .border_l_1()
                        .border_color(rgb(SIDE)),
                )
        } else {
            root
        }
    }
}

impl Draft {
    fn field(&self, id: &str, label: &'static str) -> Div {
        let field = Input::new(&self.fields[id])
            .rounded(px(9.))
            .h(px(36.))
            .aria_label(label);
        let field = match id {
            "address" => field.prefix(glyph(I::Server, 15., MUTED)),
            "tags" => field.prefix(glyph(I::Tags, 15., MUTED)),
            "key-path" => field.prefix(glyph(I::KeyRound, 15., MUTED)),
            _ => field,
        };
        column().gap_1().child(hint(label)).child(field)
    }
    fn secret(&self, id: &str, label: &'static str) -> Div {
        column().gap_1().child(hint(label)).child(
            Input::new(&self.fields[id])
                .rounded(px(9.))
                .h(px(36.))
                .aria_label(label)
                .content_type(InputContentType::Password)
                .mask_toggle(),
        )
    }
    fn multiline(&self, label: &'static str, height: f32) -> Div {
        column().gap_1().child(hint(label)).child(
            Textarea::new(self.body.as_ref().expect("multiline field"))
                .rounded(px(9.))
                .aria_label(label)
                .h(px(height)),
        )
    }
}

use termferry_icons::palette::ui_rgb as rgb;
