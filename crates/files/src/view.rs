use super::*;
use gpui_kit::{assets::IconName as I, component::input::Input, prelude::FluentBuilder};
use std::ops::Range;

const BG: u32 = 0x1c2031;
const PANEL: u32 = 0x282c3e;
const RAISED: u32 = 0x3c4256;
const TEXT: u32 = 0xeff1fb;
const MUTED: u32 = 0xa4acc5;
const BLUE: u32 = 0x91caff;
const AMBER: u32 = 0xf8bd7a;
const OK: u32 = 0x83ddc1;

fn col() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}
fn row() -> Div {
    div().flex().items_center().min_w_0().gap_2()
}
fn icon(name: I) -> impl IntoElement {
    svg()
        .path(name.path())
        .text_color(rgb(TEXT))
        .size(px(16.))
        .flex_shrink_0()
}
fn btn(id: impl Into<ElementId>, name: I, label: &'static str) -> Stateful<Div> {
    row()
        .id(id)
        .cursor_pointer()
        .flex_shrink_0()
        .rounded(px(7.))
        .px_2()
        .h(px(30.))
        .hover(|s| s.bg(rgba(0xffffff18)))
        .child(icon(name))
        .when(!label.is_empty(), |s| s.child(label))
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
            .rounded_md()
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
                    .rounded_lg()
                    .gap_3()
                    .hover(|s| s.bg(rgb(PANEL)))
                    .cursor_pointer()
                    .child(
                        row()
                            .p_2()
                            .bg(rgb(RAISED))
                            .rounded_md()
                            .text_color(rgb(BLUE))
                            .child(icon(I::HardDrive)),
                    )
                    .child(
                        col()
                            .flex_1()
                            .child(div().truncate().child(h.label.clone()))
                            .child(muted().child(h.address.clone())),
                    )
                    .child(icon(I::ChevronRight))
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
                .child(icon(I::LoaderCircle))
                .child(self.tr("连接中…", "Connecting…"));
        } else if hosts.is_empty() {
            panel = panel
                .items_center()
                .justify_center()
                .child(div().text_color(rgb(BLUE)).child(icon(I::Network)))
                .child(if self.hosts.is_empty() {
                    self.tr("请先在保险库添加主机", "Add a host in Vaults first")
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
                        .flex_1()
                        .overflow_y_scroll()
                        .children(hosts),
                );
        }
        panel.into_any_element()
    }

    fn render_header(&self, side: Side, cx: &mut Context<Self>) -> Div {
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
            .cleanable(true)
            .prefix(icon(I::Search));
        let mut header = col().flex_shrink_0().p_3().gap_2().bg(rgb(PANEL));
        let mut line = row()
            .child(icon(if local { I::HardDrive } else { I::Network }))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            )
            .child(div().flex_1());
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
                        btn("disconnect", I::Close, self.tr("切换主机", "Switch host"))
                            .on_click(cx.listener(|this, _, w, cx| this.disconnect(w, cx))),
                    );
            }
            let folder = pane.listing.path.clone();
            line = line.child(btn("mkdir", I::Plus, self.tr("文件夹", "Folder")).on_click(
                cx.listener(move |this, _, w, cx| {
                    if this.pane(side).listing.path.is_empty() {
                        return;
                    }
                    this.mkdir = Some(side);
                    this.new_name.update(cx, |f, cx| {
                        f.set_value("", w, cx);
                        f.focus(w, cx)
                    });
                    cx.notify();
                }),
            ));
            header = header.child(line).child(
                row()
                    .child(btn("up", I::ArrowUp, "").on_click(cx.listener(
                        move |this, _, w, cx| {
                            if !folder.is_empty() {
                                this.load(side, side.parent(&folder), false, w, cx)
                            }
                        },
                    )))
                    .child(div().flex_1().min_w_0().child(Input::new(&pane.path)))
                    .child(
                        btn(
                            "reload",
                            if pane.loading {
                                I::LoaderCircle
                            } else {
                                I::RefreshCw
                            },
                            "",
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
                .child(div().flex_1().min_w_0().child(filter)),
        );
        if self.mkdir == Some(side) {
            header = header.child(
                row()
                    .child(div().min_w_0().flex_1().child(Input::new(&self.new_name)))
                    .child(
                        btn(
                            "save-folder",
                            I::Check,
                            self.tr("创建并打开", "Create & open"),
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.create_folder(w, cx))),
                    )
                    .child(btn("abort-folder", I::Close, "").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.mkdir = None;
                            cx.notify()
                        },
                    ))),
            );
        }
        header
    }

    fn render_entry(&self, side: Side, i: usize, cx: &mut Context<Self>) -> AnyElement {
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
        row()
            .id(("file", i))
            .w_full()
            .h(px(34.))
            .px_3()
            .rounded_md()
            .when(pane.selected == Some(i), |s| s.bg(rgb(0x344e72)))
            .when(enabled, |s| {
                s.cursor_pointer()
                    .hover(|s| s.bg(rgb(RAISED)))
                    .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
                    .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                        if this.pane(side).serial != serial {
                            return;
                        }
                        this.pane_mut(side).selected = Some(i);
                        if e.click_count() >= 2 {
                            this.activate(side, i, w, cx)
                        }
                        cx.notify();
                    }))
            })
            .child(div().text_color(rgb(tint)).child(icon(shape)))
            .child(div().min_w_0().flex_1().truncate().child(name))
            .child(muted().w(px(78.)).text_right().child(amount))
            .child(
                muted()
                    .w(px(112.))
                    .text_right()
                    .child(modified(meta.modified)),
            )
            .into_any_element()
    }

    fn render_list(&self, side: Side, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.pane(side);
        let filter = pane.filter.read(cx).value().to_lowercase();
        let entries = &pane.listing.entries;
        let mut matches = entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                (filter.is_empty() || e.name.to_lowercase().contains(&filter)).then_some(i)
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
            .h(px(34.))
            .flex_shrink_0();
        for (sort, name, width) in [
            (Sort::Name, self.tr("名称", "Name"), 0.),
            (Sort::Size, self.tr("大小", "Size"), 78.),
            (Sort::Modified, self.tr("修改时间", "Modified"), 112.),
        ] {
            let heading = row()
                .id(("sort", sort as usize))
                .cursor_pointer()
                .when(width == 0., |s| s.flex_1())
                .when(width > 0., |s| s.w(px(width)).justify_end())
                .child(name)
                .when(pane.sort == sort, |s| {
                    s.child(icon(if pane.reverse {
                        I::ChevronDown
                    } else {
                        I::ChevronUp
                    }))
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
            } else {
                self.tr("空文件夹", "Empty folder")
            };
            col()
                .items_center()
                .justify_center()
                .gap_2()
                .flex_1()
                .text_color(rgb(MUTED))
                .child(icon(I::FolderOpen))
                .child(msg)
                .into_any_element()
        } else {
            uniform_list(
                ("entries", pane.serial),
                count,
                cx.processor(move |this, range: Range<usize>, _, cx| {
                    range
                        .filter_map(|idx| matches.get(idx))
                        .map(|&i| this.render_entry(side, i, cx))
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
        col()
            .flex_1()
            .child(headings)
            .child(div().flex_1().min_h_0().px_1().child(list))
            .child(
                row()
                    .bg(rgb(PANEL))
                    .h(px(44.))
                    .px_3()
                    .flex_shrink_0()
                    .child(muted().flex_1().child(footer))
                    .child(
                        btn(
                            "send",
                            if upload { I::ArrowRight } else { I::ArrowLeft },
                            if upload {
                                self.tr("上传", "Upload")
                            } else {
                                self.tr("下载", "Download")
                            },
                        )
                        .bg(rgb(if selected.is_some() { 0x2186e6 } else { RAISED }))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            let pane = this.pane(side);
                            if let Some(e) = pane.selected.and_then(|i| pane.listing.entries.get(i))
                            {
                                this.enqueue(side, pane.listing.path.clone(), e.name.clone(), w, cx)
                            }
                        })),
                    ),
            )
            .into_any_element()
    }

    fn render_pane(&self, side: Side, cx: &mut Context<Self>) -> AnyElement {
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
            .border_color(rgb(RAISED))
            .child(self.render_header(side, cx));
        if let Some(e) = &pane.error {
            panel = panel.child(
                div()
                    .p_2()
                    .text_color(rgb(AMBER))
                    .truncate()
                    .child(e.clone()),
            );
        }
        if picker {
            return panel.child(self.render_picker(cx)).into_any_element();
        }
        panel
            .child(self.render_list(side, cx))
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
            .bg(rgb(0x23283a))
            .px_3()
            .flex_shrink_0()
            .min_h(px(46.));
        if let Some(active) = &self.current {
            if let Some((name, allow, _)) = &active.conflict {
                bar = bar
                    .child(div().text_color(rgb(AMBER)).child(icon(I::TriangleAlert)))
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
                        btn("keep", I::Copy, self.tr("保留两份", "Keep both"))
                            .bg(rgb(RAISED))
                            .on_click(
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
                                div().h(px(3.)).bg(rgb(RAISED)).rounded_full().child(
                                    div()
                                        .h_full()
                                        .w(relative(fraction))
                                        .bg(rgb(BLUE))
                                        .rounded_full(),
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
            bar = bar.child(muted().child(text));
        }
        bar
    }
}

impl Render for Files {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                    .child(self.render_pane(Side::Local, cx))
                    .child(self.render_pane(Side::Remote, cx)),
            )
            .child(self.render_status(cx))
    }
}
