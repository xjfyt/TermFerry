use super::*;

#[derive(Clone)]
struct HostDrag(String, String);
impl Render for HostDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .p_2()
            .bg(rgb(RAISED))
            .rounded_md()
            .text_color(rgb(TEXT))
            .child(icon(I::Server))
            .child(self.1.clone())
    }
}

fn matches(h: &Host, query: &str, group: Option<&str>, tag: Option<&str>) -> bool {
    if let Some(tag) = tag
        && !h.tags.iter().any(|t| t == tag)
    {
        return false;
    }
    if query.is_empty() {
        return h.group_id.as_deref() == group;
    }
    [h.display_name(), &h.host, &h.username, &h.note]
        .into_iter()
        .chain(h.tags.iter().map(String::as_str))
        .any(|s| s.to_lowercase().contains(query))
}

impl Desktop {
    fn visible(&self, cx: &Cx) -> Vec<(&str, &Host)> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut rows: Vec<_> = self
            .records
            .iter()
            .filter_map(|r| {
                let Data::Host(h) = &r.data else { return None };
                let orphaned = h.group_id.is_some()
                    && self.group.is_none()
                    && !self.records.iter().any(|g| {
                        matches!(&g.data, Data::Group(_)) && Some(&g.id) == h.group_id.as_ref()
                    });
                let group = if orphaned {
                    h.group_id.as_deref()
                } else {
                    self.group.as_deref()
                };
                let tag_query = if self.tag.is_some() && query.is_empty() {
                    h.group_id.as_deref()
                } else {
                    group
                };
                matches(h, &query, tag_query, self.tag.as_deref()).then_some((r.id.as_str(), h))
            })
            .collect();
        rows.sort_by_cached_key(|(_, h)| h.display_name().to_lowercase());
        if self.descending {
            rows.reverse()
        }
        rows
    }

    pub(super) fn step_selection(&mut self, back: bool, cx: &mut Cx) {
        let len = self.visible(cx).len();
        self.selected = match (len, self.selected, back) {
            (0, _, _) => None,
            (_, None, true) => Some(len - 1),
            (_, None, false) => Some(0),
            (_, Some(idx), true) => Some((idx + len - 1) % len),
            (_, Some(idx), false) => Some((idx + 1) % len),
        };
        cx.notify();
    }

    pub(super) fn launch_selection(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.pending.is_some() || self.search.read(cx).is_composing() {
            return;
        }
        let text = self.search.read(cx).value();
        let input = text.trim();
        let rows = self.visible(cx);
        if let Some((id, h)) = self
            .selected
            .and_then(|idx| rows.get(idx))
            .or_else(|| (!input.is_empty() && rows.len() == 1).then(|| &rows[0]))
        {
            self.start_ssh((*id).to_string(), (*h).clone(), Placement::New, w, cx);
        } else if rows.is_empty() || input.starts_with("ssh ") || input.contains('@') {
            match termferry_model::parse_target(input) {
                Ok(host) => self.start_ssh(String::new(), host, Placement::New, w, cx),
                Err(error) => {
                    self.overlay = Overlay::Error(error);
                    cx.notify()
                }
            }
        } else {
            self.overlay = Overlay::Error(
                self.t(
                    "请选择一台主机，或输入 ssh user@hostname。",
                    "Select a host or type ssh user@hostname.",
                )
                .into(),
            );
            cx.notify();
        }
    }

    pub(super) fn go_group(&mut self, id: Option<String>, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        if self.group != id {
            let _ = self
                .store
                .set_preference("desktop.last_group", id.as_deref().unwrap_or_default());
        }
        self.group = id;
        self.selected = None;
        self.tag = None;
        self.search.update(cx, |s, cx| s.set_value("", w, cx));
        self.select(View::Vault, w, cx);
    }

    fn move_host(&mut self, id: &str, group: Option<String>, cx: &mut Cx) {
        let Some(mut record) = self.records.iter().find(|r| r.id == id).cloned() else {
            return;
        };
        if let Data::Host(h) = &mut record.data {
            h.group_id = group;
            if let Err(err) = self.store.put(&record) {
                self.overlay = Overlay::Error(err.to_string())
            }
            self.reload(cx);
        }
    }

    fn tools(&self, cx_window: &Window, cx: &Cx) -> Div {
        let hint = |text: &'static str| {
            move |_: &mut Window, cx: &mut App| -> AnyView {
                cx.new(|_| component::tooltip::Tooltip::new(text)).into()
            }
        };
        let enabled = !self.search.read(cx).value().is_empty() || self.selected.is_some();
        let available = f32::from(cx_window.viewport_size().width)
            - 185.
            - if self.panel.is_some() { 340. } else { 0. };
        let search = row()
            .h(px(36.))
            .pl(px(10.))
            .pr(px(6.))
            .gap(px(3.))
            .bg(rgb(RAISED))
            .rounded(px(10.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(Input::new(&self.search).appearance(false).cleanable(true)),
            )
            .child(
                div()
                    .id("connect")
                    .px_3()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .text_size(px(13.))
                    .rounded_md()
                    .bg(rgb(BLUE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(!enabled, |el| el.bg(rgb(0x474b59)).text_color(rgb(MUTED)))
                    .when(enabled, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(rgb(0x379bfa)))
                            .on_click(cx.listener(|this, _, w, cx| this.launch_selection(w, cx)))
                    })
                    .child(self.t("连接", "Connect")),
            );
        let actions = row()
            .h(px(31.))
            .gap(px(3.))
            .child(
                button("host", I::Plus, self.t("新建主机", "New host"))
                    .rounded_r_none()
                    .bg(rgb(RAISED))
                    .on_click(cx.listener(|this, _, w, cx| this.open(Page::Host(None), w, cx))),
            )
            .child(
                button("more", I::ChevronDown, "")
                    .rounded_l_none()
                    .px_1()
                    .tooltip(hint(self.t("导入或更多操作", "Import and more")))
                    .bg(rgb(RAISED))
                    .on_click(cx.listener(|this, _, w, cx| this.actions(w, cx))),
            )
            .when(available >= 540., |e| {
                e.child(
                    button("new-group", I::FolderPlus, self.t("新建组", "Group")).on_click(
                        cx.listener(|this, _, w, cx| this.open(Page::Group(None), w, cx)),
                    ),
                )
            })
            .child(
                button(
                    "terminal",
                    I::SquareTerminal,
                    if available < 420. {
                        ""
                    } else {
                        self.t("本地终端", "Terminal")
                    },
                )
                .tooltip(hint(self.t("本地终端", "Terminal")))
                .on_click(cx.listener(Self::local)),
            )
            .child(div().flex_1())
            .child(
                button(
                    "layout",
                    if self.list { I::LayoutGrid } else { I::List },
                    "",
                )
                .tooltip(hint(self.t("切换列表和卡片", "Switch list and grid")))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.list = !this.list;
                    let _ = this
                        .store
                        .set_preference("desktop.list", if this.list { "true" } else { "false" });
                    cx.notify()
                })),
            )
            .child(
                button("tags", I::Tags, "")
                    .tooltip(hint(self.t("按标签筛选", "Filter by tag")))
                    .when(self.tag.is_some(), |el| el.text_color(rgb(ACCENT)))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.overlay = Overlay::Tags;
                        w.focus(&this.root, cx);
                        cx.notify()
                    })),
            )
            .child(
                button(
                    "sort",
                    if self.descending {
                        I::ArrowUpAZ
                    } else {
                        I::ArrowDownAZ
                    },
                    "",
                )
                .tooltip(hint(self.t("切换排序", "Reverse order")))
                .when(self.descending, |el| el.text_color(rgb(ACCENT)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.descending = !this.descending;
                    let _ = this.store.set_preference(
                        "desktop.descending",
                        if this.descending { "true" } else { "false" },
                    );
                    this.selected = None;
                    cx.notify()
                })),
            );
        col()
            .bg(rgb(SIDE))
            .text_size(px(14.))
            .px(px(8.))
            .pt(px(10.))
            .pb(px(12.))
            .gap(px(12.))
            .flex_shrink_0()
            .child(search)
            .child(actions)
    }

    pub(super) fn hosts(&self, w: &Window, cx: &Cx) -> Div {
        let columns = if self.list {
            1
        } else {
            let available = f32::from(w.viewport_size().width)
                - 230.
                - if self.panel.is_some() { 340. } else { 0. };
            ((available / 274.) as u16).clamp(1, 8)
        };
        let grid = || {
            div()
                .grid()
                .grid_cols(columns)
                .gap(px(if self.list { 5. } else { 15. }))
                .w_full()
        };
        let query = self.search.read(cx).value().trim().to_lowercase();
        let rows = self.visible(cx);
        let mut content = col().gap(px(15.)).p(px(30.)).flex_shrink_0();
        if let Some(current) = self
            .group
            .as_ref()
            .and_then(|id| self.records.iter().find(|r| &r.id == id))
        {
            content = content.child(
                row()
                    .child(
                        button("home", I::Server, self.t("全部主机", "All hosts"))
                            .text_color(rgb(ACCENT))
                            .on_drop(cx.listener(|this, drag: &HostDrag, _, cx| {
                                this.move_host(&drag.0, None, cx)
                            }))
                            .on_click(cx.listener(|this, _, w, cx| this.go_group(None, w, cx))),
                    )
                    .child(icon(I::ChevronRight))
                    .child(current.label().to_string()),
            );
        }
        if let Some(tag) = self.tag.clone() {
            content = content.child(
                row().child(button("clear-filter", I::X, tag).bg(rgb(RAISED)).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.tag = None;
                        this.selected = None;
                        cx.notify()
                    }),
                )),
            );
        }
        let mut groups: Vec<_> = self
            .records
            .iter()
            .filter(|r| {
                matches!(r.data, Data::Group(_))
                    && r.label().to_lowercase().contains(&query)
                    && self.group.is_none()
                    && self.tag.is_none()
            })
            .collect();
        groups.sort_by_cached_key(|r| r.label().to_lowercase());
        if self.descending {
            groups.reverse()
        }
        if !groups.is_empty() {
            let mut cards = grid();
            for (idx, record) in groups.iter().enumerate() {
                let id = record.id.clone();
                let open = id.clone();
                let edit = id.clone();
                let count = self
                    .records
                    .iter()
                    .filter(|r| matches!(&r.data,Data::Host(h) if h.group_id.as_ref()==Some(&id)))
                    .count();
                cards = cards.child(
                    self.card(("group", idx), false)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.go_group(Some(open.clone()), w, cx)
                        }))
                        .on_drop(cx.listener(move |this, drag: &HostDrag, _, cx| {
                            this.move_host(&drag.0, Some(id.clone()), cx)
                        }))
                        .drag_over::<HostDrag>(|el, _, _, _| el.bg(rgb(0x365780)))
                        .child(self.badge(I::FolderOpen, AMBER, 0x483f38))
                        .child(self.labels(
                            record.label(),
                            format!("{} {}", count, self.t("台主机", "hosts")),
                        ))
                        .child(
                            button(("edit-group", idx), I::Pencil, "")
                                .invisible()
                                .group_hover("tile", |s| s.visible())
                                .text_color(rgb(MUTED))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.open(Page::Group(Some(edit.clone())), w, cx)
                                })),
                        ),
                );
            }
            content = content
                .child(self.caption(self.t("分组", "Groups"), groups.len()))
                .child(
                    cards.with_animation(("cards", self.list as usize), enter(200), |el, p| {
                        el.opacity(p).relative().top(px(7. * (1. - p)))
                    }),
                );
        }
        let panel = self.panel.as_ref().map(|panel| panel.read(cx));
        let edit_id = panel.and_then(|p| p.editing_host_id());
        let preview = panel.and_then(|p| p.host_preview(cx));
        let creating = preview.is_some() && edit_id.is_none();
        if !rows.is_empty() || creating {
            let mut cards = grid();
            if creating && let Some(host) = &preview {
                let label = if host.display_name().is_empty() {
                    self.t("输入 IP 或主机名…", "Enter IP or hostname…")
                } else {
                    host.display_name()
                };
                cards = cards.child(
                    self.card(("draft", 0), true)
                        .child(termferry_icons::badge(
                            &self.os_for(host),
                            if self.list { 30. } else { 40. },
                        ))
                        .child(self.labels(label, self.detail(host))),
                );
            }
            for (idx, (id, h)) in rows.iter().enumerate() {
                let editing = edit_id == Some(*id);
                let h = if editing {
                    preview.as_ref().unwrap_or(h)
                } else {
                    *h
                };
                let name = h.display_name().to_owned();
                let id = (*id).to_string();
                let edit = id.clone();
                let menu = id.clone();
                cards = cards.child(
                    self.card(("host-card", idx), editing || self.selected == Some(idx))
                        .on_drag(HostDrag(id.clone(), name.clone()), |drag, _, _, cx| {
                            cx.new(|_| drag.clone())
                        })
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, _, w, cx| {
                                this.selected = Some(idx);
                                this.overlay = Overlay::HostMenu(menu.clone());
                                w.focus(&this.root, cx);
                                cx.notify();
                            }),
                        )
                        .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                            this.selected = Some(idx);
                            if e.click_count() >= 2 {
                                this.connect_id(&id, Placement::New, w, cx)
                            }
                            cx.notify();
                        }))
                        .child(termferry_icons::badge(
                            &self.os_for(h),
                            if self.list { 30. } else { 40. },
                        ))
                        .child(self.labels(&name, self.detail(h)))
                        .child(
                            button(("edit-host", idx), I::Pencil, "")
                                .invisible()
                                .group_hover("tile", |s| s.visible())
                                .text_color(rgb(MUTED))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.open(Page::Host(Some(edit.clone())), w, cx)
                                })),
                        ),
                );
            }
            content = content
                .child(self.caption(self.t("主机", "Hosts"), rows.len() + usize::from(creating)))
                .child(
                    cards.with_animation(("hosts", self.list as usize), enter(225), |el, p| {
                        el.opacity(p).relative().top(px(7. * (1. - p)))
                    }),
                );
        } else if groups.is_empty() {
            let empty = query.is_empty() && self.tag.is_none();
            content = content.child(
                col()
                    .items_center()
                    .justify_center()
                    .h(px(
                        (f32::from(w.viewport_size().height) - 256.).clamp(296., 680.)
                    ))
                    .gap(px(10.))
                    .child(motion::welcome(empty))
                    .child(
                        div()
                            .text_size(px(19.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if empty {
                                self.t("添加第一台主机", "Add your first host")
                            } else {
                                self.t("未找到主机", "No results found")
                            }),
                    )
                    .child(div().text_color(rgb(MUTED)).child(if empty {
                        self.t(
                            "新建 SSH 连接，或导入已有的 SSH 配置。",
                            "Save an SSH connection or import an existing configuration.",
                        )
                    } else {
                        self.t(
                            "调整搜索条件，或直接输入 SSH 地址。",
                            "Adjust your search or enter an SSH address.",
                        )
                    }))
                    .when(empty && self.panel.is_none(), |el| {
                        el.child(
                            row()
                                .mt_2()
                                .child(
                                    button("first", I::Plus, self.t("新建主机", "New host"))
                                        .px_4()
                                        .h(px(35.))
                                        .hover(|s| s.bg(rgb(0x478eff)))
                                        .bg(rgb(BLUE))
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.open(Page::Host(None), w, cx)
                                        })),
                                )
                                .child(
                                    button("import", I::FileUp, self.t("导入配置", "Import"))
                                        .px_4()
                                        .h(px(35.))
                                        .border_1()
                                        .border_color(rgb(0x333c50))
                                        .bg(rgb(RAISED))
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.open(Page::Import, w, cx)
                                        })),
                                ),
                        )
                    }),
            );
        }
        col().flex_1().h_full().child(self.tools(w, cx)).child(
            div()
                .id("cards")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(content),
        )
    }

    fn detail(&self, h: &Host) -> String {
        let mut detail = String::from("ssh");
        if !h.username.is_empty() {
            detail.push_str(&format!(", {}", h.username))
        }
        if h.port != 22 {
            detail.push_str(&format!(" · {}", h.port))
        }
        if self.list {
            if h.display_name() != h.host {
                detail.push_str(&format!("   ·   {}", h.host))
            }
            if !h.tags.is_empty() {
                detail.push_str(&format!("   ·   {}", h.tags.join("  ")))
            }
        }
        detail
    }
    fn card(&self, id: (&'static str, usize), selected: bool) -> Stateful<Div> {
        row()
            .id(id)
            .group("tile")
            .gap(px(10.))
            .px(px(8.))
            .h(px(if self.list { 49. } else { 60. }))
            .min_w_0()
            .w_full()
            .rounded(px(14.))
            .bg(rgb(SIDE))
            .border_2()
            .border_color(if selected { rgb(BLUE) } else { rgb(SIDE) })
            .cursor_pointer()
            .hover(move |s| {
                s.bg(rgb(0x32384d))
                    .border_color(rgb(if selected { BLUE } else { 0x32384d }))
            })
            .active(|s| s.bg(rgb(RAISED)))
    }
    fn badge(&self, name: I, fg: u32, bg: u32) -> Div {
        row()
            .flex_shrink_0()
            .justify_center()
            .size(px(if self.list { 29. } else { 38. }))
            .rounded(px(10.))
            .text_color(rgb(fg))
            .bg(rgb(bg))
            .child(glyph(name, if self.list { 15. } else { 19. }, fg))
    }
    fn labels(&self, name: &str, detail: String) -> Div {
        col()
            .flex_1()
            .gap(px(1.))
            .child(div().truncate().text_size(px(14.)).child(name.to_string()))
            .child(
                div()
                    .truncate()
                    .text_color(rgb(MUTED))
                    .text_size(px(11.))
                    .child(detail),
            )
    }
    fn caption(&self, label: &str, count: usize) -> Div {
        row()
            .text_color(rgb(TEXT))
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(label.to_owned())
            .when(self.list, |e| {
                e.child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(count.to_string()),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn global_search_finds_nested_hosts_without_leaking_other_groups() {
        let h = Host {
            label: "开发 Foo".into(),
            group_id: Some("dev".into()),
            tags: vec!["prod".into()],
            ..Default::default()
        };
        assert!(!matches(&h, "", None, None));
        assert!(matches(&h, "开发", None, None));
        assert!(matches(&h, "foo", None, Some("prod")));
        assert!(!matches(&h, "foo", None, Some("local")));
    }
}
