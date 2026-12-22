//! Session tools are owned by one interactive SSH terminal. Changing panes
//! must never silently start sampling a second machine.
use super::*;
use crate::monitor::Monitor;
use termferry_files::{Directory, OpenInSftp};

pub(super) struct SessionPanel {
    owner: EntityId,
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
        let Some(tool @ (Tool::Directory | Tool::Monitor)) = self.tool else {
            self.session_panel = None;
            return;
        };
        let Some(pane) = self.active_ssh(cx) else {
            self.tool = None;
            self.session_panel = None;
            cx.notify();
            return;
        };
        let owner = pane.term.entity_id();
        let term = pane.term.clone();
        let (id, _, session) = pane.remote.as_ref().unwrap();
        let id = id.clone();
        let session = session.clone();
        let zh = self.prefs.zh;
        if let Some(panel) = &mut self.session_panel {
            if panel.owner != owner {
                self.tool = None;
                self.session_panel = None;
                cx.notify();
                return;
            }
            match (&mut panel.body, tool) {
                (Body::Resources(_), Tool::Monitor) => return,
                (Body::Files(view, last), Tool::Directory) => {
                    let revision = term.read(cx).cwd_revision();
                    if *last != revision {
                        *last = revision;
                        if let Some(path) = term.read(cx).remote_cwd().map(str::to_owned) {
                            view.update(cx, |v, cx| v.report_cwd(&path, cx));
                        }
                    }
                    return;
                }
                _ => (),
            }
        }
        let body = if tool == Tool::Directory {
            let cwd = term.read(cx).remote_cwd().map(str::to_owned);
            let focus = term.focus_handle(cx);
            let view = cx.new(|cx| Directory::new(session, zh, cwd, focus, w, cx));
            cx.subscribe_in(&view, w, move |this, source, ev: &OpenInSftp, w, cx| {
                let Some(panel) = &this.session_panel else {
                    return;
                };
                if !matches!(&panel.body,Body::Files(v,_) if v == source) {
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
        self.session_panel = Some(SessionPanel { owner, body });
        cx.notify();
    }

    pub(super) fn render_session_panel(&self, pane: &workspace::Pane, cx: &Cx) -> Div {
        let panel = col()
            .h_full()
            .w(px(332.))
            .flex_shrink_0()
            .rounded(px(15.))
            .overflow_hidden()
            .bg(rgb(SIDE))
            .text_color(rgb(TEXT));
        if let Some(active) = &self.session_panel
            && active.owner == pane.term.entity_id()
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
