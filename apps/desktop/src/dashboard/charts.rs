//! Presentation only. Missing counters leave a gap, never a fabricated zero.
use super::*;
use ssh::ResourceMetrics;

fn severity(value: f64) -> u32 {
    if value >= 90. {
        0xff9ca6
    } else if value >= 70. {
        AMBER
    } else {
        MINT
    }
}

fn gauge(value: Option<f64>) -> Div {
    const R: f32 = 15.;
    let value = value.filter(|v| v.is_finite());
    let arc = canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let centre = bounds.origin + point(px(17.), px(17.));
            let at = |p: f32| {
                let a = std::f32::consts::TAU * (p - 0.25);
                centre + point(px(R * a.cos()), px(R * a.sin()))
            };
            let draw = |fraction: f32| {
                let mut path = PathBuilder::stroke(px(3.5));
                path.move_to(at(0.));
                for i in 1..=48 {
                    path.line_to(at(fraction * i as f32 / 48.));
                }
                path.build()
            };
            if let Ok(track) = draw(1.) {
                w.paint_path(track, rgb(RAISED));
            }
            if let Some(v) = value.filter(|v| *v > 0.) {
                let fraction = (v as f32 / 100.).min(1.);
                let color = rgb(severity(v));
                if let Ok(path) = draw(fraction) {
                    w.paint_path(path, color);
                    for p in [at(0.), at(fraction)] {
                        let dot = Bounds::new(
                            point(p.x - px(1.75), p.y - px(1.75)),
                            size(px(3.5), px(3.5)),
                        );
                        w.paint_quad(fill(dot, color).corner_radii(px(1.75)));
                    }
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full();
    let number = match value {
        Some(v) if v > 999. => "999+".to_owned(),
        Some(v) => format!("{v:.0}"),
        None => "—".to_owned(),
    };
    row()
        .relative()
        .size(px(34.))
        .flex_shrink_0()
        .justify_center()
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(arc)
        .child(number)
}

fn reading(label: &'static str, value: Option<f64>, caption: String) -> Div {
    row()
        .flex_1()
        .min_w_0()
        .gap(px(7.))
        .child(gauge(value))
        .child(
            col()
                .flex_1()
                .text_size(px(11.))
                .child(div().truncate().text_color(rgb(MUTED)).child(label))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(caption),
                ),
        )
}

fn short_pair(used: Option<u64>, total: Option<u64>) -> String {
    let (Some(u), Some(t)) = (used, total.filter(|n| *n > 0)) else {
        return "—".into();
    };
    let mut size = t as f64;
    let mut used = u as f64;
    let mut unit = "B";
    for next in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if size < 1024. {
            break;
        }
        size /= 1024.;
        used /= 1024.;
        unit = next;
    }
    let compact = |n: f64| {
        if n >= 100. {
            format!("{n:.0}")
        } else {
            format!("{n:.1}")
        }
    };
    format!("{} / {} {unit}", compact(used), compact(size))
}

fn speed(label: &'static str, value: Option<f64>, color: u32) -> Div {
    let text = rate(value);
    let (number, unit) = text.split_once(' ').unwrap_or((&text, ""));
    col()
        .flex_1()
        .child(div().text_size(px(11.)).text_color(rgb(color)).child(label))
        .child(
            row()
                .gap_1()
                .items_baseline()
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(number.to_owned()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child(unit.to_owned()),
                ),
        )
}

/// A fixed window makes neighbouring hosts comparable while their histories warm up.
fn timeline(m: &Monitor, label: &'static str, read: fn(&ResourceMetrics) -> Option<f64>) -> Div {
    const N: usize = 24;
    let mut values = [None; N];
    for (slot, sample) in values.iter_mut().rev().zip(m.samples().iter().rev()) {
        *slot = read(sample);
    }
    let latest = values[N - 1];
    let bars = canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let pitch = (b.size.width + px(2.)) / N as f32;
            for (i, v) in values.iter().enumerate() {
                let rect = Bounds::new(
                    point(b.origin.x + pitch * i as f32, b.origin.y),
                    size(pitch - px(2.), b.size.height),
                );
                let shade = v.map_or_else(
                    || rgb(RAISED),
                    |v| rgb(severity(v)).alpha(0.53 + 0.47 * (v as f32 / 100.).clamp(0., 1.)),
                );
                w.paint_quad(fill(rect, shade).corner_radii(px(1.)));
            }
        },
    )
    .w_full()
    .h(px(15.));
    col()
        .flex_1()
        .gap(px(3.))
        .child(
            row()
                .justify_between()
                .text_size(px(11.))
                .child(div().text_color(rgb(MUTED)).child(label))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(latest.map_or(MUTED, severity)))
                        .child(latest.map_or_else(|| "—".into(), |v| format!("{v:.1}%"))),
                ),
        )
        .child(bars)
}

impl Desktop {
    pub(super) fn watch_metrics(&self, monitor: &Monitor) -> Div {
        let m = monitor.latest().unwrap_or_default();
        let memory = |m: &ResourceMetrics| percent(m.memory_used, m.memory_total);
        let cores = m.cpu_cores.map_or_else(
            || "—".into(),
            |n| format!("{} {}", n, self.t("核", "cores")),
        );
        let load = m.load.map(|x| x[0]);
        let extra = if let Some(gpu) = m.gpu_percent {
            reading("GPU", Some(gpu), format!("{gpu:.1}%"))
        } else {
            // The ring is relative to CPU count, the caption is the same 1m load per core.
            let pressure = load
                .zip(m.cpu_cores.filter(|n| *n > 0))
                .map(|(v, n)| v * 100. / n as f64);
            reading(
                self.t("每核负载", "Load / core"),
                pressure,
                pressure.map_or_else(|| "—".into(), |v| format!("1m  {:.2}", v / 100.)),
            )
        };
        col()
            .flex_1()
            .justify_between()
            .child(
                row()
                    .gap_3()
                    .child(reading("CPU", m.cpu_percent, cores))
                    .child(reading(
                        self.t("内存", "RAM"),
                        memory(&m),
                        short_pair(m.memory_used, m.memory_total),
                    )),
            )
            .child(
                row()
                    .gap_3()
                    .child(reading(
                        self.t("磁盘 · /", "Disk · /"),
                        percent(m.disk_used, m.disk_total),
                        short_pair(m.disk_used, m.disk_total),
                    ))
                    .child(extra),
            )
            .child(
                col()
                    .rounded(px(10.))
                    .bg(rgb(BG).alpha(0.68))
                    .px(px(10.))
                    .py(px(6.))
                    .child(
                        row()
                            .gap_3()
                            .child(speed(self.t("↓ 入站", "↓ Inbound"), m.rx_per_sec, ACCENT))
                            .child(speed(self.t("↑ 出站", "↑ Outbound"), m.tx_per_sec, MINT)),
                    )
                    .child(monitor.rate_plot(|m| m.rx_per_sec, |m| m.tx_per_sec))
                    .child(
                        row()
                            .gap_3()
                            .child(speed(
                                self.t("R  读取", "R  Read"),
                                m.disk_read_per_sec,
                                MUTED,
                            ))
                            .child(speed(
                                self.t("W  写入", "W  Write"),
                                m.disk_write_per_sec,
                                MUTED,
                            )),
                    ),
            )
            .child(
                row()
                    .gap_3()
                    .child(timeline(monitor, "CPU", |m| m.cpu_percent))
                    .child(timeline(monitor, self.t("内存", "Memory"), memory)),
            )
            .child(
                row()
                    .gap_1()
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child(glyph(I::Clock, 12., MUTED))
                    .child(
                        div().flex_1().truncate().child(
                            m.uptime_secs
                                .map_or_else(|| "—".into(), |s| uptime(s, self.prefs.zh)),
                        ),
                    )
                    .child(div().truncate().child(m.load.map_or_else(
                        || "—".into(),
                        |[_, a, b]| format!("5m / 15m   {a:.2} · {b:.2}"),
                    ))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{AMBER, MINT, severity, short_pair};
    #[test]
    fn compact_capacities_share_units_and_missing_values_are_not_zero() {
        assert_eq!(short_pair(Some(512), Some(1024)), "0.5 / 1.0 KiB");
        assert_eq!(short_pair(Some(0), Some(0)), "—");
        assert_eq!(short_pair(None, Some(1024)), "—");
        assert_eq!(severity(69.9), MINT);
        assert_eq!(severity(70.), AMBER);
        assert_ne!(severity(90.), AMBER);
    }
}
