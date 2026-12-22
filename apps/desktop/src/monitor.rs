//! On-demand, single-flight Linux sampling. The panel owns the probe, timer
//! and short history. There is no telemetry or persistent storage.
use super::*;
use ssh::{ResourceMetrics as Metrics, ResourceSample};
use std::collections::VecDeque;

const POINTS: usize = 31;
pub(super) struct Monitor {
    session: ssh::Session,
    zh: bool,
    previous: Option<ResourceSample>,
    history: VecDeque<Metrics>,
    failure: Option<bool>,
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
            probe: None,
            task: None,
        };
        panel.start(cx);
        panel
    }
    fn start(&mut self, cx: &mut Context<Self>) {
        self.failure = None;
        self.previous = None;
        self.history.clear();
        self.task = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(job) = this.update(cx, |panel, _| {
                    let session = panel.session.clone();
                    let job = tokio::spawn(async move { session.resource_sample().await });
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
    fn plot(&self, read: fn(&Metrics) -> Option<f64>, scale: f64, color: u32) -> impl IntoElement {
        let data: Vec<_> = self.history.iter().map(read).collect();
        canvas(
            |_, _, _| (),
            move |b, _, w, _| {
                let span = data.len().max(6);
                let step = b.size.width / ((span - 1) as f32);
                let mut line = PathBuilder::stroke(px(1.8));
                let mut drawing = false;
                let mut segments = 0;
                for (i, v) in data.iter().enumerate() {
                    let Some(n) = v else {
                        drawing = false;
                        continue;
                    };
                    let x = b.origin.x + step * ((span - data.len() + i) as f32);
                    let y = b.origin.y + b.size.height * (1. - (n / scale).clamp(0., 1.) as f32);
                    if drawing {
                        line.line_to(point(x, y));
                        segments += 1
                    } else {
                        line.move_to(point(x - px(1.), y));
                        line.line_to(point(x, y));
                        segments += 1;
                        drawing = true
                    }
                }
                if segments > 0
                    && let Ok(path) = line.build()
                {
                    w.paint_path(path, rgb(color))
                }
            },
        )
        .w_full()
        .h(px(31.))
    }
}

fn capacity(n: f64) -> String {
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
fn pair(used: Option<u64>, total: Option<u64>) -> String {
    match (used, total) {
        (Some(a), Some(b)) if b > 0 => format!("{} / {}", capacity(a as f64), capacity(b as f64)),
        _ => "—".into(),
    }
}
fn percent(used: Option<u64>, total: Option<u64>) -> Option<f64> {
    Some(100. * used? as f64 / total.filter(|v| *v > 0)? as f64)
}
fn card(title: &'static str, detail: String, color: u32) -> Div {
    col()
        .flex_shrink_0()
        .rounded(px(12.))
        .bg(rgb(BG))
        .p_3()
        .gap_2()
        .child(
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
        let mut panel = col().size_full().p_3().gap_2().text_size(px(13.)).child(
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
                            self.t("已暂停", "Paused")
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
        let m = self.history.back().copied().unwrap_or_default();
        let rate = |value: Option<f64>| {
            value.map_or_else(|| "—".to_owned(), |v| format!("{}/s", capacity(v)))
        };
        let peak = self
            .history
            .iter()
            .flat_map(|m| [m.rx_per_sec, m.tx_per_sec])
            .flatten()
            .fold(1., f64::max);
        let disk = percent(m.disk_used, m.disk_total);
        let load = m.load.map_or_else(
            || "—".into(),
            |[a, b, c]| format!("{a:.2}   {b:.2}   {c:.2}"),
        );
        let uptime = m.uptime_secs.map_or_else(
            || "—".into(),
            |s| {
                format!(
                    "{}d  {:02}h  {:02}m",
                    s / 86400,
                    (s / 3600) % 24,
                    (s / 60) % 60
                )
            },
        );
        let item = |name: &'static str, value: String| {
            row()
                .child(div().flex_1().text_color(rgb(MUTED)).child(name))
                .child(value)
        };
        let content = col()
            .id("metrics")
            .flex_1()
            .gap_2()
            .overflow_y_scroll()
            .child(
                card(
                    "CPU",
                    m.cpu_percent
                        .map_or_else(|| "—".into(), |n| format!("{n:.1}%")),
                    ACCENT,
                )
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
            .child(
                col()
                    .flex_shrink_0()
                    .p_3()
                    .gap_2()
                    .rounded(px(12.))
                    .bg(rgb(BG))
                    .child(
                        row()
                            .child(
                                div()
                                    .flex_1()
                                    .text_color(rgb(ACCENT))
                                    .child(format!("↓ {}", rate(m.rx_per_sec))),
                            )
                            .child(
                                div()
                                    .text_color(rgb(MINT))
                                    .child(format!("↑ {}", rate(m.tx_per_sec))),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .h(px(31.))
                            .child(self.plot(|m| m.rx_per_sec, peak, ACCENT))
                            .child(div().absolute().inset_0().child(self.plot(
                                |m| m.tx_per_sec,
                                peak,
                                MINT,
                            ))),
                    ),
            );
        panel = panel
            .child(content)
            .child(item(self.t("运行时间", "Uptime"), uptime));
        panel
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
