//! Compact session tabs and actions. A tab owns its label and live panes, never credentials.
use super::*;
use crate::workspace::TabDrag;
use gpui_kit::rgb as raw;
pub(super) use termferry_icons::glyph as mark;

pub(super) enum Closed {
    Local,
    Saved(String),
}
pub(super) struct Menu {
    index: usize,
    x: Pixels,
    selected: usize,
}
#[derive(Clone, Copy)]
enum Action {
    Duplicate,
    Rename,
    Columns,
    Rows,
    Separate,
    Files,
    Close,
    Reopen,
}

#[derive(Clone, Copy)]
pub(super) struct Tone {
    pub bg: Rgba,
    pub surface: Rgba,
    pub muted: Rgba,
    pub fg: Rgba,
    pub selected: Rgba,
    pub hover: Rgba,
}

fn tint(a: u32, b: u32, p: u32) -> Rgba {
    let part =
        |shift: u32| ((((a >> shift) & 255) * (100 - p) + ((b >> shift) & 255) * p) / 100) << shift;
    raw(part(16) | part(8) | part(0))
}
impl Tone {
    fn app() -> Self {
        Self {
            bg: rgb(0x151821),
            surface: rgb(SIDE),
            muted: rgb(TEXT),
            fg: rgb(TEXT),
            selected: rgb(RAISED),
            hover: rgb(0x32384d),
        }
    }
    pub fn terminal(name: &str) -> Self {
        let (bg, fg, _) = termferry_model::terminal_palette(name);
        let ink = if ((bg >> 16) * 299 + ((bg >> 8) & 255) * 587 + (bg & 255) * 114) > 137000 {
            0
        } else {
            0xffffff
        };
        Self {
            bg: raw(bg),
            surface: tint(bg, ink, 4),
            muted: tint(bg, ink, 64),
            fg: raw(fg),
            selected: tint(bg, fg, 20),
            hover: tint(bg, ink, 11),
        }
    }
}
pub(super) fn tip(label: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let label = label.into();
    move |_, cx| {
        cx.new(|_| component::tooltip::Tooltip::new(label.clone()))
            .into()
    }
}
pub(super) fn control(
    id: impl Into<ElementId>,
    name: I,
    label: impl Into<SharedString>,
    tone: Tone,
    selected: bool,
) -> Stateful<Div> {
    let label = label.into();
    row()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .cursor_pointer()
        .justify_center()
        .size(px(31.))
        .flex_shrink_0()
        .rounded(px(10.))
        .when(selected, |e| e.bg(tone.selected))
        .hover(move |s| s.bg(tone.hover))
        .active(move |s| s.bg(tone.selected).relative().top(px(1.)).opacity(0.85))
        .child(mark(name, if selected { tone.fg } else { tone.muted }, 17.))
        .tooltip(tip(label))
}

const CAPTION_WIDTH: f32 = 42.;
pub(super) const HEADER_HEIGHT: f32 = 51.;

fn caption_width(w: &Window) -> f32 {
    if cfg!(windows) && !w.is_fullscreen() {
        CAPTION_WIDTH * 3.
    } else {
        0.
    }
}

// Native non-client hit testing handles Snap Layouts, double clicks and WM_CLOSE.
// Setting a separate on_click would bypass the window's quit guard.
fn with_caption(bar: Div, w: &Window, tone: Tone, zh: bool) -> Div {
    use component::{Icon, IconName, Sizable};
    if caption_width(w) == 0. {
        return bar;
    }
    let (zoom, label) = if w.is_maximized() {
        (IconName::WindowRestore, tr(zh, "还原", "Restore"))
    } else {
        (IconName::WindowMaximize, tr(zh, "最大化", "Maximize"))
    };
    let mut group = row().h_full().gap_0().flex_shrink_0();
    for (id, area, icon, label) in [
        (
            "window-min",
            WindowControlArea::Min,
            IconName::WindowMinimize,
            tr(zh, "最小化", "Minimize"),
        ),
        ("window-max", WindowControlArea::Max, zoom, label),
        (
            "window-close",
            WindowControlArea::Close,
            IconName::WindowClose,
            tr(zh, "关闭窗口", "Close window"),
        ),
    ] {
        let close = matches!(area, WindowControlArea::Close);
        group = group.child(
            row()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .window_control_area(area)
                .w(px(CAPTION_WIDTH))
                .h_full()
                .justify_center()
                .text_color(tone.muted)
                .hover(move |el| {
                    el.bg(if close { raw(0xc42b1c) } else { tone.hover })
                        .text_color(if close { raw(0xffffff) } else { tone.fg })
                })
                .active(move |el| el.bg(if close { raw(0xac2418) } else { tone.selected }))
                .child(Icon::new(icon).small()),
        );
    }
    bar.pr_0().child(group)
}

fn drag_region() -> Div {
    div()
        .window_control_area(WindowControlArea::Drag)
        .h_full()
        .min_w(px(32.))
        .flex_1()
}

pub(super) fn startup_bar(w: &Window) -> Div {
    with_caption(
        row().w_full().h(px(HEADER_HEIGHT)).child(drag_region()),
        w,
        Tone::app(),
        true,
    )
}

// Leave room for navigation, the add button, a draggable strip and the
// widest tool group. The tab scroller can shrink even at minimum window size.
fn tab_layout(available: f32, count: usize, terminal: bool) -> (f32, bool) {
    let budget = available - if terminal { 550. } else { 360. };
    let width = ((budget - 24.) / count.max(1) as f32 - 5.).clamp(116., 180.);
    (
        width,
        count > 1 && count as f32 * (width + 5.) + 24. > budget + 0.1,
    )
}

fn moved(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

impl Desktop {
    fn reorder(&mut self, from: usize, to: usize, cx: &mut Cx) {
        if from == to || from.max(to) >= self.tabs.len() {
            return;
        }
        // Keep pane indices stable even when handshakes completed out of order.
        let mut indices: Vec<_> = (0..self.tabs.len()).collect();
        indices.sort_unstable_by_key(|i| self.tabs[*i].order);
        let slots = indices
            .iter()
            .map(|i| self.tabs[*i].order)
            .collect::<Vec<_>>();
        let a = indices.iter().position(|i| *i == from).unwrap();
        let b = indices.iter().position(|i| *i == to).unwrap();
        for (index, tab) in indices.into_iter().enumerate() {
            self.tabs[tab].order = slots[moved(index, a, b)];
        }
        self.scroll_tab(View::Terminal(from));
        cx.notify();
    }
    fn show_menu(&mut self, i: usize, x: Pixels, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        self.renaming = None;
        self.host_menu = None;
        self.tab_menu = Some(Menu {
            index: i,
            x,
            selected: 0,
        });
        w.focus(&self.root, cx);
        cx.notify()
    }
    fn menu_actions(&self, i: usize) -> Vec<(Action, I, &'static str)> {
        let tab = &self.tabs[i];
        let mut list = vec![
            (
                Action::Duplicate,
                I::Copy,
                self.t("复制会话", "Duplicate session"),
            ),
            (
                Action::Rename,
                I::Pencil,
                self.t("重命名标签", "Rename tab"),
            ),
            (
                Action::Columns,
                I::Columns2,
                self.t("左右分屏", "Split left and right"),
            ),
            (
                Action::Rows,
                I::Rows2,
                self.t("上下分屏", "Split top and bottom"),
            ),
        ];
        if tab.panes.len() > 1 {
            list.push((
                Action::Separate,
                I::PanelRightOpen,
                self.t("分离到新标签", "Move pane to new tab"),
            ))
        }
        if tab.panes[tab.active]
            .remote
            .as_ref()
            .is_some_and(|(id, _, _)| !id.is_empty())
        {
            list.push((
                Action::Files,
                I::FolderOpen,
                self.t("浏览远程文件", "Browse remote files"),
            ));
        }
        if !self.closed.is_empty() {
            list.push((
                Action::Reopen,
                I::RotateCw,
                self.t("重新打开上个会话", "Reopen last session"),
            ))
        }
        list.push((Action::Close, I::X, self.t("关闭标签", "Close tab")));
        list
    }
    pub(super) fn menu_key(&mut self, key: &str, w: &mut Window, cx: &mut Cx) -> bool {
        let Some(menu) = &self.tab_menu else {
            return false;
        };
        let list = self.menu_actions(menu.index);
        let i = menu.index;
        let k = menu.selected;
        match key {
            "escape" => {
                self.tab_menu = None;
                self.restore_focus(w, cx);
            }
            "up" | "down" => {
                self.tab_menu.as_mut().unwrap().selected =
                    (k + if key == "up" { list.len() - 1 } else { 1 }) % list.len()
            }
            "enter" => self.run_tab_action(i, list[k].0, w, cx),
            _ => return false,
        }
        cx.notify();
        true
    }
    pub(super) fn session_menu(&self, m: &Menu, w: &Window, cx: &Cx) -> Div {
        let i = m.index;
        let mut menu = col()
            .id("tab-popover")
            .w(px(234.))
            .p(px(6.))
            .gap(px(2.))
            .bg(rgb(SIDE))
            .border_1()
            .border_color(rgb(RAISED))
            .rounded(px(15.))
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, w, cx| {
                this.tab_menu = None;
                this.restore_focus(w, cx);
                cx.notify()
            }));
        for (n, (action, icon, label)) in self.menu_actions(i).into_iter().enumerate() {
            if matches!(action, Action::Close | Action::Columns) {
                menu = menu.child(div().h(px(1.)).bg(rgb(RAISED)).mx_2().my_1())
            }
            menu = menu.child(
                row()
                    .id(("session-action", n))
                    .h(px(33.))
                    .px_3()
                    .gap_3()
                    .rounded(px(10.))
                    .cursor_pointer()
                    .when(n == m.selected, |e| e.bg(rgb(RAISED)))
                    .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                        if *on && let Some(m) = &mut this.tab_menu {
                            m.selected = n;
                            cx.notify()
                        }
                    }))
                    .child(glyph(
                        icon,
                        16.,
                        if matches!(action, Action::Close) {
                            0xff9ca6
                        } else {
                            TEXT
                        },
                    ))
                    .child(label)
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.run_tab_action(i, action, w, cx)),
                    ),
            );
        }
        div().absolute().inset_0().occlude().child(
            div()
                .absolute()
                .left(
                    (m.x - px(22.))
                        .max(px(8.))
                        .min(w.viewport_size().width - px(244.)),
                )
                .top(px(46.))
                .child(menu.with_animation("tab-open", enter(125), |el, p| {
                    el.relative().top(px(-5. * (1. - p))).opacity(p)
                })),
        )
    }
    fn run_tab_action(&mut self, i: usize, action: Action, w: &mut Window, cx: &mut Cx) {
        self.tab_menu = None;
        self.restore_focus(w, cx);
        let k = self.tabs[i].active;
        match action {
            Action::Duplicate => self.duplicate(i, k, Placement::New, w, cx),
            Action::Rename => self.begin_rename(i, w, cx),
            Action::Close => self.request_close(i, None, w, cx),
            Action::Columns | Action::Rows => {
                self.select(View::Terminal(i), w, cx);
                self.preview(matches!(action, Action::Rows), w, cx)
            }
            Action::Files => self.session_files(i, w, cx),
            Action::Separate => self.separate(i, w, cx),
            Action::Reopen => self.reopen(w, cx),
        }
        cx.notify();
    }
    pub(super) fn reopen(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        while let Some(closed) = self.closed.pop() {
            match closed {
                Closed::Local => return self.spawn_local(Placement::New, w, cx),
                Closed::Saved(id)
                    if self
                        .records
                        .iter()
                        .any(|r| r.id == id && matches!(r.data, Data::Host(_))) =>
                {
                    return self.connect_id(&id, Placement::New, w, cx);
                }
                _ => {}
            }
        }
    }
    fn begin_rename(&mut self, i: usize, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        self.select(View::Terminal(i), w, cx);
        self.renaming = Some(i);
        let name = self.tabs[i].base_label(self.prefs.zh).to_owned();
        self.rename.update(cx, |s, cx| {
            s.set_value(name, w, cx);
            s.focus(w, cx);
            s.select_all(w, cx);
        });
        cx.notify()
    }
    pub(super) fn finish_rename(&mut self, focus: bool, w: &mut Window, cx: &mut Cx) {
        if let Some(index) = self.renaming.take()
            && let Some(tab) = self.tabs.get_mut(index)
        {
            let text = self.rename.read(cx).value();
            let value: String = text
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(96)
                .collect();
            tab.alias = (!value.is_empty()).then_some(value);
            if focus {
                self.restore_focus(w, cx)
            }
            cx.notify();
        }
    }

    pub(super) fn top(&self, w: &Window, cx: &Cx) -> Div {
        let terminal = matches!(self.view, View::Terminal(_));
        let tone = if let View::Terminal(i) = self.view {
            self.tone(i)
        } else {
            Tone::app()
        };
        let left = if cfg!(target_os = "macos") && !w.is_fullscreen() {
            83.
        } else {
            12.
        };
        if self.settings.is_some() {
            let tone = Tone::app();
            let bar = row()
                .w_full()
                .h(px(HEADER_HEIGHT))
                .flex_shrink_0()
                .pl(px(left))
                .bg(tone.bg)
                .child(
                    control(
                        "settings-back",
                        I::ArrowLeft,
                        self.t("返回 · Esc", "Back · Esc"),
                        tone,
                        false,
                    )
                    .on_click(cx.listener(|this, _, w, cx| {
                        if let Some(settings) = &this.settings {
                            settings.update(cx, |s, cx| s.close(w, cx));
                        }
                    })),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(self.t("设置", "Settings")),
                )
                .child(drag_region());
            return with_caption(bar, w, tone, self.prefs.zh);
        }
        let views = self.tab_views();
        let count = views.len() + usize::from(self.view == View::Launcher);
        let available = f32::from(w.viewport_size().width) - left - caption_width(w);
        let (width, crowded) = tab_layout(available, count, terminal);
        let mut tabs = row()
            .id("tabs")
            .track_scroll(&self.tab_scroll)
            .min_w_0()
            .overflow_x_scroll()
            .gap(px(5.));
        for view in views {
            if let View::Browser(id) = view {
                let Some(b) = self.browsers.iter().find(|b| b.id == id) else {
                    continue;
                };
                let selected = self.view == view;
                let label = b
                    .location
                    .as_ref()
                    .and_then(|url| url.host_str())
                    .or_else(|| {
                        self.records
                            .iter()
                            .find(|r| r.id == b.host)
                            .map(|r| r.label())
                    })
                    .unwrap_or_else(|| self.t("浏览器", "Browser"))
                    .to_owned();
                tabs = tabs.child(
                    row()
                        .id(("browser-tab", id))
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .h(px(30.))
                        .w(px(width))
                        .px_2()
                        .gap(px(6.))
                        .rounded(px(10.))
                        .flex_shrink_0()
                        .cursor_pointer()
                        .bg(if selected {
                            tone.selected
                        } else {
                            tone.surface
                        })
                        .text_color(if selected { tone.fg } else { tone.muted })
                        .hover(move |s| s.bg(if selected { tone.selected } else { tone.hover }))
                        .on_mouse_down(
                            MouseButton::Middle,
                            cx.listener(move |s, _, w, cx| s.close_browser(id, w, cx)),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| s.select(view, w, cx)))
                        .child(glyph(
                            I::Globe,
                            16.,
                            if b.link.is_some() { MINT } else { ACCENT },
                        ))
                        .child(div().min_w_0().flex_1().truncate().child(label))
                        .child(
                            control(
                                ("close-browser", id),
                                I::X,
                                self.t("关闭浏览器", "Close browser"),
                                tone,
                                false,
                            )
                            .size(px(21.))
                            .rounded(px(7.))
                            .on_click(cx.listener(
                                move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    s.close_browser(id, w, cx)
                                },
                            )),
                        ),
                );
                continue;
            }
            if let View::Connecting(id) = view {
                let Some(p) = self.attempt(id) else { continue };
                let selected = self.view == view;
                let label = p.host.display_name().to_owned();
                let (status, color) = if p.error.is_some() {
                    (self.t("连接失败", "Connection failed"), 0xff8c9b)
                } else if p.waiting_for_input() {
                    (self.t("等待确认", "Needs input"), AMBER)
                } else {
                    (self.t("正在连接", "Connecting"), ACCENT)
                };
                let title = format!("{label} · {status}");
                tabs = tabs.child(
                    row()
                        .id(("attempt", id))
                        .role(Role::Button)
                        .aria_label(title.clone())
                        .h(px(30.))
                        .w(px(width))
                        .px(px(6.))
                        .gap(px(6.))
                        .rounded(px(10.))
                        .flex_shrink_0()
                        .cursor_pointer()
                        .bg(if selected {
                            tone.selected
                        } else {
                            tone.surface
                        })
                        .text_color(if selected { tone.fg } else { tone.muted })
                        .hover(move |s| s.bg(if selected { tone.selected } else { tone.hover }))
                        .tooltip(tip(title))
                        .on_mouse_down(
                            MouseButton::Middle,
                            cx.listener(move |this, _, w, cx| this.cancel_attempt(id, w, cx)),
                        )
                        .on_click(cx.listener(move |this, _, w, cx| this.select(view, w, cx)))
                        .child(
                            row()
                                .size(px(20.))
                                .relative()
                                .flex_shrink_0()
                                .child(termferry_icons::badge(&self.os_for(&p.host), 19.))
                                .child(
                                    div()
                                        .absolute()
                                        .right(px(-2.))
                                        .bottom(px(-2.))
                                        .size(px(10.))
                                        .rounded_full()
                                        .bg(rgb(color))
                                        .border_2()
                                        .border_color(tone.bg),
                                ),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(label))
                        .child(
                            control(
                                ("stop-attempt", id),
                                I::X,
                                if p.error.is_some() {
                                    self.t("关闭", "Close")
                                } else {
                                    self.t("取消连接", "Cancel connection")
                                },
                                tone,
                                false,
                            )
                            .size(px(21.))
                            .rounded(px(7.))
                            .on_click(cx.listener(
                                move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.cancel_attempt(id, w, cx)
                                },
                            )),
                        ),
                );
                continue;
            }
            let View::Terminal(i) = view else { continue };
            let tab = &self.tabs[i];
            let name = tab.label(self.prefs.zh);
            let selected = self.view == View::Terminal(i);
            let pane = &tab.panes[tab.active];
            let active_color = if pane.term.read(cx).exited() {
                rgb(AMBER)
            } else {
                tone.fg
            };
            let color = if selected { active_color } else { tone.muted };
            let os = if let Some((_, h, _)) = &pane.remote {
                let slug = self.os_for(h);
                if terminal {
                    termferry_icons::symbol(&slug, 19., color).into_any_element()
                } else {
                    termferry_icons::badge(&slug, 20.).into_any_element()
                }
            } else {
                mark(I::SquareTerminal, color, 17.).into_any_element()
            };
            let editing = self.renaming == Some(i);
            let mut item = row()
                .id(("workspace", i))
                .group("session-tab")
                .h(px(30.))
                .px(px(6.))
                .gap(px(6.))
                .w(px(width
                    + if selected {
                        if crowded { 12. } else { 18. }
                    } else {
                        0.
                    }))
                .rounded(px(10.))
                .flex_shrink_0()
                .bg(if selected {
                    tone.selected
                } else {
                    tone.surface
                })
                .text_color(color);
            if editing {
                tabs = tabs.child(item.child(Input::new(&self.rename).appearance(false)));
                continue;
            }
            item = item
                .cursor_pointer()
                .hover(move |s| s.bg(if selected { tone.selected } else { tone.hover }))
                .tooltip(tip(name.clone()))
                .on_drag(TabDrag(i, name.clone()), |drag, _, _, cx| {
                    cx.new(|_| drag.clone())
                })
                .on_drop(
                    cx.listener(move |this, drag: &TabDrag, _, cx| this.reorder(drag.0, i, cx)),
                )
                .drag_over::<TabDrag>(move |el, _, _, _| {
                    el.bg(tone.selected).border_l_2().border_color(tone.fg)
                })
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                        this.show_menu(i, e.position.x, w, cx)
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, w, cx| this.request_close(i, None, w, cx)),
                )
                .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                    if e.click_count() == 2 {
                        this.begin_rename(i, w, cx)
                    } else if !selected {
                        this.select(View::Terminal(i), w, cx)
                    } else {
                        this.restore_focus(w, cx)
                    }
                }))
                .child(
                    row()
                        .relative()
                        .justify_center()
                        .size(px(21.))
                        .flex_shrink_0()
                        .when(!selected, |el| {
                            el.child(
                                div()
                                    .group_hover("session-tab", |s| s.invisible())
                                    .child(os),
                            )
                        })
                        .child(
                            row()
                                .id(("close", i))
                                .absolute()
                                .inset_0()
                                .justify_center()
                                .rounded(px(7.))
                                .when(!selected, |el| {
                                    el.invisible().group_hover("session-tab", |s| s.visible())
                                })
                                .hover(move |s| s.bg(tone.hover))
                                .child(mark(I::X, color, 15.))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.request_close(i, None, w, cx)
                                })),
                        ),
                )
                .child(div().min_w_0().flex_1().truncate().child(name));
            if selected {
                item = item.child(
                    control(
                        ("tab-more", i),
                        I::Ellipsis,
                        self.t("会话操作", "Session actions"),
                        tone,
                        false,
                    )
                    .size(px(22.))
                    .rounded(px(7.))
                    .on_click(cx.listener(
                        move |this, e: &ClickEvent, w, cx| {
                            cx.stop_propagation();
                            this.show_menu(i, e.position().x, w, cx)
                        },
                    )),
                );
            }
            tabs = tabs.child(item);
        }
        if self.view == View::Launcher {
            tabs = tabs.child(
                row()
                    .id("new-tab")
                    .bg(tone.selected)
                    .h(px(30.))
                    .w(px(width + 24.))
                    .flex_shrink_0()
                    .rounded(px(10.))
                    .px_1()
                    .child(
                        control("close-new", I::X, self.t("返回", "Back"), tone, false)
                            .size(px(24.))
                            .on_click(cx.listener(|this, _, w, cx| this.leave_launcher(w, cx))),
                    )
                    .child(self.t("新标签页", "New tab")),
            );
        }
        let mut header = row()
            .w_full()
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .gap(px(5.))
            .pl(px(left))
            .pr(px(10.))
            .bg(tone.bg)
            .text_color(tone.muted)
            .text_size(px(14.))
            .child(
                row()
                    .id("vault")
                    .h(px(30.))
                    .rounded(px(10.))
                    .px(px(9.))
                    .flex_shrink_0()
                    .bg(if self.view == View::Vault {
                        tone.selected
                    } else {
                        tone.surface
                    })
                    .cursor_pointer()
                    .hover(move |s| s.bg(tone.hover))
                    .child(mark(I::Vault, tone.muted, 16.))
                    .child(self.t("连接管理", "Connections"))
                    .child(div().w(px(1.)).h(px(20.)).bg(tone.bg))
                    .child(
                        control(
                            "vault-menu",
                            I::ChevronDown,
                            self.t("主菜单", "Main menu"),
                            tone,
                            false,
                        )
                        .size(px(22.))
                        .on_click(cx.listener(|this, _, w, cx| {
                            cx.stop_propagation();
                            this.show_app_menu(w, cx)
                        })),
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.select(View::Vault, w, cx))),
            )
            .child(
                row()
                    .id("sftp")
                    .h(px(30.))
                    .rounded(px(10.))
                    .px(px(10.))
                    .flex_shrink_0()
                    .bg(if self.view == View::Files {
                        tone.selected
                    } else {
                        tone.surface
                    })
                    .cursor_pointer()
                    .hover(move |s| s.bg(tone.hover))
                    .child(mark(I::FolderOpen, tone.muted, 16.))
                    .child("SFTP")
                    .when(
                        self.view != View::Files && self.waiting_file_prompt().is_some(),
                        |el| el.child(div().size(px(7.)).rounded_full().bg(rgb(AMBER))),
                    )
                    .tooltip(tip(self.t("文件传输", "File transfer")))
                    .on_click(cx.listener(|this, _, w, cx| {
                        if let View::Terminal(i) = this.view {
                            this.session_files(i, w, cx)
                        } else {
                            this.select(View::Files, w, cx)
                        }
                    })),
            )
            .when(count > 0, |e| {
                e.child(div().h(px(21.)).w(px(1.)).bg(tone.hover))
            })
            .child(tabs)
            .when(crowded, |el| {
                el.child(
                    control(
                        "prev-tab",
                        I::ChevronLeft,
                        self.t("上一标签页", "Previous tab"),
                        tone,
                        false,
                    )
                    .w(px(21.))
                    .on_click(cx.listener(|this, _, w, cx| this.cycle(true, w, cx))),
                )
                .child(
                    control(
                        "next-tab",
                        I::ChevronRight,
                        self.t("下一标签页", "Next tab"),
                        tone,
                        false,
                    )
                    .w(px(21.))
                    .on_click(cx.listener(|this, _, w, cx| this.cycle(false, w, cx))),
                )
            })
            .child(
                control(
                    "addtab",
                    I::Plus,
                    self.t("新标签页", "New tab"),
                    tone,
                    false,
                )
                .on_click(cx.listener(|this, _, w, cx| this.new_tab(w, cx))),
            )
            .child(drag_region());
        if let View::Terminal(i) = self.view {
            header = header.child(self.tools_bar(i, tone, cx));
        } else if self.view == View::Launcher && !self.closed.is_empty() {
            header = header.child(
                control(
                    "restore",
                    I::RotateCw,
                    self.t("重新打开上个会话", "Reopen last session"),
                    tone,
                    false,
                )
                .on_click(cx.listener(|this, _, w, cx| this.reopen(w, cx))),
            );
        }
        if !terminal {
            header = header.child(
                control(
                    "open-settings",
                    I::Settings,
                    self.t("设置与同步", "Preferences & sync"),
                    tone,
                    false,
                )
                .on_click(cx.listener(|this, _, w, cx| this.show_settings(w, cx))),
            );
        }
        with_caption(header, w, tone, self.prefs.zh)
    }
    // Network completion must not reshuffle tab positions or number shortcuts.
    pub(super) fn tab_views(&self) -> Vec<View> {
        let mut views = ordered_views(
            self.tabs.iter().map(|t| t.order),
            self.pending
                .iter()
                .filter(|p| p.file_panel().is_none())
                .map(|p| (p.order, p.attempt)),
        );
        for b in &self.browsers {
            if self.pending.iter().any(|p| p.browser() == Some(b.id)) {
                continue;
            }
            let at = views.partition_point(|v| match *v {
                View::Browser(id) => id < b.id,
                View::Connecting(id) => self.attempt(id).is_some_and(|p| p.order < b.id),
                View::Terminal(i) => self.tabs[i].order < b.id,
                _ => false,
            });
            views.insert(at, View::Browser(b.id));
        }
        views
    }
    pub(super) fn tab_view(&self, index: usize) -> Option<View> {
        self.tab_views().get(index).copied()
    }
    pub(super) fn scroll_tab(&self, view: View) {
        if let Some(i) = self.tab_views().iter().position(|v| *v == view) {
            self.tab_scroll.scroll_to_item(i)
        }
    }
    pub(super) fn cycle(&mut self, back: bool, w: &mut Window, cx: &mut Cx) {
        let tabs = self.tab_views();
        let n = tabs.len();
        if n == 0 {
            return;
        }
        let k = match tabs.iter().position(|v| *v == self.view) {
            Some(i) => (i + if back { n - 1 } else { 1 }) % n,
            None if back => n - 1,
            _ => 0,
        };
        self.select(tabs[k], w, cx)
    }
}

fn ordered_views(
    tabs: impl Iterator<Item = usize>,
    pending: impl Iterator<Item = (usize, usize)>,
) -> Vec<View> {
    let mut items = tabs
        .enumerate()
        .map(|(i, n)| (n, View::Terminal(i)))
        .chain(pending.map(|(order, id)| (order, View::Connecting(id))))
        .collect::<Vec<_>>();
    items.sort_unstable_by_key(|(n, _)| *n);
    items.into_iter().map(|(_, v)| v).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn caption_controls_reduce_tab_space_without_hiding_single_tab() {
        let min = 890. - 12. - 3. * CAPTION_WIDTH;
        assert!(!tab_layout(min, 1, true).1);
        assert!(tab_layout(min, 2, true).1);
        let normal = 1280. - 12.;
        assert!(!tab_layout(normal, 5, true).1);
        assert!(tab_layout(normal - 3. * CAPTION_WIDTH, 5, true).1);
        assert_eq!(tab_layout(min, 30, false), (116., true));
    }

    #[::core::prelude::v1::test]
    fn slow_connections_keep_their_slot_after_out_of_order_completion() {
        let views = |tabs: &[usize], pending: &[usize]| {
            ordered_views(tabs.iter().copied(), pending.iter().map(|&id| (id, id)))
        };
        use View::*;
        assert!(
            ordered_views([2, 3].into_iter(), [(1, 4)].into_iter())
                == [Connecting(4), Terminal(0), Terminal(1)]
        );
        assert!(views(&[2], &[1, 3]) == [Connecting(1), Terminal(0), Connecting(3)]);
        assert!(views(&[2, 3, 1], &[]) == [Terminal(2), Terminal(0), Terminal(1)]);
        assert!(views(&[3], &[1]) == [Connecting(1), Terminal(0)]);
    }
    #[::core::prelude::v1::test]
    fn reordering_preserves_selected_session() {
        for a in 0..6 {
            for b in 0..6 {
                let mut order: Vec<_> = (0..6).collect();
                let item = order.remove(a);
                order.insert(b, item);
                for i in 0..6 {
                    assert_eq!(order[moved(i, a, b)], i)
                }
            }
        }
    }
}
