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
            Placement::Files(_) => "SFTP",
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

// A single clock drives all pulses on the active leg. The leg behind a
// verified jump stays lit, and the next leg stays idle until its turn.
fn path(mut scene: Div, from: f32, to: f32, active: bool, complete: bool, t: f32) -> Div {
    scene = scene.child(
        div()
            .absolute()
            .left(px(from))
            .top(px(69.))
            .w(px(to - from))
            .h(px(2.))
            .rounded_full()
            .bg(rgb(if complete { MINT } else { RAISED })),
    );
    if active {
        for i in 0..4 {
            let phase = (t + 1. - i as f32 * 0.052).fract();
            let size = 6. - i as f32;
            let opacity = (std::f32::consts::PI * phase).sin() * (1. - i as f32 * 0.16);
            scene = scene.child(
                div()
                    .absolute()
                    .left(px(from + (to - from) * phase - size / 2.))
                    .top(px(70. - size / 2.))
                    .size(px(size))
                    .rounded_full()
                    .bg(rgb(ACCENT))
                    .opacity(opacity),
            );
        }
    }
    scene
}

fn route(mut scene: Div, hop: Option<&str>, destination: &str, is_jump: bool, t: f32) -> Div {
    let end = if hop.is_some() { 338. } else { 254. };
    let active = if is_jump { 203. } else { end };
    if hop.is_some() {
        scene = path(scene, 85., 180., is_jump, !is_jump, t);
        scene = path(scene, 226., end - 32., !is_jump, false, t);
    } else {
        scene = path(scene, 85., end - 32., true, false, t);
    }
    for phase in [t, (t + 0.5).fract()] {
        let radius = if is_jump { 24. } else { 32. } + phase * 37.;
        scene = scene.child(
            div()
                .absolute()
                .left(px(active - radius))
                .top(px(70. - radius))
                .size(px(radius * 2.))
                .rounded_full()
                .bg(rgba(0x2196f322))
                .border_1()
                .border_color(rgba(0x2196f38c))
                .opacity((1. - phase).powi(2)),
        );
    }
    scene = scene.child(
        row()
            .absolute()
            .left(px(39.))
            .top(px(47.))
            .size(px(46.))
            .rounded(px(13.))
            .bg(rgb(SIDE))
            .border_1()
            .border_color(rgb(RAISED))
            .justify_center()
            .child(glyph(I::SquareTerminal, 24., MUTED)),
    );
    if let Some(slug) = hop {
        scene = scene.child(
            termferry_icons::badge(slug, 46.)
                .absolute()
                .left(px(180.))
                .top(px(47.)),
        );
        if !is_jump {
            scene = scene.child(
                row()
                    .absolute()
                    .left(px(212.))
                    .top(px(79.))
                    .size(px(20.))
                    .rounded_full()
                    .bg(rgb(SIDE))
                    .border_1()
                    .border_color(rgb(MINT))
                    .justify_center()
                    .child(glyph(I::Check, 12., MINT)),
            );
        }
    }
    scene.child(
        termferry_icons::badge(destination, 64.)
            .absolute()
            .left(px(end - 32.))
            .top(px(38.))
            .when(is_jump, |e| e.opacity(0.52)),
    )
}

impl Desktop {
    pub(crate) fn connection_view(&self, id: usize, cx: &Cx) -> impl IntoElement {
        let mut page = col()
            .id(("connection-page", id))
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(BG))
            .text_color(rgb(TEXT));
        if let Some(p) = self.attempt(id) {
            page = page.child(
                col()
                    .w_full()
                    .min_h_full()
                    .flex_shrink_0()
                    .py_5()
                    .items_center()
                    .justify_center()
                    .child(self.connection_body(p, cx)),
            );
        }
        page
    }
    fn connection_body(&self, p: &Pending, cx: &Cx) -> Div {
        let id = p.attempt;
        let hop = p.jump.as_ref().map(|h| self.os_for(h));
        let destination = self.os_for(&p.host);
        let stage = p.stage;
        let phase = stage.phase;
        let status = if stage.is_jump {
            format!(
                "{} · {}",
                self.t("跳板机", "Jump host"),
                phase.label(self.prefs.zh)
            )
        } else {
            phase.label(self.prefs.zh).into()
        };
        let running = p.error.is_none() && p.prompt.is_none();
        let diagram = div()
            .relative()
            .w(px(if hop.is_some() { 406. } else { 324. }))
            .h(px(140.))
            .flex_shrink_0();
        let diagram = if running {
            diagram
                .with_animation(
                    ("ssh-route", id),
                    Animation::new(Duration::from_millis(1550))
                        .repeat_synced()
                        .with_max_fps(48.),
                    move |el, t| route(el, hop.as_deref(), &destination, stage.is_jump, t),
                )
                .into_any_element()
        } else {
            route(diagram, hop.as_deref(), &destination, stage.is_jump, 0.).into_any_element()
        };
        let body = col()
            .w(px(540.))
            .max_w_full()
            .px_5()
            .items_center()
            .child(diagram)
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .text_size(px(25.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(p.host.display_name().to_owned()),
            )
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .mt(px(7.))
                    .text_size(px(14.))
                    .text_color(rgb(MUTED))
                    .child(p.caption(self.prefs.zh)),
            );
        if let Some(message) = &p.error {
            return body
                .child(
                    col()
                        .w_full()
                        .mt_5()
                        .p_4()
                        .rounded(px(14.))
                        .bg(rgb(SIDE))
                        .gap_2()
                        .child(
                            row()
                                .text_color(rgb(0xff8c9b))
                                .child(glyph(I::X, 16., 0xff8c9b))
                                .child(self.t("连接失败", "Connection failed")),
                        )
                        .child(div().text_size(px(13.)).child(message.clone())),
                )
                .child(
                    row()
                        .mt_4()
                        .child(
                            button(("close-error", id), I::X, self.t("关闭", "Close"))
                                .role(Role::Button)
                                .aria_label(self.t("关闭", "Close"))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.cancel_attempt(id, w, cx)
                                })),
                        )
                        .child(
                            button(("retry", id), I::RotateCw, self.t("重试", "Retry"))
                                .role(Role::Button)
                                .aria_label(self.t("重试", "Retry"))
                                .bg(rgb(BLUE))
                                .on_click(
                                    cx.listener(move |this, _, w, cx| {
                                        this.retry_attempt(id, w, cx)
                                    }),
                                ),
                        ),
                );
        }
        if let Some(prompt) = &p.prompt {
            return body.child(self.challenge(id, prompt, cx).with_animation(
                ("verify", id),
                enter(165),
                |el, t| {
                    el.relative()
                        .top(px(5. * (1. - t)))
                        .opacity(0.55 + t * 0.45)
                },
            ));
        }
        body.child(
            div()
                .text_size(px(14.))
                .text_color(rgb(ACCENT))
                .mt(px(22.))
                .child(status)
                .with_animation(
                    ("ssh-phase", phase as usize * 2 + usize::from(stage.is_jump)),
                    enter(180),
                    |el, p| {
                        el.relative()
                            .top(px(5. * (1. - p)))
                            .opacity(0.55 + 0.45 * p)
                    },
                ),
        )
        .child(
            row()
                .id("cancel-connect")
                .role(Role::Button)
                .aria_label(self.t("取消连接", "Cancel connection"))
                .h(px(34.))
                .rounded(px(10.))
                .px_4()
                .mt(px(31.))
                .bg(rgb(SIDE))
                .border_1()
                .border_color(rgb(RAISED))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(RAISED)))
                .active(|s| s.bg(rgb(0x32496c)))
                .child(self.t("取消", "Cancel"))
                .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child("Esc"))
                .on_click(cx.listener(move |this, _, w, cx| this.cancel_attempt(id, w, cx))),
        )
    }

    pub(crate) fn file_dialog(&self, p: &Pending, w: &Window, cx: &Cx) -> AnyElement {
        let (Some(side), Some(prompt)) = (p.file_panel(), &p.prompt) else {
            return div().into_any_element();
        };
        let label = match side {
            FilePanel::Left => self.t("SFTP · 左栏", "SFTP · Left pane"),
            FilePanel::Right => self.t("SFTP · 右栏", "SFTP · Right pane"),
        };
        let name = p.host.display_name().to_owned();
        let body = col()
            .id(("file-credential", prompt.serial))
            .role(Role::Dialog)
            .aria_label(format!("{label} · {name}"))
            .w(px(510.))
            .max_h(w.viewport_size().height - px(76.))
            .overflow_y_scroll()
            .p_5()
            .rounded(px(18.))
            .border_1()
            .border_color(rgba(0xffffff20))
            .shadow_lg()
            .bg(rgb(BG))
            .child(
                row()
                    .gap_3()
                    .child(termferry_icons::badge(&self.os_for(&p.host), 37.))
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(div().text_color(rgb(MUTED)).text_size(px(12.)).child(label))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(16.))
                                    .child(name),
                            ),
                    ),
            )
            .child(self.challenge(p.attempt, prompt, cx));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x070b1890))
            .child(
                body.with_animation(("file-auth", prompt.serial), enter(145), |el, p| {
                    el.opacity(p).relative().top(px(6. * (1. - p)))
                }),
            )
            .into_any_element()
    }

    fn challenge(&self, id: usize, prompt: &Prompt, cx: &Cx) -> Div {
        let serial = prompt.serial;
        let challenge = &prompt.question.challenge;
        let title = match challenge {
            Challenge::Fingerprint(_) => self.t("核对主机指纹", "Verify host fingerprint"),
            Challenge::Username => self.t("输入用户名", "Enter username"),
            Challenge::Password => self.t("输入密码", "Enter password"),
            Challenge::Interactive => self.t("交互式认证", "Interactive authentication"),
        };
        let mut body = col()
            .w_full()
            .flex_shrink_0()
            .mt_5()
            .gap_3()
            .child(
                row().gap_2().child(glyph(I::KeyRound, 16., AMBER)).child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(16.))
                        .child(title),
                ),
            )
            .child(
                div()
                    .text_color(rgb(ACCENT))
                    .child(prompt.question.description.clone()),
            );
        let verifying = matches!(challenge, Challenge::Fingerprint(_));
        let action = if let Challenge::Fingerprint(value) = challenge {
            let key = col()
                .bg(rgb(SIDE))
                .rounded(px(10.))
                .p_3()
                .gap_2()
                .child(
                    row()
                        .child(self.t("首次连接", "First connection"))
                        .child(div().flex_1())
                        .child(
                            button(
                                ("copy-fingerprint", serial),
                                if prompt.copied { I::Check } else { I::Copy },
                                if prompt.copied {
                                    self.t("已复制", "Copied")
                                } else {
                                    self.t("复制指纹", "Copy fingerprint")
                                },
                            )
                            .role(Role::Button)
                            .aria_label(self.t("复制指纹", "Copy fingerprint"))
                            .text_size(px(12.))
                            .text_color(rgb(if prompt.copied { MINT } else { ACCENT }))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(prompt) = this
                                        .pending
                                        .iter_mut()
                                        .find(|p| p.attempt == id)
                                        .and_then(|p| p.prompt.as_mut())
                                        && prompt.serial == serial
                                        && let Challenge::Fingerprint(value) =
                                            &prompt.question.challenge
                                    {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            value.clone(),
                                        ));
                                        prompt.copied = true;
                                        cx.notify();
                                    }
                                },
                            )),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .font_family("monospace")
                        .child(value.clone()),
                );
            let notice=self.t(
                "请通过可信渠道核对上方指纹。确认后将保存此指纹，并用于验证之后的连接。",
                "Verify this fingerprint through a trusted source. It will be saved and checked on future connections.",
            );
            body = body.child(key).child(notice);
            self.t("信任并继续", "Trust and continue")
        } else {
            self.t("继续", "Continue")
        };
        for ((label, _), field) in prompt.question.fields.iter().zip(&prompt.inputs) {
            body = body.child(
                col()
                    .gap_1()
                    .child(div().text_color(rgb(MUTED)).child(label.clone()))
                    .child(Input::new(field)),
            );
        }
        body.child(
            row()
                .justify_end()
                .mt_1()
                .child(
                    button(("cancel-connect", serial), I::X, self.t("取消", "Cancel"))
                        .role(Role::Button)
                        .aria_label(self.t("取消", "Cancel"))
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.cancel_attempt(id, w, cx)),
                        ),
                )
                .child(
                    row()
                        .id(("answer", serial))
                        .role(Role::Button)
                        .aria_label(action)
                        .cursor_pointer()
                        .px_3()
                        .h(px(33.))
                        .rounded(px(10.))
                        .bg(rgb(BLUE))
                        .text_color(gpui_kit::rgb(0xffffff))
                        .hover(|s| s.bg(rgb(0x438aff)))
                        .active(|s| s.bg(rgb(0x2169d9)))
                        .child(action)
                        .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                            // A double click must not accept the next pane's fingerprint.
                            if !verifying || e.click_count() <= 1 {
                                this.answer(id, serial, w, cx);
                            }
                        })),
                ),
        )
    }
}
