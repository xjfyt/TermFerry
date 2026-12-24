use super::*;
use termferry_model::Forward;

#[derive(Clone)]
pub(super) enum Placement {
    New,
    Files(FilePanel),
    Monitor,
    Forward(String, Forward),
    Browser(usize, Box<url::Url>, bool),
    Split(usize, bool),
    Replace(usize, usize),
}

#[derive(Clone)]
pub(super) struct TabDrag(pub usize, pub String);
impl Render for TabDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .p_2()
            .rounded_lg()
            .bg(rgb(RAISED))
            .text_color(rgb(TEXT))
            .child(icon(I::Terminal))
            .child(self.1.clone())
    }
}

pub(super) struct Pane {
    pub term: Entity<Terminal>,
    pub(super) remote: Option<(String, Host, ssh::Session)>,
    pub(super) override_theme: Option<String>,
    jump: Option<Host>,
    startup: Option<String>,
    opened_at: std::time::Instant,
    exit_seen: bool,
    reconnect_attempted: bool,
}
impl Pane {
    pub(super) fn matches_config(&self, records: &[Record]) -> bool {
        self.remote.as_ref().is_some_and(|(id, host, _)| {
            !id.is_empty() && unchanged(records, id, host, self.jump.as_ref())
        })
    }
    pub(super) fn configured<'a>(&'a self, default: &'a str) -> &'a str {
        self.remote
            .as_ref()
            .map(|(_, h, _)| h.theme.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(default)
    }
    pub(super) fn scheme<'a>(&'a self, default: &'a str) -> &'a str {
        self.override_theme
            .as_deref()
            .unwrap_or_else(|| self.configured(default))
    }
    pub(super) fn name(&self, zh: bool) -> &str {
        self.remote
            .as_ref()
            .map(|(_, h, _)| h.display_name())
            .unwrap_or(tr(zh, "本地终端", "Local terminal"))
    }
}

pub(super) struct Workspace {
    pub(super) order: usize,
    pub panes: Vec<Pane>,
    pub active: usize,
    vertical: bool,
    fraction: f32,
    pub(super) alias: Option<String>,
}

impl Workspace {
    pub fn base_label(&self, zh: bool) -> &str {
        self.alias
            .as_deref()
            .unwrap_or_else(|| self.panes[self.active].name(zh))
    }
    pub fn label(&self, zh: bool) -> String {
        let name = self.base_label(zh);
        if self.panes.len() > 1 {
            format!("{name}  +{}", self.panes.len() - 1)
        } else {
            name.into()
        }
    }
}

impl Desktop {
    pub(super) fn configure_host_terminal(
        &self,
        term: &Entity<Terminal>,
        host: &Host,
        cx: &mut Cx,
    ) {
        term.update(cx, |term, cx| {
            term.set_backspace(&host.backspace);
            if !host.theme.is_empty() {
                term.set_theme(&host.theme, cx);
            }
        });
    }

    pub(super) fn local(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Cx) {
        self.spawn_local(Placement::New, w, cx);
    }

    pub(super) fn spawn_local(&mut self, placement: Placement, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        let term =
            cx.new(|cx| Terminal::local_with_options(&self.prefs.shell, &self.prefs.term, cx));
        self.next_attempt += 1;
        let idx = self.add_term(term, None, None, placement, self.next_attempt, cx);
        self.select(View::Terminal(idx), w, cx)
    }

    pub(super) fn add_term(
        &mut self,
        term: Entity<Terminal>,
        remote: Option<(String, Host, ssh::Session)>,
        jump: Option<Host>,
        target: Placement,
        order: usize,
        cx: &mut Cx,
    ) -> usize {
        self.configure_terminal(&term, cx);
        let mut startup = None;
        if let Some((_, host, _)) = &remote {
            self.configure_host_terminal(&term, host, cx);
            // Snapshot the text shown to the user. Sync must never change the
            // command behind an existing Paste button or send it on its own.
            if !matches!(target, Placement::Replace(..)) {
                startup = startup_command(host, &self.records);
            }
        }
        let mut pane = Pane {
            override_theme: None,
            term,
            remote,
            jump,
            startup,
            opened_at: std::time::Instant::now(),
            exit_seen: false,
            reconnect_attempted: false,
        };
        match target {
            Placement::Replace(i, k) if self.tabs.get(i).is_some_and(|t| k < t.panes.len()) => {
                let tab = &mut self.tabs[i];
                pane.reconnect_attempted = tab.panes[k].reconnect_attempted;
                tab.panes[k] = pane;
                if self.view != View::Terminal(i) {
                    tab.active = k;
                }
                i
            }
            Placement::Split(i, vertical) if i < self.tabs.len() => {
                let tab = &mut self.tabs[i];
                if self.view != View::Terminal(i) {
                    tab.active = tab.panes.len();
                }
                tab.vertical = vertical;
                tab.panes.push(pane);
                i
            }
            _ => {
                self.tabs.push(Workspace {
                    order,
                    panes: vec![pane],
                    active: 0,
                    vertical: false,
                    fraction: 0.5,
                    alias: None,
                });
                self.tabs.len() - 1
            }
        }
    }

    pub(super) fn restore_focus(&self, w: &mut Window, cx: &mut Cx) {
        if self.settings.is_some() {
            return;
        }
        let focus = match self.view {
            View::Launcher => self.launch.focus_handle(cx),
            View::Files => self
                .file_prompt()
                .and_then(|p| p.focus(cx))
                .unwrap_or_else(|| self.root.clone()),
            View::Connecting(id) => self
                .attempt(id)
                .and_then(|p| p.focus(cx))
                .unwrap_or_else(|| self.root.clone()),
            View::Terminal(i) if i < self.tabs.len() => {
                let tab = &self.tabs[i];
                tab.panes[tab.active].term.focus_handle(cx)
            }
            View::Vault if self.side == Side::Hosts && self.panel.is_none() => {
                self.search.focus_handle(cx)
            }
            _ => self.root.clone(),
        };
        w.focus(&focus, cx);
    }

    pub(super) fn step_pane(&mut self, previous: bool, w: &mut Window, cx: &mut Cx) {
        if let View::Terminal(i) = self.view {
            let tab = &mut self.tabs[i];
            tab.active =
                (tab.active + if previous { tab.panes.len() - 1 } else { 1 }) % tab.panes.len();
            self.restore_focus(w, cx);
            cx.notify();
        }
    }

    pub(super) fn check_exits(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.settings.is_some() || !matches!(self.overlay, Overlay::None) {
            return;
        }
        let View::Terminal(i) = self.view else { return };
        let mut reconnect = None;
        let mut focused = None;
        for (k, pane) in self.tabs[i].panes.iter_mut().enumerate() {
            if pane.term.focus_handle(cx).is_focused(w) {
                focused = Some(k);
            }
            if pane.exit_seen || !pane.term.read(cx).exited() {
                continue;
            }
            if self.prefs.reconnect
                && pane.term.read(cx).failed()
                && (!pane.reconnect_attempted
                    || pane.opened_at.elapsed() >= Duration::from_secs(30))
                && let Some((id, host, _)) = &pane.remote
                && unchanged(&self.records, id, host, pane.jump.as_ref())
            {
                // Let the next tick pick up other panes after this attempt.
                if reconnect.is_some() {
                    continue;
                }
                pane.reconnect_attempted = true;
                reconnect = Some(k);
            }
            pane.exit_seen = true;
            cx.notify();
        }
        if let Some(k) = focused
            && self.tabs[i].active != k
        {
            self.tabs[i].active = k;
            cx.notify()
        }
        if let Some(k) = reconnect {
            self.duplicate(i, k, Placement::Replace(i, k), w, cx);
        }
    }

    pub(super) fn duplicate(
        &mut self,
        i: usize,
        k: usize,
        target: Placement,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let remote = self.tabs[i].panes[k].remote.clone();
        if let Some((id, host, _)) = remote {
            if id.is_empty() {
                self.start_ssh(id, host, target, w, cx);
            } else {
                self.connect_id(&id, target, w, cx);
            }
        } else {
            self.spawn_local(target, w, cx)
        }
    }

    pub(super) fn split(&mut self, vertical: bool, w: &mut Window, cx: &mut Cx) {
        if let View::Terminal(i) = self.view {
            self.duplicate(i, self.tabs[i].active, Placement::Split(i, vertical), w, cx);
        }
    }

    pub(super) fn request_close(
        &mut self,
        i: usize,
        pane: Option<usize>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if self.edit_guard(cx)
            || i >= self.tabs.len()
            || pane.is_some_and(|k| k >= self.tabs[i].panes.len())
        {
            return;
        }
        self.confirm_session(i, pane, w, cx);
    }

    pub(super) fn close_term(
        &mut self,
        i: usize,
        pane: Option<usize>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        self.overlay = Overlay::None;
        let was_active = self.view == View::Terminal(i);
        let Some(tab) = self.tabs.get_mut(i) else {
            return;
        };
        let Some(closing) = tab.panes.get(pane.unwrap_or(tab.active)) else {
            return;
        };
        match &closing.remote {
            None => self.closed.push(Closed::Local),
            Some((id, _, _)) if !id.is_empty() => self.closed.push(Closed::Saved(id.clone())),
            _ => {}
        }
        if self.closed.len() > 16 {
            self.closed.remove(0);
        }
        if let Some(k) = pane
            && tab.panes.len() > 1
        {
            tab.panes.remove(k);
            tab.active = after_removal(tab.active, k, tab.panes.len());
            self.select(View::Terminal(i), w, cx);
            return;
        }
        let order = self.tab_views();
        let neighbour = order
            .iter()
            .position(|v| *v == View::Terminal(i))
            .and_then(|idx| {
                order
                    .get(idx + 1)
                    .or_else(|| idx.checked_sub(1).and_then(|j| order.get(j)))
            })
            .copied()
            .unwrap_or(View::Vault);
        self.tabs.remove(i);
        let n = self.tabs.len();
        self.last_tab = after_removal(self.last_tab, i, n);
        for view in [&mut self.view, &mut self.return_view] {
            if *view == View::Terminal(i) {
                *view = neighbour;
            }
            if let View::Terminal(active) = view
                && *active > i
            {
                *active -= 1;
            }
        }
        if was_active {
            self.scroll_tab(self.view);
            self.zoomed = false;
            self.pane_preview = None;
            self.tool = None;
            self.session_panels.clear();
        }
        self.restore_focus(w, cx);
        cx.notify();
    }

    pub(super) fn find_next(&mut self, backwards: bool, cx: &mut Cx) {
        if let View::Terminal(i) = self.view {
            let query = self.find.read(cx).value();
            let tab = &self.tabs[i];
            self.no_match = !query.is_empty()
                && !tab.panes[tab.active]
                    .term
                    .update(cx, |term, cx| term.search(&query, backwards, cx));
            cx.notify();
        }
    }

    pub(super) fn session_files(&mut self, i: usize, w: &mut Window, cx: &mut Cx) {
        if self.pending_files(FilePanel::Right).is_some() || self.waiting_file_prompt().is_some() {
            return self.select(View::Files, w, cx);
        }
        if self.edit_guard(cx) {
            return;
        }
        let tab = &self.tabs[i];
        let pane = &tab.panes[tab.active];
        let Some((id, host, session)) = pane.remote.clone().filter(|(id, _, _)| {
            !id.is_empty() && self.files.read(cx).can_switch_host(FilePanel::Right)
        }) else {
            return self.select(View::Files, w, cx);
        };
        if session.is_closed() || !unchanged(&self.records, &id, &host, pane.jump.as_ref()) {
            self.connect_id(&id, Placement::Files(FilePanel::Right), w, cx)
        } else {
            self.select(View::Files, w, cx);
            self.files.update(cx, |f, cx| {
                f.connected(FilePanel::Right, id, session, w, cx)
            });
        }
    }

    pub(super) fn preview(&mut self, vertical: bool, w: &mut Window, cx: &mut Cx) {
        if !matches!(self.view, View::Terminal(_)) {
            return;
        }
        self.pane_preview = (self.pane_preview != Some(vertical)).then_some(vertical);
        self.tool = None;
        self.zoomed = false;
        if self.pane_preview.is_some() {
            let hint = self.t("搜索其他主机", "Search other hosts");
            self.split_filter.update(cx, |f, cx| {
                f.set_placeholder(hint, w, cx);
                f.set_value("", w, cx);
                f.focus(w, cx);
            });
        } else {
            self.restore_focus(w, cx);
        }
        cx.notify()
    }

    pub(super) fn split_hosts(&self, cx: &Cx) -> Vec<(&str, &Host)> {
        let query = self.split_filter.read(cx).value().trim().to_lowercase();
        let mut rows: Vec<_> = self
            .records
            .iter()
            .filter_map(|r| match &r.data {
                Data::Host(h)
                    if query.is_empty()
                        || [h.display_name(), &h.host, &h.username]
                            .iter()
                            .any(|s| s.to_lowercase().contains(&query)) =>
                {
                    Some((r.id.as_str(), h))
                }
                _ => None,
            })
            .collect();
        self.order_hosts(&mut rows);
        rows
    }

    fn split_picker(&self, i: usize, vertical: bool, cx: &Cx) -> impl IntoElement + use<> {
        let t = self.tone(i);
        let mut actions = row()
            .gap_2()
            .flex_wrap()
            .justify_center()
            .flex_shrink_0()
            .child(
                button("duplicate", I::Plus, self.t("复制当前会话", "Duplicate"))
                    .bg(t.selected)
                    .text_color(t.fg)
                    .on_click(cx.listener(move |this, _, w, cx| this.split(vertical, w, cx))),
            );
        if self.active_ssh(cx).is_some() {
            for (tool, icon, label) in [
                (Tool::Directory, I::FolderOpen, "SFTP"),
                (Tool::Monitor, I::ChartPie, self.t("资源监控", "Resources")),
            ] {
                actions = actions.child(
                    button(("split-tool", tool as usize), icon, label)
                        .bg(t.hover)
                        .text_color(t.fg)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.dock.place(
                                tool,
                                if vertical {
                                    dock::Edge::Bottom
                                } else {
                                    dock::Edge::Right
                                },
                            );
                            if this.session_open(tool) {
                                this.pane_preview = None;
                                this.adjust_panels(w, cx);
                                this.restore_focus(w, cx);
                                cx.notify();
                            } else {
                                this.toggle_tool(tool, w, cx);
                            }
                        })),
                );
            }
        }
        let mut choices = col().id("split-hosts").flex_1().gap_1().overflow_y_scroll();
        let hosts = self.split_hosts(cx);
        if hosts.is_empty() {
            choices = choices.child(
                div()
                    .text_center()
                    .child(self.t("没有匹配的主机", "No matching hosts")),
            );
        }
        for (id, h) in hosts {
            let id = id.to_owned();
            choices = choices.child(
                row()
                    .id(format!("split-{id}"))
                    .h(px(45.))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .px_2()
                    .rounded(px(9.))
                    .hover(move |s| s.bg(t.hover))
                    .child(termferry_icons::badge(&self.os_for(h), 29.))
                    .child(
                        col()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_color(t.fg)
                                    .child(h.display_name().to_owned()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .child(format!("{}:{}", h.host, h.port)),
                            ),
                    )
                    .child(chrome::mark(I::ChevronRight, t.muted, 15.))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.connect_id(&id, Placement::Split(i, vertical), w, cx)
                    })),
            );
        }
        col()
            .id("drop-preview")
            .flex_1()
            .m_2()
            .p_3()
            .items_center()
            .justify_center()
            .bg(t.surface)
            .text_color(t.muted)
            .text_size(px(13.))
            .rounded(px(15.))
            .border_1()
            .border_color(t.selected)
            .drag_over::<TabDrag>(move |s, _, _, _| s.bg(t.selected).border_color(t.fg))
            .on_drop(cx.listener(move |this, d: &TabDrag, w, cx| this.merge_tabs(d.0, i, w, cx)))
            .child(
                col()
                    .w_full()
                    .max_w(px(480.))
                    .h_full()
                    .max_h(px(460.))
                    .gap_2()
                    .child(
                        row()
                            .flex_shrink_0()
                            .child(chrome::mark(
                                if vertical { I::Rows2 } else { I::Columns2 },
                                t.fg,
                                18.,
                            ))
                            .child(div().flex_1().truncate().child(self.t(
                                "选择主机或拖入会话标签",
                                "Choose a host or drop a session tab",
                            )))
                            .child(
                                chrome::control(
                                    "cancel-preview",
                                    I::X,
                                    self.t("取消", "Cancel"),
                                    t,
                                    false,
                                )
                                .on_click(
                                    cx.listener(move |this, _, w, cx| {
                                        this.preview(vertical, w, cx)
                                    }),
                                ),
                            ),
                    )
                    .child(actions)
                    .child(
                        Input::new(&self.split_filter)
                            .prefix(chrome::mark(I::Search, t.muted, 15.))
                            .rounded(px(9.))
                            .cleanable(true),
                    )
                    .child(choices),
            )
    }

    pub(super) fn zoom(&mut self, w: &mut Window, cx: &mut Cx) {
        if let View::Terminal(i) = self.view
            && self.tabs[i].panes.len() > 1
        {
            self.pane_preview = None;
            self.zoomed = !self.zoomed;
            self.restore_focus(w, cx);
            cx.notify()
        }
    }

    pub(super) fn separate(&mut self, i: usize, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        let tab = &mut self.tabs[i];
        if tab.panes.len() < 2 {
            return;
        }
        let pane = tab.panes.remove(tab.active);
        tab.active = tab.active.min(tab.panes.len() - 1);
        self.next_attempt += 1;
        self.tabs.push(Workspace {
            order: self.next_attempt,
            panes: vec![pane],
            active: 0,
            alias: None,
            vertical: false,
            fraction: 0.5,
        });
        self.select(View::Terminal(self.tabs.len() - 1), w, cx);
    }

    fn merge_tabs(&mut self, from: usize, to: usize, w: &mut Window, cx: &mut Cx) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(from);
        let i = to - usize::from(from < to);
        let tab = &mut self.tabs[i];
        if let Some(axis) = self.pane_preview {
            tab.vertical = axis;
        }
        tab.active = tab.panes.len() + removed.active;
        tab.panes.extend(removed.panes);
        self.select(View::Terminal(i), w, cx);
    }

    fn startup_action(&mut self, i: usize, k: usize, paste: bool, w: &mut Window, cx: &mut Cx) {
        let tab = &mut self.tabs[i];
        let pane = &mut tab.panes[k];
        if let Some(command) = pane.startup.take()
            && paste
        {
            pane.term.update(cx, |term, cx| term.paste(&command, cx));
        }
        tab.active = k;
        self.restore_focus(w, cx);
        cx.notify();
    }

    fn resize_split(
        &mut self,
        i: usize,
        point: Point<Pixels>,
        bounds: Bounds<Pixels>,
        cx: &mut Cx,
    ) {
        let Some(tab) = self.tabs.get_mut(i) else {
            return;
        };
        if tab.panes.len() != 2 {
            return;
        }
        let pos = point - bounds.origin;
        let f = if tab.vertical {
            pos.y / bounds.size.height
        } else {
            pos.x / bounds.size.width
        };
        if f.is_finite() {
            tab.fraction = f.clamp(0.16, 0.84);
            cx.notify()
        }
    }

    pub(super) fn workspace(&self, i: usize, cx: &Cx) -> Div {
        let tab = &self.tabs[i];
        let t = self.tone(i);
        let divided = tab.panes.len() > 1 && !self.zoomed;
        let measured = std::rc::Rc::new(std::cell::Cell::new(None));
        let split_bounds = measured.clone();
        let mut panes = div()
            .id("workspace")
            .size_full()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .bg(t.bg)
            .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<Resize>, _, cx| {
                this.resize_split(i, e.event.position, e.bounds, cx);
            }))
            .on_drop(cx.listener(move |this, _: &Resize, w, cx| {
                if let Some(bounds) = split_bounds.get() {
                    this.resize_split(i, w.mouse_position(), bounds, cx);
                }
            }))
            .when(tab.vertical, |el| el.flex_col())
            .on_drop(
                cx.listener(move |this, drag: &TabDrag, w, cx| this.merge_tabs(drag.0, i, w, cx)),
            );
        for (k, pane) in tab.panes.iter().enumerate() {
            if self.zoomed && k != tab.active {
                continue;
            }
            if k > 0 && divided {
                let divider = div()
                    .id(("divider", k))
                    .flex_shrink_0()
                    .when(tab.vertical, |d| d.h(px(6.)).w_full())
                    .when(!tab.vertical, |d| d.w(px(6.)).h_full())
                    .when(tab.panes.len() == 2, |d| {
                        d.rounded_full()
                            .cursor(if tab.vertical {
                                CursorStyle::ResizeUpDown
                            } else {
                                CursorStyle::ResizeLeftRight
                            })
                            .hover(move |s| s.bg(t.hover))
                            .on_drag(Resize, |_, _, _, cx| cx.new(|_| Resize))
                            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                if e.click_count() == 2 {
                                    this.tabs[i].fraction = 0.5;
                                    cx.notify()
                                }
                            }))
                    });
                panes = panes.child(divider);
            }
            let tone = chrome::Tone::terminal(pane.scheme(&self.prefs.theme));
            let exited = pane.term.read(cx).exited();
            panes = panes.child(
                col()
                    .id(("pane", k))
                    .flex_1()
                    .overflow_hidden()
                    .bg(tone.bg)
                    .when(divided, |el| {
                        el.rounded(px(12.))
                            .border_1()
                            .border_color(if k == tab.active {
                                tone.selected
                            } else {
                                tone.hover
                            })
                    })
                    .when(divided && tab.panes.len() == 2, |mut el| {
                        el.style().flex_grow = Some(if k == 0 {
                            tab.fraction
                        } else {
                            1. - tab.fraction
                        });
                        el
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if this.tabs[i].active != k {
                                this.tabs[i].active = k;
                                this.no_match = false;
                                cx.notify();
                            }
                        }),
                    )
                    .when(divided || exited, |el| {
                        el.child(
                            row()
                                .id(("pane-head", k))
                                .h(px(29.))
                                .flex_shrink_0()
                                .px_2()
                                .bg(tone.surface)
                                .text_color(if k == tab.active { tone.fg } else { tone.muted })
                                .text_sm()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, ev: &ClickEvent, w, cx| {
                                    this.tabs[i].active = k;
                                    if ev.click_count() == 2 {
                                        this.zoom(w, cx);
                                        return;
                                    }
                                    this.restore_focus(w, cx);
                                    cx.notify()
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .child(pane.name(self.prefs.zh).to_string()),
                                )
                                .when(exited, |el| {
                                    el.child(
                                        button(
                                            ("restart", k),
                                            I::RefreshCw,
                                            self.t("已断开，重连", "Disconnected · Reconnect"),
                                        )
                                        .text_color(rgb(AMBER))
                                        .on_click(
                                            cx.listener(move |this, _, w, cx| {
                                                cx.stop_propagation();
                                                this.duplicate(
                                                    i,
                                                    k,
                                                    Placement::Replace(i, k),
                                                    w,
                                                    cx,
                                                )
                                            }),
                                        ),
                                    )
                                })
                                .child(button(("close-pane", k), I::X, "").on_click(cx.listener(
                                    move |this, _, w, cx| {
                                        cx.stop_propagation();
                                        this.request_close(i, Some(k), w, cx)
                                    },
                                ))),
                        )
                    })
                    .when_some(pane.startup.as_ref().filter(|_| !exited), |el, cmd| {
                        el.child(
                            row()
                                .px_2()
                                .py_1()
                                .bg(rgb(RAISED))
                                .text_sm()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .id(("startup-preview", k))
                                        .flex_1()
                                        .min_w_0()
                                        .max_h(px(90.))
                                        .overflow_y_scroll()
                                        .text_color(rgb(ACCENT))
                                        .child(cmd.clone()),
                                )
                                .child(
                                    button(
                                        ("startup-paste", k),
                                        I::Braces,
                                        self.t("粘贴片段", "Paste snippet"),
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, w, cx| {
                                            this.startup_action(i, k, true, w, cx)
                                        },
                                    )),
                                )
                                .child(button(("startup-dismiss", k), I::X, "").on_click(
                                    cx.listener(move |this, _, w, cx| {
                                        this.startup_action(i, k, false, w, cx)
                                    }),
                                )),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .child(pane.term.clone()),
                    ),
            );
        }
        let mut layout = div()
            .on_children_prepainted(move |children, _, _| measured.set(children.first().copied()))
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .when(self.pane_preview == Some(true), |el| el.flex_col())
            .child(panes);
        if let Some(vertical) = self.pane_preview {
            layout = layout.child(self.split_picker(i, vertical, cx));
        }
        self.docked_workspace(i, layout, cx)
    }
}

fn after_removal(current: usize, removed: usize, len: usize) -> usize {
    current
        .saturating_sub(usize::from(removed < current))
        .min(len.saturating_sub(1))
}

#[derive(Clone)]
struct Resize;
impl Render for Resize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub(super) fn unchanged(
    records: &[Record],
    id: &str,
    original: &Host,
    jump: Option<&Host>,
) -> bool {
    let matches_host = |key: &str, h: &Host| {
        records
            .iter()
            .any(|r| r.id == key && matches!(&r.data,Data::Host(found) if found == h))
    };
    (id.is_empty() || matches_host(id, original))
        && original
            .jump_id
            .as_ref()
            .is_none_or(|key| jump.is_some_and(|h| matches_host(key, h)))
}

fn startup_command(host: &Host, records: &[Record]) -> Option<String> {
    let id = host.startup_snippet_id.as_ref()?;
    let snippet = records.iter().find_map(|r| match &r.data {
        Data::Snippet(s) if &r.id == id => Some(s),
        _ => None,
    })?;
    // Never append Enter. A multi-line command also goes through the
    // terminal's normal multi-line paste confirmation.
    let command = snippet.command.replace("\r\n", "\n").replace('\r', "\n");
    let command = command.trim_end_matches('\n');
    if command.trim().is_empty() || command.chars().any(|c| c.is_control() && c != '\n') {
        return None;
    }
    Some(command.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use termferry_model::Snippet;

    #[::core::prelude::v1::test]
    fn closing_a_preceding_pane_keeps_focus_on_the_same_terminal() {
        assert_eq!(after_removal(2, 0, 2), 1);
        assert_eq!(after_removal(1, 1, 2), 1);
        assert_eq!(after_removal(2, 2, 2), 1);
        assert_eq!(after_removal(0, 0, 0), 0);
    }

    #[::core::prelude::v1::test]
    fn startup_drops_trailing_enter_and_refuses_control_bytes() {
        let lookup = |command: &str| {
            let record = Record::new(Data::Snippet(Snippet {
                label: String::new(),
                command: command.into(),
            }));
            let host = Host {
                startup_snippet_id: Some(record.id.clone()),
                ..Host::default()
            };
            startup_command(&host, &[record])
        };
        assert_eq!(lookup("pwd\r\n\n").as_deref(), Some("pwd"));
        assert_eq!(lookup("pwd\rls").as_deref(), Some("pwd\nls"));
        assert!(lookup("pwd\x1b[201~").is_none());
        assert!(lookup("ls\t").is_none());
    }
}
