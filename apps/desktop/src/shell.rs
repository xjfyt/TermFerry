use super::*;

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

    pub(super) fn show_settings(&mut self, account: bool, w: &mut Window, cx: &mut Cx) {
        self.overlay = Overlay::None;
        cx.notify();
        self.host_menu = None;
        self.tab_menu = None;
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
        self.tool = None;
        self.session_panel = None;
        self.pane_preview = None;
        self.zoomed = false;
        self.renaming = None;
        self.tab_menu = None;
        self.host_menu = None;
        self.no_match = false;
        self.view = view;
        if let View::Terminal(i) = view {
            self.last_tab = i;
            self.tab_scroll.scroll_to_item(i);
        }
        self.restore_focus(w, cx);
        cx.notify();
    }

    pub(super) fn open(&mut self, page: Page, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        self.host_menu = None;
        self.tab_menu = None;
        self.renaming = None;
        self.tool = None;
        self.session_panel = None;
        self.pane_preview = None;
        self.zoomed = false;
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
        if self.view == View::Launcher {
            w.focus(&self.launch.focus_handle(cx), cx);
            return;
        }
        if self.edit_guard(cx) {
            return;
        }
        self.host_menu = None;
        self.tab_menu = None;
        self.overlay = Overlay::Actions;
        self.reset_launch(w, cx);
        cx.notify();
    }

    fn reset_launch(&mut self, w: &mut Window, cx: &mut Cx) {
        self.launch_index = 0;
        self.launch_scroll.set_offset(Default::default());
        self.launch
            .update(cx, |field, cx| field.set_value("", w, cx));
        w.focus(&self.launch.focus_handle(cx), cx);
    }
    pub(super) fn new_tab(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        if self.view != View::Launcher {
            self.return_view = self.view;
        }
        self.select(View::Launcher, w, cx);
        self.tab_scroll.scroll_to_item(self.tabs.len());
        self.reset_launch(w, cx);
    }
    pub(super) fn leave_launcher(&mut self, w: &mut Window, cx: &mut Cx) {
        let view = match self.return_view {
            View::Terminal(i) if i >= self.tabs.len() => View::Vault,
            other => other,
        };
        self.select(view, w, cx);
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        if self.closing.is_some() {
            self.close_key(e, w, cx);
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        let k = &e.keystroke;
        let m = k.modifiers;
        let cmd = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control && m.shift
        };
        let search = self.search.focus_handle(cx).is_focused(w);
        let launch = self.launch.focus_handle(cx).is_focused(w);
        if self
            .panel
            .as_ref()
            .is_some_and(|p| p.read(cx).is_composing(cx))
            || [
                &self.search,
                &self.launch,
                &self.rename,
                &self.find,
                &self.snippet_filter,
                &self.dashboard.search,
            ]
            .into_iter()
            .any(|field| field.focus_handle(cx).is_focused(w) && field.read(cx).is_composing())
        {
            return;
        }
        if cmd && k.key == "q" {
            if !e.is_held && self.ask_quit(w, cx) {
                w.remove_window();
            }
        } else if self.view == View::Files
            && self.pending.is_none()
            && matches!(self.overlay, Overlay::None)
            && ((cmd && matches!(k.key.as_str(), "f" | "r")) || k.key == "escape")
            && self
                .files
                .update(cx, |f, cx| f.file_shortcut(&k.key, w, cx))
        {
            // Consumed by the focused file pane.
        } else if self.host_menu.is_some()
            && self.pending.is_none()
            && matches!(self.overlay, Overlay::None)
        {
            self.host_menu_key(&k.key, w, cx);
        } else if self.tab_menu.is_some() && self.pending.is_none() {
            if !self.menu_key(&k.key, w, cx) {
                return;
            }
        } else if self.renaming.is_some() && self.pending.is_none() {
            if k.key != "escape" {
                return;
            }
            self.renaming = None;
            self.restore_focus(w, cx);
            cx.notify();
        } else if launch
            && self.pending.is_none()
            && !cmd
            && matches!(k.key.as_str(), "up" | "down")
        {
            self.launch_step(k.key == "up", cx)
        } else if self.pending.is_some() || !matches!(self.overlay, Overlay::None) {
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
                "e" | "m" if m.shift && !m.alt && self.active_ssh(cx).is_some() => {
                    if !e.is_held {
                        self.toggle_tool(
                            if k.key == "e" {
                                Tool::Directory
                            } else {
                                Tool::Monitor
                            },
                            w,
                            cx,
                        )
                    }
                }
                "s" if m.shift && matches!(self.view, View::Terminal(_)) => {
                    self.toggle_tool(Tool::Snippets, w, cx)
                }
                "s" if m.shift => self.open(Page::Snippets, w, cx),
                "enter" if m.shift => self.zoom(w, cx),
                "t" if cfg!(target_os = "macos") && m.shift => self.reopen(w, cx),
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
                "t" => self.new_tab(w, cx),
                "j" => self.select(View::Vault, w, cx),
                "l" => self.spawn_local(Placement::New, w, cx),
                "p" => self.open(Page::Forwards, w, cx),
                "f" if self.view == View::Vault
                    && self.side == Side::Hosts
                    && self.panel.is_none() =>
                {
                    self.search.update(cx, |s, cx| {
                        s.focus(w, cx);
                        s.select_all(w, cx)
                    })
                }
                "f" if self.view == View::Vault && self.side == Side::Dashboard => {
                    self.dashboard.search.update(cx, |f, cx| {
                        f.focus(w, cx);
                        f.select_all(w, cx)
                    });
                }
                "f" if self.view == View::Vault && self.side != Side::Hosts => {
                    if let Some(panel) = &self.panel {
                        panel.update(cx, |p, cx| p.focus_search(w, cx));
                    }
                }
                "f" if matches!(self.view, View::Terminal(_)) => {
                    self.toggle_tool(Tool::Find, w, cx)
                }
                "w" => {
                    if let View::Terminal(i) = self.view {
                        self.request_close(i, None, w, cx)
                    } else if self.view == View::Launcher {
                        self.leave_launcher(w, cx)
                    } else {
                        self.select(View::Vault, w, cx)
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
                "f2" if search && self.panel.is_none() => self.edit_selected(w, cx),
                "escape" if self.view == View::Vault && self.side == Side::Dashboard => {
                    self.dashboard.escape(w, cx)
                }
                "escape" if search && self.panel.is_none() => self.escape_search(w, cx),
                "escape" if self.view == View::Launcher => self.leave_launcher(w, cx),
                "escape" if self.pane_preview.is_some() => {
                    self.pane_preview = None;
                    cx.notify()
                }
                "escape"
                    if matches!(self.tool, Some(Tool::Find | Tool::Themes | Tool::Snippets)) =>
                {
                    self.hide_tool(w, cx)
                }
                // When a zoomed pane owns the keyboard, Escape must still reach Vim and other TUIs.
                "escape" if self.view == View::Vault && self.panel.is_some() => {
                    if let Some(panel) = &self.panel {
                        panel.update(cx, |p, cx| p.escape(w, cx))
                    }
                }
                _ => return,
            }
        }
        cx.stop_propagation();
        w.prevent_default();
    }

    fn side_bar(&self, cx: &Cx) -> Div {
        let items = [
            (None, Side::Hosts, I::Server, self.t("主机", "Hosts")),
            (
                None,
                Side::Dashboard,
                I::LayoutDashboard,
                self.t("仪表盘", "Dashboard"),
            ),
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
                    .role(Role::Button)
                    .aria_label(label)
                    .flex_shrink_0()
                    .cursor_pointer()
                    .text_color(rgb(if self.side == side { TEXT } else { MUTED }))
                    .child(glyph(
                        name,
                        17.,
                        if self.side == side { TEXT } else { MUTED },
                    ))
                    .child(label)
                    .when(side == Side::Dashboard && self.dashboard.count() > 0, |e| {
                        e.child(div().flex_1()).child(
                            row()
                                .gap_1()
                                .text_size(px(12.))
                                .text_color(rgb(MINT))
                                .child(div().size(px(6.)).rounded_full().bg(rgb(MINT)))
                                .child(self.dashboard.count().to_string()),
                        )
                    })
                    .px(px(12.))
                    .gap_3()
                    .h(px(36.))
                    .rounded(px(10.))
                    .hover(|s| s.bg(rgba(0xffffff0b)))
                    .active(|s| s.bg(rgba(0xffffff16)).relative().top(px(1.)).opacity(0.85))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if side == Side::Dashboard {
                            this.show_dashboard(w, cx)
                        } else if let Some(p) = page.as_ref() {
                            this.open(p.clone(), w, cx)
                        } else {
                            this.go_group(None, w, cx)
                        }
                    })),
            );
        }
        let mut nav = nav
            .child(div().flex_1())
            .child(div().h(px(1.)).mx_2().mb_1().bg(rgb(RAISED)));
        for (id, icon, label, hint) in [
            ("palette", I::Command, self.t("命令面板", "Commands"), "⌘ K"),
            (
                "preferences",
                I::Settings,
                self.t("设置与同步", "Settings"),
                "⌘ ,",
            ),
        ] {
            nav = nav.child(
                row()
                    .id(id)
                    .h(px(34.))
                    .px(px(12.))
                    .gap_3()
                    .rounded(px(10.))
                    .text_color(rgb(MUTED))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0x32384d)).text_color(rgb(TEXT)))
                    .active(|s| s.bg(rgb(RAISED)).relative().top(px(1.)).opacity(0.85))
                    .child(glyph(icon, 17., MUTED))
                    .child(label)
                    .child(div().flex_1())
                    .when(cfg!(target_os = "macos"), |el| {
                        el.child(div().text_size(px(12.)).child(hint))
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if id == "palette" {
                            this.actions(w, cx)
                        } else {
                            this.show_settings(false, w, cx)
                        }
                    })),
            );
        }
        nav
    }

    fn modal_body(&self, cx: &Cx) -> Div {
        let body = col().gap_3();
        match &self.overlay {
            Overlay::None => self.connection_view(cx),
            Overlay::Actions => unreachable!("palette rendered separately"),
            Overlay::Error(message) => body
                .child(
                    row()
                        .gap_3()
                        .child(glyph(I::CircleAlert, 21., AMBER))
                        .child(
                            div()
                                .text_size(px(17.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(self.t("操作未完成", "Action could not be completed")),
                        ),
                )
                .child(
                    div()
                        .text_color(rgb(0xbac2d6))
                        .line_height(px(21.))
                        .child(message.clone()),
                )
                .child(
                    row().justify_end().child(
                        row()
                            .id("dismiss")
                            .role(Role::Button)
                            .aria_label(self.t("关闭", "Close"))
                            .cursor_pointer()
                            .h(px(34.))
                            .rounded(px(11.))
                            .px_4()
                            .bg(rgb(RAISED))
                            .hover(|s| s.bg(rgb(0x495269)))
                            .active(|s| s.opacity(0.8))
                            .child(self.t("关闭", "Close"))
                            .on_click(cx.listener(|this, _, w, cx| this.cancel(w, cx))),
                    ),
                ),
        }
    }
}

impl Render for Desktop {
    fn render(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let title = match self.view {
            View::Terminal(i) => format!("{} — TermFerry", self.tabs[i].label(self.prefs.zh)),
            View::Launcher => self.t("新标签页 — TermFerry", "New tab — TermFerry").into(),
            View::Files => "SFTP — TermFerry".into(),
            _ => "TermFerry".into(),
        };
        if self.session_title != title {
            w.set_window_title(&title);
            self.session_title = title;
        }
        let body = match self.view {
            View::Launcher => self
                .launcher(w, cx, false)
                .relative()
                .with_animation("launcher-enter", enter(205), |el, p| {
                    el.top(px(10. * (1. - p))).opacity(p)
                })
                .into_any_element(),
            View::Terminal(i) => self.workspace(i, cx).into_any_element(),
            View::Files => div()
                .size_full()
                .child(self.files.clone())
                .with_animation("files-enter", enter(195), |el, p| {
                    el.relative().top(px(7. * (1. - p))).opacity(p)
                })
                .into_any_element(),
            View::Settings => unreachable!("settings use a separate window"),
            View::Vault => {
                let mut body = div().flex().size_full().child(self.side_bar(cx));
                if self.side == Side::Hosts {
                    body = body.child(self.hosts(w, cx))
                } else if self.side == Side::Dashboard {
                    body = body.child(self.dashboard_view(w, cx).with_animation(
                        "dashboard-enter",
                        enter(180),
                        |el, p| el.relative().top(px(7. * (1. - p))).opacity(p),
                    ))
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
                body.with_animation("home-enter", enter(175), |el, p| {
                    el.relative().left(px(-7. * (1. - p))).opacity(p)
                })
                .into_any_element()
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
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pressed))
            .child(self.top(w, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(body),
            );
        if let Some(dialog) = &self.closing {
            return root
                .key_context("TermFerryClose")
                .child(self.close_sheet(dialog, cx));
        }
        if let Some(menu) = &self.tab_menu
            && self.pending.is_none()
            && matches!(self.overlay, Overlay::None)
        {
            root = root.child(self.session_menu(menu, w, cx));
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|p| !p.waiting_for_input())
            && matches!(self.overlay, Overlay::None)
        {
            root = root.child(
                div().absolute().inset_0().occlude().pt(px(51.)).child(
                    self.connecting(cx)
                        .with_animation("connect-enter", enter(160), |el, p| el.opacity(p)),
                ),
            );
        } else if matches!(self.overlay, Overlay::Actions) && self.pending.is_none() {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .justify_center()
                    .pt(px(80.))
                    .items_start()
                    .bg(rgba(0x080c1880))
                    .child(
                        col()
                            .id("quick-launch")
                            .w(px(680.))
                            .h_auto()
                            .flex_none()
                            .rounded(px(20.))
                            .bg(rgb(BG))
                            .shadow_lg()
                            .p(px(12.))
                            .on_mouse_down_out(cx.listener(|this, _, w, cx| this.cancel(w, cx)))
                            .child(self.launcher(w, cx, true))
                            .with_animation("quick-open", enter(145), |el, p| {
                                el.relative().top(px(-8. * (1. - p))).opacity(p)
                            }),
                    ),
            );
        } else if self.pending.is_some() || !matches!(self.overlay, Overlay::None) {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .justify_center()
                    .items_center()
                    .bg(rgba(0x070b1875))
                    .child(
                        col()
                            .id("dialog")
                            .role(Role::Dialog)
                            .aria_label(if self.pending.is_some() {
                                self.t("SSH 连接", "SSH connection")
                            } else {
                                self.t("操作未完成", "Action could not be completed")
                            })
                            .w(px(458.))
                            .max_h(w.viewport_size().height - px(70.))
                            .overflow_y_scroll()
                            .p_5()
                            .gap_2()
                            .rounded(px(18.))
                            .border_1()
                            .border_color(rgba(0xffffff1e))
                            .shadow_lg()
                            .bg(rgb(SIDE))
                            .on_mouse_down_out(cx.listener(|this, _, w, cx| this.cancel(w, cx)))
                            .child(self.modal_body(cx))
                            .with_animation("modal-enter", enter(170), |el, p| {
                                el.opacity(p).relative().top(px(11. * (1. - p)))
                            }),
                    ),
            );
        }
        root.children(self.press.map(motion::pulse))
    }
}
