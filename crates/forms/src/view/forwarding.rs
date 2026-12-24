use super::*;

fn endpoint(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn destination(rule: &Forward) -> String {
    if rule.kind == ForwardKind::Dynamic {
        "SOCKS5".into()
    } else {
        endpoint(&rule.target_host, rule.target_port)
    }
}

pub(super) fn route(rule: &Forward) -> String {
    format!(
        "{} → {}",
        endpoint(&rule.bind_host, rule.bind_port),
        destination(rule)
    )
}

fn host_detail(h: &Host) -> String {
    let user = if h.username.is_empty() {
        String::new()
    } else {
        format!("{}@", h.username)
    };
    format!("{user}{}", endpoint(&h.host, h.port))
}

fn host_matches(h: &Host, group: &str, q: &str) -> bool {
    q.is_empty()
        || [h.display_name(), group, &host_detail(h)]
            .iter()
            .any(|s| s.to_lowercase().contains(q))
}

fn labels(name: &str, detail: String) -> Div {
    column()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(div().text_size(px(14.)).truncate().child(name.to_owned()))
        .child(hint(detail).truncate().text_size(px(11.)))
}

impl Panel {
    pub(super) fn forward_tile(
        &self,
        r: &Record,
        f: &Forward,
        via: Option<&Host>,
        cx: &Context<Self>,
    ) -> Div {
        let id = r.id.clone();
        let active = self.active.contains(&id);
        let selected = self
            .draft
            .as_ref()
            .and_then(|d| d.original.as_ref())
            .is_some_and(|old| old.id == id);
        let (slug, host) = via
            .map(|h| (self.store.os_icon(h), h.display_name()))
            .unwrap_or_default();
        let action = |key: &str, icon: I, label: &'static str, action: Action, tint: u32| {
            row()
                .id(format!("{key}-{id}"))
                .role(Role::Button)
                .aria_label(format!("{label} {}", f.label))
                .size(px(30.))
                .flex_shrink_0()
                .justify_center()
                .rounded(px(9.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(SURFACE)))
                .active(|s| s.bg(rgb(RAISED)))
                .child(glyph(icon, 15., tint))
                .tooltip(move |_, cx| {
                    cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(label))
                        .into()
                })
                .on_click(cx.listener(move |p, _, w, cx| {
                    cx.stop_propagation();
                    p.run(action.clone(), w, cx)
                }))
        };
        let mut head = row()
            .gap(px(6.))
            .child(termferry_icons::badge(&slug, 34.))
            .child(labels(
                &f.label,
                if host.is_empty() {
                    self.t("主机不可用", "Host unavailable").into()
                } else {
                    host.into()
                },
            ));
        if !active {
            head = head.child(action(
                "edit",
                I::Pencil,
                self.t("编辑", "Edit"),
                Action::Edit(Some(id.clone())),
                MUTED,
            ));
            if self.draft.is_none() {
                head = head.child(action(
                    "delete",
                    I::Trash,
                    self.t("删除", "Delete"),
                    Action::Remove(id.clone()),
                    MUTED,
                ));
            }
        } else {
            head = head.child(hint(self.t("运行中", "Active")).text_color(rgb(SUCCESS)));
        }
        if f.kind == ForwardKind::Local && via.is_some() {
            head = head.child(action(
                "browse",
                I::Globe,
                self.t("在浏览器中预览", "Preview in browser"),
                Action::Emit(Event::Browser(id.clone())),
                SKY,
            ));
        }
        head = head.child(
            action(
                "toggle",
                if active { I::Square } else { I::Play },
                if active {
                    self.t("停止", "Stop")
                } else {
                    self.t("启动", "Start")
                },
                Action::Emit(Event::Forward(id.clone())),
                if active { SUCCESS } else { SKY },
            )
            .bg(rgb(if active { 0x25463f } else { 0x32496c })),
        );
        let path = route(f);
        let line = row()
            .id(format!("route-{id}"))
            .gap_2()
            .rounded(px(8.))
            .px_2()
            .h(px(31.))
            .bg(rgb(BASE))
            .text_size(px(12.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(endpoint(&f.bind_host, f.bind_port)),
            )
            .child(glyph(
                I::ArrowRight,
                14.,
                if active { SUCCESS } else { SKY },
            ))
            .child(div().min_w_0().truncate().child(destination(f)))
            .tooltip(move |_, cx| {
                cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(path.clone()))
                    .into()
            });
        let mut tile = column()
            .id(format!("item-{id}"))
            .min_w_0()
            .rounded(px(14.))
            .bg(rgb(SIDE))
            .border_1()
            .border_color(rgb(if selected {
                BLUE
            } else if active {
                SUCCESS
            } else {
                SIDE
            }))
            .p(px(11.))
            .gap(px(10.));
        if !active {
            tile = tile
                .cursor_pointer()
                .hover(|s| s.bg(rgb(0x32384d)))
                .on_click(
                    cx.listener(move |p, _, w, cx| p.run(Action::Edit(Some(id.clone())), w, cx)),
                );
        }
        if self.list {
            tile = tile.gap_1().py_2();
        }
        column().min_w_0().child(tile.child(head).child(line))
    }

    fn host_button(&self, d: &Draft, all: &[Record], cx: &Context<Self>) -> impl IntoElement {
        let host = all.iter().find_map(|r| match &r.data {
            Data::Host(h) if Some(&r.id) == d.host.as_ref() => Some(h),
            _ => None,
        });
        let mut pick = row()
            .id("pick-host")
            .role(Role::Button)
            .aria_label(self.t("选择主机", "Select host"))
            .rounded(px(10.))
            .bg(rgb(BASE))
            .px_3()
            .h(px(52.))
            .border_1()
            .border_color(rgb(SURFACE))
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(SKY)));
        if let Some(h) = host {
            pick = pick
                .child(termferry_icons::badge(&self.store.os_icon(h), 30.))
                .child(labels(h.display_name(), host_detail(h)));
        } else {
            pick = pick
                .child(glyph(I::Server, 18., SKY))
                .child(div().flex_1().child(self.t("选择主机", "Select a host")));
        }
        pick.child(glyph(I::ChevronRight, 15., MUTED))
            .on_click(cx.listener(|p, _, w, cx| p.run(Action::Pick(Pick::Host), w, cx)))
    }

    pub(super) fn host_picker(&self, d: &Draft, all: &[Record], cx: &Context<Self>) -> Div {
        let query = self.host_search.read(cx).value().trim().to_lowercase();
        let groups: HashMap<_, _> = all
            .iter()
            .filter_map(|r| match &r.data {
                Data::Group(g) => Some((&r.id, g.label.as_str())),
                _ => None,
            })
            .collect();
        let mut rows: Vec<_> = all
            .iter()
            .filter_map(|r| {
                let Data::Host(h) = &r.data else { return None };
                let group = h
                    .group_id
                    .as_ref()
                    .and_then(|id| groups.get(id))
                    .copied()
                    .unwrap_or(self.t("未分组", "Ungrouped"));
                host_matches(h, group, &query).then_some((group, &r.id, h))
            })
            .collect();
        rows.sort_by_key(|(group, _, _)| *group);
        let mut list = column()
            .id("forward-hosts")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&d.credential_scroll)
            .gap_1()
            .pr_1();
        if rows.is_empty() {
            list = list.child(hint(self.t("没有匹配的主机", "No matching hosts")).p_4());
        }
        let mut previous = None;
        for (group, id, h) in rows {
            if previous != Some(group) {
                previous = Some(group);
                list = list.child(
                    row()
                        .pt_3()
                        .pb_1()
                        .child(glyph(I::FolderOpen, 14., MUTED))
                        .child(hint(group.to_owned()).truncate()),
                );
            }
            let selected = d.host.as_ref() == Some(id);
            let id = id.clone();
            let detail = host_detail(h);
            list = list.child(
                row()
                    .id(format!("host-{id}"))
                    .role(Role::Button)
                    .aria_label(format!("{} {detail}", h.display_name()))
                    .h(px(53.))
                    .flex_shrink_0()
                    .px_2()
                    .rounded(px(10.))
                    .cursor_pointer()
                    .bg(rgb(if selected { 0x32496c } else { SIDE }))
                    .hover(|s| s.bg(rgb(SURFACE)))
                    .child(termferry_icons::badge(&self.store.os_icon(h), 31.))
                    .child(labels(h.display_name(), detail))
                    .when(selected, |s| s.child(glyph(I::Check, 16., SKY)))
                    .on_click(cx.listener(move |p, _, w, cx| {
                        p.run(Action::Choose(Pick::Host, Some(id.clone())), w, cx)
                    })),
            );
        }
        column()
            .flex_1()
            .min_h_0()
            .p_3()
            .child(
                row()
                    .child(
                        self.button(
                            "back-hosts-picker",
                            self.t("返回", "Back"),
                            Action::Pick(Pick::Host),
                            cx,
                        )
                        .ghost()
                        .icon(I::ArrowLeft),
                    )
                    .child(heading(self.t("选择 SSH 主机", "Select SSH host"))),
            )
            .child(Input::new(&self.host_search).cleanable(true).prefix(glyph(
                I::Search,
                15.,
                MUTED,
            )))
            .child(list)
    }

    pub(super) fn forward_editor(&self, d: &Draft, all: &[Record], cx: &Context<Self>) -> Div {
        let mut modes = row().gap_1().p_1().rounded(px(11.)).bg(rgb(SIDE));
        for (i, kind) in [
            ForwardKind::Local,
            ForwardKind::Remote,
            ForwardKind::Dynamic,
        ]
        .into_iter()
        .enumerate()
        {
            modes = modes.child(
                row()
                    .id(("mode", i))
                    .flex_1()
                    .justify_center()
                    .h(px(32.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .bg(rgb(if d.kind == kind { 0x32496c } else { SIDE }))
                    .text_color(rgb(if d.kind == kind { SKY } else { MUTED }))
                    .hover(|s| s.bg(rgb(SURFACE)))
                    .child(self.forward_name(kind))
                    .on_click(cx.listener(move |p, _, w, cx| p.run(Action::Kind(kind), w, cx))),
            );
        }
        let remote = d.kind == ForwardKind::Remote;
        let (local, server) = (self.t("本机", "Local"), self.t("服务器", "Server"));
        let fields = |bind: bool| {
            let (field, port, caption) = if bind {
                ("bind", "bind-port", self.t("监听地址", "Listen on"))
            } else {
                ("target", "target-port", self.t("目标地址", "Destination"))
            };
            row()
                .items_end()
                .child(d.field(field, caption).flex_1().min_w_0())
                .child(d.field(port, self.t("端口", "Port")).w(px(87.)))
        };
        let mut route = card()
            .p_3()
            .gap_2()
            .child(
                row()
                    .child(glyph(if remote { I::Server } else { I::Monitor }, 16., SKY))
                    .child(heading(if remote { server } else { local })),
            )
            .child(fields(true));
        if d.kind == ForwardKind::Dynamic {
            route = route.child(hint(self.t(
                "通过 SSH 主机提供 SOCKS5 代理",
                "SOCKS5 proxy via the SSH host",
            )));
        } else {
            route = route
                .child(div().h(px(1.)).my_1().bg(rgb(SURFACE)))
                .child(
                    row()
                        .child(glyph(I::ArrowDown, 16., SKY))
                        .child(heading(if remote { local } else { server })),
                )
                .child(fields(false));
        }
        column()
            .p_4()
            .max_w(px(752.))
            .gap_3()
            .child(modes)
            .child(
                card()
                    .p_3()
                    .gap_2()
                    .child(d.field("label", self.t("规则名称", "Rule name")))
                    .child(hint("SSH"))
                    .child(self.host_button(d, all, cx)),
            )
            .child(route)
            .child(hint(self.t(
                "仅允许监听回环地址。",
                "Only loopback listeners are allowed.",
            )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn route_preserves_ipv6_and_hides_unused_target() {
        let mut f = Forward {
            bind_host: "::1".into(),
            bind_port: 9000,
            target_host: "example.org".into(),
            target_port: 80,
            ..Default::default()
        };
        assert_eq!(route(&f), "[::1]:9000 → example.org:80");
        f.kind = ForwardKind::Dynamic;
        assert_eq!(route(&f), "[::1]:9000 → SOCKS5");
    }
    #[::core::prelude::v1::test]
    fn host_search_includes_group_user_and_port() {
        let h = Host {
            label: "Lab".into(),
            host: "example.org".into(),
            username: "Alice".into(),
            port: 2222,
            ..Default::default()
        };
        for q in ["lab", "example", "alice", "2222", "testing"] {
            assert!(host_matches(&h, "Testing", q));
        }
        assert!(!host_matches(&h, "Testing", "absent"));
    }
}
