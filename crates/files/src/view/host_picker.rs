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
    pub(super) fn select_host(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_switch_host() {
            return;
        }
        self.view.menu = None;
        self.view.edit = None;
        self.view.active = Some(Side::Remote);
        self.prompt = None;
        self.mkdir = None;
        self.picker.stage = Stage::Select;
        self.picker.error = None;
        self.change_group(None, w, cx);
        self.refresh_hosts(cx);
    }

    fn change_group(&mut self, group: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        self.picker.group = group;
        self.picker.scroll.set_offset(Default::default());
        self.picker.search.update(cx, |f, cx| {
            f.set_value("", w, cx);
            f.focus(w, cx);
        });
        cx.notify();
    }

    fn picker_back(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.picker.group.is_some() {
            self.change_group(None, w, cx);
        } else if self.session.is_some() {
            self.close_picker(cx);
        }
    }

    pub(super) fn picker_shortcut(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.picker.stage != Stage::Select || self.picker.search.read(cx).is_composing() {
            return false;
        }
        match key {
            "escape" if !self.picker.search.read(cx).value().is_empty() => {
                self.picker
                    .search
                    .update(cx, |f, cx| f.set_value("", w, cx));
            }
            "escape" if self.picker.group.is_some() || self.session.is_some() => {
                self.picker_back(w, cx)
            }
            "f" => self.picker.search.update(cx, |f, cx| {
                f.focus(w, cx);
                f.select_all(w, cx);
            }),
            "r" => self.refresh_hosts(cx),
            _ => return false,
        }
        true
    }

    pub(super) fn render_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.picker.stage == Stage::Connecting {
            return enter(
                "sftp-opening",
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(emblem(I::LoaderCircle))
                    .child(self.tr("正在连接主机…", "Connecting to host…")),
            )
            .into_any_element();
        }
        let catalog = &self.picker.catalog;
        let group = self.picker.group.as_deref();
        let title = catalog
            .groups
            .iter()
            .find(|g| Some(g.id.as_str()) == group)
            .map(|g| g.label.as_str())
            .unwrap_or(self.tr("选择主机", "Select host"));
        let header = row()
            .h(px(38.))
            .when(group.is_some() || self.session.is_some(), |s| {
                let back = if group.is_some() {
                    self.tr("返回主机列表", "Back to hosts")
                } else {
                    self.tr("返回当前连接", "Back to connection")
                };
                s.child(
                    tool("back-to-files", I::ArrowLeft, back, true)
                        .on_click(cx.listener(|this, _, w, cx| this.picker_back(w, cx))),
                )
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.to_owned()),
            );
        let search = row()
            .h(px(33.))
            .px_2()
            .rounded(px(9.))
            .bg(rgb(PANEL))
            .child(tinted(I::Search, MUTED, 15.))
            .child(muted().flex_shrink_0().child(self.tr("搜索", "Search")))
            .child(
                div().min_w_0().flex_1().child(
                    Input::new(&self.picker.search)
                        .appearance(false)
                        .cleanable(true),
                ),
            );
        let query = self.picker.search.read(cx).value().trim().to_lowercase();
        let mut panel = col().flex_1().child(
            col()
                .flex_shrink_0()
                .px_3()
                .py_1()
                .child(header)
                .child(search),
        );
        if let Some(error) = &self.picker.error {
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
            .track_scroll(&self.picker.scroll)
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
                list =
                    list.child(
                        item(
                            format!("group-{id}"),
                            termferry_icons::group_badge(36.),
                            &g.label,
                            count,
                        )
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.change_group(Some(id.clone()), w, cx)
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
                    if this.picker.stage == Stage::Select && this.can_switch_host() {
                        cx.emit(Event::Connect(id.clone()));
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
