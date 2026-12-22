use super::*;
use crate::workspace::TabDrag;
use termferry_forms::Event;

impl Desktop {
    pub(super) fn edit_guard(&mut self, cx: &mut Cx) -> bool {
        if self
            .panel
            .as_ref()
            .is_some_and(|p| p.read(cx).has_pending_edits())
        {
            self.overlay = Overlay::Error(
                self.t(
                    "请先保存编辑内容或在编辑器内取消。",
                    "Save changes or cancel in the editor before leaving.",
                )
                .into(),
            );
            cx.notify();
            true
        } else {
            false
        }
    }

    fn show_settings(&mut self, account: bool, w: &mut Window, cx: &mut Cx) {
        self.overlay = Overlay::None;
        cx.notify();
        if self.opening_settings {
            return;
        }
        if let Some((handle, weak)) = &self.settings
            && let Some(settings) = weak.upgrade()
            && handle
                .update(cx, |_, win, cx| {
                    if account {
                        settings.update(cx, |s, cx| s.open_account(win, cx));
                    }
                    win.activate_window();
                })
                .is_ok()
        {
            return;
        }
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(self.t("设置", "Settings").into()),
                appears_transparent: cfg!(target_os = "macos"),
                traffic_light_position: cfg!(target_os = "macos")
                    .then_some(point(px(11.), px(13.))),
            }),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1100.), px(680.)),
                cx,
            ))),
            window_min_size: Some(size(px(850.), px(540.))),
            app_id: Some("TermFerry".into()),
            ..Default::default()
        };
        let store = self.store.clone();
        let zh = self.prefs.zh;
        self.opening_settings = true;
        let task = gpui_kit::open_window(options, cx, move |win, cx| {
            cx.new(|cx| {
                let mut settings = Settings::new(store, zh, win, cx);
                if account {
                    settings.open_account(win, cx)
                }
                settings
            })
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await;
            let _ = cx.update(|w, cx| {
                this.update(cx, |this, cx| {
                    this.opening_settings = false;
                    let (handle, settings) = match result {
                        Ok(pair) => pair,
                        Err(e) => {
                            this.overlay = Overlay::Error(e.to_string());
                            cx.notify();
                            return;
                        }
                    };
                    this.settings = Some((handle, settings.downgrade()));
                    cx.subscribe_in(
                        &settings,
                        w,
                        |this, _, ev: &termferry_settings::Event, w, cx| match ev {
                            termferry_settings::Event::Changed => this.preferences(w, cx),
                            termferry_settings::Event::Close => {
                                if let Some((handle, _)) = this.settings.take() {
                                    cx.defer(move |cx| {
                                        let _ = handle.update(cx, |_, win, _| win.remove_window());
                                    });
                                }
                            }
                        },
                    )
                    .detach();
                })
            });
        })
        .detach();
    }

    pub(super) fn select(&mut self, view: View, w: &mut Window, cx: &mut Cx) {
        if view == View::Settings {
            return self.show_settings(false, w, cx);
        }
        if self.edit_guard(cx) {
            return;
        }
        self.overlay = Overlay::None;
        self.panel = None;
        self.side = Side::Hosts;
        self.finding = false;
        self.view = view;
        if let View::Terminal(i) = view {
            self.last_tab = i;
        }
        self.restore_focus(w, cx);
        cx.notify();
    }

    pub(super) fn open(&mut self, page: Page, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        self.view = View::Vault;
        self.overlay = Overlay::None;
        self.side = match &page {
            Page::Host(_) | Page::Group(_) => Side::Hosts,
            Page::Keys => Side::Keys,
            Page::Forwards => Side::Forwards,
            Page::Snippets => Side::Snippets,
            Page::KnownHosts => Side::Known,
            Page::Logs => Side::Logs,
            Page::Import => Side::Import,
        };
        w.focus(&self.root, cx);
        let panel = cx.new(|cx| Panel::new(page, self.store.clone(), self.prefs.zh, w, cx));
        cx.observe(&panel, |_, _, cx| cx.notify()).detach();
        panel.update(cx, |p, cx| p.set_defaults(self.group.clone(), cx));
        cx.subscribe_in(&panel, w, |this, _, ev: &Event, w, cx| match ev {
            Event::Close => {
                this.panel = None;
                this.select(View::Vault, w, cx)
            }
            Event::Changed => this.reload(cx),
            Event::Connect(id) => {
                this.reload(cx);
                this.connect_id(id, Placement::New, w, cx)
            }
            Event::Paste(text) => {
                if this.edit_guard(cx) {
                    return;
                }
                if let Some(tab) = this.tabs.get(this.last_tab) {
                    let terminal = tab.panes[tab.active].term.clone();
                    this.select(View::Terminal(this.last_tab), w, cx);
                    terminal.update(cx, |t, cx| t.paste(text, cx));
                } else {
                    this.overlay = Overlay::Error(
                        this.t("请先打开一个终端会话。", "Open a terminal session first.")
                            .into(),
                    );
                    cx.notify()
                }
            }
            Event::Forward(id) => this.toggle_forward(id, w, cx),
        })
        .detach();
        self.panel = Some(panel);
        self.update_forwards(cx);
        cx.notify();
    }

    pub(super) fn actions(&mut self, w: &mut Window, cx: &mut Cx) {
        self.overlay = Overlay::Actions;
        w.focus(&self.root, cx);
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        let k = &e.keystroke;
        let m = k.modifiers;
        let cmd = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control && m.shift
        };
        let search = self.search.focus_handle(cx).is_focused(w);
        if search && self.search.read(cx).is_composing()
            || self.find.focus_handle(cx).is_focused(w) && self.find.read(cx).is_composing()
        {
            return;
        }
        if self.pending.is_some() || !matches!(self.overlay, Overlay::None) {
            if k.key == "escape" {
                self.cancel(w, cx)
            } else {
                return;
            }
        } else if cmd {
            match k.key.as_str() {
                "k" if cfg!(target_os = "macos") && m.shift => {
                    if let View::Terminal(i) = self.view {
                        let tab = &self.tabs[i];
                        tab.panes[tab.active]
                            .term
                            .update(cx, |t, cx| t.clear_buffer(cx));
                    }
                }
                "s" if m.shift => self.open(Page::Snippets, w, cx),
                "[" | "]" | "{" | "}" if m.shift && !self.tabs.is_empty() => {
                    let len = self.tabs.len();
                    let prev = matches!(k.key.as_str(), "[" | "{");
                    let idx = match self.view {
                        View::Terminal(i) => (i + if prev { len - 1 } else { 1 }) % len,
                        _ if prev => len - 1,
                        _ => 0,
                    };
                    self.select(View::Terminal(idx), w, cx)
                }
                "k" => self.actions(w, cx),
                "j" | "t" => self.select(View::Vault, w, cx),
                "l" => self.spawn_local(Placement::New, w, cx),
                "p" => self.open(Page::Forwards, w, cx),
                "f" if matches!(self.view, View::Terminal(_)) => self.toggle_search(w, cx),
                "w" => {
                    if let View::Terminal(i) = self.view {
                        self.request_close(i, None, w, cx)
                    } else {
                        self.select(View::Vault, w, cx)
                    }
                }
                "q" => {
                    if self.ask_quit(w, cx) {
                        w.remove_window()
                    }
                }
                "," => self.select(View::Settings, w, cx),
                "d" => self.split(m.alt, w, cx),
                "left" | "up" if m.alt => self.step_pane(true, w, cx),
                "right" | "down" if m.alt => self.step_pane(false, w, cx),
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => {
                    let i = (k.key.as_bytes()[0] - b'1') as usize;
                    if i < self.tabs.len() {
                        self.select(View::Terminal(i), w, cx)
                    }
                }
                _ => return,
            }
        } else {
            match k.key.as_str() {
                "up" | "down" if search => self.step_selection(k.key == "up", cx),
                "escape" if search => self.go_group(None, w, cx),
                "escape" if self.finding => self.toggle_search(w, cx),
                "escape" if self.view == View::Vault && self.panel.is_some() => {
                    self.select(View::Vault, w, cx)
                }
                _ => return,
            }
        }
        cx.stop_propagation();
        w.prevent_default();
    }

    fn top(&self, w: &Window, cx: &Cx) -> Div {
        let mut tabs = row()
            .id("tabs")
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .gap_1();
        for (i, tab) in self.tabs.iter().enumerate() {
            let name = tab.label(self.prefs.zh);
            tabs = tabs.child(
                row()
                    .id(("workspace", i))
                    .gap_2()
                    .px_2()
                    .h(px(30.))
                    .rounded_lg()
                    .cursor_pointer()
                    .flex_shrink_0()
                    .w(px(180.))
                    .bg(rgb(if self.view == View::Terminal(i) {
                        0x535763
                    } else {
                        0x474b59
                    }))
                    .hover(|s| s.bg(rgb(0x535763)))
                    .on_drag(TabDrag(i, name.clone()), |drag, _, _, cx| {
                        cx.new(|_| drag.clone())
                    })
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.select(View::Terminal(i), w, cx)),
                    )
                    .child(if let Some((_, host, _)) = &tab.panes[tab.active].remote {
                        termferry_icons::badge(&self.os_for(host), 20.).into_any_element()
                    } else {
                        icon(I::Terminal).into_any_element()
                    })
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(
                        button(("close", i), I::X, "")
                            .px_1()
                            .h(px(23.))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.request_close(i, None, w, cx);
                            })),
                    ),
            );
        }
        tabs = tabs
            .child(
                button("addtab", I::Plus, "")
                    .on_click(cx.listener(|this, _, w, cx| this.select(View::Vault, w, cx))),
            )
            .child(
                div()
                    .flex_1()
                    .h(px(50.))
                    .window_control_area(WindowControlArea::Drag),
            );
        let active = rgb(if self.view == View::Vault {
            0x535763
        } else {
            0x474b59
        });
        row()
            .w_full()
            .h(px(51.))
            .text_size(px(14.))
            .flex_shrink_0()
            .px_3()
            .gap(px(6.))
            .bg(rgb(0x3c404f))
            .when(cfg!(target_os = "macos") && !w.is_fullscreen(), |e| {
                e.pl(px(83.))
            })
            .child(
                row()
                    .flex_shrink_0()
                    .gap(px(1.))
                    .child(
                        button("vault", I::Vault, self.t("连接管理", "Connections"))
                            .bg(active)
                            .rounded_r_none()
                            .on_click(
                                cx.listener(|this, _, w, cx| this.select(View::Vault, w, cx)),
                            ),
                    )
                    .child(
                        button("vault-menu", I::ChevronDown, "")
                            .px(px(5.))
                            .rounded_l_none()
                            .bg(active)
                            .on_click(cx.listener(|this, _, w, cx| this.actions(w, cx))),
                    ),
            )
            .child(
                button("sftp", I::FolderOpen, "SFTP")
                    .bg(rgb(if self.view == View::Files {
                        0x535763
                    } else {
                        0x474b59
                    }))
                    .on_click(cx.listener(|this, _, w, cx| this.select(View::Files, w, cx))),
            )
            .child(tabs)
            .child(
                div()
                    .window_control_area(WindowControlArea::Drag)
                    .w(px(28.))
                    .h_full(),
            )
            .when(!self.sync_label.0.is_empty(), |e| {
                e.child(
                    button(
                        "synced",
                        if self.ephemeral {
                            I::CircleAlert
                        } else {
                            I::Cloud
                        },
                        self.sync_label.0.clone(),
                    )
                    .text_sm()
                    .text_color(rgb(self.sync_label.1))
                    .on_click(cx.listener(|this, _, w, cx| this.show_settings(true, w, cx))),
                )
            })
            .child(
                button("settings", I::Settings, "")
                    .on_click(cx.listener(|this, _, w, cx| this.select(View::Settings, w, cx))),
            )
    }

    fn side_bar(&self, cx: &Cx) -> Div {
        let items = [
            (None, Side::Hosts, I::Server, self.t("主机", "Hosts")),
            (
                Some(Page::Keys),
                Side::Keys,
                I::KeyRound,
                self.t("密钥与身份", "Keychain"),
            ),
            (
                Some(Page::Forwards),
                Side::Forwards,
                I::ArrowRightLeft,
                self.t("端口转发", "Port Forwarding"),
            ),
            (
                Some(Page::Snippets),
                Side::Snippets,
                I::Braces,
                self.t("命令片段", "Snippets"),
            ),
            (
                Some(Page::KnownHosts),
                Side::Known,
                I::ShieldCheck,
                self.t("已知主机", "Known Hosts"),
            ),
            (
                Some(Page::Logs),
                Side::Logs,
                I::Clock,
                self.t("日志", "Logs"),
            ),
        ];
        let mut nav = col()
            .flex_shrink_0()
            .h_full()
            .w(px(185.))
            .relative()
            .px(px(10.))
            .pt(px(16.))
            .pb(px(13.))
            .gap(px(8.))
            .text_size(px(14.))
            .bg(rgb(SIDE));
        if let Some(idx) = items.iter().position(|(_, side, _, _)| self.side == *side) {
            nav = nav.child(
                div()
                    .absolute()
                    .left(px(10.))
                    .right(px(10.))
                    .h(px(36.))
                    .bg(rgb(RAISED))
                    .rounded(px(10.))
                    .with_spring(
                        "nav-selection",
                        SpringAnimation::new(SpringConfig::new(580., 46., 1.))
                            .to(px(16. + 44. * idx as f32)),
                        |el, y| el.top(y),
                    ),
            );
        }
        for (idx, (page, side, name, label)) in items.into_iter().enumerate() {
            nav = nav.child(
                row()
                    .id(("nav", idx))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .text_color(rgb(if self.side == side { TEXT } else { MUTED }))
                    .child(glyph(
                        name,
                        17.,
                        if self.side == side { TEXT } else { MUTED },
                    ))
                    .child(label)
                    .px(px(12.))
                    .gap_3()
                    .h(px(36.))
                    .rounded(px(10.))
                    .hover(|s| s.bg(rgba(0xffffff0b)))
                    .active(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Some(p) = page.as_ref() {
                            this.open(p.clone(), w, cx)
                        } else {
                            this.go_group(None, w, cx)
                        }
                    })),
            );
        }
        nav.child(div().flex_1())
            .child(div().h(px(1.)).mx_2().mb_2().bg(rgb(0x2c3343)))
            .child(
                button("palette", I::Command, self.t("命令面板", "Commands"))
                    .text_color(rgb(MUTED))
                    .on_click(cx.listener(|this, _, w, cx| this.actions(w, cx))),
            )
            .child(
                button(
                    "preferences",
                    I::Settings,
                    self.t("设置与同步", "Preferences"),
                )
                .text_color(rgb(MUTED))
                .on_click(cx.listener(|this, _, w, cx| this.select(View::Settings, w, cx))),
            )
    }

    fn action_menu(&self, cx: &Cx) -> Div {
        let mut menu = col().gap_2().child(
            div()
                .text_color(rgb(MUTED))
                .child(self.t("命令面板", "Command palette")),
        );
        for (i, (name, label, page)) in [
            (I::Plus, self.t("新建主机", "New host"), Page::Host(None)),
            (
                I::FolderPlus,
                self.t("新建分组", "New group"),
                Page::Group(None),
            ),
            (
                I::FileUp,
                self.t("导入 SSH Config", "Import SSH Config"),
                Page::Import,
            ),
            (I::KeyRound, self.t("密钥与身份", "Keychain"), Page::Keys),
            (I::Braces, self.t("命令片段", "Snippets"), Page::Snippets),
            (
                I::ArrowRightLeft,
                self.t("端口转发", "Port forwarding"),
                Page::Forwards,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            menu = menu.child(
                button(("act", i), name, label)
                    .on_click(cx.listener(move |this, _, w, cx| this.open(page.clone(), w, cx))),
            );
        }
        menu.child(
            button(
                "act-local",
                I::Terminal,
                self.t("本地终端", "Local terminal"),
            )
            .on_click(cx.listener(Self::local)),
        )
        .child(
            button("act-files", I::FolderOpen, "SFTP")
                .on_click(cx.listener(|this, _, w, cx| this.select(View::Files, w, cx))),
        )
        .child(
            button(
                "act-settings",
                I::Settings,
                self.t("设置与同步", "Preferences"),
            )
            .on_click(cx.listener(|this, _, w, cx| this.select(View::Settings, w, cx))),
        )
    }

    fn modal_body(&self, cx: &Cx) -> Div {
        let cancel = row()
            .id("cancel")
            .cursor_pointer()
            .rounded_md()
            .px_3()
            .h(px(31.))
            .hover(|s| s.bg(rgb(RAISED)))
            .child(self.t("取消", "Cancel"))
            .on_click(cx.listener(|this, _, w, cx| this.cancel(w, cx)));
        let body = col().gap_3();
        match &self.overlay {
            Overlay::None => self.connection_view(cx),
            Overlay::Quit => body
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(self.t("退出 TermFerry？", "Quit TermFerry?")),
                )
                .child(div().text_color(rgb(MUTED)).child(self.t(
                    "所有会话将断开，未完成的传输将取消。",
                    "All sessions will close and unfinished transfers will be cancelled.",
                )))
                .child(
                    row().justify_end().child(cancel).child(
                        button("quit", I::LogOut, self.t("退出", "Quit"))
                            .bg(rgb(BLUE))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.pending = None;
                                this.files.update(cx, |f, cx| f.cancel_all(cx));
                                if this.files.read(cx).busy() {
                                    this.overlay = Overlay::Error(
                                        this.t(
                                            "正在取消文件传输，完成后请再次退出。",
                                            "Cancelling transfers. Quit again after cleanup.",
                                        )
                                        .into(),
                                    );
                                    cx.notify();
                                } else {
                                    w.remove_window()
                                }
                            })),
                    ),
                ),
            Overlay::AboutToClose(i, k) => {
                let i = *i;
                let k = *k;
                body.child(self.t("关闭正在运行的会话？", "Close the active session?"))
                    .child(
                        row().justify_end().child(cancel).child(
                            button("close-session", I::Unplug, self.t("断开", "Disconnect"))
                                .bg(rgb(BLUE))
                                .on_click(
                                    cx.listener(move |this, _, w, cx| this.close_term(i, k, w, cx)),
                                ),
                        ),
                    )
            }
            Overlay::Actions => self.action_menu(cx),
            Overlay::Error(message) => body
                .child(
                    row()
                        .text_color(rgb(AMBER))
                        .child(icon(I::CircleAlert))
                        .child("TermFerry"),
                )
                .child(message.clone())
                .child(
                    button("dismiss", I::X, self.t("关闭", "Close"))
                        .bg(rgb(RAISED))
                        .on_click(cx.listener(|this, _, w, cx| this.cancel(w, cx))),
                ),
            Overlay::Tags => {
                let tags: std::collections::BTreeSet<_> = self
                    .records
                    .iter()
                    .filter_map(|r| {
                        if let Data::Host(h) = &r.data {
                            Some(&h.tags)
                        } else {
                            None
                        }
                    })
                    .flatten()
                    .collect();
                let mut body = body.child(self.t("按标签筛选", "Filter by tag"));
                if tags.is_empty() {
                    body = body.child(
                        div()
                            .text_color(rgb(MUTED))
                            .child(self.t("编辑主机时可添加标签。", "Add tags by editing a host.")),
                    )
                }
                for (idx, tag) in tags.into_iter().enumerate() {
                    let tag = tag.clone();
                    body = body.child(button(("tag", idx), I::Tags, tag.clone()).on_click(
                        cx.listener(move |this, _, w, cx| {
                            this.go_group(None, w, cx);
                            this.tag = Some(tag.clone());
                            cx.notify()
                        }),
                    ));
                }
                body
            }
            Overlay::HostMenu(id) => {
                let id = id.clone();
                let edit = id.clone();
                let files = id.clone();
                let cache_key =
                    self.records
                        .iter()
                        .find(|r| r.id == id)
                        .and_then(|r| match &r.data {
                            Data::Host(h)
                                if self.prefs.detect_os
                                    && h.os_icon.is_empty()
                                    && !self.os_for(h).is_empty() =>
                            {
                                Some(termferry_model::os_cache_key(h))
                            }
                            _ => None,
                        });
                body.child(
                    button(
                        "open-host",
                        I::SquareTerminal,
                        self.t("在新标签中连接", "Open in new tab"),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.connect_id(&id, Placement::New, w, cx)
                    })),
                )
                .child(
                    button("open-files", I::FolderOpen, "SFTP").on_click(cx.listener(
                        move |this, _, w, cx| this.connect_id(&files, Placement::Files, w, cx),
                    )),
                )
                .child(
                    button("edit", I::Pencil, self.t("编辑主机", "Edit host")).on_click(
                        cx.listener(move |this, _, w, cx| {
                            this.open(Page::Host(Some(edit.clone())), w, cx)
                        }),
                    ),
                )
                .when_some(cache_key, |e, key| {
                    e.child(
                        button(
                            "reset-os",
                            I::RefreshCw,
                            self.t("下次连接重新识别系统", "Detect OS on next connection"),
                        )
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Err(err) = this.store.set_preference(&key, "") {
                                this.overlay = Overlay::Error(err.to_string());
                                cx.notify()
                            } else {
                                this.cancel(w, cx)
                            }
                        })),
                    )
                })
            }
        }
    }
}

impl Render for Desktop {
    fn render(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let body = match self.view {
            View::Terminal(i) => self.workspace(i, cx).into_any_element(),
            View::Files => div()
                .size_full()
                .child(self.files.clone())
                .with_animation("files-enter", enter(155), |el, p| el.opacity(p))
                .into_any_element(),
            View::Settings => unreachable!("settings use a separate window"),
            View::Vault => {
                let mut body = div().flex().size_full().child(self.side_bar(cx));
                if self.side == Side::Hosts {
                    body = body.child(self.hosts(w, cx))
                }
                if let Some(panel) = self.panel.clone() {
                    body = body.child(
                        col()
                            .h_full()
                            .when(self.side == Side::Hosts, |e| e.w(px(340.)).flex_shrink_0())
                            .when(self.side != Side::Hosts, |e| e.flex_1())
                            .child(panel)
                            .with_animation(
                                ("panel-enter", self.side as usize),
                                enter(225),
                                |el, p| el.opacity(p).relative().left(px(24. * (1. - p))),
                            ),
                    );
                }
                body.into_any_element()
            }
        };
        let mut root = col()
            .relative()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .text_size(px(14.))
            .track_focus(&self.root)
            .capture_key_down(cx.listener(Self::key))
            .child(self.top(w, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(body),
            );
        if self.pending.is_some() || !matches!(self.overlay, Overlay::None) {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .justify_center()
                    .items_center()
                    .bg(rgba(0x0c0e1aa0))
                    .child(
                        col()
                            .id("dialog")
                            .w(px(458.))
                            .max_h(w.viewport_size().height - px(70.))
                            .overflow_y_scroll()
                            .p_5()
                            .gap_2()
                            .rounded_xl()
                            .border_1()
                            .border_color(rgb(0x374052))
                            .shadow_lg()
                            .bg(rgb(SIDE))
                            .on_mouse_down_out(cx.listener(|this, _, w, cx| this.cancel(w, cx)))
                            .child(
                                row().justify_end().child(
                                    button("x", I::X, "")
                                        .text_color(rgb(MUTED))
                                        .on_click(cx.listener(|this, _, w, cx| this.cancel(w, cx))),
                                ),
                            )
                            .child(self.modal_body(cx))
                            .with_animation("modal-enter", enter(170), |el, p| {
                                el.opacity(p).relative().top(px(11. * (1. - p)))
                            }),
                    ),
            );
        }
        root
    }
}
