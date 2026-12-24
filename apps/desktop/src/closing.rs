//! Closing is independent of connection and form prompts. Cancelling a close
//! must not drop an authentication reply, disconnect a session, or lose focus.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    App,
    Session(usize, Option<usize>),
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct Impact {
    ssh: usize,
    local: usize,
    tunnels: usize,
    monitors: usize,
    transfers: usize,
    operation: bool,
    pending: usize,
    dirty: bool,
}

impl Impact {
    fn idle(self) -> bool {
        self == Self::default()
    }

    fn needs_review(self, confirm_close: bool) -> bool {
        self.dirty || self.transfers > 0 || self.operation || (confirm_close && !self.idle())
    }

    fn details(self, zh: bool) -> Vec<String> {
        let mut lines = Vec::new();
        if self.dirty {
            lines.push(tr(zh, "未保存的修改会丢失。", "Unsaved changes will be lost.").into());
        }
        for (n, verb, unit, en, singular, plural) in [
            (
                self.ssh,
                "断开",
                "个 SSH 会话",
                "Disconnect",
                "SSH session",
                "SSH sessions",
            ),
            (
                self.pending,
                "取消",
                "个正在建立的连接",
                "Cancel",
                "connection in progress",
                "connections in progress",
            ),
            (
                self.local,
                "关闭",
                "个本地终端",
                "Close",
                "local terminal",
                "local terminals",
            ),
            (
                self.monitors,
                "停止",
                "项主机监控",
                "Stop",
                "host monitor",
                "host monitors",
            ),
            (
                self.tunnels,
                "停止",
                "条端口转发",
                "Stop",
                "port forward",
                "port forwards",
            ),
            (
                self.transfers,
                "取消",
                "项文件传输",
                "Cancel",
                "file transfer",
                "file transfers",
            ),
        ] {
            if n != 0 {
                lines.push(if zh {
                    format!("将{verb} {n} {unit}。")
                } else {
                    format!("{en} {n} {}.", if n == 1 { singular } else { plural })
                });
            }
        }
        if self.operation {
            lines.push(
                tr(
                    zh,
                    "将等待文件操作完成。",
                    "Wait for the current file operation to finish.",
                )
                .into(),
            );
        }
        if lines.is_empty() {
            lines.push(
                tr(
                    zh,
                    "会话已结束，可以安全关闭。",
                    "The session has ended. It is safe to close.",
                )
                .into(),
            );
        }
        lines
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Review,
    Waiting,
}
pub(super) struct Dialog {
    pub(super) previous: Option<FocusHandle>,
    target: Target,
    phase: Phase,
    confirm: bool,
    impact: Impact,
}
#[derive(Debug, PartialEq)]
enum Choice {
    Stay,
    Accept,
    Select(bool),
    Ignore,
}

fn choice(key: &str, selected: bool, held: bool, waiting: bool) -> Choice {
    if held {
        return Choice::Ignore;
    }
    if key == "escape" {
        return Choice::Stay;
    }
    if waiting {
        return Choice::Ignore;
    }
    match key {
        "tab" => Choice::Select(!selected),
        "left" => Choice::Select(false),
        "right" => Choice::Select(true),
        "enter" | "space" | " " if selected => Choice::Accept,
        "enter" | "space" | " " => Choice::Stay,
        _ => Choice::Ignore,
    }
}

impl Desktop {
    fn impact(&self, target: Target, cx: &Cx) -> Impact {
        let mut state = Impact::default();
        if target == Target::App {
            let files = self.files.read(cx);
            state.transfers = files.transfer_count();
            state.operation = files.has_file_operation();
            state.tunnels = self.tunnels.values().filter(|t| !t.is_finished()).count()
                + self.browsers.iter().filter(|b| b.link.is_some()).count();
            state.monitors = self.dashboard.count();
            state.pending = self.pending.iter().filter(|p| p.error.is_none()).count();
            state.dirty = self
                .panel
                .as_ref()
                .is_some_and(|p| p.read(cx).has_pending_edits());
        }
        for (i, tab) in self.tabs.iter().enumerate() {
            for (j, p) in tab.panes.iter().enumerate() {
                if let Target::Session(index, pane) = target
                    && (index != i || pane.is_some_and(|k| k != j))
                {
                    continue;
                }
                if !p.term.read(cx).exited() {
                    if p.remote.is_some() {
                        state.ssh += 1
                    } else {
                        state.local += 1
                    }
                }
            }
        }
        state
    }

    pub(super) fn ask_quit(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
        if self.closing.is_some() {
            return false;
        }
        let impact = self.impact(Target::App, cx);
        if !impact.needs_review(self.prefs.confirm_close) {
            return true;
        }
        self.review_close(Target::App, impact, w, cx);
        false
    }

    pub(super) fn confirm_session(
        &mut self,
        i: usize,
        pane: Option<usize>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let target = Target::Session(i, pane);
        let impact = self.impact(target, cx);
        if impact.needs_review(self.prefs.confirm_close) {
            self.review_close(target, impact, w, cx)
        } else {
            self.close_term(i, pane, w, cx)
        }
    }

    fn review_close(&mut self, target: Target, impact: Impact, w: &mut Window, cx: &mut Cx) {
        self.files.update(cx, |files, cx| files.dismiss_menu(cx));
        self.host_menu = None;
        self.tab_menu = None;
        self.closing = Some(Dialog {
            previous: w.focused(cx),
            target,
            impact,
            confirm: false,
            phase: Phase::Review,
        });
        w.focus(&self.root, cx);
        cx.notify()
    }

    fn stay(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(dialog) = self.closing.take() else {
            return;
        };
        if let Some(handle) = dialog.previous
            && self.file_prompt().is_none()
        {
            w.focus(&handle, cx)
        } else {
            self.restore_focus(w, cx)
        }
        cx.notify()
    }

    fn accept_close(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(dialog) = self.closing.as_ref() else {
            return;
        };
        if dialog.phase == Phase::Waiting {
            return;
        }
        if let Target::Session(i, pane) = dialog.target {
            self.closing = None;
            self.close_term(i, pane, w, cx);
            return;
        }
        // Don't silently discard additional work that appeared after review.
        if self.impact(Target::App, cx) != dialog.impact {
            self.update_close(w, cx);
            return;
        }
        if !self.files.read(cx).busy() {
            w.remove_window();
            return;
        }
        if let Some(dialog) = &mut self.closing {
            dialog.phase = Phase::Waiting;
            dialog.confirm = false;
        }
        if !self.pending.is_empty() {
            self.pending.clear();
            if matches!(self.view, View::Connecting(_)) {
                self.view = View::Vault;
            }
            w.focus(&self.root, cx);
        }
        self.files.update(cx, |files, cx| files.prepare_exit(cx));
        cx.notify();
    }

    pub(super) fn update_close(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(dialog) = &self.closing else { return };
        if dialog.phase == Phase::Waiting {
            let files = self.files.read(cx);
            if files.busy() {
                return;
            }
            if files.cleanup_failed() {
                self.closing = None;
                self.overlay = Overlay::Error(
                    self.t(
                        "文件操作未能正常结束。请在 SFTP 中检查结果后再退出。",
                        "A file operation failed. Check SFTP before quitting.",
                    )
                    .into(),
                );
                cx.notify();
            } else {
                w.remove_window();
            }
            return;
        }
        let impact = self.impact(dialog.target, cx);
        if let Some(dialog) = &mut self.closing
            && dialog.impact != impact
        {
            dialog.impact = impact;
            dialog.confirm = false;
            cx.notify();
        }
    }

    pub(super) fn close_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        let Some(dialog) = &mut self.closing else {
            return;
        };
        let key = &event.keystroke;
        let m = key.modifiers;
        if m.control || m.platform || m.alt {
            return;
        }
        match choice(
            &key.key,
            dialog.confirm,
            event.is_held,
            dialog.phase == Phase::Waiting,
        ) {
            Choice::Stay => self.stay(w, cx),
            Choice::Accept => self.accept_close(w, cx),
            Choice::Select(confirm) => {
                dialog.confirm = confirm;
                cx.notify();
            }
            Choice::Ignore => {}
        }
    }

    pub(super) fn close_sheet(&self, dialog: &Dialog, cx: &Cx) -> AnyElement {
        let zh = self.prefs.zh;
        let waiting = dialog.phase == Phase::Waiting;
        let danger = dialog.impact.dirty || dialog.impact.transfers != 0;
        let (symbol, title, action) = match dialog.target {
            _ if waiting => (
                I::LoaderCircle,
                self.t("正在结束文件操作", "Finishing file operations"),
                "",
            ),
            Target::App => (
                I::LogOut,
                self.t("退出 TermFerry？", "Quit TermFerry?"),
                if dialog.impact.dirty {
                    self.t("放弃修改并退出", "Discard and quit")
                } else {
                    self.t("退出", "Quit")
                },
            ),
            Target::Session(_, Some(_)) => (
                I::Unplug,
                self.t("关闭这个窗格？", "Close this pane?"),
                self.t("关闭窗格", "Close pane"),
            ),
            Target::Session(_, None) => (
                I::Terminal,
                self.t("关闭这个标签页？", "Close this tab?"),
                self.t("关闭标签页", "Close tab"),
            ),
        };
        let tint = if waiting {
            ACCENT
        } else if danger {
            AMBER
        } else {
            0xffa398
        };
        let badge = row()
            .flex_shrink_0()
            .size(px(42.))
            .rounded(px(14.))
            .justify_center()
            .bg(rgba((tint << 8) | 0x1b))
            .border_1()
            .border_color(rgba((tint << 8) | 0x19))
            .child(if waiting {
                svg()
                    .path(symbol.path())
                    .size(px(21.))
                    .text_color(rgb(tint))
                    .with_animation(
                        "close-progress",
                        Animation::new(Duration::from_millis(860))
                            .repeat_synced()
                            .with_max_fps(30.),
                        |el, t| el.with_transformation(Transformation::rotate(percentage(t))),
                    )
                    .into_any_element()
            } else {
                glyph(symbol, 21., tint).into_any_element()
            });
        let mut detail = col().flex_1().gap(px(6.)).child(
            div()
                .text_size(px(17.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        );
        if let Target::Session(i, k) = dialog.target
            && let Some(tab) = self.tabs.get(i)
        {
            let label = k
                .and_then(|k| tab.panes.get(k))
                .map_or_else(|| tab.base_label(zh), |p| p.name(zh));
            detail = detail.child(
                div()
                    .truncate()
                    .text_color(rgb(ACCENT))
                    .text_size(px(13.))
                    .child(label.to_owned()),
            );
        }
        let lines = if waiting {
            vec![
                self.t(
                    "清理完成后将自动退出。「留在应用」不会恢复已取消的传输。",
                    "TermFerry will quit when ready. Staying won’t resume cancelled transfers.",
                )
                .to_string(),
            ]
        } else {
            dialog.impact.details(zh)
        };
        let description = lines.join(" ");
        detail = detail.child(
            col()
                .text_size(px(13.))
                .line_height(px(21.))
                .text_color(rgb(MUTED))
                .children(lines.into_iter().map(|line| div().child(line))),
        );
        let stay = close_button(
            "stay",
            if waiting {
                self.t("留在应用", "Stay open")
            } else {
                self.t("取消", "Cancel")
            },
            false,
            !dialog.confirm,
        )
        .on_click(cx.listener(|this, _, w, cx| this.stay(w, cx)));
        let buttons = row()
            .justify_end()
            .gap(px(10.))
            .child(stay)
            .when(!waiting, |el| {
                el.child(
                    close_button("confirm-close", action, true, dialog.confirm)
                        .on_click(cx.listener(|this, _, w, cx| this.accept_close(w, cx))),
                )
            });
        let sheet = col()
            .id("close-sheet")
            .role(Role::AlertDialog)
            .aria_label(title)
            .aria_description(description)
            .w(px(390.))
            .rounded(px(15.))
            .border_1()
            .border_color(rgba(0xffffff1e))
            .bg(rgb(SIDE))
            .shadow_lg()
            .p(px(21.))
            .gap(px(21.))
            .child(row().items_start().gap(px(14.)).child(badge).child(detail))
            .child(buttons)
            .when(!waiting, |el| {
                el.on_mouse_down_out(cx.listener(|this, _, w, cx| this.stay(w, cx)))
            })
            .with_animation("close-enter", enter(185), |el, p| {
                el.relative().top(px(10. * (1. - p))).opacity(p)
            });
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x070b1875))
                    .with_animation("close-dim", enter(145), |el, p| el.opacity(p)),
            )
            .child(sheet)
            .into_any_element()
    }
}

fn close_button(
    id: &'static str,
    label: &'static str,
    danger: bool,
    selected: bool,
) -> Stateful<Div> {
    let (bg, hover, fg) = if danger {
        (0x653c49, 0x834354, 0xffd6da)
    } else {
        (0x303748, RAISED, TEXT)
    };
    row()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .aria_selected(selected)
        .justify_center()
        .min_w(px(82.))
        .h(px(36.))
        .px(px(14.))
        .rounded(px(10.))
        .cursor_pointer()
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .font_weight(FontWeight::MEDIUM)
        .border_1()
        .border_color(if selected {
            rgb(if danger { 0xff989c } else { ACCENT })
        } else {
            rgba(0)
        })
        .hover(move |el| el.bg(rgb(hover)))
        .active(|s| s.relative().top(px(1.)).opacity(0.78))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn review_is_optional_for_sessions_but_preserves_data_loss_guards() {
        let idle = Impact::default();
        assert!(!idle.needs_review(true));
        let live = Impact {
            ssh: 1,
            local: 1,
            tunnels: 1,
            pending: 1,
            monitors: 1,
            ..idle
        };
        assert!(!live.needs_review(false));
        assert!(live.needs_review(true));
        for impact in [
            Impact {
                dirty: true,
                ..idle
            },
            Impact {
                transfers: 1,
                ..idle
            },
            Impact {
                operation: true,
                ..idle
            },
        ] {
            assert!(impact.needs_review(false));
        }
    }

    #[::core::prelude::v1::test]
    fn only_relevant_consequences_are_listed() {
        assert!(Impact::default().idle());
        let live = Impact {
            ssh: 1,
            ..Default::default()
        };
        assert_eq!(live.details(true), ["将断开 1 个 SSH 会话。"]);
        assert_eq!(live.details(false), ["Disconnect 1 SSH session."]);
        let monitors = Impact {
            monitors: 2,
            ..Default::default()
        };
        assert!(!monitors.idle());
        assert_eq!(monitors.details(true), ["将停止 2 项主机监控。"]);
        let mixed = Impact {
            local: 1,
            tunnels: 2,
            operation: true,
            pending: 4,
            dirty: true,
            transfers: 3,
            ..live
        };
        assert_eq!(mixed.details(true).len(), 7);
        assert!(
            mixed
                .details(false)
                .iter()
                .any(|line| line == "Cancel 4 connections in progress.")
        );
        assert!(mixed.details(false)[0].starts_with("Unsaved"));
        assert!(
            !Impact {
                operation: true,
                ..Default::default()
            }
            .idle()
        );
    }
    #[::core::prelude::v1::test]
    fn close_is_opt_in_and_never_repeats() {
        assert_eq!(choice("enter", false, false, false), Choice::Stay);
        assert_eq!(choice("right", false, false, false), Choice::Select(true));
        assert_eq!(choice("tab", true, false, false), Choice::Select(false));
        assert_eq!(choice("enter", true, false, false), Choice::Accept);
        assert_eq!(choice("enter", true, true, false), Choice::Ignore);
        assert_eq!(choice("enter", true, false, true), Choice::Ignore);
        assert_eq!(choice("escape", true, false, true), Choice::Stay);
    }
}
