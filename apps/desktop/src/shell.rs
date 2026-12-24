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

    // Keep the active workspace intact. A connection can finish while settings
    // are visible, in which case we resume the new terminal on return.
    pub(super) fn show_settings(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.settings.is_some() {
            return;
        }
        if matches!(self.overlay, Overlay::None) {
            self.settings_return = w
                .focused(cx)
                .filter(|focus| focus != &self.root)
                .map(|focus| (self.view, focus));
        }
        self.overlay = Overlay::None;
        self.host_menu = None;
        self.tab_menu = None;
        let settings = cx.new(|cx| Settings::new(self.store.clone(), self.prefs.zh, w, cx));
        cx.subscribe_in(
            &settings,
            w,
            |this, _, ev: &termferry_settings::Event, w, cx| match ev {
                termferry_settings::Event::Changed => this.preferences(w, cx),
                termferry_settings::Event::Close => {
                    this.settings = None;
                    if let Some((view, focus)) = this.settings_return.take()
                        && view == this.view
                        && !matches!(view, View::Connecting(_))
                        && this.file_prompt().is_none()
                    {
                        w.focus(&focus, cx);
                    } else {
                        this.restore_focus(w, cx);
                    }
                    cx.notify();
                }
            },
        )
        .detach();
        self.settings = Some(settings);
        cx.notify();
    }

    pub(super) fn select(&mut self, view: View, w: &mut Window, cx: &mut Cx) {
        if view == View::Settings {
            return self.show_settings(w, cx);
        }
        if self.edit_guard(cx) {
            return;
        }
        self.overlay = Overlay::None;
        self.panel = None;
        self.side = Side::Hosts;
        self.tool = None;
        self.session_panels.clear();
        self.pane_preview = None;
        self.zoomed = false;
        self.renaming = None;
        self.tab_menu = None;
        self.host_menu = None;
        self.no_match = false;
        self.view = view;
        if matches!(view, View::Browser(_)) {
            self.scroll_tab(view);
        }
        if let View::Connecting(id) = view {
            if self.attempt(id).is_none() {
                self.view = View::Vault;
                self.restore_focus(w, cx);
                cx.notify();
                return;
            };
            self.scroll_tab(view);
        }
        if let View::Terminal(i) = view {
            self.last_tab = i;
            self.scroll_tab(view);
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
        self.session_panels.clear();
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
            Event::Browser(rule) => this.new_browser(Some(rule), w, cx),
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
        self.tab_scroll.scroll_to_item(self.tab_views().len());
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
        if self.settings.is_some() {
            // The settings entity owns Esc, text composition and close-page keys.
            if cmd && k.key == "q" {
                if !e.is_held && self.ask_quit(w, cx) {
                    w.remove_window();
                }
                cx.stop_propagation();
                w.prevent_default();
            }
            return;
        }
        if let Some(p) = self.file_prompt()
            && !(cmd && k.key == "q")
        {
            // The connection page owns text input while the file panes are hidden.
            if !p.composing(cx) && matches!(k.key.as_str(), "escape" | "tab") {
                if k.key == "tab" {
                    p.cycle_question(m.shift, w, cx);
                } else if !e.is_held {
                    self.cancel_attempt(p.attempt, w, cx);
                }
                cx.stop_propagation();
                w.prevent_default();
            }
            return;
        }
        if let View::Connecting(id) = self.view
            && let Some(p) = self.attempt(id)
            && p.waiting_for_input()
            && matches!(self.overlay, Overlay::None)
            && self.tab_menu.is_none()
        {
            if p.composing(cx) {
                return;
            }
            if k.key == "tab" && !cmd {
                p.cycle_question(m.shift, w, cx);
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
        }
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
                &self.split_filter,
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
        } else if let Overlay::Menu(index) = self.overlay {
            self.app_menu_key(index, &k.key, w, cx);
        } else if !cfg!(target_os = "macos")
            && m.control
            && !m.shift
            && !m.alt
            && matches!(self.overlay, Overlay::None)
            && !matches!(self.view, View::Terminal(_))
            && matches!(k.key.as_str(), "1" | "2" | ",")
        {
            self.select(
                match k.key.as_str() {
                    "1" => View::Vault,
                    "2" => View::Files,
                    _ => View::Settings,
                },
                w,
                cx,
            );
        } else if self.view == View::Files
            && matches!(self.overlay, Overlay::None)
            && ((cmd && matches!(k.key.as_str(), "f" | "r")) || k.key == "escape")
            && self
                .files
                .update(cx, |f, cx| f.file_shortcut(&k.key, w, cx))
        {
            // Consumed by the focused file pane.
        } else if self.host_menu.is_some() && matches!(self.overlay, Overlay::None) {
            self.host_menu_key(&k.key, w, cx);
        } else if self.tab_menu.is_some() {
            if !self.menu_key(&k.key, w, cx) {
                return;
            }
        } else if self.renaming.is_some() {
            if k.key != "escape" {
                return;
            }
            self.renaming = None;
            self.restore_focus(w, cx);
            cx.notify();
        } else if launch && !cmd && matches!(k.key.as_str(), "up" | "down") {
            self.launch_step(k.key == "up", cx)
        } else if !matches!(self.overlay, Overlay::None) {
            if k.key == "escape" {
                self.cancel(w, cx)
            } else {
                return;
            }
        } else if let View::Browser(id) = self.view
            && !m.alt
            && !(cfg!(target_os = "macos") && m.shift)
            && self.browser_key(
                id,
                &k.key,
                m.platform || (!cfg!(target_os = "macos") && m.control),
                w,
                cx,
            )
        {
            // Handled by the browser before shared workspace shortcuts.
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
                "[" | "]" | "{" | "}" if m.shift => {
                    self.cycle(matches!(k.key.as_str(), "[" | "{"), w, cx)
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
                "f" if self.view == View::Vault && self.side == Side::Browser => {
                    if let Some(search) = &self.browser_search {
                        search.update(cx, |f, cx| {
                            f.focus(w, cx);
                            f.select_all(w, cx)
                        });
                    }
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
                "w" if e.is_held => {}
                "w" if matches!(self.view, View::Connecting(_)) => self.cancel(w, cx),
                "w" => {
                    if let View::Browser(id) = self.view {
                        self.close_browser(id, w, cx)
                    } else if let View::Terminal(i) = self.view {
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
                    if let Some(view) = self.tab_view(i) {
                        self.select(view, w, cx)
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
                "escape" if matches!(self.view, View::Connecting(_)) && self.panel.is_none() => {
                    self.cancel(w, cx)
                }
                "escape" if self.view == View::Launcher => self.leave_launcher(w, cx),
                "escape" if self.pane_preview.is_some() => {
                    self.pane_preview = None;
                    self.restore_focus(w, cx);
                    cx.notify()
                }
                "escape"
                    if matches!(self.tool, Some(Tool::Find | Tool::Themes | Tool::Snippets)) =>
                {
                    self.hide_tool(w, cx)
                }
                // When a zoomed pane owns the keyboard, Escape must still reach Vim and other TUIs.
                "escape"
                    if matches!(self.view, View::Vault | View::Connecting(_))
                        && self.panel.is_some() =>
                {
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
            (None, Side::Browser, I::Globe, self.t("浏览器", "Browser")),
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
                        } else if side == Side::Browser {
                            this.show_browser(w, cx)
                        } else if let Some(p) = page.as_ref() {
                            this.open(p.clone(), w, cx)
                        } else {
                            this.go_group(None, w, cx)
                        }
                    })),
            );
        }
        nav
    }

    fn modal_body(&self, cx: &Cx) -> Div {
        let body = col().gap_3();
        match &self.overlay {
            Overlay::None | Overlay::Menu(_) => unreachable!(),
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
        let visible = if self.settings.is_some() {
            View::Settings
        } else {
            self.view
        };
        self.show_browser_surface(visible, w);
        let title = match visible {
            View::Browser(_) => self.t("浏览器 — TermFerry", "Browser — TermFerry").into(),
            View::Settings => self.t("设置 — TermFerry", "Settings — TermFerry").into(),
            View::Terminal(i) => format!("{} — TermFerry", self.tabs[i].label(self.prefs.zh)),
            View::Connecting(id) => self
                .attempt(id)
                .map(|p| format!("{} — TermFerry", p.host.display_name()))
                .unwrap_or_else(|| "TermFerry".into()),
            View::Launcher => self.t("新标签页 — TermFerry", "New tab — TermFerry").into(),
            View::Files => "SFTP — TermFerry".into(),
            _ => "TermFerry".into(),
        };
        if self.session_title != title {
            w.set_window_title(&title);
            self.session_title = title;
        }
        let body = match visible {
            View::Browser(id) => self.browser_view(id, cx).into_any_element(),
            View::Connecting(id) => self.connection_view(id, w, cx).into_any_element(),
            View::Launcher => self
                .launcher(w, cx, false)
                .relative()
                .with_animation("launcher-enter", enter(205), |el, p| {
                    el.top(px(10. * (1. - p))).opacity(p)
                })
                .into_any_element(),
            View::Terminal(i) => self.workspace(i, cx).into_any_element(),
            View::Files => {
                if let Some(p) = self.waiting_file_prompt() {
                    self.connection_view(p.attempt, w, cx).into_any_element()
                } else {
                    div()
                        .size_full()
                        .child(self.files.clone())
                        .with_animation("files-enter", enter(195), |el, p| {
                            el.relative().top(px(7. * (1. - p))).opacity(p)
                        })
                        .into_any_element()
                }
            }
            View::Settings => self
                .settings
                .clone()
                .expect("visible settings")
                .into_any_element(),
            View::Vault => {
                let mut body = div().flex().size_full().child(self.side_bar(cx));
                if self.side == Side::Hosts {
                    body = body.child(self.hosts(w, cx))
                } else if self.side == Side::Browser {
                    if let Some(search) = &self.browser_search {
                        body = body.child(self.browser_hosts(None, search, cx).with_animation(
                            "browser-home",
                            enter(190),
                            |el, t| el.relative().left(px(12. * (1. - t))).opacity(t),
                        ))
                    }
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
        if self.settings.is_some() {
            return root;
        }
        if let Some(menu) = &self.tab_menu
            && matches!(self.overlay, Overlay::None)
        {
            root = root.child(self.session_menu(menu, w, cx));
        }
        if let Overlay::Menu(index) = self.overlay {
            root = root.child(self.app_menu(index, w, cx));
        } else if matches!(self.overlay, Overlay::Actions) {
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
        } else if !matches!(self.overlay, Overlay::None) {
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
                            .aria_label(self.t("操作未完成", "Action could not be completed"))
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
