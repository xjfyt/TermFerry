use super::*;

fn item(id: String, badge: Div, name: &str, detail: String) -> Stateful<Div> {
    row()
        .id(id)
        .flex_shrink_0()
        .h(px(56.))
        .px_3()
        .rounded(px(10.))
        .gap_3()
        .hover(|s| s.bg(rgb(PANEL)))
        .active(|s| s.bg(rgb(SELECTED)))
        .cursor_pointer()
        .child(badge)
        .child(
            col()
                .flex_1()
                .gap_1()
                .child(div().truncate().child(name.to_owned()))
                .child(muted().child(detail)),
        )
        .child(tinted(I::ChevronRight, MUTED, 16.))
}

fn heading(text: &'static str) -> Div {
    div()
        .px_3()
        .py_2()
        .flex_shrink_0()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

impl Files {
    pub(super) fn select_host(&mut self, side: Panel, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_switch_host(side) {
            return;
        }
        self.view.menu = None;
        if self.view.edit.is_some_and(|(s, _)| s == side) {
            self.view.edit = None;
        }
        self.view.active = Some(side);
        if self.prompt.as_ref().is_some_and(|p| p.side == side) {
            self.prompt = None;
        }
        if self.mkdir == Some(side) {
            self.mkdir = None;
        }
        let picker = &mut self.pane_mut(side).picker;
        picker.stage = Stage::Select;
        picker.error = None;
        self.change_group(side, None, w, cx);
        self.refresh_hosts(cx);
    }

    fn change_group(
        &mut self,
        side: Panel,
        group: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picker = &mut self.pane_mut(side).picker;
        picker.group = group;
        picker.error = None;
        picker.scroll.set_offset(Default::default());
        picker.search.update(cx, |f, cx| {
            f.set_value("", w, cx);
            f.focus(w, cx);
        });
        cx.notify();
    }

    fn picker_back(&mut self, side: Panel, w: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane(side);
        if pane.picker.group.is_some() {
            self.change_group(side, None, w, cx);
        } else if pane.attached {
            self.close_picker(side, cx);
        }
    }

    pub(super) fn picker_shortcut(
        &mut self,
        side: Panel,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pane = self.pane(side);
        let picker = &pane.picker;
        if picker.stage == Stage::Welcome && key == "f" && self.can_switch_host(side) {
            self.select_host(side, w, cx);
            return true;
        }
        if picker.stage == Stage::Connecting && key == "escape" {
            cx.emit(Event::Cancel(side));
            return true;
        }
        if picker.stage != Stage::Select || picker.search.read(cx).is_composing() {
            return false;
        }
        match key {
            "escape" if !picker.search.read(cx).value().is_empty() => {
                picker.search.update(cx, |f, cx| f.set_value("", w, cx));
            }
            "escape" if picker.group.is_some() || pane.attached => self.picker_back(side, w, cx),
            "f" => picker.search.update(cx, |f, cx| {
                f.focus(w, cx);
                f.select_all(w, cx);
            }),
            "r" => self.refresh_hosts(cx),
            _ => return false,
        }
        true
    }

    pub(super) fn render_picker(&self, side: Panel, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.pane(side);
        let picker = &pane.picker;
        if picker.stage == Stage::Welcome {
            return col()
                .size_full()
                .items_center()
                .justify_center()
                .gap_4()
                .px_4()
                .child(
                    row()
                        .size(px(60.))
                        .justify_center()
                        .rounded(px(15.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .child(tinted(I::Folder, TEXT, 24.)),
                )
                .child(
                    div()
                        .mt_3()
                        .text_size(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(self.tr("连接主机", "Connect to host")),
                )
                .child(
                    div()
                        .max_w(px(262.))
                        .text_center()
                        .text_color(rgb(MUTED))
                        .text_size(px(14.))
                        .line_height(px(21.))
                        .child(self.tr(
                            "选择已保存的主机，用 SFTP 管理文件。",
                            "Choose a saved host to manage its files over SFTP.",
                        )),
                )
                .child(
                    button_base(
                        "select-host",
                        I::Server,
                        self.tr("选择主机", "Select host"),
                        TEXT,
                    )
                    .cursor_pointer()
                    .mt_1()
                    .h(px(36.))
                    .px_4()
                    .bg(rgb(RAISED))
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .on_click(cx.listener(move |this, _, w, cx| this.select_host(side, w, cx))),
                )
                .into_any_element();
        }
        if picker.stage == Stage::Connecting {
            return enter(
                "sftp-opening",
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(emblem(I::LoaderCircle))
                    .child(self.tr("正在连接主机…", "Connecting to host…"))
                    .child(
                        btn("cancel-connection", I::Close, self.tr("取消", "Cancel")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if this.pane(side).picker.stage == Stage::Connecting {
                                    cx.emit(Event::Cancel(side));
                                }
                            }),
                        ),
                    ),
            )
            .into_any_element();
        }
        let catalog = &picker.catalog;
        let group = picker.group.as_deref();
        let title = catalog
            .groups
            .iter()
            .find(|g| Some(g.id.as_str()) == group)
            .map(|g| g.label.as_str())
            .unwrap_or(self.tr("选择主机", "Select host"));
        let header = row()
            .h(px(38.))
            .when(group.is_some() || pane.attached, |s| {
                let back = if group.is_some() {
                    self.tr("返回主机列表", "Back to hosts")
                } else if pane.kind() == Side::Local {
                    self.tr("返回本地目录", "Back to local folder")
                } else {
                    self.tr("返回当前连接", "Back to connection")
                };
                s.child(
                    tool("back-to-files", I::ArrowLeft, back, true)
                        .on_click(cx.listener(move |this, _, w, cx| this.picker_back(side, w, cx))),
                )
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.to_owned()),
            )
            .child(
                primary(
                    "select-local",
                    I::HardDrive,
                    self.tr("本地", "Local"),
                    false,
                )
                .h(px(26.))
                .rounded(px(7.))
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.pane(side).picker.stage == Stage::Select && this.can_switch_host(side) {
                        this.switch_local(side, w, cx);
                    }
                })),
            );
        let search = row()
            .h(px(33.))
            .px_2()
            .rounded(px(9.))
            .bg(rgb(PANEL))
            .child(tinted(I::Search, MUTED, 15.))
            .child(muted().flex_shrink_0().child(self.tr("搜索", "Search")))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(Input::new(&picker.search).appearance(false).cleanable(true)),
            );
        let query = picker.search.read(cx).value().trim().to_lowercase();
        let mut panel = col().flex_1().child(
            col()
                .flex_shrink_0()
                .px_3()
                .py_1()
                .child(header)
                .child(search),
        );
        if let Some(error) = &picker.error {
            panel = panel.child(
                div()
                    .id("picker-error")
                    .px_3()
                    .py_1()
                    .text_color(rgb(AMBER))
                    .tooltip(hint(error.clone()))
                    .truncate()
                    .child(error.clone()),
            );
        }

        let mut list = col()
            .id("host-list")
            .flex_1()
            .p_3()
            .track_scroll(&picker.scroll)
            .overflow_y_scroll();
        let mut empty = true;
        if group.is_none() {
            for g in catalog
                .groups
                .iter()
                .filter(|g| g.label.to_lowercase().contains(&query))
            {
                if empty {
                    list = list.child(heading(self.tr("分组", "Groups")));
                    empty = false;
                }
                let id = g.id.clone();
                let count = format!("{} {}", g.count, self.tr("台主机", "hosts"));
                list = list.child(
                    item(
                        format!("group-{id}"),
                        termferry_icons::group_badge(36.),
                        &g.label,
                        count,
                    )
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.change_group(side, Some(id.clone()), w, cx)
                    })),
                );
            }
        }
        for (index, h) in catalog.visible(group, &query).enumerate() {
            if index == 0 {
                list = list.child(heading(self.tr("主机", "Hosts")));
                empty = false;
            }
            let id = h.id.clone();
            list = list.child(
                item(
                    format!("host-{id}"),
                    termferry_icons::badge(&h.icon, 36.),
                    &h.label,
                    h.address.clone(),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.pane(side).picker.stage == Stage::Select && this.can_switch_host(side) {
                        cx.emit(Event::Connect(side, id.clone()));
                    }
                })),
            );
        }
        if empty {
            let msg = if !query.is_empty() {
                self.tr("没有匹配的主机", "No matching hosts")
            } else if group.is_some() {
                self.tr("分组中暂无主机", "No hosts in this group")
            } else {
                self.tr(
                    "请先在连接管理中添加主机",
                    "Add a host in Connections first",
                )
            };
            list = list
                .items_center()
                .justify_center()
                .gap_3()
                .child(emblem(I::Search))
                .child(msg);
        }
        enter("sftp-choose", panel.child(list)).into_any_element()
    }
}
