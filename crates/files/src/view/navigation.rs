use super::*;

#[derive(Default)]
pub(super) struct History {
    paths: Vec<String>,
    cursor: usize,
    target: Option<(usize, usize)>,
}

impl History {
    // Commit only a successful listing. A failed jump must not move the cursor
    // or discard the forward stack, nor should refreshing duplicate a location.
    fn observe(&mut self, pane: &Pane) {
        if pane.loading {
            return;
        }
        let path = &pane.listing.path;
        let target = self.target.take();
        if pane.error.is_some() || path.is_empty() {
            return;
        }
        if let Some((serial, index)) = target
            && serial == pane.serial
            && self.paths.get(index) == Some(path)
        {
            self.cursor = index;
        } else if self.paths.get(self.cursor) != Some(path) {
            self.paths.truncate(self.cursor + 1);
            self.paths.push(path.clone());
            if self.paths.len() > 100 {
                self.paths.remove(0);
            }
            self.cursor = self.paths.len() - 1;
        }
    }
}

impl Files {
    pub(super) fn observe_paths(&mut self) {
        for (history, pane) in self.view.history.iter_mut().zip(&self.panes) {
            history.observe(pane);
        }
        if let Some((side, serial)) = self.view.edit
            && self.pane(side).serial != serial
        {
            self.view.edit = None;
        }
    }

    fn history_button(&self, side: Panel, forward: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let history = &self.view.history[side as usize];
        let (id, icon, title, index) = if forward {
            (
                "forward",
                I::ChevronRight,
                self.tr("前进", "Forward"),
                history.cursor.checked_add(1),
            )
        } else {
            (
                "back",
                I::ChevronLeft,
                self.tr("后退", "Back"),
                history.cursor.checked_sub(1),
            )
        };
        let Some(index) = index.filter(|&i| i < history.paths.len() && !self.pane(side).loading)
        else {
            return button_base(id, icon, "", MUTED).size(px(26.)).opacity(0.42);
        };
        let path = history.paths[index].clone();
        btn(id, icon, "")
            .size(px(26.))
            .tooltip(hint(format!("{title} · {path}")))
            .on_click(cx.listener(move |this, _, w, cx| {
                this.load(side, path.clone(), false, w, cx);
                this.view.history[side as usize].target = Some((this.pane(side).serial, index));
            }))
    }

    pub(super) fn edit_path(&mut self, side: Panel, w: &mut Window, cx: &mut Context<Self>) {
        self.view.active = Some(side);
        self.view.edit = Some((side, self.pane(side).serial));
        let pane = self.pane(side);
        pane.path.update(cx, |f, cx| {
            f.set_value(pane.listing.path.clone(), w, cx);
            f.focus(w, cx);
            f.select_all(w, cx);
        });
        cx.notify();
    }

    fn breadcrumbs(&self, side: Panel, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.pane(side);
        if self.view.edit.is_some_and(|(s, _)| s == side) {
            return div()
                .id("path-field")
                .flex_1()
                .min_w_0()
                .child(Input::new(&pane.path).rounded(px(8.)))
                .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                    if this.view.edit.is_some_and(|(s, _)| s == side) {
                        this.view.edit = None;
                        cx.notify();
                    }
                }))
                .capture_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                    if e.keystroke.key == "escape" && !this.pane(side).path.read(cx).is_composing()
                    {
                        this.view.edit = None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .into_any_element();
        }
        let mut bar = row()
            .id("crumbs")
            .flex_1()
            .h(px(28.))
            .gap_0()
            .overflow_hidden()
            .tooltip(hint(format!(
                "{} · {}",
                pane.listing.path,
                self.tr("双击编辑路径", "Double-click to edit path")
            )))
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                if e.click_count() == 2 {
                    this.edit_path(side, w, cx);
                }
            }));
        let mut current = pane.listing.path.clone();
        let mut crumbs = vec![];
        while !current.is_empty() {
            let parent = pane.kind().parent(&current);
            let root = current == parent;
            let label = if root {
                current.clone()
            } else {
                current
                    .strip_prefix(&parent)
                    .unwrap_or(&current)
                    .trim_start_matches(['/', '\\'])
                    .to_owned()
            };
            crumbs.push((label, current));
            if root || crumbs.len() >= if compact { 2 } else { 4 } {
                break;
            }
            current = parent;
        }
        for (index, (label, path)) in crumbs.into_iter().enumerate().rev() {
            if index > 0 {
                bar = bar
                    .child(
                        row()
                            .gap_1()
                            .id(("crumb", index))
                            .min_w_0()
                            .max_w(px(if compact { 66. } else { 102. }))
                            .px_1()
                            .py_1()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_color(rgb(TEXT))
                            .hover(|s| s.bg(rgb(RAISED)).text_color(rgb(TEXT)))
                            .active(|s| s.bg(rgb(SELECTED)))
                            .child(icons::folder(16.))
                            .child(div().truncate().child(label))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.load(side, path.clone(), false, w, cx);
                            })),
                    )
                    .child(tinted(I::ChevronRight, MUTED, 12.));
            } else {
                bar = bar.child(
                    row()
                        .gap_1()
                        .min_w(px(44.))
                        .px_1()
                        .child(icons::folder(16.))
                        .child(div().truncate().child(label)),
                );
            }
        }
        bar.into_any_element()
    }

    fn search_control(&self, side: Panel, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let field = &self.pane(side).filter;
        if self.view.search[side as usize] || !field.read(cx).value().is_empty() {
            let input = row()
                .gap_1()
                .h(px(30.))
                .px_2()
                .rounded(px(9.))
                .bg(rgb(PANEL))
                .child(tinted(I::Search, MUTED, 14.))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(Input::new(field).appearance(false)),
                )
                .child(
                    tool(
                        "end-filter",
                        I::Close,
                        self.tr("清除筛选", "Clear filter"),
                        true,
                    )
                    .size(px(23.))
                    .on_click(cx.listener(move |this, _, w, cx| this.end_filter(side, w, cx))),
                )
                .capture_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                    if e.keystroke.key == "escape"
                        && !this.pane(side).filter.read(cx).is_composing()
                    {
                        this.end_filter(side, w, cx);
                        cx.stop_propagation();
                    }
                }));
            return div()
                .flex_1()
                .max_w(px(196.))
                .min_w(px(100.))
                .child(enter("search-slide", input))
                .into_any_element();
        }
        tool("filter", I::Search, self.tr("筛选", "Filter"), compact)
            .on_click(cx.listener(move |this, _, w, cx| {
                this.start_filter(side, w, cx);
            }))
            .into_any_element()
    }

    pub(super) fn start_filter(&mut self, side: Panel, w: &mut Window, cx: &mut Context<Self>) {
        self.view.active = Some(side);
        self.view.search[side as usize] = true;
        self.pane(side).filter.update(cx, |f, cx| {
            f.focus(w, cx);
            f.select_all(w, cx);
        });
        cx.notify();
    }

    fn end_filter(&mut self, side: Panel, w: &mut Window, cx: &mut Context<Self>) {
        self.view.search[side as usize] = false;
        self.pane(side)
            .filter
            .update(cx, |f, cx| f.set_value("", w, cx));
        cx.notify();
    }

    pub(super) fn render_header(&self, side: Panel, compact: bool, cx: &mut Context<Self>) -> Div {
        let pane = self.pane(side);
        let local = pane.kind() == Side::Local;
        let host = pane
            .picker
            .catalog
            .hosts
            .iter()
            .find(|h| !local && pane.host_id.as_ref() == Some(&h.id));
        let name = if local {
            self.tr("本地", "Local")
        } else {
            host.map(|h| h.label.as_str())
                .unwrap_or(self.tr("远端", "Remote"))
        };
        let switch = self.can_switch_host(side);
        let title = row()
            .id("switch-host")
            .role(Role::Button)
            .aria_label(format!("{name} · {}", self.tr("切换主机", "Switch host")))
            .gap_1()
            .px_2()
            .h(px(32.))
            .rounded(px(9.))
            .tooltip(hint(if switch {
                self.tr("切换主机", "Switch host")
            } else {
                self.tr(
                    "请先完成当前 SFTP 操作",
                    "Finish the current SFTP operation first",
                )
            }))
            .when(switch, |s| {
                s.cursor_pointer()
                    .hover(|s| s.bg(rgb(RAISED)))
                    .active(|s| s.bg(rgb(SELECTED)))
                    .on_click(cx.listener(move |this, _, w, cx| this.select_host(side, w, cx)))
            })
            .child(if let Some(h) = host {
                termferry_icons::badge(&h.icon, 21.).into_any_element()
            } else {
                tinted(if local { I::HardDrive } else { I::Network }, BLUE, 17.)
            })
            .child(
                div()
                    .min_w_0()
                    .ml_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.to_owned()),
            )
            .when(!local, |el| {
                el.child(div().flex_shrink_0().size(px(6.)).rounded_full().bg(rgb(
                    if pane.session.as_ref().is_some_and(|s| !s.is_closed()) {
                        OK
                    } else {
                        AMBER
                    },
                )))
            })
            .child(tinted(I::ChevronDown, MUTED, 14.));
        let title = row()
            .gap_1()
            .h(px(44.))
            .child(title)
            .when(!compact || !self.view.search[side as usize], |el| {
                el.child(div().flex_1())
            })
            .child(self.search_control(side, compact, cx))
            .child(
                tool("actions", I::Ellipsis, self.tr("操作", "Actions"), compact).on_click(
                    cx.listener(move |this, e: &ClickEvent, w, cx| {
                        this.open_menu(side, None, e.position(), w, cx)
                    }),
                ),
            );
        let mut head = col()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .px_3()
            .py_2()
            .child(title);
        let folder = pane.listing.path.clone();
        head = head.child(
            row()
                .gap(px(2.))
                .h(px(39.))
                .child(self.history_button(side, false, cx))
                .child(self.history_button(side, true, cx))
                .child(self.breadcrumbs(side, compact, cx))
                .child(
                    tool("up", I::ArrowUp, self.tr("上一级", "Parent folder"), true)
                        .size(px(26.))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if !folder.is_empty() {
                                let path = this.pane(side).kind().parent(&folder);
                                this.load(side, path, false, w, cx);
                            }
                        })),
                )
                .child(
                    tool(
                        "reload",
                        if pane.loading {
                            I::LoaderCircle
                        } else {
                            I::RefreshCw
                        },
                        self.tr("刷新", "Refresh"),
                        true,
                    )
                    .size(px(26.))
                    .on_click(cx.listener(move |this, _, w, cx| this.reload(side, w, cx))),
                ),
        );
        if self.mkdir == Some(side) {
            head = head.child(enter(
                "new-folder",
                row()
                    .py_1()
                    .child(tinted(I::FolderPlus, AMBER, 16.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(Input::new(&self.new_name).rounded(px(8.))),
                    )
                    .child(
                        tool(
                            "save-folder",
                            I::Check,
                            self.tr("创建并打开", "Create & open"),
                            compact,
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.create_folder(w, cx))),
                    )
                    .child(
                        tool("abort-folder", I::Close, self.tr("取消", "Cancel"), true).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.mkdir = None;
                                cx.notify();
                            }),
                        ),
                    ),
            ));
        }
        head
    }
}
