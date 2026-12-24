//! On-demand, single-flight Linux sampling. The panel owns the probe, timer
//! and short history. There is no telemetry or persistent storage.
use super::*;
use ssh::{ResourceMetrics as Metrics, ResourceSample};
use std::collections::VecDeque;

const POINTS: usize = 31;
// Bound remote exec fan-out even for a fleet of already-open transports.
// Dropping a queued probe also releases its place in the semaphore.
static SAMPLE_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
pub(super) struct Monitor {
    session: ssh::Session,
    zh: bool,
    previous: Option<ResourceSample>,
    history: VecDeque<Metrics>,
    failure: Option<bool>,
    show_processes: bool,
    sort_by_memory: bool,
    show_system: bool,
    probe: Option<tokio::task::AbortHandle>,
    task: Option<Task<()>>,
}
impl Drop for Monitor {
    fn drop(&mut self) {
        if let Some(probe) = self.probe.take() {
            probe.abort();
        }
    }
}
impl Monitor {
    pub(super) fn new(session: ssh::Session, zh: bool, cx: &mut Context<Self>) -> Self {
        let mut panel = Self {
            session,
            zh,
            previous: None,
            history: VecDeque::new(),
            failure: None,
            show_processes: false,
            sort_by_memory: false,
            show_system: false,
            probe: None,
            task: None,
        };
        panel.start(cx);
        panel
    }
    pub(super) fn latest(&self) -> Option<Metrics> {
        self.history.back().copied().filter(|_| !self.failed())
    }

    pub(super) fn samples(&self) -> &VecDeque<Metrics> {
        &self.history
    }

    pub(super) fn failed(&self) -> bool {
        self.failure.is_some()
    }

    pub(super) fn unsupported(&self) -> bool {
        self.failure == Some(true)
    }

    pub(super) fn session(&self) -> &ssh::Session {
        &self.session
    }

    pub(super) fn set_language(&mut self, zh: bool, cx: &mut Context<Self>) {
        if self.zh != zh {
            self.zh = zh;
            cx.notify();
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.failure = None;
        self.previous = None;
        self.history.clear();
        self.task = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(job) = this.update(cx, |panel, _| {
                    let session = panel.session.clone();
                    let job = tokio::spawn(async move {
                        let _permit = SAMPLE_SLOTS.acquire().await?;
                        session.resource_sample().await
                    });
                    panel.probe = Some(job.abort_handle());
                    job
                }) else {
                    break;
                };
                let result = job.await.map_err(anyhow::Error::from).and_then(|r| r);
                let Ok(true) = this.update(cx, |panel, cx| {
                    panel.probe = None;
                    match result {
                        Ok(sample) => {
                            let metrics = sample.metrics(panel.previous.as_ref());
                            panel.previous = Some(sample);
                            if panel.history.len() == POINTS {
                                panel.history.pop_front();
                            }
                            panel.history.push_back(metrics);
                        }
                        Err(e) => panel.failure = Some(e.is::<ssh::ResourceUnsupported>()),
                    }
                    cx.notify();
                    panel.failure.is_none()
                }) else {
                    break;
                };
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        }));
        cx.notify()
    }
    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        tr(self.zh, zh, en)
    }
    fn plot(&self, read: Series, scale: f64, color: u32) -> impl IntoElement {
        let data: Vec<_> = self.history.iter().map(read).collect();
        canvas(
            |_, _, _| (),
            move |b, _, w, _| {
                let span = data.len().max(6);
                let step = (b.size.width - px(6.)) / ((span - 1) as f32);
                let baseline = b.origin.y + b.size.height - px(3.);
                let points: Vec<_> = data
                    .iter()
                    .enumerate()
                    .map(|(i, value)| {
                        let value = (*value)?;
                        let x = b.origin.x + px(3.) + step * ((span - data.len() + i) as f32);
                        let y = baseline
                            - (b.size.height - px(6.)) * (value / scale).clamp(0., 1.) as f32;
                        Some(point(x, y))
                    })
                    .collect();
                // Never join samples across an interval for which the host
                // supplied no counter (new device, reset or missing probe).
                for series in points.split(Option::is_none).filter(|s| s.len() > 1) {
                    let mut points = series.iter().flatten().copied();
                    let Some(first) = points.next() else { continue };
                    let mut line = PathBuilder::stroke(px(1.8));
                    let mut area = PathBuilder::fill();
                    line.move_to(first);
                    area.move_to(point(first.x, baseline));
                    area.line_to(first);
                    let mut last = first;
                    for p in points {
                        line.line_to(p);
                        area.line_to(p);
                        last = p;
                    }
                    area.line_to(point(last.x, baseline));
                    area.close();
                    if let Ok(path) = area.build() {
                        w.paint_path(path, rgb(color).alpha(0.09));
                    }
                    if let Ok(path) = line.build() {
                        w.paint_path(path, rgb(color));
                    }
                }
                if let Some(Some(p)) = points.last() {
                    let dot =
                        Bounds::new(point(p.x - px(2.5), p.y - px(2.5)), size(px(5.), px(5.)));
                    w.paint_quad(fill(dot, rgb(color)).corner_radii(px(2.5)));
                }
            },
        )
        .w_full()
        .flex_shrink_0()
        .h(px(32.))
    }

    fn rates(&self, title: &'static str, first: Series, second: Series, labels: [&str; 2]) -> Div {
        let latest = self.latest().unwrap_or_default();
        let rate = |label: &str, value: Option<f64>, color: u32| {
            let text = value.map_or_else(|| "—".to_owned(), |v| format!("{}/s", capacity(v)));
            div()
                .text_color(rgb(color))
                .text_size(px(12.))
                .child(format!("{label} {text}"))
        };
        tile()
            .child(
                row()
                    .child(div().flex_1().child(title))
                    .child(rate(labels[0], first(&latest), ACCENT))
                    .child(rate(labels[1], second(&latest), MINT)),
            )
            .child(self.rate_plot(first, second))
    }

    pub(super) fn rate_plot(&self, first: Series, second: Series) -> Div {
        let peak = self
            .history
            .iter()
            .flat_map(|m| [first(m), second(m)])
            .flatten()
            .fold(1., f64::max);
        div()
            .relative()
            .h(px(32.))
            .flex_shrink_0()
            .child(self.plot(first, peak, ACCENT))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(self.plot(second, peak, MINT)),
            )
    }

    fn process_table(&self, cx: &mut Context<Self>) -> Div {
        let rows = self.previous.as_ref().map_or(&[][..], |sample| {
            if self.sort_by_memory {
                sample.top_memory()
            } else {
                sample.top_cpu()
            }
        });
        let panel =
            tile().child(
                disclosure(
                    "processes",
                    self.t("进程", "Processes"),
                    self.show_processes,
                )
                .child(div().text_size(px(12.)).text_color(rgb(MUTED)).child(
                    if self.sort_by_memory {
                        self.t("内存前 5", "Top 5 by memory")
                    } else {
                        self.t("CPU 前 5", "Top 5 by CPU")
                    },
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_processes = !this.show_processes;
                    cx.notify();
                })),
            );
        if !self.show_processes {
            return panel;
        }
        if rows.is_empty() {
            return panel.child(div().text_size(px(12.)).text_color(rgb(MUTED)).child(
                if self.previous.is_some() {
                    self.t("暂无进程数据", "No process data")
                } else {
                    self.t("采样中…", "Sampling…")
                },
            ));
        }
        let sort = |memory: bool, label: &'static str| {
            let selected = self.sort_by_memory == memory;
            let hint = if memory {
                self.t("按常驻内存 (RSS) 排序", "Sort by resident memory (RSS)")
            } else {
                self.t("按进程平均 CPU 占用排序", "Sort by lifetime CPU usage")
            };
            row()
                .id(if memory { "sort-rss" } else { "sort-cpu" })
                .role(Role::Button)
                .aria_label(label)
                .w(px(if memory { 76. } else { 60. }))
                .h(px(23.))
                .rounded(px(6.))
                .gap(px(2.))
                .justify_end()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(RAISED)))
                .when(selected, |e| {
                    e.text_color(rgb(if memory { MINT } else { ACCENT }))
                        .child(glyph(
                            I::ChevronDown,
                            12.,
                            if memory { MINT } else { ACCENT },
                        ))
                })
                .child(label)
                .tooltip(chrome::tip(hint))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sort_by_memory = memory;
                    cx.notify();
                }))
        };
        let mut table = col().text_size(px(12.)).child(
            row()
                .gap_1()
                .text_color(rgb(MUTED))
                .child(div().flex_1().child(self.t("名称", "Name")))
                .child(div().w(px(50.)).text_right().child("PID"))
                .child(sort(false, "CPU"))
                .child(sort(true, self.t("内存", "Memory"))),
        );
        for p in rows {
            table = table.child(
                row()
                    .id(("process", p.pid as usize))
                    .gap_1()
                    .h(px(25.))
                    .rounded(px(5.))
                    .hover(|e| e.bg(rgb(SIDE)))
                    .tooltip(chrome::tip(p.name.clone()))
                    .child(div().flex_1().min_w_0().truncate().child(p.name.clone()))
                    .child(
                        div()
                            .w(px(50.))
                            .text_right()
                            .text_color(rgb(MUTED))
                            .child(p.pid.to_string()),
                    )
                    .child(
                        div()
                            .w(px(60.))
                            .text_right()
                            .when(!self.sort_by_memory, |s| s.text_color(rgb(ACCENT)))
                            .child(format!("{:.1}%", p.cpu_percent)),
                    )
                    .child(
                        div()
                            .w(px(76.))
                            .text_right()
                            .when(self.sort_by_memory, |s| s.text_color(rgb(MINT)))
                            .child(capacity(p.memory_bytes as f64)),
                    ),
            );
        }
        table = table.child(div().pt_1().text_color(rgb(MUTED)).child(self.t(
            "CPU 为进程启动以来的平均值，内存为常驻集。",
            "Lifetime CPU average · Resident memory (RSS)",
        )));
        panel.child(reveal("process-list", table))
    }

    fn system_info(&self, m: Metrics, cx: &mut Context<Self>) -> Div {
        let uptime = m.uptime_secs.map_or_else(
            || "—".into(),
            |s| {
                let (d, h, min) = (s / 86400, (s / 3600) % 24, (s / 60) % 60);
                if d == 0 && self.zh {
                    format!("已运行 {h} 时 {min} 分")
                } else if d == 0 {
                    format!("Up {h}h {min}m")
                } else if self.zh {
                    format!("已运行 {d} 天 {h:02} 时 {min:02} 分")
                } else {
                    format!("Up {d}d {h:02}h {min:02}m")
                }
            },
        );
        let mut section = tile().child(
            disclosure("system", self.t("系统信息", "System"), self.show_system)
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .child(uptime),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_system = !this.show_system;
                    cx.notify();
                })),
        );
        if self.show_system {
            let free = |used: Option<u64>, total: Option<u64>| {
                total
                    .zip(used)
                    .and_then(|(total, used)| total.checked_sub(used))
                    .map_or_else(|| "—".to_owned(), |v| capacity(v as f64))
            };
            let details = col()
                .gap_2()
                .child(item(
                    self.t("系统", "Operating system"),
                    if self.previous.is_some() {
                        "Linux"
                    } else {
                        "—"
                    }
                    .into(),
                ))
                .child(item(
                    self.t("逻辑处理器", "Logical CPUs"),
                    m.cpu_cores
                        .map_or_else(|| "—".to_owned(), |n| n.to_string()),
                ))
                .child(item(
                    self.t("可用内存", "Available memory"),
                    free(m.memory_used, m.memory_total),
                ))
                .child(item(
                    self.t("根分区未用空间", "Unused space on /"),
                    free(m.disk_used, m.disk_total),
                ));
            section = section.child(reveal("system-detail", details));
        }
        section
    }
}

type Series = fn(&Metrics) -> Option<f64>;

fn disclosure(id: &'static str, title: &'static str, open: bool) -> Stateful<Div> {
    row()
        .id(id)
        .role(Role::Button)
        .aria_label(title)
        .h(px(26.))
        .gap_1()
        .rounded(px(7.))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(SIDE)))
        .active(|s| s.opacity(0.7))
        .child(glyph(
            if open {
                I::ChevronDown
            } else {
                I::ChevronRight
            },
            15.,
            MUTED,
        ))
        .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(title))
}

fn reveal(id: &'static str, content: Div) -> impl IntoElement {
    content.relative().with_animation(id, enter(160), |el, t| {
        el.opacity(t).top(px((1. - t) * -4.))
    })
}

fn item(name: &'static str, value: String) -> Div {
    row()
        .text_size(px(12.))
        .child(div().flex_1().text_color(rgb(MUTED)).child(name))
        .child(value)
}

fn tile() -> Div {
    // This monitor can also appear in the narrow dashboard detail view.
    // Let its actual container width choose one, two or three columns.
    col()
        .flex_basis(relative(0.31))
        .min_w(px(246.))
        .max_w_full()
        .flex_grow(1.)
        .flex_shrink_0()
        .rounded(px(12.))
        .bg(rgb(BG))
        .px_3()
        .py_2()
        .gap(px(5.))
}

pub(super) fn capacity(n: f64) -> String {
    let mut v = n;
    let mut unit = "B";
    for next in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if v < 1024. {
            break;
        }
        v /= 1024.;
        unit = next;
    }
    format!("{v:.1} {unit}")
}
pub(super) fn pair(used: Option<u64>, total: Option<u64>) -> String {
    match (used, total) {
        (Some(a), Some(b)) if b > 0 => format!("{} / {}", capacity(a as f64), capacity(b as f64)),
        _ => "—".into(),
    }
}
pub(super) fn percent(used: Option<u64>, total: Option<u64>) -> Option<f64> {
    Some(100. * used? as f64 / total.filter(|v| *v > 0)? as f64)
}
fn card(title: &'static str, detail: String, color: u32) -> Div {
    tile().child(
        row().child(div().flex_1().child(title)).child(
            div()
                .text_color(rgb(color))
                .font_weight(FontWeight::SEMIBOLD)
                .child(detail),
        ),
    )
}
impl Render for Monitor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = col().size_full().p_3().gap_2().text_size(px(13.)).child(
            row()
                .h(px(32.))
                .flex_shrink_0()
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(self.t("资源监控", "Resources")),
                )
                .child(
                    div()
                        .size(px(6.))
                        .rounded_full()
                        .bg(rgb(if self.failure.is_some() {
                            AMBER
                        } else if self.previous.is_none() {
                            MUTED
                        } else {
                            MINT
                        })),
                )
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .child(if self.failure.is_some() {
                            if self.unsupported() {
                                self.t("不支持", "Unsupported")
                            } else {
                                self.t("已暂停", "Paused")
                            }
                        } else if self.previous.is_none() {
                            self.t("采样中…", "Sampling…")
                        } else {
                            self.t("实时", "Live")
                        }),
                ),
        );
        if let Some(unsupported) = self.failure {
            let text = if unsupported {
                self.t("目前仅支持 Linux 主机。", "Only Linux hosts are supported.")
            } else {
                self.t(
                    "无法读取资源数据。请检查连接及远端命令权限。",
                    "Could not read metrics. Check the connection and remote command permissions.",
                )
            };
            return panel.child(
                col()
                    .flex_1()
                    .gap_3()
                    .justify_center()
                    .items_center()
                    .text_color(rgb(MUTED))
                    .child(text)
                    .when(!unsupported, |e| {
                        e.child(
                            button("retry-probe", I::RefreshCw, self.t("重新采样", "Retry"))
                                .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
                        )
                    }),
            );
        }
        let m = self.latest().unwrap_or_default();
        let pct = |v: Option<f64>| v.map_or_else(|| "—".to_owned(), |x| format!("{x:.1}%"));
        let disk = percent(m.disk_used, m.disk_total);
        let load = m.load.map_or_else(
            || "—".into(),
            |[a, b, c]| format!("{a:.2}   {b:.2}   {c:.2}"),
        );
        let content = div()
            .flex()
            .flex_wrap()
            .w_full()
            .flex_shrink_0()
            .gap_2()
            .child(
                card("CPU", pct(m.cpu_percent), ACCENT)
                    .child(self.plot(|m| m.cpu_percent, 100., ACCENT))
                    .child(item(self.t("负载  1 / 5 / 15", "Load  1 / 5 / 15"), load)),
            )
            .child(
                card(
                    self.t("内存", "Memory"),
                    pair(m.memory_used, m.memory_total),
                    MINT,
                )
                .child(self.plot(
                    |m| percent(m.memory_used, m.memory_total),
                    100.,
                    MINT,
                )),
            )
            .when_some(m.gpu_percent, |el, utilization| {
                el.child(
                    card(
                        self.t("GPU 平均利用率", "GPU average"),
                        pct(Some(utilization)),
                        0xff9ca6,
                    )
                    .child(self.plot(|m| m.gpu_percent, 100., 0xff9ca6)),
                )
            })
            .child(
                card(
                    self.t("磁盘  /", "Disk  /"),
                    pair(m.disk_used, m.disk_total),
                    AMBER,
                )
                .child(div().rounded_full().bg(rgb(RAISED)).h(px(5.)).when_some(
                    disk,
                    |e, v| {
                        e.child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(AMBER))
                                .w(relative((v / 100.).clamp(0., 1.) as f32)),
                        )
                    },
                )),
            )
            .child(self.rates(
                self.t("磁盘 I/O", "Disk I/O"),
                |m| m.disk_read_per_sec,
                |m| m.disk_write_per_sec,
                [self.t("读", "R"), self.t("写", "W")],
            ))
            .child(self.rates(
                self.t("网络", "Network"),
                |m| m.rx_per_sec,
                |m| m.tx_per_sec,
                ["↓", "↑"],
            ))
            .child(self.process_table(cx))
            .child(self.system_info(m, cx));
        panel.child(
            col()
                .id("metrics")
                .flex_1()
                .overflow_y_scroll()
                .child(content),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{capacity, pair, percent};
    #[test]
    fn absent_and_zero_are_distinct() {
        assert_eq!(pair(None, Some(4)), "—");
        assert_eq!(percent(Some(0), Some(4)), Some(0.));
        assert_eq!(percent(Some(3), Some(0)), None);
        assert_eq!(capacity(1536.), "1.5 KiB");
    }
}
