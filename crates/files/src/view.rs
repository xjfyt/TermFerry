use super::*;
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
        .active(|s| s.bg(rgb(SELECTED)))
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
struct DragFile {
    side: Side,
    folder: String,
    name: String,
    serial: usize,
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
    fn render_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.remote.filter.read(cx).value().to_lowercase();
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
                    .p_3()
                    .rounded(px(12.))
                    .gap_3()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .hover(|s| s.bg(rgb(RAISED)).border_color(rgb(PRIMARY)))
                    .active(|s| s.bg(rgb(SELECTED)))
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
                        .gap_2()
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

    fn render_header(&self, side: Side, compact: bool, cx: &mut Context<Self>) -> Div {
        let pane = self.pane(side);
        let local = side == Side::Local;
        let name = if local {
            self.tr("本地", "Local").into()
        } else {
            self.hosts
                .iter()
                .find(|h| self.host_id.as_ref() == Some(&h.id))
                .map(|h| h.label.clone())
                .unwrap_or_else(|| self.tr("远端", "Remote").into())
        };
        let picker = !local && self.session.is_none();
        let filter = Input::new(&pane.filter)
            .rounded(px(9.))
            .cleanable(true)
            .prefix(tinted(I::Search, MUTED, 15.));
        let mut header = col()
            .flex_shrink_0()
            .p_3()
            .gap_2()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(BORDER));
        let mut line = row()
            .child(
                if let Some(h) = self
                    .hosts
                    .iter()
                    .find(|h| !local && self.host_id.as_ref() == Some(&h.id))
                {
                    termferry_icons::badge(&h.icon, 22.).into_any_element()
                } else {
                    tinted(if local { I::HardDrive } else { I::Network }, BLUE, 18.)
                },
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            );
        if !picker {
            if !local {
                let connected = self.session.as_ref().is_some_and(|s| !s.is_closed());
                line = line
                    .child(div().rounded_full().size(px(7.)).bg(rgb(if connected {
                        OK
                    } else {
                        AMBER
                    })))
                    .child(
                        tool(
                            "disconnect",
                            I::Close,
                            self.tr("切换主机", "Switch host"),
                            compact,
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.disconnect(w, cx))),
                    );
            }
            let folder = pane.listing.path.clone();
            line = line.child(
                tool(
                    "mkdir",
                    I::FolderPlus,
                    self.tr("新建文件夹", "New folder"),
                    compact,
                )
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.pane(side).listing.path.is_empty() {
                        return;
                    }
                    this.prompt = None;
                    this.mkdir = Some(side);
                    this.new_name.update(cx, |f, cx| {
                        f.set_value("", w, cx);
                        f.focus(w, cx)
                    });
                    cx.notify();
                })),
            );
            header = header.child(line).child(
                row()
                    .gap_1()
                    .child(
                        tool("home", I::House, self.tr("主目录", "Home directory"), true).on_click(
                            cx.listener(move |this, _, w, cx| {
                                let path = if local {
                                    std::env::home_dir()
                                        .and_then(|p| p.into_os_string().into_string().ok())
                                } else {
                                    Some(".".to_owned())
                                };
                                if let Some(path) = path {
                                    this.load(side, path, false, w, cx);
                                }
                            }),
                        ),
                    )
                    .child(
                        tool("up", I::ArrowUp, self.tr("上一级", "Parent folder"), true).on_click(
                            cx.listener(move |this, _, w, cx| {
                                if !folder.is_empty() {
                                    this.load(side, side.parent(&folder), false, w, cx)
                                }
                            }),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&pane.path).rounded(px(9.))),
                    )
                    .when(!pane.listing.path.is_empty(), |line| {
                        line.child(
                            btn("copy-path", I::Copy, "")
                                .tooltip(hint(format!(
                                    "{} · {}",
                                    self.tr("复制路径", "Copy path"),
                                    pane.listing.path
                                )))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let path = this.pane(side).listing.path.clone();
                                    cx.write_to_clipboard(ClipboardItem::new_string(path));
                                    if !this.busy() && this.retry.is_none() {
                                        this.status =
                                            this.tr("目录路径已复制", "Folder path copied").into();
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .child(
                        tool(
                            "reload",
                            if pane.loading {
                                I::LoaderCircle
                            } else {
                                I::RefreshCw
                            },
                            self.tr("刷新目录", "Refresh folder"),
                            true,
                        )
                        .on_click(cx.listener(move |this, _, w, cx| this.reload(side, w, cx))),
                    ),
            );
        } else {
            header = header.child(line)
        }
        let filter_label = if picker {
            self.tr("搜索主机", "Search hosts")
        } else {
            self.tr("筛选", "Filter")
        };
        header = header.child(
            row()
                .child(muted().flex_shrink_0().child(filter_label))
                .child(div().flex_1().min_w_0().child(filter))
                .when(!picker, |line| {
                    line.child(
                        tool(
                            "hidden",
                            if self.show_hidden { I::Eye } else { I::EyeOff },
                            if self.show_hidden {
                                self.tr("不显示隐藏项", "Hide hidden files")
                            } else {
                                self.tr("显示隐藏项", "Show hidden files")
                            },
                            compact,
                        )
                        .when(self.show_hidden, |s| s.bg(rgb(SELECTED)))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_hidden(cx))),
                    )
                }),
        );
        if self.mkdir == Some(side) {
            header = header.child(
                row()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(Input::new(&self.new_name).rounded(px(9.))),
                    )
                    .child(
                        btn(
                            "save-folder",
                            I::Check,
                            self.tr("创建并打开", "Create & open"),
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.create_folder(w, cx))),
                    )
                    .child(
                        tool(
                            "abort-folder",
                            I::Close,
                            self.tr("取消新建", "Cancel new folder"),
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mkdir = None;
                            cx.notify()
                        })),
                    ),
            );
        }
        header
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
        let selected = pane.selected == Some(i);
        let detail_color = if selected { TEXT } else { MUTED };
        row()
            .id(("file", i))
            .tooltip(hint(format!("{name}   ·   {amount}   ·   {timestamp}")))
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
                    .active(|s| s.bg(rgb(SELECTED)))
                    .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
                    .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                        if this.pane(side).serial != serial {
                            return;
                        }
                        this.prompt = None;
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
            .bg(rgb(PANEL))
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .mb_1()
            .border_b_1()
            .border_color(rgb(BORDER))
            .h(px(34.))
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
                .active(|s| s.bg(rgb(SELECTED)))
                .when(width == 0., |s| s.flex_1())
                .when(width > 0., |s| s.w(px(width)).justify_end())
                .child(name)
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
        let mut footer = if self.zh {
            format!("{count} 项")
        } else {
            format!("{count} items")
        };
        if skipped > 0 {
            footer += &format!(" · {skipped} {}", self.tr("项不可用", "unavailable"));
        }
        let selected = pane.selected.filter(|&i| i < entries.len());
        if let Some(i) = selected
            && let Some(perms) = entries[i].meta.mode
        {
            footer += &format!(" · {:04o}", perms & 0o7777);
        }
        let upload = side == Side::Local;
        let destination = self.pane(side.other());
        let reason = if self.session.is_none() || destination.listing.path.is_empty() {
            Some(self.tr("请先选择目标目录", "Select a destination folder first"))
        } else if pane.loading || destination.loading || self.working {
            Some(self.tr("请等待操作完成", "Wait for the current action to finish"))
        } else if selected.is_none() {
            Some(self.tr("请选择文件或文件夹", "Select a file or folder"))
        } else {
            None
        };
        let (arrow, label) = if upload {
            (I::ArrowRight, self.tr("上传", "Upload"))
        } else {
            (I::ArrowLeft, self.tr("下载", "Download"))
        };
        let send = if let Some(reason) = reason {
            button_base("send", arrow, label, MUTED)
                .bg(rgb(RAISED))
                .tooltip(hint(reason))
        } else {
            primary("send", arrow, label, false).on_click(cx.listener(move |this, _, w, cx| {
                let pane = this.pane(side);
                if let Some(e) = pane.selected.and_then(|i| pane.listing.entries.get(i)) {
                    this.enqueue(side, pane.listing.path.clone(), e.name.clone(), w, cx)
                }
            }))
        };
        col()
            .flex_1()
            .child(headings)
            .child(enter(
                ("directory", pane.serial * 2 + usize::from(pane.loading)),
                div().flex_1().min_h_0().px_1().child(list),
            ))
            .child(
                row()
                    .bg(rgb(PANEL))
                    .h(px(46.))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .px_3()
                    .flex_shrink_0()
                    .child(muted().flex_1().min_w_0().child(footer))
                    .when(
                        selected.is_some()
                            && !pane.loading
                            && !self.busy()
                            && self.retry.is_none()
                            && self.prompt.is_none(),
                        |bar| {
                            bar.when(
                                upload
                                    && selected.is_some_and(|i| entries[i].meta.kind == Kind::File),
                                |bar| {
                                    bar.child(
                                        tool(
                                            "open",
                                            I::ExternalLink,
                                            self.tr("打开方式", "Open with"),
                                            compact,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, w, cx| {
                                                this.ask(side, false, w, cx)
                                            }),
                                        ),
                                    )
                                },
                            )
                            .child(
                                tool("delete", I::Trash, self.tr("删除", "Delete"), compact)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.ask(side, true, w, cx)
                                    })),
                            )
                        },
                    )
                    .child(send),
            )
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
            .h_full()
            .overflow_hidden()
            .bg(rgb(BG))
            .border_1()
            .border_color(rgb(BORDER))
            .rounded(px(15.))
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
        let mut bar = row().px_3().flex_shrink_0().min_h(px(46.));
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
            let text = if self.status.is_empty() {
                self.tr(
                    "双击文件传输，双击目录打开，也可在两栏间拖动。",
                    "Double-click a file to transfer or a folder to open. Drag between panes.",
                )
                .to_string()
            } else {
                self.status.clone()
            };
            bar = bar.child(tinted(I::Info, MUTED, 14.)).child(
                muted()
                    .id("file-status")
                    .tooltip(hint(text.clone()))
                    .child(text),
            );
        }
        bar
    }
}

impl Render for Files {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = window.viewport_size().width < px(860.);
        col()
            .size_full()
            .text_color(rgb(TEXT))
            .bg(rgb(BG))
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .min_h_0()
                    .flex_1()
                    .w_full()
                    .px_3()
                    .pt_3()
                    .gap_3()
                    .child(self.render_pane(Side::Local, compact, cx))
                    .child(self.render_pane(Side::Remote, compact, cx)),
            )
            .child(enter(
                if self
                    .current
                    .as_ref()
                    .is_some_and(|job| job.conflict.is_some())
                {
                    "sftp-conflict"
                } else if self.current.is_some() {
                    "sftp-active"
                } else if self.retry.is_some() {
                    "sftp-retry"
                } else {
                    "sftp-ready"
                },
                self.render_status(cx),
            ))
    }
}

use termferry_icons::palette::ui_rgb as rgb;
