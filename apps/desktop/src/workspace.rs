use super::*;
use termferry_model::Forward;

#[derive(Clone)]
pub(super) enum Placement {
    New,
    Files,
    Forward(String, Forward),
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
    remote: Option<(String, Host, ssh::Session)>,
    exit_seen: bool,
    reconnect_attempted: bool,
}
impl Pane {
    fn name(&self, zh: bool) -> &str {
        self.remote
            .as_ref()
            .map(|(_, h, _)| h.display_name())
            .unwrap_or(tr(zh, "本地终端", "Local terminal"))
    }
}

pub(super) struct Workspace {
    pub panes: Vec<Pane>,
    pub active: usize,
    vertical: bool,
}

impl Workspace {
    pub fn label(&self, zh: bool) -> String {
        let name = self.panes[self.active].name(zh);
        if self.panes.len() > 1 {
            format!("{name}  +{}", self.panes.len() - 1)
        } else {
            name.into()
        }
    }
}

impl Desktop {
    pub(super) fn configure_terminal(&self, term: &Entity<Terminal>, cx: &mut Cx) {
        term.update(cx, |term, cx| {
            term.set_language(self.prefs.zh, cx);
            term.set_theme(&self.prefs.theme, cx);
            term.set_font(&self.prefs.font, self.prefs.font_size, cx);
        });
    }

    pub(super) fn local(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Cx) {
        self.spawn_local(Placement::New, w, cx);
    }

    pub(super) fn spawn_local(&mut self, placement: Placement, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        let term = cx.new(Terminal::local);
        self.add_term(term, None, placement, w, cx)
    }

    pub(super) fn add_term(
        &mut self,
        term: Entity<Terminal>,
        remote: Option<(String, Host, ssh::Session)>,
        target: Placement,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        self.configure_terminal(&term, cx);
        let mut pane = Pane {
            term,
            remote,
            exit_seen: false,
            reconnect_attempted: false,
        };
        let idx = match target {
            Placement::Replace(i, k) if self.tabs.get(i).is_some_and(|t| k < t.panes.len()) => {
                let tab = &mut self.tabs[i];
                pane.reconnect_attempted = tab.panes[k].reconnect_attempted;
                tab.panes[k] = pane;
                tab.active = k;
                i
            }
            Placement::Split(i, vertical) if i < self.tabs.len() => {
                let tab = &mut self.tabs[i];
                tab.active = tab.panes.len();
                tab.vertical = vertical;
                tab.panes.push(pane);
                i
            }
            _ => {
                self.tabs.push(Workspace {
                    panes: vec![pane],
                    active: 0,
                    vertical: false,
                });
                self.tabs.len() - 1
            }
        };
        self.select(View::Terminal(idx), w, cx);
    }

    pub(super) fn restore_focus(&self, w: &mut Window, cx: &mut Cx) {
        let focus = match self.view {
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
        if self.pending.is_some() || !matches!(self.overlay, Overlay::None) {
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
            pane.exit_seen = true;
            if self.prefs.reconnect
                && !pane.reconnect_attempted
                && pane
                    .remote
                    .as_ref()
                    .is_some_and(|(_, _, session)| session.is_closed())
                && reconnect.is_none()
            {
                pane.reconnect_attempted = true;
                reconnect = Some(k);
            }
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

    fn duplicate(&mut self, i: usize, k: usize, target: Placement, w: &mut Window, cx: &mut Cx) {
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
        if self.tabs[i]
            .panes
            .iter()
            .enumerate()
            .any(|(idx, p)| pane.is_none_or(|k| idx == k) && !p.term.read(cx).exited())
        {
            self.overlay = Overlay::AboutToClose(i, pane);
            w.focus(&self.root, cx);
            cx.notify();
        } else {
            self.close_term(i, pane, w, cx)
        }
    }

    pub(super) fn close_term(
        &mut self,
        i: usize,
        pane: Option<usize>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        self.overlay = Overlay::None;
        let tab = &mut self.tabs[i];
        if let Some(k) = pane
            && tab.panes.len() > 1
        {
            tab.panes.remove(k);
            tab.active = tab.active.min(tab.panes.len() - 1);
            self.select(View::Terminal(i), w, cx);
        } else {
            self.tabs.remove(i);
            self.last_tab = self
                .last_tab
                .saturating_sub(usize::from(i < self.last_tab))
                .min(self.tabs.len().saturating_sub(1));
            let next = if let View::Terminal(active) = self.view {
                if self.tabs.is_empty() {
                    View::Vault
                } else {
                    View::Terminal(
                        active
                            .saturating_sub(usize::from(i < active))
                            .min(self.tabs.len() - 1),
                    )
                }
            } else {
                self.view
            };
            self.select(next, w, cx);
        }
    }

    pub(super) fn find_next(&mut self, backwards: bool, cx: &mut Cx) {
        if let View::Terminal(i) = self.view {
            let query = self.find.read(cx).value();
            let tab = &self.tabs[i];
            self.no_match = !tab.panes[tab.active]
                .term
                .update(cx, |term, cx| term.search(&query, backwards, cx));
            cx.notify();
        }
    }

    pub(super) fn toggle_search(&mut self, w: &mut Window, cx: &mut Cx) {
        if !matches!(self.view, View::Terminal(_)) {
            return;
        }
        self.finding = !self.finding;
        self.no_match = false;
        if self.finding {
            w.focus(&self.find.focus_handle(cx), cx)
        } else {
            self.restore_focus(w, cx)
        }
        cx.notify();
    }

    fn merge_tabs(&mut self, from: usize, to: usize, w: &mut Window, cx: &mut Cx) {
        if from == to || from >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(from);
        let i = to - usize::from(from < to);
        let tab = &mut self.tabs[i];
        tab.active = tab.panes.len() + removed.active;
        tab.panes.extend(removed.panes);
        self.select(View::Terminal(i), w, cx);
    }

    pub(super) fn workspace(&self, i: usize, cx: &Cx) -> Div {
        let tab = &self.tabs[i];
        let active = &tab.panes[tab.active];
        let file_id = active
            .remote
            .as_ref()
            .filter(|(id, _, _)| !id.is_empty())
            .cloned();
        let bar = row()
            .bg(rgb(SIDE))
            .px_3()
            .h(px(43.))
            .flex_shrink_0()
            .when_some(file_id, |el, (id, host, session)| {
                el.child(
                    button("remote-files", I::FolderOpen, "SFTP").on_click(cx.listener(
                        move |this, _, w, cx| {
                            if this.files.read(cx).busy() {
                                this.select(View::Files, w, cx);
                            } else if !session.is_closed()
                                && this.records.iter().any(|r| {
                                    r.id == id && matches!(&r.data, Data::Host(h) if h==&host)
                                })
                            {
                                this.select(View::Files, w, cx);
                                this.files.update(cx, |f, cx| {
                                    f.connected(id.clone(), session.clone(), w, cx)
                                });
                            } else {
                                this.connect_id(&id, Placement::Files, w, cx)
                            }
                        },
                    )),
                )
            })
            .child(
                button("cmds", I::Braces, self.t("命令片段", "Snippets"))
                    .on_click(cx.listener(|this, _, w, cx| this.open(Page::Snippets, w, cx))),
            )
            .child(div().flex_1())
            .when(self.finding, |el| {
                el.child(
                    div()
                        .w(px(226.))
                        .child(Input::new(&self.find).cleanable(true)),
                )
                .when(self.no_match, |el| {
                    el.child(
                        div()
                            .text_sm()
                            .text_color(rgb(AMBER))
                            .child(self.t("无匹配", "No match")),
                    )
                })
                .child(
                    button("prev", I::ChevronUp, "")
                        .on_click(cx.listener(|this, _, _, cx| this.find_next(true, cx))),
                )
                .child(
                    button("next", I::ChevronDown, "")
                        .on_click(cx.listener(|this, _, _, cx| this.find_next(false, cx))),
                )
            })
            .child(
                button("find", if self.finding { I::X } else { I::Search }, "")
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_search(w, cx))),
            )
            .child(
                button("cols", I::Columns2, "")
                    .on_click(cx.listener(|this, _, w, cx| this.split(false, w, cx))),
            )
            .child(
                button("rows", I::Rows2, "")
                    .on_click(cx.listener(|this, _, w, cx| this.split(true, w, cx))),
            );
        let mut panes = div()
            .id("workspace")
            .size_full()
            .flex()
            .flex_1()
            .min_h_0()
            .gap(px(2.))
            .bg(rgb(SIDE))
            .when(tab.vertical, |el| el.flex_col())
            .on_drop(
                cx.listener(move |this, drag: &TabDrag, w, cx| this.merge_tabs(drag.0, i, w, cx)),
            );
        for (k, pane) in tab.panes.iter().enumerate() {
            let exited = pane.term.read(cx).exited();
            panes = panes.child(
                col()
                    .id(("pane", k))
                    .flex_1()
                    .overflow_hidden()
                    .bg(rgb(BG))
                    .when(tab.panes.len() > 1 || exited, |el| {
                        el.child(
                            row()
                                .id(("pane-head", k))
                                .h(px(32.))
                                .px_2()
                                .bg(rgb(if k == tab.active { RAISED } else { SIDE }))
                                .text_sm()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.tabs[i].active = k;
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
        col().size_full().child(bar).child(panes)
    }
}
