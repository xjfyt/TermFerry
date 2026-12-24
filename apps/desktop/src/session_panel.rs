//! Session tools are owned by one interactive SSH terminal. Changing panes
//! must never silently start sampling a second machine.
use super::*;
use crate::monitor::Monitor;
use termferry_files::{Directory, OpenInSftp};

pub(super) struct SessionPanel {
    owner: EntityId,
    pub(super) tool: Tool,
    body: Body,
}
enum Body {
    Files(Entity<Directory>, u64),
    Resources(Entity<Monitor>),
}

impl Desktop {
    pub(super) fn active_ssh(&self, cx: &Cx) -> Option<&workspace::Pane> {
        let View::Terminal(i) = self.view else {
            return None;
        };
        let tab = self.tabs.get(i)?;
        let pane = tab.panes.get(tab.active)?;
        (pane.remote.is_some() && !pane.term.read(cx).exited()).then_some(pane)
    }

    pub(super) fn sync_panel(&mut self, w: &mut Window, cx: &mut Cx) {
        if !cx.has_active_drag() && self.dock.preview.take().is_some() {
            cx.notify();
        }
        if self.session_panels.is_empty() {
            return;
        }
        let owner = self.active_ssh(cx).map(|p| p.term.clone());
        self.session_panels.retain_mut(|panel| {
            let Some(term) = &owner else {
                cx.notify();
                return false;
            };
            if panel.owner != term.entity_id() {
                cx.notify();
                return false;
            }
            if let Body::Files(view, last) = &mut panel.body {
                let term = term.read(cx);
                if *last != term.cwd_revision() {
                    *last = term.cwd_revision();
                    if let Some(path) = term.remote_cwd().map(str::to_owned) {
                        view.update(cx, |v, cx| v.report_cwd(&path, cx));
                    }
                }
            }
            true
        });
        self.adjust_panels(w, cx);
    }

    pub(super) fn session_open(&self, tool: Tool) -> bool {
        self.session_panels.iter().any(|p| p.tool == tool)
    }

    pub(super) fn adjust_panels(&self, w: &Window, cx: &mut Cx) {
        for panel in &self.session_panels {
            let wide = self.dock.edge(panel.tool).wide() && w.viewport_size().width >= px(680.);
            match &panel.body {
                Body::Files(view, _) if view.read(cx).wide() != wide => {
                    view.update(cx, |v, cx| v.set_wide(wide, cx))
                }
                Body::Resources(view) if view.read(cx).wide != wide => view.update(cx, |v, cx| {
                    v.wide = wide;
                    cx.notify();
                }),
                _ => {}
            }
        }
    }

    pub(super) fn toggle_session(&mut self, tool: Tool, w: &mut Window, cx: &mut Cx) {
        self.sync_panel(w, cx);
        if self.session_open(tool) {
            self.session_panels.retain(|p| p.tool != tool);
            self.restore_focus(w, cx);
            cx.notify();
            return;
        }
        let Some(pane) = self.active_ssh(cx) else {
            return;
        };
        let term = pane.term.clone();
        let owner = term.entity_id();
        let (id, _, session) = pane.remote.as_ref().unwrap().clone();
        let zh = self.prefs.zh;
        let body = if tool == Tool::Directory {
            let cwd = term.read(cx).remote_cwd().map(str::to_owned);
            let focus = term.focus_handle(cx);
            let view = cx.new(|cx| Directory::new(session, zh, cwd, focus, w, cx));
            cx.subscribe_in(&view, w, move |this, source, ev: &OpenInSftp, w, cx| {
                if !this
                    .session_panels
                    .iter()
                    .any(|p| matches!(&p.body, Body::Files(v,_) if v==source))
                {
                    return;
                }
                let Some(pane) = this.active_ssh(cx) else {
                    return;
                };
                if pane.term.entity_id() != owner {
                    return;
                }
                if !pane.matches_config(&this.records) {
                    this.overlay = Overlay::Error(
                        this.t(
                            "主机配置已更改，请重新连接后再打开 SFTP。",
                            "Host settings changed. Reconnect before opening SFTP.",
                        )
                        .into(),
                    );
                    cx.notify();
                    return;
                }
                let (id, _, session) = pane.remote.as_ref().unwrap().clone();
                this.files.update(cx, |files, cx| {
                    files.open_directory(id, session, ev.0.clone(), w, cx)
                });
                this.select(View::Files, w, cx);
            })
            .detach();
            Body::Files(view, term.read(cx).cwd_revision())
        } else {
            // When the dashboard already owns a probe on this exact SSH
            // transport, display its history instead of doubling the traffic.
            Body::Resources(
                self.dashboard
                    .shared(&id, &session, cx)
                    .unwrap_or_else(|| cx.new(|cx| Monitor::new(session, zh, cx))),
            )
        };
        self.session_panels.push(SessionPanel { owner, body, tool });
        self.adjust_panels(w, cx);
        self.restore_focus(w, cx);
        cx.notify();
    }

    pub(super) fn render_session_panel(&self, tool: Tool, pane: &workspace::Pane, cx: &Cx) -> Div {
        let panel = col()
            .size_full()
            .overflow_hidden()
            .bg(rgb(SIDE))
            .text_color(rgb(TEXT));
        if let Some(active) = self
            .session_panels
            .iter()
            .find(|p| p.tool == tool && p.owner == pane.term.entity_id())
            && !pane.term.read(cx).exited()
        {
            match &active.body {
                Body::Files(view, _) => panel.child(view.clone()),
                Body::Resources(view) => panel.child(view.clone()),
            }
        } else {
            div()
        }
    }
}
