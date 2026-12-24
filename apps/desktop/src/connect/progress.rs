//! The worker is the only source of connection milestones. Motion indicates
//! activity, never predicts a completion percentage or blocks the next frame.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    KnownHosts,
    Probe,
    SaveKey,
    Identity,
    Session,
    Terminal,
    Forward,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Stage {
    pub phase: Phase,
    pub is_jump: bool,
}

impl Phase {
    fn label(self, zh: bool) -> &'static str {
        match self {
            Self::KnownHosts => tr(zh, "正在检查已知主机…", "Checking known hosts…"),
            Self::Probe => tr(zh, "正在获取主机指纹…", "Requesting the host fingerprint…"),
            Self::SaveKey => tr(zh, "正在保存主机指纹…", "Saving the host fingerprint…"),
            Self::Identity => tr(zh, "正在检查登录信息…", "Checking login details…"),
            Self::Session => tr(zh, "正在建立 SSH 会话…", "Opening the SSH session…"),
            Self::Terminal => tr(zh, "正在启动远程终端…", "Starting the remote shell…"),
            Self::Forward => tr(zh, "正在启动端口转发…", "Starting port forwarding…"),
        }
    }

    pub(super) fn failure(self, zh: bool) -> &'static str {
        match self {
            Self::KnownHosts => tr(zh, "无法核对已知主机", "Could not check known hosts"),
            Self::Probe => tr(
                zh,
                "无法获取主机指纹",
                "Could not retrieve the host fingerprint",
            ),
            Self::SaveKey => tr(zh, "无法保存指纹", "Could not save the host fingerprint"),
            Self::Identity => tr(
                zh,
                "无法使用此登录信息",
                "Could not use these login details",
            ),
            Self::Session => tr(zh, "SSH 连接失败", "SSH connection failed"),
            Self::Terminal => tr(zh, "无法启动远程终端", "Could not start a remote shell"),
            Self::Forward => tr(zh, "无法启动端口转发", "Could not start port forwarding"),
        }
    }
}

impl Pending {
    pub(super) fn active_host(&self) -> &Host {
        if self.stage.is_jump {
            self.jump.as_ref().unwrap_or(&self.host)
        } else {
            &self.host
        }
    }

    fn caption(&self, zh: bool) -> String {
        let host = &self.host;
        let protocol = match &self.target {
            Placement::Files(FilePanel::Left) => tr(zh, "SFTP · 左栏", "SFTP · Left pane"),
            Placement::Files(FilePanel::Right) => tr(zh, "SFTP · 右栏", "SFTP · Right pane"),
            Placement::Monitor => tr(zh, "资源监控", "Monitoring"),
            Placement::Forward(..) => tr(zh, "端口转发", "Port forwarding"),
            _ => "SSH",
        };
        let user = if host.username.is_empty() {
            String::new()
        } else {
            format!("{}@", host.username)
        };
        let addr = if host.host.contains(':') && !host.host.starts_with('[') {
            format!("[{}]", host.host)
        } else {
            host.host.clone()
        };
        let via = self
            .jump
            .as_ref()
            .map(|hop| format!("   ·   {} {}", tr(zh, "经由", "via"), hop.display_name()))
            .unwrap_or_default();
        format!("{protocol}   ·   {user}{addr}:{}{via}", host.port)
    }
}

const FAIL: u32 = 0xff616b;

fn action(id: impl Into<ElementId>, label: &'static str, primary: bool) -> Stateful<Div> {
    row()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .justify_center()
        .h(px(36.))
        .flex_shrink_0()
        .px(px(16.))
        .rounded(px(10.))
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(if primary { BLUE } else { 0x303748 }))
        .text_color(if primary {
            gpui_kit::rgb(0xffffff)
        } else {
            rgb(TEXT)
        })
        .hover(move |s| s.bg(rgb(if primary { 0x348ff0 } else { RAISED })))
        .active(|s| s.opacity(0.78))
        .child(label)
}

impl Stage {
    fn status(self, zh: bool) -> String {
        let label = self.phase.label(zh);
        if self.is_jump {
            format!("{} · {label}", tr(zh, "跳板机", "Jump host"))
        } else {
            label.into()
        }
    }
}

impl Pending {
    pub(super) fn log_text(&self, zh: bool) -> String {
        // Only local phase names and the connection error. Prompt content can
        // contain server-supplied challenges and must never enter the log.
        let mut lines: Vec<_> = self.history.iter().map(|stage| stage.status(zh)).collect();
        if let Some(error) = &self.error {
            lines.push(error.clone());
        }
        lines.join("\n")
    }

    fn rail(&self) -> Div {
        let failed = self.error.is_some();
        let challenge = self.prompt.as_ref().map(|q| &q.question.challenge);
        let username = matches!(challenge, Some(Challenge::Username(_)))
            && !self.prompt.as_ref().is_some_and(|q| q.keys_only);
        let start = if username { I::UserRound } else { I::Plug };
        let middle = match challenge {
            Some(Challenge::Fingerprint(..)) => I::FingerprintPattern,
            _ if matches!(
                self.stage.phase,
                Phase::KnownHosts | Phase::Probe | Phase::SaveKey
            ) =>
            {
                I::FingerprintPattern
            }
            _ => I::KeyRound,
        };
        let step = match self.stage.phase {
            Phase::KnownHosts | Phase::Probe if challenge.is_none() => 0,
            Phase::Terminal | Phase::Forward => 2,
            _ => 1,
        };
        let mut rail = row().gap_0().px_2().w_full();
        let end = match self.target {
            Placement::Forward(..) => I::ArrowRightLeft,
            Placement::Files(_) => I::FolderOpen,
            Placement::Monitor => I::LayoutDashboard,
            _ => I::Terminal,
        };
        for (index, icon) in [start, middle, end].into_iter().enumerate() {
            if (failed || username) && index == 1 {
                continue;
            }
            let color = if failed {
                FAIL
            } else if index <= step {
                BLUE
            } else {
                0x535763
            };
            if index > 0 {
                rail = rail.child(div().flex_1().h(px(4.)).bg(rgb(color)));
            }
            let dot = row()
                .justify_center()
                .size(px(24.))
                .rounded_full()
                .bg(rgb(color))
                .child(termferry_icons::glyph(icon, gpui_kit::rgb(0xffffff), 14.));
            if !failed && challenge.is_none() && index == step {
                rail = rail.child(
                    dot.relative().with_animation(
                        ("active-stage", self.attempt),
                        Animation::new(Duration::from_millis(1100))
                            .repeat_synced()
                            .with_max_fps(30.),
                        |el, t| {
                            el.child(
                                div()
                                    .absolute()
                                    .inset(px(-5. * t))
                                    .rounded_full()
                                    .border_2()
                                    .border_color(rgb(BLUE))
                                    .opacity(1. - t),
                            )
                        },
                    ),
                );
            } else {
                rail = rail.child(dot);
            }
        }
        rail
    }
}

impl Desktop {
    pub(crate) fn connection_view(&self, id: usize, w: &Window, cx: &Cx) -> impl IntoElement {
        let mut page = col()
            .id(("connection-page", id))
            .flex_1()
            .h_full()
            .overflow_y_scroll()
            .bg(rgb(0x131727))
            .text_color(rgb(TEXT))
            .items_center();
        if let Some(p) = self.attempt(id) {
            let top = ((f32::from(w.viewport_size().height) - 550.) * 0.28 + 22.).clamp(24., 92.);
            page = page.child(
                col()
                    .w(px(436.))
                    .max_w_full()
                    .px_5()
                    .pt(px(top))
                    .pb_8()
                    .flex_shrink_0()
                    .gap(px(26.))
                    .child(self.connection_header(p, cx))
                    .child(p.rail())
                    .child(self.connection_body(p, cx)),
            );
        }
        div().flex().size_full().child(page).children(
            self.panel
                .clone()
                .map(|panel| col().w(px(340.)).flex_shrink_0().h_full().child(panel)),
        )
    }

    fn connection_header(&self, p: &Pending, cx: &Cx) -> Div {
        let id = p.attempt;
        let title = if p.error.is_some() {
            if p.copied_log {
                self.t("已复制", "Copied")
            } else {
                self.t("复制日志", "Copy logs")
            }
        } else if p.show_log {
            self.t("隐藏日志", "Hide logs")
        } else {
            self.t("查看日志", "Show logs")
        };
        row()
            .px_2()
            .gap_4()
            .w_full()
            .child(termferry_icons::badge(&self.os_for(&p.host), 40.))
            .child(
                col()
                    .flex_1()
                    .gap_1()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(p.host.display_name().to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .truncate()
                            .child(p.caption(self.prefs.zh)),
                    ),
            )
            .child(
                action(("log-toggle", id), title, false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(p) = this.pending.iter_mut().find(|p| p.attempt == id) {
                            if p.error.is_some() {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    p.log_text(this.prefs.zh),
                                ));
                                p.copied_log = true;
                            } else {
                                p.show_log = !p.show_log;
                            }
                            cx.notify();
                        }
                    },
                )),
            )
    }

    fn close_connection(&self, id: usize, cx: &Cx) -> Stateful<Div> {
        action(("cancel-connect", id), self.t("关闭", "Close"), false)
            .on_click(cx.listener(move |this, _, w, cx| this.cancel_attempt(id, w, cx)))
    }

    fn connection_body(&self, p: &Pending, cx: &Cx) -> Div {
        let id = p.attempt;
        let mut body = col().w_full().gap_5();
        if p.error.is_some() {
            body = body.child(
                div()
                    .text_color(rgb(FAIL))
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_center()
                    .child(self.t("连接失败", "Connection failed")),
            );
        }
        if p.error.is_some() || p.show_log {
            body = body.child(
                col()
                    .id(("attempt-log", id))
                    .w_full()
                    .flex_shrink_0()
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .bg(rgb(SIDE))
                    .rounded(px(15.))
                    .p_5()
                    .line_height(px(22.))
                    .child(p.log_text(self.prefs.zh)),
            );
        }
        if p.error.is_some() {
            return body.child(
                row()
                    .gap(px(10.))
                    .mt_3()
                    .child(self.close_connection(id, cx))
                    .when(
                        self.panel.is_none()
                            && (p.id.is_empty() || self.records.iter().any(|r| r.id == p.id)),
                        |el| {
                            el.child(
                                action(("edit-failed", id), self.t("编辑主机", "Edit host"), false)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.edit_attempt(id, w, cx)
                                    })),
                            )
                        },
                    )
                    .child(div().flex_1())
                    .when(self.panel.is_none(), |el| {
                        el.child(
                            action(("retry", id), self.t("重新连接", "Start over"), true).on_click(
                                cx.listener(move |this, _, w, cx| this.retry_attempt(id, w, cx)),
                            ),
                        )
                    }),
            );
        }
        if let Some(prompt) = &p.prompt {
            return body.child(self.challenge(id, prompt, cx).with_animation(
                ("verify", prompt.serial),
                enter(145),
                |el, t| el.opacity(t),
            ));
        }
        body.items_center()
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .child(p.stage.status(self.prefs.zh)),
            )
            .child(self.close_connection(id, cx))
    }

    fn challenge(&self, id: usize, prompt: &Prompt, cx: &Cx) -> Div {
        let serial = prompt.serial;
        let mut body = col().w_full().flex_shrink_0().gap(px(18.));
        let mut actions = row()
            .w_full()
            .mt_3()
            .gap(px(10.))
            .child(self.close_connection(id, cx));
        if let Challenge::Fingerprint(value, _) = &prompt.question.challenge {
            let copy = if prompt.copied {
                self.t("已复制", "Copied")
            } else {
                self.t("复制指纹", "Copy fingerprint")
            };
            body = body
                .gap_5()
                .child(
                    div()
                        .text_size(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(self.t("确认连接此主机？", "Connect to this host?")),
                )
                .child(prompt.question.description.clone())
                .child(self.t(
                    "首次连接，请通过可信渠道核对主机指纹。",
                    "First connection. Verify the host fingerprint through a trusted source.",
                ))
                .child(
                    col()
                        .gap_2()
                        .child(
                            row()
                                .child(
                                    div()
                                        .text_color(rgb(MUTED))
                                        .child(self.t("主机指纹", "Host fingerprint")),
                                )
                                .child(div().flex_1())
                                .child(
                                    button(
                                        ("copy-fingerprint", serial),
                                        if prompt.copied { I::Check } else { I::Copy },
                                        copy,
                                    )
                                    .role(Role::Button)
                                    .aria_label(copy)
                                    .text_color(rgb(ACCENT))
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if let Some(q) = this.question_mut(id, serial)
                                                && let Challenge::Fingerprint(value, _) =
                                                    &q.question.challenge
                                            {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    value.clone(),
                                                ));
                                                q.copied = true;
                                                cx.notify();
                                            }
                                        },
                                    )),
                                ),
                        )
                        .child(
                            div()
                                .font_family("monospace")
                                .text_size(px(12.))
                                .child(value.clone()),
                        ),
                )
                .child(self.t(
                    "要将此指纹保存到已知主机吗？",
                    "Add this fingerprint to known hosts?",
                ));
            actions = actions.child(div().flex_1());
            for (key, label, trust) in [
                ("once", self.t("仅本次继续", "Continue once"), Trust::Once),
                (
                    "remember",
                    self.t("保存并继续", "Add and continue"),
                    Trust::Remember,
                ),
            ] {
                actions = actions.child(
                    action((key, serial), label, trust == Trust::Remember)
                        .when(!self.prefs.zh, |el| el.px_3())
                        .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                            if e.click_count() <= 1 {
                                this.answer(id, serial, Some(trust), w, cx);
                            }
                        })),
                );
            }
        } else {
            if !matches!(prompt.question.challenge, Challenge::Username(_))
                || self.attempt(id).is_some_and(|p| p.jump.is_some())
            {
                body = body.child(
                    div()
                        .text_color(rgb(MUTED))
                        .child(prompt.question.description.clone()),
                );
            }
            for ((label, visible), field) in prompt.question.fields.iter().zip(&prompt.inputs) {
                let input = Styled::h(Input::new(field).aria_label(label.clone()), px(36.))
                    .rounded(px(10.))
                    .bg(rgb(0x131727))
                    .border_1()
                    .border_color(rgb(RAISED));
                if matches!(prompt.question.challenge, Challenge::Interactive(_)) {
                    body = body.child(label.clone());
                }
                body = body.child(if *visible { input } else { input.mask_toggle() });
            }
            if let Some(search) = &prompt.search {
                body = body.child(self.credential_list(id, prompt, search, cx));
                if prompt.keys_only && self.view == View::Connecting(id) {
                    actions = actions.child(
                        action(("add-key", serial), self.t("添加密钥", "Add key"), false)
                            .on_click(cx.listener(|this, _, w, cx| this.add_connection_key(w, cx))),
                    );
                }
            }
            let enabled = prompt.ready(&self.records, cx);
            actions = actions.child(div().flex_1()).child(
                action(("answer", serial), self.t("继续", "Continue"), enabled)
                    .when(!enabled, |el| el.opacity(0.48).cursor_default())
                    .when(enabled, |el| {
                        el.on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                            if e.click_count() <= 1 {
                                this.answer(id, serial, None, w, cx);
                            }
                        }))
                    }),
            );
        }
        body.child(actions)
    }
}
