//! Terminal tools share the active pane's colour scheme.
use super::*;
use crate::chrome::{Tone, control, mark};
use termferry_model::{TERMINAL_THEMES, terminal_palette};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tool {
    Find,
    Snippets,
    Themes,
    Directory,
    Monitor,
}

impl Desktop {
    pub(super) fn tone(&self, i: usize) -> Tone {
        let tab = &self.tabs[i];
        Tone::terminal(tab.panes[tab.active].scheme(&self.prefs.theme))
    }

    pub(super) fn tools_bar(&self, i: usize, t: Tone, cx: &Cx) -> Div {
        let split = self.tabs[i].panes.len() > 1;
        row()
            .gap(px(3.))
            .flex_shrink_0()
            .when(self.active_ssh(cx).is_some(), |e| {
                let mac = cfg!(target_os = "macos");
                let files = self.t("远端文件", "Remote files");
                let stats = self.t(
                    "资源监控 · Linux 只读采样",
                    "Resources · Linux read-only probe",
                );
                e.child(
                    control(
                        "remote-files",
                        I::FolderOpen,
                        format!("{files}   {}", if mac { "⌘⇧E" } else { "Ctrl Shift E" }),
                        t,
                        self.tool == Some(Tool::Directory),
                    )
                    .on_click(
                        cx.listener(|this, _, w, cx| this.toggle_tool(Tool::Directory, w, cx)),
                    ),
                )
                .child(
                    control(
                        "remote-monitor",
                        I::ChartPie,
                        format!("{stats}   {}", if mac { "⌘⇧M" } else { "Ctrl Shift M" }),
                        t,
                        self.tool == Some(Tool::Monitor),
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_tool(Tool::Monitor, w, cx))),
                )
                .child(div().h(px(16.)).mx(px(3.)).w(px(1.)).bg(t.hover))
            })
            .child(
                control(
                    "find",
                    I::Search,
                    self.t("查找终端内容", "Find in terminal"),
                    t,
                    self.tool == Some(Tool::Find),
                )
                .on_click(cx.listener(|this, _, w, cx| this.toggle_tool(Tool::Find, w, cx))),
            )
            .child(div().h(px(16.)).mx(px(3.)).w(px(1.)).bg(t.hover))
            .child(
                control(
                    "cols",
                    I::Columns2,
                    self.t("左右分屏", "Split left and right"),
                    t,
                    self.pane_preview == Some(false),
                )
                .on_click(cx.listener(|this, _, w, cx| this.preview(false, w, cx))),
            )
            .child(
                control(
                    "rows",
                    I::Rows2,
                    self.t("上下分屏", "Split top and bottom"),
                    t,
                    self.pane_preview == Some(true),
                )
                .on_click(cx.listener(|this, _, w, cx| this.preview(true, w, cx))),
            )
            .when(split, |e| {
                e.child(
                    control(
                        "zoom-pane",
                        if self.zoomed {
                            I::Minimize
                        } else {
                            I::Maximize
                        },
                        if self.zoomed {
                            self.t("还原分屏", "Restore panes")
                        } else {
                            self.t("独显当前分屏", "Maximize pane")
                        },
                        t,
                        self.zoomed,
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.zoom(w, cx))),
                )
            })
            .child(
                control(
                    "side-tools",
                    if self.tool.is_none() {
                        I::PanelRight
                    } else {
                        I::PanelRightClose
                    },
                    self.t("会话工具", "Session tools"),
                    t,
                    matches!(self.tool, Some(Tool::Snippets | Tool::Themes)),
                )
                .on_click(cx.listener(|this, _, w, cx| {
                    if this.tool.is_some() {
                        this.hide_tool(w, cx)
                    } else {
                        this.toggle_tool(Tool::Find, w, cx)
                    }
                })),
            )
    }
    pub(super) fn hide_tool(&mut self, w: &mut Window, cx: &mut Cx) {
        self.tool = None;
        self.session_panel = None;
        self.no_match = false;
        self.restore_focus(w, cx);
        cx.notify()
    }
    pub(super) fn toggle_tool(&mut self, tool: Tool, w: &mut Window, cx: &mut Cx) {
        if self.tool == Some(tool) {
            return self.hide_tool(w, cx);
        }
        self.tool = Some(tool);
        self.sync_panel(w, cx);
        self.pane_preview = None;
        self.no_match = false;
        match tool {
            Tool::Find => self.find.update(cx, |s, cx| {
                s.focus(w, cx);
                s.select_all(w, cx)
            }),
            Tool::Snippets => self.snippet_filter.update(cx, |s, cx| {
                s.focus(w, cx);
                s.select_all(w, cx)
            }),
            Tool::Directory | Tool::Monitor | Tool::Themes => self.restore_focus(w, cx),
        }
        cx.notify()
    }

    pub(super) fn tool_panel(&self, i: usize, tool: Tool, cx: &Cx) -> Div {
        let t = self.tone(i);
        let tab = &self.tabs[i];
        let current = &tab.panes[tab.active];
        let mut navigation = row().gap_1().flex_shrink_0();
        for (idx, (name, section, text)) in [
            (I::Search, Tool::Find, self.t("查找", "Find")),
            (I::Braces, Tool::Snippets, self.t("命令片段", "Snippets")),
            (
                I::Palette,
                Tool::Themes,
                self.t("会话主题", "Session theme"),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            navigation = navigation.child(
                control(("side", idx), name, text, t, tool == section).on_click(cx.listener(
                    move |this, _, w, cx| {
                        if this.tool != Some(section) {
                            this.toggle_tool(section, w, cx)
                        }
                    },
                )),
            );
        }
        let mut panel = col()
            .w(px(300.))
            .h_full()
            .flex_shrink_0()
            .gap(px(14.))
            .p(px(10.))
            .rounded(px(15.))
            .bg(t.surface)
            .text_color(t.muted)
            .child(
                navigation.child(div().flex_1()).child(
                    control("tool-x", I::X, self.t("关闭", "Close"), t, false)
                        .on_click(cx.listener(|this, _, w, cx| this.hide_tool(w, cx))),
                ),
            );
        let field = |input: &Field| {
            row()
                .h(px(34.))
                .flex_shrink_0()
                .gap_1()
                .pl_2()
                .rounded(px(11.))
                .bg(t.hover)
                .child(mark(I::Search, t.fg, 17.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(input).appearance(false).cleanable(true)),
                )
        };
        let mut content = col()
            .id(("side-scroll", tool as usize))
            .flex_1()
            .overflow_y_scroll()
            .gap_2();
        match tool {
            Tool::Monitor | Tool::Directory => {
                return self.render_session_panel(current, cx);
            }
            Tool::Find => {
                panel = panel
                    .child(
                        field(&self.find)
                            .child(
                                control(
                                    "prev",
                                    I::ChevronUp,
                                    self.t("上一个 · Shift Enter", "Previous · Shift Enter"),
                                    t,
                                    false,
                                )
                                .size(px(24.))
                                .on_click(cx.listener(|this, _, _, cx| this.find_next(true, cx))),
                            )
                            .child(
                                control(
                                    "next",
                                    I::ChevronDown,
                                    self.t("下一个 · Enter", "Next · Enter"),
                                    t,
                                    false,
                                )
                                .size(px(24.))
                                .on_click(cx.listener(|this, _, _, cx| this.find_next(false, cx))),
                            ),
                    )
                    .when(self.no_match, |e| {
                        e.child(
                            div()
                                .text_sm()
                                .text_color(rgb(AMBER))
                                .child(self.t("无匹配", "No matches")),
                        )
                    });
                content = content.child(div().h(px(1.)).bg(t.hover));
                for (idx, (icon, label)) in [
                    (I::Copy, self.t("复制选中内容", "Copy selection")),
                    (I::SquareTerminal, self.t("清屏", "Clear terminal")),
                ]
                .into_iter()
                .enumerate()
                {
                    content = content.child(
                        row()
                            .id(("tool", idx))
                            .cursor_pointer()
                            .h(px(34.))
                            .px_2()
                            .rounded(px(10.))
                            .hover(move |s| s.bg(t.hover))
                            .child(mark(icon, t.muted, 16.))
                            .child(label)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                let tab = &this.tabs[i];
                                tab.panes[tab.active].term.update(cx, |term, cx| {
                                    if idx == 0 {
                                        term.copy_selection(cx)
                                    } else {
                                        term.clear_buffer(cx)
                                    }
                                });
                                this.restore_focus(w, cx)
                            })),
                    );
                }
            }
            Tool::Snippets => {
                panel = panel.child(field(&self.snippet_filter));
                let query = self.snippet_filter.read(cx).value().trim().to_lowercase();
                let mut rows: Vec<_> = self
                    .records
                    .iter()
                    .filter_map(|r| match &r.data {
                        Data::Snippet(s)
                            if s.label.to_lowercase().contains(&query)
                                || s.command.to_lowercase().contains(&query) =>
                        {
                            Some(s)
                        }
                        _ => None,
                    })
                    .collect();
                rows.sort_by_cached_key(|s| s.label.to_lowercase());
                if rows.is_empty() {
                    content = content.child(
                        div()
                            .text_sm()
                            .child(self.t("没有匹配的片段", "No matching snippets")),
                    );
                }
                for (k, s) in rows.into_iter().enumerate() {
                    let command = s.command.trim_end_matches(['\r', '\n']).to_owned();
                    content = content.child(
                        col()
                            .id(("snippet", k))
                            .p_2()
                            .gap_1()
                            .flex_shrink_0()
                            .rounded(px(11.))
                            .bg(t.bg)
                            .hover(move |el| el.bg(t.hover))
                            .cursor_pointer()
                            .child(div().truncate().text_color(t.fg).child(s.label.clone()))
                            .child(div().text_sm().truncate().child(command.clone()))
                            .tooltip(chrome::tip(
                                self.t("粘贴到当前终端", "Paste in active terminal"),
                            ))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                let tab = &this.tabs[i];
                                tab.panes[tab.active]
                                    .term
                                    .update(cx, |term, cx| term.paste(&command, cx));
                                this.restore_focus(w, cx);
                            })),
                    );
                }
                content = content.child(
                    row()
                        .id("edit-snippets")
                        .px_2()
                        .h(px(32.))
                        .cursor_pointer()
                        .rounded(px(10.))
                        .hover(move |e| e.bg(t.hover))
                        .child(mark(I::Pencil, t.muted, 16.))
                        .child(self.t("管理片段", "Manage snippets"))
                        .on_click(cx.listener(|this, _, w, cx| this.open(Page::Snippets, w, cx))),
                );
            }
            Tool::Themes => {
                panel = panel.child(
                    div()
                        .text_sm()
                        .child(self.t("仅应用于当前分屏", "This pane only")),
                );
                for (k, &(name, label)) in
                    std::iter::once(&("", self.t("恢复默认", "Use configured theme")))
                        .chain(TERMINAL_THEMES.iter())
                        .enumerate()
                {
                    let (bg, fg, _) = terminal_palette(if name.is_empty() {
                        current.configured(&self.prefs.theme)
                    } else {
                        name
                    });
                    content = content.child(
                        row()
                            .id(("scheme", k))
                            .flex_shrink_0()
                            .px_2()
                            .gap_3()
                            .h(px(39.))
                            .rounded(px(11.))
                            .cursor_pointer()
                            .hover(move |e| e.bg(t.hover))
                            .child(
                                div()
                                    .w(px(42.))
                                    .text_center()
                                    .rounded(px(7.))
                                    .bg(gpui_kit::rgb(bg))
                                    .text_color(gpui_kit::rgb(fg))
                                    .child("Aa"),
                            )
                            .child(div().flex_1().child(label))
                            .when(
                                current.override_theme.as_deref().unwrap_or_default() == name,
                                |e| e.child(mark(I::Check, t.fg, 15.)),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let tab = &mut this.tabs[i];
                                let pane = &mut tab.panes[tab.active];
                                pane.override_theme = (!name.is_empty()).then(|| name.to_owned());
                                pane.term.update(cx, |term, cx| {
                                    term.set_theme(pane.scheme(&this.prefs.theme), cx)
                                });
                                cx.notify();
                            })),
                    );
                }
            }
        }
        panel.child(content)
    }
}
