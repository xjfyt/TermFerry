use super::*;
use termferry_model::{OS_ICONS, TERMINAL_THEMES, terminal_palette};

pub(super) const CARD: u32 = 0x282c3e;
pub(super) const LINE: u32 = 0x444859;

fn section() -> Div {
    column()
        .w_full()
        .flex_shrink_0()
        .p(px(20.))
        .gap(px(10.))
        .bg(rgb(CARD))
        .rounded(px(10.))
}

fn caption(s: &'static str) -> Div {
    div()
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(s)
}

impl Draft {
    fn entry(&self, id: &str, title: &'static str) -> Div {
        let field = Styled::h(
            Input::new(&self.fields[id]).aria_label(title),
            px(if id == "port" { 28. } else { 36. }),
        )
        .text_size(px(14.))
        .bg(rgb(CARD))
        .rounded(px(9.))
        .border_1()
        .border_color(rgb(LINE));
        let field = match id {
            "direct-password" => field
                .content_type(InputContentType::Password)
                .mask_toggle()
                .prefix(glyph(I::Lock, 15., MUTED)),
            "username" => field.prefix(glyph(I::UserRound, 15., MUTED)),
            "tags" => field.prefix(glyph(I::Tags, 15., MUTED)),
            _ => field,
        };
        div().min_w_0().child(field)
    }
}

impl Panel {
    pub(super) fn host_header(&self, cx: &Context<Self>) -> Div {
        let menu = self
            .draft
            .as_ref()
            .is_some_and(|d| d.picker == Some(Pick::Menu));
        let tool = |id: &'static str, icon: I, action: Action| {
            row()
                .id(id)
                .role(gpui_kit::Role::Button)
                .aria_label(if id == "host-more" {
                    self.t("更多操作", "More actions")
                } else {
                    self.t("收起主机详情", "Close host details")
                })
                .size(px(32.))
                .rounded(px(8.))
                .cursor_pointer()
                .justify_center()
                .bg(rgb(if menu && id == "host-more" {
                    0x32496c
                } else {
                    CARD
                }))
                .hover(|s| s.bg(rgb(LINE)))
                .active(|s| s.bg(rgb(0x32496c)))
                .child(glyph(icon, 19., TEXT))
                .on_click(cx.listener(move |p, _, w, cx| p.run(action.clone(), w, cx)))
        };
        let mut bar = column()
            .gap_0()
            .flex_shrink_0()
            .bg(rgb(CARD))
            .border_b_1()
            .border_color(rgb(RAISED))
            .child(
                row()
                    .px(px(16.))
                    .h(px(57.))
                    .gap_1()
                    .child(caption(self.title()).text_size(px(16.)))
                    .children(
                        self.has_pending_edits()
                            .then(|| div().size(px(6.)).rounded_full().bg(rgb(SKY))),
                    )
                    .child(div().flex_1())
                    .when(self.has_pending_edits(), |el| {
                        el.child(
                            self.button("save", self.t("保存", "Save"), Action::Save(false), cx)
                                .ghost()
                                .text_color(rgb(SKY)),
                        )
                    })
                    .child(tool("host-more", I::Ellipsis, Action::Pick(Pick::Menu)))
                    .child(tool("host-close", I::ArrowRightToLine, Action::Back)),
            );
        if let Some(d) = &self.draft
            && menu
        {
            let mut actions = row().flex_wrap().gap_1().justify_end().px_3().pb_2().when(
                !self.has_pending_edits(),
                |el| {
                    el.child(
                        self.button("save-menu", self.t("保存", "Save"), Action::Save(false), cx)
                            .ghost(),
                    )
                },
            );
            if let Some(h) = self.host_preview(cx)
                && !h.host.is_empty()
            {
                actions = actions.child(
                    self.button(
                        "copy-address",
                        self.t("复制地址", "Copy address"),
                        Action::Copy(h.host),
                        cx,
                    )
                    .ghost(),
                );
            }
            if let Some(old) = &d.original {
                actions = actions.child(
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
            bar = bar.child(reveal("host-actions", actions));
        }
        bar
    }

    fn option_list(&self, d: &Draft, which: Pick, cx: &Context<Self>) -> Div {
        let h = &d.base;
        let keys: &[(&str, &str)] = &[("del", "DEL  ·  ^?"), ("bs", "BS  ·  ^H")];
        let (id, selected, values, default) = match which {
            Pick::Os => ("os", &h.os_icon, OS_ICONS, self.t("自动识别", "Automatic")),
            Pick::Backspace => ("backspace", &h.backspace, keys, self.t("默认", "Default")),
            Pick::Theme => (
                "theme",
                &h.theme,
                TERMINAL_THEMES,
                self.t("跟随全局主题", "Global theme"),
            ),
            _ => unreachable!(),
        };
        let mut choices = column()
            .id(format!("options-{id}"))
            .max_h(px(210.))
            .overflow_y_scroll()
            .gap_1()
            .p_1()
            .bg(rgb(0x1c2031))
            .rounded(px(9.));
        for (slug, label) in std::iter::once(("", default)).chain(values.iter().copied()) {
            let active = slug == selected.as_str();
            let value = (!slug.is_empty()).then(|| slug.to_owned());
            let mut choice = row()
                .id(format!("choice-{id}-{slug}"))
                .flex_shrink_0()
                .cursor_pointer()
                .h(px(32.))
                .px_2()
                .rounded(px(6.))
                .bg(rgb(if active { 0x32496c } else { 0x1c2031 }))
                .hover(|s| s.bg(rgb(LINE)))
                .active(|s| s.bg(rgb(0x32496c)));
            if which == Pick::Os {
                choice = choice.child(termferry_icons::badge(slug, 21.));
            } else if which == Pick::Theme && !slug.is_empty() {
                let (bg, fg, cursor) = terminal_palette(slug);
                choice = choice.child(
                    row()
                        .rounded(px(4.))
                        .px_1()
                        .gap_1()
                        .bg(gpui_kit::rgb(bg))
                        .text_color(gpui_kit::rgb(fg))
                        .child("Aa")
                        .child(div().h(px(13.)).w(px(5.)).bg(gpui_kit::rgb(cursor))),
                );
            }
            choices = choices.child(
                choice
                    .child(div().flex_1().truncate().child(label.to_owned()))
                    .children(active.then_some(IconName::Check))
                    .on_click(cx.listener(move |p, _, w, cx| {
                        p.run(Action::Choose(which, value.clone()), w, cx)
                    })),
            );
        }
        div().child(
            choices
                .overflow_y_scrollbar()
                .id(format!("options-scroll-{id}")),
        )
    }

    fn setting(&self, d: &Draft, which: Pick, cx: &Context<Self>) -> Div {
        let (title, id, value) = if which == Pick::Theme {
            (
                self.t("终端主题", "Terminal theme"),
                "theme",
                TERMINAL_THEMES
                    .iter()
                    .find(|(k, _)| *k == d.base.theme)
                    .map(|(_, v)| *v)
                    .unwrap_or(self.t("跟随全局主题", "Global theme")),
            )
        } else {
            (
                self.t("退格键", "Backspace"),
                "backspace",
                match d.base.backspace.as_str() {
                    "del" => "DEL  ·  ^?",
                    "bs" => "BS  ·  ^H",
                    _ => self.t("默认", "Default"),
                },
            )
        };
        let open = d.picker == Some(which);
        column()
            .gap_1()
            .child(
                row()
                    .id(id)
                    .cursor_pointer()
                    .h(px(36.))
                    .border_1()
                    .border_color(rgb(if open { BLUE } else { LINE }))
                    .gap_2()
                    .px_3()
                    .rounded(px(8.))
                    .hover(|s| s.bg(rgb(0x32384d)))
                    .active(|s| s.bg(rgb(0x32496c)))
                    .child(glyph(
                        if which == Pick::Theme {
                            I::Palette
                        } else {
                            I::Delete
                        },
                        15.,
                        MUTED,
                    ))
                    .child(div().flex_shrink_0().text_color(rgb(MUTED)).child(title))
                    .child(
                        hint(value)
                            .min_w_0()
                            .truncate()
                            .flex_1()
                            .text_right()
                            .text_color(rgb(if open { SKY } else { MUTED })),
                    )
                    .child(glyph(
                        if open { I::ChevronUp } else { I::ChevronDown },
                        15.,
                        MUTED,
                    ))
                    .on_click(cx.listener(move |p, _, w, cx| p.run(Action::Pick(which), w, cx))),
            )
            .children(open.then(|| reveal(format!("{id}-list"), self.option_list(d, which, cx))))
    }

    pub(super) fn host_editor(&self, d: &Draft, all: &[Record], cx: &Context<Self>) -> Div {
        let personal = section().py(px(15.)).child(
            row()
                .gap_3()
                .child(termferry_icons::glyph(I::Vault, rgb(TEXT), 17.))
                .child(self.t("个人", "Personal")),
        );
        let os_open = d.picker == Some(Pick::Os);
        let slug = if d.base.os_icon.is_empty() {
            self.host_preview(cx)
                .map(|h| self.store.os_icon(&h))
                .unwrap_or_default()
        } else {
            d.base.os_icon.clone()
        };
        let address = section()
            .child(caption(self.t("地址", "Address")))
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        row()
                            .id("os")
                            .role(gpui_kit::Role::Button)
                            .aria_label(self.t("选择系统图标", "Choose OS icon"))
                            .cursor_pointer()
                            .flex_shrink_0()
                            .hover(|s| s.opacity(0.82))
                            .active(|s| s.opacity(0.65))
                            .child(termferry_icons::badge(&slug, 36.))
                            .on_click(
                                cx.listener(|p, _, w, cx| p.run(Action::Pick(Pick::Os), w, cx)),
                            ),
                    )
                    .child(
                        d.entry("address", self.t("IP 或主机名", "IP or hostname"))
                            .flex_1(),
                    ),
            )
            .children(os_open.then(|| reveal("os-list", self.option_list(d, Pick::Os, cx))));
        let general = section()
            .child(caption(self.t("常规", "General")))
            .child(d.entry("label", self.t("标签名称", "Label")))
            .child(self.picker(d, Pick::Group, all, cx))
            .child(d.entry("tags", self.t("标签", "Tags")))
            .child(self.setting(d, Pick::Backspace, cx));
        let port = self.t("端口", "Port");
        let ssh = section().pt(px(15.)).gap(px(14.)).child(
            row()
                .child(caption(self.t("SSH 端口", "SSH on")))
                .child(d.entry("port", port).w(px(78.)))
                .when(!self.zh, |el| el.child("port")),
        );
        let mut credentials = ssh
            .child(div().w_full().h(px(1.)).bg(rgb(RAISED)))
            .child(caption(self.t("凭据", "Credentials")))
            .child(d.entry("username", self.t("用户名", "Username")));
        if d.inline {
            credentials = credentials.child(reveal(
                "new-identity",
                column()
                    .gap_3()
                    .child(d.field(
                        "identity-name",
                        self.t("身份名称（默认使用主机名）", "Identity name (optional)"),
                    ))
                    .child(self.auth_editor(d, cx)),
            ));
        } else {
            if d.identity.is_none() {
                credentials =
                    credentials.child(d.entry("direct-password", self.t("密码", "Password")));
                if d.fields["direct-password"]
                    .read(cx)
                    .text()
                    .chars()
                    .next()
                    .is_some()
                {
                    credentials =
                        credentials.child(hint(self.credential_status(AuthKind::Password)));
                }
            }
            credentials = credentials.child(self.credential_controls(d, all, cx));
        }
        let toggle = if d.inline {
            self.t("返回", "Back")
        } else {
            self.t("新建身份或导入密钥", "New identity or key")
        };
        credentials = credentials.child(
            self.button("inline", toggle, Action::ToggleInline, cx)
                .icon(if d.inline {
                    IconName::ChevronLeft
                } else {
                    IconName::Plus
                })
                .ghost(),
        );
        let advanced = section()
            .child(caption(self.t("高级", "Advanced")))
            .child(self.picker(d, Pick::Jump, all, cx))
            .child(self.picker(d, Pick::Startup, all, cx))
            .child(hint(self.t(
                "启动片段只会粘贴到终端，不自动执行。",
                "Paste the snippet without running it.",
            )))
            .child(self.setting(d, Pick::Theme, cx));
        column()
            .w_full()
            .p(px(15.))
            .gap(px(15.))
            .flex_shrink_0()
            .child(personal)
            .child(address)
            .child(general)
            .child(credentials)
            .child(advanced)
            .child(section().child(d.multiline(self.t("备注", "Notes"), 84.)))
    }
}
