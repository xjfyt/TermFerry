use super::*;

fn tool(id: impl Into<ElementId>, icon: I, label: &'static str) -> Stateful<Div> {
    tool_with_hover(id, icon, label, SURFACE)
}

fn create_tool(title: &'static str) -> Stateful<Div> {
    tool_with_hover("new", I::Plus, title, 0x535763)
        .bg(rgb(SURFACE))
        .child(title)
}

// GPUI permits only one hover style on an element, including in debug builds.
fn tool_with_hover(
    id: impl Into<ElementId>,
    icon: I,
    label: &'static str,
    hover: u32,
) -> Stateful<Div> {
    row()
        .id(id)
        .h(px(30.))
        .px(px(8.))
        .rounded(px(10.))
        .cursor_pointer()
        .flex_shrink_0()
        .hover(|s| s.bg(rgb(hover)))
        .active(|s| s.bg(rgb(0x32496c)))
        .child(glyph(icon, 16., TEXT))
        .tooltip(move |_, cx| -> AnyView {
            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(label))
                .into()
        })
}

impl Panel {
    fn create_label(&self) -> Option<&'static str> {
        match self.page {
            Page::Keys => Some(self.t("新建身份", "New identity")),
            Page::Snippets => Some(self.t("新建片段", "New snippet")),
            Page::Forwards => Some(self.t("新建规则", "New rule")),
            _ => None,
        }
    }

    pub(super) fn edit_title(&self) -> &'static str {
        if self.page == Page::Keys
            && self
                .draft
                .as_ref()
                .is_some_and(|d| matches!(d.auth, AuthKind::Key | AuthKind::KeyFile))
        {
            return if self.draft.as_ref().is_some_and(|d| d.original.is_none()) {
                self.t("新建密钥", "New key")
            } else {
                self.t("编辑密钥", "Edit key")
            };
        }
        if self.draft.as_ref().is_some_and(|d| d.original.is_none()) {
            return self.create_label().unwrap_or(self.title());
        }
        match self.page {
            Page::Keys => self.t("编辑身份", "Edit identity"),
            Page::Snippets => self.t("编辑片段", "Edit snippet"),
            Page::Forwards => self.t("编辑规则", "Edit rule"),
            _ => self.title(),
        }
    }

    fn tools(&self, width: f32, cx: &Context<Self>) -> Div {
        let mut bar = row()
            .h(px(54.))
            .px_3()
            .gap(px(3.))
            .bg(rgb(SIDE))
            .flex_shrink_0()
            .text_size(px(14.));
        if self.searching {
            bar = bar.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .bg(rgb(SURFACE))
                    .rounded(px(10.))
                    .child(
                        Input::new(&self.search)
                            .appearance(false)
                            .cleanable(true)
                            .prefix(glyph(I::Search, 15., MUTED)),
                    ),
            );
        } else {
            if self.page == Page::Keys {
                let label = self.t("新建密钥", "New key");
                bar = bar.child(
                    tool("new-key", I::KeyRound, label)
                        .children((width >= 425.).then_some(label))
                        .on_click(cx.listener(|p, _, w, cx| {
                            let pending = p.has_pending_edits();
                            p.run(Action::Edit(None), w, cx);
                            if !pending && let Some(d) = &mut p.draft {
                                d.auth = AuthKind::Key;
                                d.initial_auth = AuthKind::Key;
                            }
                        })),
                );
            }
            if let Some(title) = self.create_label() {
                bar = bar.child(
                    create_tool(title)
                        .on_click(cx.listener(|p, _, w, cx| p.run(Action::Edit(None), w, cx))),
                );
            } else {
                bar = bar.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(self.title()),
                );
            }
            bar = bar.child(div().flex_1());
        }
        let search = if self.searching {
            self.t("关闭搜索", "Close search")
        } else {
            self.t("搜索", "Search")
        };
        bar = bar.child(
            tool(
                "search-toggle",
                if self.searching { I::X } else { I::Search },
                search,
            )
            .on_click(cx.listener(|p, _, w, cx| {
                p.searching = !p.searching;
                p.search.update(cx, |s, cx| {
                    if p.searching {
                        s.focus(w, cx)
                    } else {
                        s.set_value("", w, cx)
                    }
                });
                cx.notify()
            })),
        );
        if self.page != Page::Logs {
            bar = bar.child(
                tool(
                    "layout",
                    if self.list { I::LayoutGrid } else { I::List },
                    self.t("切换列表和卡片", "Switch list and grid"),
                )
                .on_click(cx.listener(|p, _, _, cx| {
                    p.list = !p.list;
                    cx.notify()
                })),
            );
        }
        let log = self.page == Page::Logs;
        let sort = match (log, self.reverse) {
            (true, true) => self.t("最新在前", "Newest first"),
            (true, false) => self.t("最早在前", "Oldest first"),
            (false, true) => self.t("按名称升序", "Sort A–Z"),
            _ => self.t("按名称降序", "Sort Z–A"),
        };
        bar = bar.child(
            tool(
                "sort",
                match (log, self.reverse) {
                    (true, true) => I::ArrowUp,
                    (true, false) => I::ArrowDown,
                    (false, true) => I::ArrowUpAZ,
                    _ => I::ArrowDownAZ,
                },
                sort,
            )
            .on_click(cx.listener(|p, _, _, cx| {
                p.reverse = !p.reverse;
                cx.notify()
            })),
        );
        if width >= 385. && self.draft.is_none() {
            bar = bar.child(
                tool(
                    "back-hosts",
                    I::PanelRightClose,
                    self.t("返回主机", "Back to hosts"),
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Close))),
            );
        }
        bar
    }

    fn empty(&self, query: &str, cx: &Context<Self>) -> Div {
        let empty = query.is_empty();
        let help = if !empty {
            self.t("请更换关键词再试。", "Try a different search.")
        } else {
            match self.page {
                Page::Keys => self.t(
                    "添加身份或私钥，供多台主机使用。",
                    "Reuse a login or private key across hosts.",
                ),
                Page::Snippets => self.t(
                    "保存常用命令，随时粘贴到终端。",
                    "Save commands to paste into your terminal.",
                ),
                Page::Forwards => self.t(
                    "通过 SSH 创建本地、远程或动态转发。",
                    "Forward a local, remote or SOCKS port over SSH.",
                ),
                Page::KnownHosts => self.t(
                    "连接时确认的主机指纹会保存在这里。",
                    "Host fingerprints appear here after verification.",
                ),
                _ => self.t(
                    "这里显示本机的连接记录。",
                    "Connection history on this device appears here.",
                ),
            }
        };
        let mut body = column()
            .items_center()
            .justify_center()
            .min_h(px(300.))
            .text_center()
            .gap(px(10.))
            .child(
                row()
                    .size(px(74.))
                    .justify_center()
                    .rounded(px(22.))
                    .bg(rgb(SIDE))
                    .child(glyph(
                        if empty { self.symbol() } else { I::Search },
                        32.,
                        SKY,
                    )),
            )
            .child(
                heading(if empty {
                    self.title()
                } else {
                    self.t("无匹配结果", "No matches")
                })
                .text_size(px(19.)),
            )
            .child(div().text_color(rgb(MUTED)).child(help));
        if empty
            && self.draft.is_none()
            && let Some(title) = self.create_label()
        {
            body = body.child(accent(
                self.button("first", title, Action::Edit(None), cx)
                    .icon(IconName::Plus),
                cx,
            ));
        }
        body
    }

    pub(super) fn library(&self, all: &[Record], width: f32, cx: &Context<Self>) -> Div {
        let logs = self.page == Page::Logs;
        let flat = self.list || logs;
        let inset = if width < 500. { 12. } else { 30. };
        let tile_width = if self.page == Page::KnownHosts {
            505.
        } else if self.page == Page::Forwards {
            370.
        } else if self.page == Page::Snippets {
            310.
        } else {
            256.
        };
        let cols = if flat {
            1
        } else {
            (((width - 2. * inset + 10.) / tile_width) as u16).clamp(1, 8)
        };
        let q = self.search.read(cx).value().trim().to_lowercase();
        let matches = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
        let mut sections: Vec<(String, Vec<Div>)> = vec![];
        let mut push = |name: String, entry: Div| {
            if let Some((_, items)) = sections.iter_mut().find(|(g, _)| *g == name) {
                items.push(entry)
            } else {
                sections.push((name, vec![entry]))
            }
        };
        let mut records: Vec<_> = all.iter().collect();
        if self.reverse {
            records.reverse();
        }
        if logs && !self.logs.is_empty() {
            records.clear();
            let mut entries: Vec<_> = self.logs.iter().collect();
            if self.reverse {
                entries.reverse();
            }
            for (a, b) in entries {
                if matches(a) || matches(b) {
                    push(
                        self.title().into(),
                        card().child(a.clone()).child(hint(b.clone())),
                    );
                }
            }
        }
        for r in records {
            let id = &r.id;
            let active = self.active.contains(id);
            let mut name = r.label().to_owned();
            let icon = self.symbol();
            let mut tint = SKY;
            let (section, description) = match (&self.page, &r.data) {
                (Page::Keys, Data::Identity(i)) => {
                    let key = matches!(i.kind, AuthKind::Key | AuthKind::KeyFile);
                    (
                        if key {
                            self.t("密钥", "Keys")
                        } else {
                            self.t("身份", "Identities")
                        }
                        .to_owned(),
                        {
                            let kind = match i.public_key.split_whitespace().next().filter(|_| key)
                            {
                                Some("ssh-rsa") => "RSA",
                                Some("ssh-ed25519") => "Ed25519",
                                Some(s) if s.starts_with("ecdsa-") => "ECDSA",
                                _ => self.auth_name(i.kind),
                            };
                            if i.username.is_empty() {
                                kind.to_owned()
                            } else {
                                format!("{kind}  ·  {}", i.username)
                            }
                        },
                    )
                }
                (Page::Snippets, Data::Snippet(s)) => {
                    tint = SUCCESS;
                    let n = s.command.lines().count();
                    (
                        self.title().to_owned(),
                        format!(
                            "{n} {}",
                            self.t("行", if n == 1 { "line" } else { "lines" })
                        ),
                    )
                }
                (Page::Forwards, Data::Forward(f)) => {
                    let section = self.forward_name(f.kind);
                    let via = all
                        .iter()
                        .find(|h| h.id == f.host_id)
                        .and_then(|h| match &h.data {
                            Data::Host(h) => Some(h),
                            _ => None,
                        });
                    if matches(section)
                        || matches(&name)
                        || matches(&forwarding::route(f))
                        || via.is_some_and(|h| matches(h.display_name()) || matches(&h.host))
                    {
                        push(section.into(), self.forward_tile(r, f, via, cx));
                    }
                    continue;
                }
                (Page::KnownHosts, Data::KnownHost(h)) => {
                    name = format!("{}:{}", h.host, h.port);
                    tint = SUCCESS;
                    (self.title().to_owned(), h.fingerprint.clone())
                }
                (Page::Logs, Data::Log(l)) => {
                    let date = DateTime::from_timestamp(l.at, 0)
                        .map(|d| d.with_timezone(&Local))
                        .unwrap_or_default();
                    (
                        date.format("%Y-%m-%d").to_string(),
                        format!("{}   {}", date.format("%H:%M:%S"), l.message),
                    )
                }
                _ => continue,
            };
            if !matches(&section) && !matches(&name) && !matches(&description) {
                continue;
            }
            let selected = self
                .draft
                .as_ref()
                .and_then(|d| d.original.as_ref())
                .is_some_and(|old| old.id == *id);
            let action = |key: &'static str, symbol: I, title: &'static str, action: Action| {
                tool(format!("{key}-{id}"), symbol, title)
                    .px(px(6.))
                    .on_click(cx.listener(move |p, _, w, cx| {
                        cx.stop_propagation();
                        p.run(action.clone(), w, cx)
                    }))
            };
            let mark = if flat { 29. } else { 40. };
            let mut tile = row()
                .id(format!("item-{id}"))
                .group("tile")
                .w_full()
                .min_w_0()
                .min_h(px(if flat { 49. } else { 60. }))
                .gap(px(6.))
                .px(px(8.))
                .rounded(px(15.))
                .bg(rgb(SIDE))
                .border_2()
                .border_color(rgb(if selected { BLUE } else { SIDE }))
                .hover(move |s| {
                    s.bg(rgb(0x32384d))
                        .border_color(rgb(if selected { BLUE } else { 0x32384d }))
                })
                .child(if let Data::Identity(i) = &r.data {
                    termferry_icons::credential_badge(
                        matches!(i.kind, AuthKind::Key | AuthKind::KeyFile),
                        mark,
                    )
                } else {
                    row()
                        .size(px(mark))
                        .flex_shrink_0()
                        .justify_center()
                        .rounded(px(10.))
                        .bg(rgb(SURFACE))
                        .child(glyph(icon, if flat { 15. } else { 19. }, tint))
                });
            let mut labels = column()
                .min_w_0()
                .flex_1()
                .gap(px(1.))
                .child(div().truncate().text_size(px(14.)).child(name));
            if logs && width >= 600. {
                tile = tile
                    .child(labels)
                    .child(hint(description).min_w_0().flex_basis(px(290.)).truncate());
            } else {
                if self.page == Page::KnownHosts {
                    // Fingerprints must stay fully visible for manual comparison.
                    labels = labels.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(description),
                    );
                } else {
                    labels = labels.child(hint(description).text_size(px(11.)).truncate());
                }
                tile = tile.child(labels);
            }
            match &r.data {
                Data::Snippet(s) => {
                    tile = tile
                        .child(action(
                            "copy",
                            I::Copy,
                            self.t("复制", "Copy"),
                            Action::Copy(s.command.clone()),
                        ))
                        .child(action(
                            "paste",
                            I::SquareTerminal,
                            self.t("粘贴到终端", "Paste to terminal"),
                            Action::Emit(Event::Paste(s.command.clone())),
                        ));
                }
                Data::KnownHost(h) => {
                    tile = tile.child(action(
                        "copy",
                        I::Copy,
                        self.t("复制指纹", "Copy fingerprint"),
                        Action::Copy(h.fingerprint.clone()),
                    ))
                }
                _ => (),
            }
            if !active && !matches!(self.page, Page::KnownHosts | Page::Logs) {
                let edit = id.clone();
                tile = tile
                    .cursor_pointer()
                    .active(|s| s.bg(rgb(SURFACE)))
                    .on_click(cx.listener(move |p, _, w, cx| {
                        p.run(Action::Edit(Some(edit.clone())), w, cx)
                    }))
                    .child(
                        action(
                            "edit",
                            I::Pencil,
                            self.t("编辑", "Edit"),
                            Action::Edit(Some(id.clone())),
                        )
                        .invisible()
                        .group_hover("tile", |s| s.visible()),
                    );
            }
            if !active && self.draft.is_none() {
                tile = tile.child(
                    action(
                        "delete",
                        I::Trash,
                        self.t("删除", "Delete"),
                        Action::Remove(id.clone()),
                    )
                    .invisible()
                    .group_hover("tile", |s| s.visible()),
                );
            }
            let entry = column().min_w_0().gap_0().child(tile);
            push(section, entry);
        }
        let mut content = column().gap(px(13.)).px(px(inset)).py(px(20.)).w_full();
        if sections.is_empty() {
            content = content.child(reveal("empty", self.empty(&q, cx)));
        }
        if self.page == Page::Keys {
            sections.sort_by_key(|(name, _)| name != self.t("密钥", "Keys"));
        }
        for (heading, items) in sections {
            let mut caption = row()
                .font_weight(FontWeight::SEMIBOLD)
                .child(heading)
                .child(hint(items.len().to_string()));
            if logs && width >= 600. {
                caption = caption
                    .child(div().flex_1())
                    .child(hint(self.t("时间 · 事件", "Time · Event")).w(px(336.)));
            }
            content = content.child(caption).child(
                div()
                    .grid()
                    .grid_cols(cols)
                    .gap_x(px(10.))
                    .gap_y(px(if flat { 5. } else { 13. }))
                    .w_full()
                    .children(items),
            );
        }
        column()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .gap_0()
            .text_size(px(14.))
            .bg(rgb(SIDE))
            .child(self.tools(width, cx))
            .child(
                div()
                    .id("list-scroll")
                    .bg(rgb(BASE))
                    .rounded_tl(px(16.))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn library_create_actions_build_without_duplicate_hover() {
        // This is the same GPUI element construction used by Panel::tools.
        // Registering hover twice panics here, even before opening a window.
        for title in ["新建身份", "新建片段", "新建规则"] {
            assert_eq!(Element::id(&create_tool(title)), Some("new".into()));
        }
        let search = tool("search-toggle", I::Search, "搜索");
        assert_eq!(Element::id(&search), Some("search-toggle".into()));
    }
}
