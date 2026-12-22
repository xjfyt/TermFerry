use super::*;

pub(crate) mod directory;
mod menu;
mod navigation;

#[derive(Default)]
pub(super) struct ViewState {
    fraction: Option<f32>,
    active: Option<Side>,
    host: Option<String>,
    search: [bool; 2],
    edit: Option<(Side, usize)>,
    menu: Option<menu::Menu>,
    history: [navigation::History; 2],
}

use gpui_kit::{assets::IconName as I, component::input::Input, prelude::FluentBuilder};
use std::{ops::Range, time::Duration};

const BG: u32 = 0x1c2031;
const PANEL: u32 = 0x282c3e;
const RAISED: u32 = 0x3c4256;
const TEXT: u32 = 0xffffff;
const MUTED: u32 = 0x969bb0;
const BLUE: u32 = 0x84b7ff;
const SELECTED: u32 = 0x32496c;
const PRIMARY: u32 = 0x2196f3;
const BORDER: u32 = 0x3c4256;
const AMBER: u32 = 0xf8bd7a;
const OK: u32 = 0x83ddc1;

fn col() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}
fn row() -> Div {
    div().flex().items_center().min_w_0().gap_2()
}
fn icon(name: I) -> AnyElement {
    tinted(name, TEXT, 16.)
}
fn tinted(name: I, color: u32, edge: f32) -> AnyElement {
    let image = svg()
        .path(name.path())
        .text_color(rgb(color))
        .size(px(edge))
        .flex_shrink_0();
    if name == I::LoaderCircle {
        return image
            .with_animation(
                "sftp-spinner",
                Animation::new(Duration::from_millis(840))
                    .repeat_synced()
                    .with_max_fps(30.),
                |svg, t| svg.with_transformation(Transformation::rotate(percentage(t))),
            )
            .into_any_element();
    }
    image.into_any_element()
}

// Transitions are keyed to the navigation state, not to progress frames or
// individual rows. GPUI applies the final state immediately for reduced motion.
fn enter(id: impl Into<ElementId>, content: Div) -> impl IntoElement {
    content.relative().with_animation(
        id,
        Animation::new(Duration::from_millis(170)).with_easing(|x| 1. - (1. - x).powi(3)),
        |el, t| el.opacity(t).top(px(5. * (1. - t))),
    )
}

fn emblem(name: I) -> Div {
    row()
        .size(px(54.))
        .justify_center()
        .rounded(px(16.))
        .bg(rgb(RAISED))
        .border_1()
        .border_color(rgb(BORDER))
        .child(tinted(name, BLUE, 25.))
}
fn hint(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| {
        cx.new(|_| component::tooltip::Tooltip::new(text.clone()))
            .into()
    }
}

fn button_base(
    id: impl Into<ElementId>,
    name: I,
    label: &'static str,
    color: u32,
) -> Stateful<Div> {
    row()
        .id(id)
        .flex_shrink_0()
        .justify_center()
        .gap(px(6.))
        .rounded(px(9.))
        .px_2()
        .h(px(32.))
        .text_color(rgb(color))
        .child(tinted(name, color, 16.))
        .when(!label.is_empty(), |s| s.child(label))
}

fn btn(id: impl Into<ElementId>, name: I, label: &'static str) -> Stateful<Div> {
    button_base(id, name, label, TEXT)
        .cursor_pointer()
        .hover(|s| s.bg(rgb(RAISED)))
        .active(|s| s.bg(rgb(SELECTED)).relative().top(px(1.)).opacity(0.84))
}

fn tool(id: &'static str, name: I, label: &'static str, compact: bool) -> Stateful<Div> {
    btn(id, name, if compact { "" } else { label }).when(compact, |s| s.tooltip(hint(label)))
}

fn primary(id: &'static str, name: I, label: &'static str, danger: bool) -> Stateful<Div> {
    let (bg, hover, active) = if danger {
        (0xbd4050, 0xce4658, 0x982e40)
    } else {
        (0x1672c4, 0x197bcf, 0x125eab)
    };
    // Solid buttons keep white text even when the light palette is active.
    button_base(id, name, label, 0xfdfdff)
        .cursor_pointer()
        .bg(rgb(bg))
        .hover(move |s| s.bg(rgb(hover)))
        .active(move |s| s.bg(rgb(active)))
}

fn muted() -> Div {
    div().text_color(rgb(MUTED)).text_size(px(12.)).truncate()
}

pub fn size(n: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut value = n as f64;
    let mut idx = 0;
    while value >= 1024. && idx < UNITS.len() - 1 {
        idx += 1;
        value /= 1024.;
    }
    if idx == 0 {
        format!("{n} B")
    } else {
        format!("{value:.1} {}", UNITS[idx])
    }
}

fn date_width(compact: bool) -> f32 {
    if compact { 58. } else { 112. }
}

fn modified(ns: u64) -> String {
    if ns == 0 {
        return "—".into();
    }
    chrono::DateTime::from_timestamp((ns / 1_000_000_000) as i64, 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

#[derive(Clone)]
pub(super) struct DragFile {
    pub(super) side: Side,
    pub(super) folder: String,
    pub(super) name: String,
    pub(super) serial: usize,
}
impl Render for DragFile {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .bg(rgb(RAISED))
            .border_1()
            .border_color(rgb(PRIMARY))
            .rounded_md()
            .shadow_md()
            .p_2()
            .text_color(rgb(TEXT))
            .child(icon(I::File))
            .child(self.name.clone())
    }
}

impl Files {
    pub(super) fn prepare_remote_view(&mut self, session: &Session) {
        self.view.menu = None;
        self.view.search[Side::Remote as usize] = false;
        self.view.active = Some(Side::Remote);
        // A saved host may have been edited and reconnected under the same ID.
        // Let observe_paths discard history from a different transport.
        if !self
            .session
            .as_ref()
            .is_some_and(|old| old.same_transport(session))
        {
            self.view.host = None;
        }
    }

    fn render_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.remote.filter.read(cx).value().to_lowercase();
        if !self.connecting
            && !self.view.search[Side::Remote as usize]
            && query.is_empty()
            && !self.hosts.is_empty()
        {
            return enter(
                "choose-remote",
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(emblem(I::Network))
                    .child(
                        primary(
                            "choose-host",
                            I::ChevronDown,
                            self.tr("选择主机", "Select host"),
                            false,
                        )
                        .on_click(
                            cx.listener(|this, _, w, cx| this.start_filter(Side::Remote, w, cx)),
                        ),
                    ),
            )
            .into_any_element();
        }
        let hosts = self
            .hosts
            .iter()
            .filter(|h| {
                h.address.to_lowercase().contains(&query) || h.label.to_lowercase().contains(&query)
            })
            .map(|h| {
                let id = h.id.clone();
                row()
                    .id(format!("host-{id}"))
                    .px_3()
                    .py_2()
                    .rounded(px(10.))
                    .gap_3()
                    .hover(|s| s.bg(rgb(PANEL)))
                    .active(|s| s.bg(rgb(SELECTED)).relative().top(px(1.)).opacity(0.84))
                    .cursor_pointer()
                    .child(termferry_icons::badge(&h.icon, 32.))
                    .child(
                        col()
                            .flex_1()
                            .child(div().truncate().child(h.label.clone()))
                            .child(muted().child(h.address.clone())),
                    )
                    .child(tinted(I::ChevronRight, MUTED, 16.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.connecting {
                            this.connecting = true;
                            this.remote.error = None;
                            cx.emit(Event::Connect(id.clone()));
                            cx.notify();
                        }
                    }))
            })
            .collect::<Vec<_>>();
        let mut panel = col().flex_1().p_3().gap_2();
        if self.connecting {
            panel = panel
                .items_center()
                .justify_center()
                .gap_3()
                .child(emblem(I::LoaderCircle))
                .child(self.tr("正在连接主机…", "Connecting to host…"));
        } else if hosts.is_empty() {
            panel = panel
                .items_center()
                .justify_center()
                .gap_3()
                .child(emblem(if self.hosts.is_empty() {
                    I::Network
                } else {
                    I::Search
                }))
                .child(if self.hosts.is_empty() {
                    self.tr(
                        "请先在连接管理中添加主机",
                        "Add a host in Connections first",
                    )
                } else {
                    self.tr("没有匹配的主机", "No matching hosts")
                });
        } else {
            panel = panel
                .child(
                    muted()
                        .px_3()
                        .child(self.tr("选择主机以浏览远端文件", "Select a host to browse files")),
                )
                .child(
                    col()
                        .id("host-list")
                        .gap_1()
                        .flex_1()
                        .overflow_y_scroll()
                        .children(hosts),
                );
        }
        enter(
            if self.connecting {
                "sftp-opening"
            } else {
                "sftp-choose"
            },
            panel,
        )
        .into_any_element()
    }

    fn render_entry(
        &self,
        side: Side,
        i: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pane = self.pane(side);
        let Some(entry) = pane.listing.entries.get(i) else {
            return div().into_any_element();
        };
        let name = entry.name.clone();
        let meta = entry.meta;
        let serial = pane.serial;
        let drag = DragFile {
            side,
            name: name.clone(),
            serial,
            folder: pane.listing.path.clone(),
        };
        let (shape, tint) = match meta.kind {
            Kind::Dir => (I::Folder, AMBER),
            Kind::File => (I::File, BLUE),
            Kind::Link => (I::ExternalLink, MUTED),
            Kind::Other => (I::Ban, MUTED),
        };
        let enabled = matches!(meta.kind, Kind::File | Kind::Dir);
        let amount = match meta.kind {
            Kind::File => size(meta.size),
            Kind::Link => self.tr("链接", "Link").into(),
            _ => "—".into(),
        };
        let timestamp = modified(meta.modified);
        let mode = meta
            .mode
            .map(|bits| format!("   ·   {:04o}", bits & 0o7777))
            .unwrap_or_default();
        let selected = pane.selected == Some(i);
        let detail_color = if selected { TEXT } else { MUTED };
        row()
            .id(("file", i))
            .group("file-row")
            .tooltip(hint(format!(
                "{name}   ·   {amount}   ·   {timestamp}{mode}"
            )))
            .w_full()
            .h(px(36.))
            .px_2()
            .rounded(px(9.))
            .when(selected, |s| {
                s.bg(rgb(SELECTED)).font_weight(FontWeight::MEDIUM)
            })
            .when(enabled, |s| {
                s.cursor_pointer()
                    .when(!selected, |s| s.hover(|s| s.bg(rgb(PANEL))))
                    .active(|s| s.bg(rgb(SELECTED)).relative().top(px(1.)).opacity(0.84))
                    .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
                    .external_drag_payload(self.payload(cx))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                            if this.pane(side).serial == serial {
                                cx.stop_propagation();
                                this.open_menu(side, Some(i), e.position, w, cx);
                            }
                        }),
                    )
                    .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                        if this.pane(side).serial != serial {
                            return;
                        }
                        this.prompt = None;
                        this.view.active = Some(side);
                        this.pane_mut(side).selected = Some(i);
                        if e.click_count() >= 2 {
                            this.activate(side, i, w, cx)
                        }
                        cx.notify();
                    }))
            })
            .child(tinted(shape, tint, 16.))
            .child(div().min_w_0().flex_1().truncate().child(name))
            .child(
                muted()
                    .text_color(rgb(detail_color))
                    .w(px(78.))
                    .text_right()
                    .child(amount),
            )
            .child(
                muted()
                    .text_color(rgb(detail_color))
                    .w(px(date_width(compact)))
                    .text_right()
                    .child(if compact {
                        timestamp
                            .split_once(' ')
                            .map(|(date, _)| date.to_owned())
                            .unwrap_or(timestamp)
                    } else {
                        timestamp
                    }),
            )
            .child(div().w(px(24.)).flex_shrink_0().when(enabled, |cell| {
                cell.child(
                    tool(
                        "file-options",
                        I::Ellipsis,
                        self.tr("文件操作", "File actions"),
                        true,
                    )
                    .size(px(24.))
                    .when(!selected, |button| {
                        button
                            .opacity(0.)
                            .group_hover("file-row", |s| s.opacity(1.))
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(
                        move |this, e: &ClickEvent, w, cx| {
                            cx.stop_propagation();
                            if this.pane(side).serial == serial {
                                this.open_menu(side, Some(i), e.position(), w, cx);
                            }
                        },
                    )),
                )
            }))
            .into_any_element()
    }

    fn render_list(&self, side: Side, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.pane(side);
        let filter = pane.filter.read(cx).value().to_lowercase();
        let entries = &pane.listing.entries;
        let mut matches = entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                ((self.show_hidden || !e.hidden)
                    && (filter.is_empty() || e.name.to_lowercase().contains(&filter)))
                .then_some(i)
            })
            .collect::<Vec<_>>();
        if pane.sort != Sort::Name {
            matches.sort_by_key(|&i| {
                let meta = entries[i].meta;
                if pane.sort == Sort::Modified {
                    meta.modified
                } else {
                    meta.size
                }
            });
        }
        if pane.reverse {
            matches.reverse();
        }
        let count = matches.len();
        let mut headings = row()
            .px_3()
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .mb_1()
            .border_b_1()
            .border_color(rgb(BORDER))
            .h(px(31.))
            .flex_shrink_0();
        for (sort, name, width) in [
            (Sort::Name, self.tr("名称", "Name"), 0.),
            (Sort::Size, self.tr("大小", "Size"), 78.),
            (
                Sort::Modified,
                if compact {
                    self.tr("日期", "Date")
                } else {
                    self.tr("修改时间", "Modified")
                },
                date_width(compact),
            ),
        ] {
            let heading = row()
                .id(("sort", sort as usize))
                .h(px(26.))
                .rounded(px(7.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(RAISED)).text_color(rgb(TEXT)))
                .active(|s| s.bg(rgb(SELECTED)).relative().top(px(1.)).opacity(0.84))
                .when(width == 0., |s| s.flex_1())
                .when(width > 0., |s| s.w(px(width)).justify_end())
                .child(name)
                .when(sort == Sort::Name && !compact, |s| {
                    s.child(muted().child(count.to_string()))
                })
                .when(pane.sort == sort, |s| {
                    s.text_color(rgb(BLUE)).child(tinted(
                        if pane.reverse {
                            I::ChevronDown
                        } else {
                            I::ChevronUp
                        },
                        BLUE,
                        13.,
                    ))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let p = this.pane_mut(side);
                    p.reverse = p.sort == sort && !p.reverse;
                    p.sort = sort;
                    cx.notify();
                }));
            headings = headings.child(heading);
        }
        let list = if count == 0 {
            let msg = if pane.loading {
                self.tr("读取目录中…", "Loading…")
            } else if pane.listing.path.is_empty() {
                self.tr("目录不可用", "Folder unavailable")
            } else if !filter.is_empty() {
                self.tr("没有匹配项", "No matches")
            } else if !entries.is_empty() {
                self.tr("所有项目均已隐藏", "All items hidden")
            } else {
                self.tr("空文件夹", "Empty folder")
            };
            col()
                .items_center()
                .justify_center()
                .gap_2()
                .flex_1()
                .text_color(rgb(MUTED))
                .child(emblem(if pane.loading {
                    I::LoaderCircle
                } else if !filter.is_empty() {
                    I::Search
                } else {
                    I::FolderOpen
                }))
                .child(msg)
                .into_any_element()
        } else {
            uniform_list(
                ("entries", pane.serial),
                count,
                cx.processor(move |this, range: Range<usize>, _, cx| {
                    range
                        .filter_map(|idx| matches.get(idx))
                        .map(|&i| this.render_entry(side, i, compact, cx))
                        .collect()
                }),
            )
            .size_full()
            .into_any_element()
        };
        let skipped = pane.listing.skipped;
        headings = headings.child(div().w(px(24.)).flex_shrink_0());
        col()
            .flex_1()
            .child(headings)
            .child(enter(
                ("directory", pane.serial * 2 + usize::from(pane.loading)),
                div().flex_1().min_h_0().px_1().child(list),
            ))
            .when(skipped > 0, |list| {
                list.child(
                    muted()
                        .px_3()
                        .py_1()
                        .child(format!("{skipped} {}", self.tr("项不可用", "unavailable"))),
                )
            })
            .into_any_element()
    }

    fn render_pane(&self, side: Side, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let picker = side == Side::Remote && self.session.is_none();
        let pane = self.pane(side);
        let mut panel = col()
            .id(if side == Side::Local {
                "local-files"
            } else {
                "remote-files"
            })
            .flex_1()
            .flex_grow(if side == Side::Local {
                self.view.fraction.unwrap_or(0.5)
            } else {
                1. - self.view.fraction.unwrap_or(0.5)
            })
            .h_full()
            .overflow_hidden()
            .bg(rgb(BG))
            .border_1()
            .border_color(rgba(0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| this.view.active = Some(side)),
            )
            .child(self.render_header(side, compact, cx));
        if let Some(e) = &pane.error {
            panel = panel.child(
                div()
                    .id("pane-error")
                    .tooltip(hint(e.clone()))
                    .p_2()
                    .text_color(rgb(AMBER))
                    .truncate()
                    .child(e.clone()),
            );
        }
        if picker {
            return panel.child(self.render_picker(cx)).into_any_element();
        }
        if let Some(p) = self.prompt.as_ref().filter(|p| p.side == side) {
            let mut card = col().gap_2().p_3().bg(rgb(PANEL)).border_b_1().border_color(rgb(BORDER))
                .child(div().text_color(rgb(if p.delete {AMBER} else {TEXT})).child(
                    if p.delete {
                        self.tr("永久删除？仅支持文件或空目录，无法恢复。","Delete permanently? Only files or empty folders. This cannot be undone.")
                    } else {
                        self.tr("打开方式 · 输入可信应用的完整路径","Open with · Enter a trusted application's full path")
                    }))
                .child(div().child(p.name.clone()));
            if !p.delete || self.confirm_delete {
                if p.delete {
                    card = card.child(muted().child(self.tr(
                        "输入上方完整名称以确认",
                        "Type the exact name above to confirm",
                    )));
                }
                card = card.child(Input::new(&self.answer).rounded(px(9.)));
            }
            card = card.child(
                row()
                    .justify_end()
                    .child(
                        btn("cancel-action", I::Close, self.tr("取消", "Cancel")).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.prompt = None;
                                cx.notify()
                            }),
                        ),
                    )
                    .child(
                        primary(
                            "accept-action",
                            if p.delete { I::Trash } else { I::ExternalLink },
                            if p.delete {
                                self.tr("永久删除", "Delete permanently")
                            } else {
                                self.tr("打开", "Open")
                            },
                            p.delete,
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.accept(w, cx))),
                    ),
            );
            panel = panel.child(enter("file-action", card));
        }
        panel
            .child(self.render_list(side, compact, cx))
            .drag_over::<DragFile>(move |style, d, _, _| {
                if d.side != side {
                    style.border_color(rgb(BLUE))
                } else {
                    style
                }
            })
            .on_drop(cx.listener(move |this, drag: &DragFile, w, cx| {
                if drag.side != side && this.pane(drag.side).serial == drag.serial {
                    this.enqueue(drag.side, drag.folder.clone(), drag.name.clone(), w, cx);
                }
            }))
            .when(side == Side::Remote, |panel| {
                panel
                    .drag_over::<ExternalPaths>(|style, _, _, _| style.border_color(rgb(BLUE)))
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, w, cx| {
                        for path in paths.paths() {
                            this.drop_path(path, w, cx);
                        }
                    }))
            })
            .into_any_element()
    }

    fn render_status(&self, cx: &mut Context<Self>) -> Div {
        let mut bar = row()
            .px_3()
            .flex_shrink_0()
            .min_h(px(42.))
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(BORDER));
        if let Some(active) = &self.current {
            if let Some((name, allow, _)) = &active.conflict {
                bar = bar
                    .child(tinted(I::TriangleAlert, AMBER, 17.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .child(format!(
                                "{}   {name}",
                                self.tr("同名文件", "Already exists")
                            )),
                    )
                    .child(
                        btn("skip", I::ArrowRight, self.tr("跳过", "Skip")).on_click(
                            cx.listener(|this, _, _, cx| this.resolve(Decision::Skip, cx)),
                        ),
                    )
                    .child(
                        primary("keep", I::Copy, self.tr("保留两份", "Keep both"), false).on_click(
                            cx.listener(|this, _, _, cx| this.resolve(Decision::Both, cx)),
                        ),
                    )
                    .when(*allow, |bar| {
                        bar.child(
                            btn("replace", I::Replace, self.tr("替换", "Replace"))
                                .text_color(rgb(AMBER))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.resolve(Decision::Replace, cx)
                                })),
                        )
                    });
            } else {
                let fraction = if active.total > 0 {
                    active.bytes as f32 / active.total as f32
                } else {
                    0.
                };
                bar = bar
                    .child(icon(if active.job.side == Side::Local {
                        I::ArrowUp
                    } else {
                        I::ArrowDown
                    }))
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(
                                row()
                                    .child(div().flex_1().truncate().child(active.name.clone()))
                                    .child(muted().child(format!(
                                        "{} / {}",
                                        size(active.bytes),
                                        size(active.total)
                                    ))),
                            )
                            .child(
                                div().h(px(4.)).bg(rgb(BORDER)).rounded_full().child(
                                    div()
                                        .h_full()
                                        .w(relative(fraction.clamp(0., 1.)))
                                        .bg(rgb(PRIMARY))
                                        .rounded_full()
                                        .overflow_hidden()
                                        .relative()
                                        .child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .w(relative(0.28))
                                                .h_full()
                                                .rounded_full()
                                                .bg(rgba(0xffffff44))
                                                .with_animation(
                                                    "sftp-progress",
                                                    Animation::new(Duration::from_millis(1450))
                                                        .repeat()
                                                        .with_max_fps(30.),
                                                    |s, t| s.left(relative(t * 1.28 - 0.28)),
                                                ),
                                        ),
                                ),
                            ),
                    )
                    .child(muted().child(format!(
                        "{} {}",
                        self.queue.len(),
                        self.tr("等待", "queued")
                    )));
            }
            bar = bar.child(
                btn("cancel", I::Close, self.tr("取消队列", "Cancel queue")).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.cancel_all(cx);
                    },
                )),
            );
        } else if let Some(active) = &self.export {
            bar = bar
                .child(muted().flex_1().truncate().child(active.label.clone()))
                .child(
                    btn("cancel-export", I::X, self.tr("取消", "Cancel")).on_click(cx.listener(
                        |this, _, _, _| {
                            if let Some(e) = &this.export {
                                e.cancel.cancel()
                            }
                        },
                    )),
                );
        } else if self.retry.is_some() {
            bar = bar
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_color(rgb(AMBER))
                        .child(self.status.clone()),
                )
                .child(
                    btn("retry", I::RefreshCw, self.tr("重试", "Retry")).on_click(cx.listener(
                        |this, _, w, cx| {
                            if let Some(job) = this.retry.take() {
                                this.queue.push_front(job);
                            }
                            this.begin_next(w, cx);
                        },
                    )),
                )
                .child(
                    btn("dismiss", I::Close, self.tr("略过", "Dismiss")).on_click(cx.listener(
                        |this, _, w, cx| {
                            this.retry = None;
                            this.status.clear();
                            this.begin_next(w, cx);
                        },
                    )),
                );
        } else {
            bar = bar
                .child(tinted(I::Info, MUTED, 14.))
                .child(
                    muted()
                        .flex_1()
                        .id("file-status")
                        .tooltip(hint(self.status.clone()))
                        .child(self.status.clone()),
                )
                .child(
                    tool("close-status", I::Close, self.tr("关闭", "Close"), true).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.status.clear();
                            cx.notify();
                        }),
                    ),
                );
        }
        bar
    }
}

#[derive(Clone)]
struct Divider;
impl Render for Divider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
impl Files {
    // Keep shortcuts scoped to the most recently used pane. With no explicit
    // selection, search the remote host picker or the connected directory.
    pub fn file_shortcut(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.view.menu.is_some() {
            return false;
        }
        if self.mkdir.is_some() || self.prompt.is_some() {
            if key != "escape"
                || self.new_name.read(cx).is_composing()
                || self.answer.read(cx).is_composing()
            {
                return false;
            }
            self.mkdir = None;
            self.prompt = None;
            cx.notify();
            return true;
        }
        let side = self.view.active.unwrap_or(Side::Remote);
        if self.pane(side).filter.read(cx).is_composing()
            || self.pane(side).path.read(cx).is_composing()
        {
            return false;
        }
        match key {
            "f" => self.start_filter(side, w, cx),
            "r" if side == Side::Local || self.session.is_some() => self.reload(side, w, cx),
            _ => return false,
        }
        true
    }

    pub fn dismiss_menu(&mut self, cx: &mut Context<Self>) {
        if self.view.menu.take().is_some() {
            cx.notify()
        }
    }
}

impl Render for Files {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.observe_paths();
        let width = window.viewport_size().width;
        let min = (px(320.) / width.max(px(1.))).min(0.5);
        let f = self.view.fraction.unwrap_or(0.5).clamp(min, 1. - min);
        self.view.fraction = Some(f);
        let status = self.current.is_some()
            || self.export.is_some()
            || self.retry.is_some()
            || !self.status.is_empty();
        col()
            .size_full()
            .on_drag_move(cx.listener(Self::drag_out))
            .text_color(rgb(TEXT))
            .bg(rgb(BG))
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .min_h_0()
                    .flex_1()
                    .w_full()
                    .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Divider>, _, cx| {
                        let width = event.bounds.size.width;
                        if width <= px(0.) {
                            return;
                        }
                        let min = (px(320.) / width).min(0.5);
                        let value = (event.event.position.x - event.bounds.origin.x) / width;
                        this.view.fraction = Some(value.clamp(min, 1. - min));
                        cx.notify();
                    }))
                    .child(self.render_pane(Side::Local, width * f < px(430.), cx))
                    .child(
                        div()
                            .id("sftp-divider")
                            .w(px(7.))
                            .flex_shrink_0()
                            .h_full()
                            .flex()
                            .justify_center()
                            .cursor(CursorStyle::ResizeLeftRight)
                            .hover(|s| s.bg(rgb(RAISED)))
                            .active(|s| s.bg(rgb(BLUE)))
                            .on_drag(Divider, |_, _, _, cx| cx.new(|_| Divider))
                            .on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                                if e.click_count() >= 2 {
                                    this.view.fraction = None;
                                    cx.notify();
                                }
                            }))
                            .child(div().w(px(1.)).h_full().bg(rgb(BORDER))),
                    )
                    .child(self.render_pane(Side::Remote, width * (1. - f) < px(430.), cx)),
            )
            .when(status, |bar| {
                bar.child(enter(
                    if self
                        .current
                        .as_ref()
                        .is_some_and(|job| job.conflict.is_some())
                    {
                        "sftp-conflict"
                    } else if self.current.is_some() || self.export.is_some() {
                        "sftp-active"
                    } else if self.retry.is_some() {
                        "sftp-retry"
                    } else {
                        "sftp-ready"
                    },
                    self.render_status(cx),
                ))
            })
            .children(self.render_menu())
    }
}

use termferry_icons::palette::ui_rgb as rgb;
