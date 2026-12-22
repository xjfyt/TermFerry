//! The grid and dense list share actions and exact state semantics.
use super::*;

fn property(icon: I, title: &'static str, value: String, color: u32) -> Div {
    row()
        .flex_1()
        .min_w_0()
        .gap(px(7.))
        .child(
            row()
                .size(px(31.))
                .rounded_full()
                .justify_center()
                .flex_shrink_0()
                .bg(rgb(color).alpha(0.11))
                .child(glyph(icon, 15., color)),
        )
        .child(
            col()
                .flex_1()
                .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(title))
                .child(div().truncate().child(value)),
        )
}

fn route_line(color: u32) -> Div {
    row()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(div().h(px(1.)).flex_1().bg(rgb(color).alpha(0.5)))
        .child(glyph(I::ChevronRight, 12., color))
}

impl Desktop {
    fn watch_status(&self, id: &str, cx: &Cx) -> (&'static str, u32) {
        if let Some(w) = self.dashboard.active.get(id) {
            if w.monitor.read(cx).latest().is_some() {
                (self.t("监控中", "Live"), MINT)
            } else {
                (self.t("采样中", "Sampling"), ACCENT)
            }
        } else if self.dashboard.queued(id) {
            (self.t("排队中", "Queued"), MUTED)
        } else if let Some(p) = self.pending.iter().find(|p| p.monitor_id() == Some(id)) {
            if p.waiting_for_input() {
                (self.t("待确认", "Needs input"), AMBER)
            } else {
                (self.t("连接中", "Connecting"), ACCENT)
            }
        } else {
            match self.dashboard.failures.get(id) {
                Some(Failure::Unsupported) => (self.t("仅 Linux", "Linux only"), AMBER),
                Some(Failure::Interrupted) => (self.t("已中断", "Interrupted"), 0xff9ca6),
                Some(Failure::Connection(_)) => (self.t("连接失败", "Failed"), 0xff9ca6),
                None => (self.t("未监控", "Idle"), MUTED),
            }
        }
    }

    fn watch_title(&self, id: &str, h: &Host, cx: &Cx) -> Div {
        let (status, color) = self.watch_status(id, cx);
        let endpoint = if h.port == 22 && h.host != h.display_name() {
            h.host.clone()
        } else if h.host.contains(':') {
            format!("[{}]:{}", h.host, h.port)
        } else {
            format!("{}:{}", h.host, h.port)
        };
        row()
            .min_w_0()
            .flex_shrink_0()
            .gap(px(9.))
            .child(termferry_icons::badge(&self.os_for(h), 31.))
            .child(
                col()
                    .flex_1()
                    .child(
                        div()
                            .id(format!("watch-name-{id}"))
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(h.display_name().to_owned())
                            .tooltip(chrome::tip(format!("{} · {}", h.display_name(), endpoint))),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(MUTED))
                            .text_size(px(11.))
                            .child(endpoint),
                    ),
            )
            .child(
                row()
                    .gap_1()
                    .flex_shrink_0()
                    .rounded_full()
                    .px_2()
                    .py(px(3.))
                    .bg(rgb(color).alpha(0.10))
                    .text_color(rgb(color))
                    .text_size(px(11.))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
                    .child(status),
            )
    }

    fn watch_actions(&self, id: &str, h: &Host, cx: &Cx) -> Div {
        let running = self.dashboard.active.contains_key(id);
        let detail = self.dashboard.detail.as_deref() == Some(id);
        let (action, label) = if running {
            (I::Square, self.t("停止", "Stop"))
        } else if self.dashboard.queued(id) {
            (I::X, self.t("取消排队", "Cancel"))
        } else if self.monitor_connecting(id) {
            (I::PanelRightOpen, self.t("查看连接", "View"))
        } else if self.dashboard.failures.contains_key(id) {
            (I::RefreshCw, self.t("重试", "Retry"))
        } else {
            (I::Play, self.t("开始监控", "Monitor"))
        };
        let target = id.to_owned();
        let mut actions = row().gap(px(6.)).flex_shrink_0().child(
            button(format!("ssh-{id}"), I::Terminal, "SSH")
                .bg(rgb(RAISED).alpha(0.76))
                .px_1()
                .gap_1()
                .justify_center()
                .flex_1()
                .role(Role::Button)
                .aria_label(format!("SSH · {}", h.display_name()))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.connect_id(&target, Placement::New, w, cx)
                })),
        );
        if running {
            let key = id.to_owned();
            let desc = if detail {
                self.t("收起", "Hide")
            } else {
                self.t("详情", "Details")
            };
            actions = actions.child(
                button(format!("details-{id}"), I::PanelRight, desc)
                    .px_1()
                    .gap_1()
                    .justify_center()
                    .flex_1()
                    .role(Role::Button)
                    .aria_label(format!("{} · {}", desc, h.display_name()))
                    .bg(rgb(if detail { 0x365780 } else { 0x32496c }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dashboard.detail = (!detail).then(|| key.clone());
                        cx.notify();
                    })),
            );
        }
        let key = id.to_owned();
        actions.child(
            button(format!("watch-{id}"), action, label)
                .role(Role::Button)
                .aria_label(format!("{} · {}", label, h.display_name()))
                .px_1()
                .gap_1()
                .justify_center()
                .flex_1()
                .bg(rgb(if running { RAISED } else { 0x32496c }))
                .tooltip(chrome::tip(if running {
                    self.t("停止这台主机的监控", "Stop monitoring this host")
                        .to_owned()
                } else if self.dashboard.queued(id) {
                    label.to_owned()
                } else if self.monitor_connecting(id) {
                    self.t(
                        "查看连接进度与身份核验",
                        "View connection and SSH verification",
                    )
                    .to_owned()
                } else if let Some(Failure::Connection(error)) = self.dashboard.failures.get(id) {
                    error.clone()
                } else {
                    self.t(
                        "通过 SSH 只读采样 Linux 资源，切换页面后继续",
                        "Read Linux metrics over SSH, including in the background",
                    )
                    .to_owned()
                }))
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.dashboard.queued(&key) {
                        this.dashboard.unqueue(&key);
                        cx.notify();
                    } else if this.dashboard.active.contains_key(&key) {
                        this.dashboard.stop(&key);
                        cx.notify();
                    } else {
                        this.connect_id(&key, Placement::Monitor, w, cx);
                    }
                })),
        )
    }

    fn saved_profile(&self, h: &Host) -> Div {
        let identity = h.identity_id.as_ref().and_then(|id| {
            self.records.iter().find_map(|r| match &r.data {
                Data::Identity(person) if &r.id == id => Some(person),
                _ => None,
            })
        });
        let user = if !h.username.is_empty() {
            h.username.as_str()
        } else {
            identity
                .map(|i| i.username.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("—")
        };
        let jump = h.jump_id.as_deref().map(|id| self.record_label(id));
        let user_node = |name: String, icon: I, color: u32| {
            col()
                .items_center()
                .gap_1()
                .max_w(px(85.))
                .child(
                    row()
                        .size(px(34.))
                        .justify_center()
                        .rounded(px(8.))
                        .bg(rgb(color).alpha(0.13))
                        .child(glyph(icon, 16., color)),
                )
                .child(div().max_w_full().truncate().text_size(px(11.)).child(name))
        };
        let path = row()
            .gap(px(6.))
            .child(user_node(self.t("本机", "Local").into(), I::Monitor, MUTED))
            .child(route_line(ACCENT))
            .when_some(jump, |el, label| {
                el.child(user_node(label.into(), I::ArrowRightLeft, AMBER))
                    .child(route_line(ACCENT))
            })
            .child(user_node(
                self.t("目标主机", "Target").into(),
                I::Server,
                ACCENT,
            ));
        let credential = identity.map_or_else(
            || self.t("连接时输入", "Prompt").into(),
            |i| {
                if i.label.trim().is_empty() {
                    match i.kind {
                        termferry_model::AuthKind::Password => self.t("密码", "Password"),
                        termferry_model::AuthKind::Interactive => {
                            self.t("交互式认证", "Interactive")
                        }
                        _ => self.t("密钥", "Key"),
                    }
                    .to_owned()
                } else {
                    i.label.clone()
                }
            },
        );
        col()
            .flex_1()
            .justify_around()
            .child(
                div()
                    .bg(linear_gradient(
                        120.,
                        linear_color_stop(rgb(BG), 0.),
                        linear_color_stop(rgb(BG).alpha(0.45), 1.),
                    ))
                    .rounded(px(12.))
                    .px_4()
                    .py_5()
                    .child(path),
            )
            .child(
                row()
                    .gap_3()
                    .child(property(
                        I::UserRound,
                        self.t("用户", "User"),
                        user.to_owned(),
                        ACCENT,
                    ))
                    .child(property(
                        I::Network,
                        self.t("端口", "Port"),
                        h.port.to_string(),
                        MINT,
                    )),
            )
            .child(
                row()
                    .gap_3()
                    .child(property(
                        I::KeyRound,
                        self.t("身份", "Identity"),
                        credential,
                        AMBER,
                    ))
                    .child(property(
                        I::ArrowRightLeft,
                        self.t("连接方式", "Route"),
                        jump.unwrap_or_else(|| self.t("直连", "Direct")).to_owned(),
                        ACCENT,
                    )),
            )
    }

    fn group_badge(&self, id: &str, h: &Host, cx: &Cx) -> Div {
        let mut badges = row().gap_1().h(px(20.)).min_w_0().text_size(px(11.));
        if let Some(key) = h.group_id.clone() {
            let name = self.record_label(&key).to_owned();
            let chosen = self.dashboard.group.includes(h) && self.dashboard.group != Group::All;
            badges = badges.child(
                row()
                    .id(format!("watch-group-{id}"))
                    .min_w_0()
                    .gap_1()
                    .max_w(px(167.))
                    .h(px(20.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(rgb(MINT).alpha(if chosen { 0.2 } else { 0.075 }))
                    .border_1()
                    .border_color(rgb(MINT).alpha(0.25))
                    .hover(|s| s.bg(rgb(MINT).alpha(0.17)))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .tooltip(chrome::tip(name.clone()))
                    .text_color(rgb(MINT))
                    .child(glyph(I::FolderOpen, 12., MINT))
                    .child(div().min_w_0().truncate().child(name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dashboard.choose_group(if chosen {
                            Group::All
                        } else {
                            Group::Named(key.clone())
                        });
                        cx.notify();
                    })),
            );
        } else {
            badges = badges.child(
                div()
                    .text_color(rgb(MUTED))
                    .child(self.t("未分组", "Ungrouped")),
            );
        }
        badges.when(!h.tags.is_empty(), |el| {
            el.child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(ACCENT))
                    .child(format!("#{}", h.tags.join("  #"))),
            )
        })
    }

    pub(super) fn watch_card(&self, id: &str, h: &Host, width: f32, cx: &Cx) -> Div {
        let watch = self.dashboard.active.get(id);
        let detail = self.dashboard.detail.as_deref() == Some(id);
        let mut card = col()
            .w(px(width))
            .h(px(428.))
            .flex_shrink_0()
            .gap(px(10.))
            .rounded(px(15.))
            .p(px(13.))
            .text_size(px(12.))
            .bg(rgb(SIDE))
            .border_1()
            .border_color(if detail {
                rgb(ACCENT)
            } else if watch.is_some() {
                rgb(MINT).alpha(0.29)
            } else {
                rgb(RAISED).alpha(0.76)
            })
            .child(self.watch_title(id, h, cx));
        card = card.child(if let Some(w) = watch {
            self.watch_metrics(w.monitor.read(cx))
        } else {
            self.saved_profile(h)
        });
        card.child(self.group_badge(id, h, cx))
            .child(self.watch_actions(id, h, cx))
    }

    pub(super) fn watch_row(&self, id: &str, h: &Host, width: f32, cx: &Cx) -> Div {
        let watch = self.dashboard.active.get(id);
        let mut item = row()
            .px_3()
            .h(px(62.))
            .flex_shrink_0()
            .rounded(px(12.))
            .bg(rgb(SIDE))
            .gap_3()
            .text_size(px(12.))
            .child(div().flex_1().min_w_0().child(self.watch_title(id, h, cx)));
        if width >= 656. {
            item = item.child(div().w(px(if width > 890. { 188. } else { 142. })).child(
                if let Some(w) = watch {
                    let m = w.monitor.read(cx).latest().unwrap_or_default();
                    let pct = |v: Option<f64>| v.map_or_else(|| "—".into(), |v| format!("{v:.0}%"));
                    row()
                        .text_size(px(11.))
                        .child(
                            div()
                                .text_color(rgb(ACCENT))
                                .child(format!("CPU {}", pct(m.cpu_percent))),
                        )
                        .child(div().text_color(rgb(MINT)).child(format!(
                            "{} {}",
                            self.t("内存", "RAM"),
                            pct(percent(m.memory_used, m.memory_total))
                        )))
                } else {
                    self.group_badge(id, h, cx)
                },
            ));
        }
        if width > 890. {
            item = item.child(div().w(px(152.)).when_some(watch, |el, w| {
                el.child(
                    w.monitor
                        .read(cx)
                        .rate_plot(|m| m.rx_per_sec, |m| m.tx_per_sec),
                )
            }));
        }
        if width < 520. {
            return col()
                .rounded(px(12.))
                .bg(rgb(SIDE))
                .flex_shrink_0()
                .child(item)
                .child(div().px_3().pb_2().child(self.watch_actions(id, h, cx)));
        }
        item.child(div().w(px(228.)).child(self.watch_actions(id, h, cx)))
    }
}
