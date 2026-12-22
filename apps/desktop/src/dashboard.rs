//! Local, manually started SSH monitors. Only the user's explicit action
//! creates a transport. A saved host is never probed just to render a card.
use super::*;
use crate::monitor::{Monitor, capacity, percent};

struct Watch {
    host: Host,
    jump: Option<Host>,
    monitor: Entity<Monitor>,
    _observer: Subscription,
}
pub(super) struct Dashboard {
    pub(super) search: Field,
    active: HashMap<String, Watch>,
    failures: HashMap<String, bool>,
    detail: Option<String>,
    scroll: ScrollHandle,
    filter: Filter,
}
fn placeholder(zh: bool) -> &'static str {
    tr(
        zh,
        "搜索主机、地址或标签",
        "Search hosts, addresses or tags",
    )
}
impl Dashboard {
    pub(super) fn new(zh: bool, w: &mut Window, cx: &mut Cx) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder(placeholder(zh)));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.dashboard.scroll.set_offset(Default::default());
                cx.notify();
            }
        })
        .detach();
        Self {
            search,
            active: HashMap::new(),
            failures: HashMap::new(),
            detail: None,
            scroll: ScrollHandle::new(),
            filter: Filter::All,
        }
    }
    pub(super) fn set_language(&self, zh: bool, w: &mut Window, cx: &mut Cx) {
        self.search
            .update(cx, |s, cx| s.set_placeholder(placeholder(zh), w, cx));
        for watch in self.active.values() {
            watch.monitor.update(cx, |m, cx| m.set_language(zh, cx));
        }
    }
    pub(super) fn shared(
        &self,
        id: &str,
        session: &ssh::Session,
        cx: &Cx,
    ) -> Option<Entity<Monitor>> {
        let monitor = &self.active.get(id)?.monitor;
        monitor
            .read(cx)
            .session()
            .same_transport(session)
            .then(|| monitor.clone())
    }
    pub(super) fn count(&self) -> usize {
        self.active.len()
    }
    pub(super) fn reconcile(&mut self, records: &[Record]) {
        self.active.retain(|id, watch| {
            workspace::unchanged(records, id, &watch.host, watch.jump.as_ref())
        });
        self.failures
            .retain(|id, _| records.iter().any(|r| &r.id == id));
        self.detail.take_if(|id| !self.active.contains_key(id));
    }
    pub(super) fn escape(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.detail.take().is_none() {
            self.search.update(cx, |s, cx| s.set_value("", w, cx));
        }
        cx.notify();
    }
    fn stop(&mut self, id: &str) {
        self.detail.take_if(|d| d == id);
        self.active.remove(id);
    }
}

fn matches_host(host: &Host, q: &str) -> bool {
    q.is_empty()
        || [host.display_name(), &host.host, &host.username]
            .into_iter()
            .chain(host.tags.iter().map(String::as_str))
            .any(|s| s.to_lowercase().contains(q))
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Filter {
    #[default]
    All,
    Live,
    Idle,
}
impl Filter {
    fn includes(self, live: bool) -> bool {
        self == Self::All || (self == Self::Live) == live
    }
}

const GAP: f32 = 14.;
fn card_grid(space: f32) -> (usize, f32) {
    let columns = ((space + GAP) / (276. + GAP)).floor().max(1.) as usize;
    (
        columns,
        ((space + GAP) / columns as f32 - GAP).clamp(0., 330.),
    )
}

fn meter(name: &'static str, value: Option<f64>, color: u32) -> Div {
    let value = value.map(|v| v.clamp(0., 100.));
    let text = value.map_or_else(|| "—".into(), |v| format!("{v:.0}%"));
    let arc = canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let draw = |fraction: f32| {
                let mut path = PathBuilder::stroke(px(4.));
                for i in 0..=64 {
                    let a = std::f32::consts::TAU * (fraction * i as f32 / 64. - 0.25);
                    let p = point(
                        bounds.origin.x + px(26. + 23. * a.cos()),
                        bounds.origin.y + px(26. + 23. * a.sin()),
                    );
                    if i == 0 {
                        path.move_to(p);
                    } else {
                        path.line_to(p);
                    }
                }
                path.build()
            };
            if let Ok(track) = draw(1.) {
                w.paint_path(track, rgb(RAISED));
            }
            if let Some(v) = value.filter(|v| *v > 0.)
                && let Ok(line) = draw(v as f32 / 100.)
            {
                w.paint_path(line, rgb(if v >= 90. { 0xff9ca6 } else { color }));
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full();
    col()
        .flex_1()
        .gap_1()
        .items_center()
        .child(
            row()
                .relative()
                .size(px(52.))
                .justify_center()
                .font_weight(FontWeight::SEMIBOLD)
                .child(arc)
                .child(text),
        )
        .child(div().text_color(rgb(MUTED)).child(name))
}

fn rate(n: Option<f64>) -> String {
    n.map_or_else(|| "—".into(), |n| format!("{}/s", capacity(n)))
}
fn speed(label: &'static str, n: Option<f64>, color: u32) -> Div {
    let text = rate(n);
    let (num, unit) = text.split_once(' ').unwrap_or((&text, ""));
    col()
        .flex_1()
        .gap(px(2.))
        .child(
            row()
                .gap_1()
                .text_color(rgb(MUTED))
                .text_size(px(11.))
                .child(div().rounded_full().size(px(6.)).bg(rgb(color)))
                .child(label),
        )
        .child(
            row()
                .gap_1()
                .items_baseline()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(15.))
                        .child(num.to_owned()),
                )
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .text_size(px(11.))
                        .child(unit.to_owned()),
                ),
        )
}
fn fact(icon: I, label: &'static str, value: String) -> Div {
    row()
        .text_color(rgb(MUTED))
        .child(glyph(icon, 15., MUTED))
        .child(label)
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_right()
                .truncate()
                .text_color(rgb(TEXT))
                .child(value),
        )
}
fn uptime(secs: u64, zh: bool) -> String {
    let (days, hours, minutes) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
    match (zh, days) {
        (true, 0) => format!("已运行 {hours} 时 {minutes} 分"),
        (false, 0) => format!("Up {hours}h {minutes}m"),
        (true, _) => format!("已运行 {days} 天 {hours} 时"),
        (false, _) => format!("Up {days}d {hours}h"),
    }
}

impl Desktop {
    pub(super) fn show_dashboard(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        self.select(View::Vault, w, cx);
        self.side = Side::Dashboard;
        w.focus(&self.root, cx);
        cx.notify();
    }

    pub(super) fn start_watch(
        &mut self,
        id: String,
        host: Host,
        jump: Option<Host>,
        session: ssh::Session,
        cx: &mut Cx,
    ) {
        if id.is_empty() || !workspace::unchanged(&self.records, &id, &host, jump.as_ref()) {
            self.overlay = Overlay::Error(
                self.t(
                    "主机配置已变更，请重新连接。",
                    "Host settings changed. Reconnect to monitor.",
                )
                .into(),
            );
            return;
        }
        let monitor = cx.new(|cx| Monitor::new(session, self.prefs.zh, cx));
        let key = id.clone();
        let observer = cx.observe(&monitor, move |this, view, cx| {
            if !this
                .dashboard
                .active
                .get(&key)
                .is_some_and(|w| w.monitor.entity_id() == view.entity_id())
            {
                return;
            }
            let m = view.read(cx);
            if m.failed() || m.session().is_closed() {
                this.dashboard.failures.insert(key.clone(), m.unsupported());
                this.dashboard.stop(&key);
                cx.notify();
            } else if this.view == View::Vault && this.side == Side::Dashboard {
                cx.notify();
            }
        });
        self.dashboard.failures.remove(&id);
        self.dashboard.active.insert(
            id,
            Watch {
                host,
                jump,
                monitor,
                _observer: observer,
            },
        );
        cx.notify();
    }

    fn watch_card(&self, id: &str, h: &Host, width: f32, cx: &Cx) -> Div {
        let watch = self.dashboard.active.get(id);
        let detail = self.dashboard.detail.as_deref() == Some(id);
        let failure = self.dashboard.failures.get(id);
        let (status, color) = match watch {
            Some(w) if w.monitor.read(cx).latest().is_some() => (self.t("监控中", "Live"), MINT),
            Some(_) => (self.t("采样中", "Sampling"), ACCENT),
            None => match failure {
                Some(true) => (self.t("仅 Linux", "Linux only"), AMBER),
                Some(false) => (self.t("已中断", "Interrupted"), AMBER),
                None => (self.t("未监控", "Idle"), MUTED),
            },
        };
        let mut card = col()
            .w(px(width))
            .h(px(388.))
            .flex_shrink_0()
            .gap(px(14.))
            .rounded(px(18.))
            .p(px(15.))
            .text_size(px(12.))
            .bg(rgb(SIDE))
            .border_1()
            .border_color(rgb(if detail { ACCENT } else { RAISED }))
            .child(
                row()
                    .gap(px(10.))
                    .child(termferry_icons::badge(&self.os_for(h), 36.))
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(h.display_name().to_owned()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_color(rgb(MUTED))
                                    .child(h.host.clone()),
                            ),
                    )
                    .child(
                        row()
                            .gap_1()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .px_2()
                            .py_1()
                            .rounded_full()
                            .bg(rgb(color).alpha(0.11))
                            .text_color(rgb(color))
                            .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
                            .child(status),
                    ),
            );
        card = card.child(if let Some(w) = watch {
            self.watch_metrics(w.monitor.read(cx))
        } else {
            self.saved_profile(h)
        });
        let key = id.to_owned();
        let label = if watch.is_some() {
            self.t("停止", "Stop")
        } else if failure.is_some() {
            self.t("重试", "Retry")
        } else {
            self.t("开始监控", "Monitor")
        };
        let mut actions = row().gap_1().child(
            button(format!("ssh-{id}"), I::Terminal, "SSH")
                .bg(rgb(RAISED))
                .px_1()
                .gap_1()
                .justify_center()
                .flex_1()
                .role(Role::Button)
                .aria_label(format!("SSH · {}", h.display_name()))
                .on_click(
                    cx.listener(move |this, _, w, cx| this.connect_id(&key, Placement::New, w, cx)),
                ),
        );
        if watch.is_some() {
            let key = id.to_owned();
            let desc = if detail {
                self.t("收起", "Hide")
            } else {
                self.t("详情", "Details")
            };
            actions = actions.child(
                button(format!("details-{id}"), I::PanelRight, desc)
                    .px_1()
                    .gap_1()
                    .justify_center()
                    .flex_1()
                    .role(Role::Button)
                    .aria_label(format!("{} · {}", desc, h.display_name()))
                    .bg(rgb(if detail { 0x32496c } else { RAISED }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dashboard.detail = (!detail).then(|| key.clone());
                        cx.notify();
                    })),
            );
        }
        let key = id.to_owned();
        card.child(
            actions.child(
                button(
                    format!("watch-{id}"),
                    if watch.is_some() { I::Square } else { I::Play },
                    label,
                )
                .role(Role::Button)
                .aria_label(format!("{} · {}", label, h.display_name()))
                .px_1()
                .gap_1()
                .justify_center()
                .flex_1()
                .bg(rgb(if watch.is_some() { RAISED } else { 0x32496c }))
                .tooltip(chrome::tip(if watch.is_some() {
                    self.t("停止这台主机的监控", "Stop monitoring this host")
                } else {
                    self.t(
                        "通过 SSH 只读采样 Linux 资源，切换页面后继续",
                        "Read Linux metrics over SSH, including in the background",
                    )
                }))
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.dashboard.active.contains_key(&key) {
                        this.dashboard.stop(&key);
                        cx.notify();
                    } else {
                        this.connect_id(&key, Placement::Monitor, w, cx);
                    }
                })),
            ),
        )
    }

    fn watch_metrics(&self, monitor: &Monitor) -> Div {
        let m = monitor.latest().unwrap_or_default();
        let cores = m.cpu_cores.map_or_else(
            || "—".into(),
            |n| format!("{} {}", n, self.t("核", "cores")),
        );
        col()
            .flex_1()
            .justify_between()
            .child(
                row()
                    .gap_1()
                    .child(meter("CPU", m.cpu_percent, ACCENT))
                    .child(meter(
                        self.t("内存", "RAM"),
                        percent(m.memory_used, m.memory_total),
                        MINT,
                    ))
                    .child(meter(
                        self.t("根分区", "Root"),
                        percent(m.disk_used, m.disk_total),
                        AMBER,
                    ))
                    .when_some(m.gpu_percent, |r, v| {
                        r.child(meter("GPU", Some(v), 0xff9ca6))
                    }),
            )
            .child(
                col()
                    .bg(rgb(BG))
                    .rounded(px(12.))
                    .px_3()
                    .py_2()
                    .gap_1()
                    .child(
                        row()
                            .child(speed(self.t("网络接收", "Download"), m.rx_per_sec, ACCENT))
                            .child(speed(self.t("网络发送", "Upload"), m.tx_per_sec, MINT)),
                    )
                    .child(monitor.rate_plot(|m| m.rx_per_sec, |m| m.tx_per_sec))
                    .child(
                        row()
                            .child(speed(
                                self.t("磁盘读取", "Disk read"),
                                m.disk_read_per_sec,
                                AMBER,
                            ))
                            .child(speed(
                                self.t("磁盘写入", "Disk write"),
                                m.disk_write_per_sec,
                                0xff9ca6,
                            )),
                    ),
            )
            .child(
                row()
                    .gap_1()
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child(glyph(I::Clock, 13., MUTED))
                    .child(
                        div().flex_1().truncate().child(
                            m.uptime_secs
                                .map_or_else(|| "—".into(), |s| uptime(s, self.prefs.zh)),
                        ),
                    )
                    .child(cores),
            )
    }

    fn saved_profile(&self, h: &Host) -> Div {
        let linked = |id: &Option<String>, default: &str| {
            id.as_ref()
                .map_or(default, |id| {
                    self.records
                        .iter()
                        .find(|r| &r.id == id)
                        .map_or("—", Record::label)
                })
                .to_owned()
        };
        let user = if h.username.is_empty() {
            "—"
        } else {
            &h.username
        };
        let tags = if h.tags.is_empty() {
            "—".to_owned()
        } else {
            h.tags.join("  ·  ")
        };
        col()
            .flex_1()
            .bg(rgb(BG))
            .rounded(px(12.))
            .p_3()
            .justify_between()
            .child(fact(I::Terminal, self.t("用户名", "User"), user.to_owned()))
            .child(fact(I::Network, self.t("端口", "Port"), h.port.to_string()))
            .child(fact(
                I::KeyRound,
                self.t("身份", "Identity"),
                linked(&h.identity_id, "—"),
            ))
            .child(div().h(px(1.)).bg(rgb(RAISED)))
            .child(fact(
                I::ArrowRightLeft,
                self.t("跳板机", "Jump host"),
                linked(&h.jump_id, self.t("直连", "Direct")),
            ))
            .child(fact(
                I::FolderOpen,
                self.t("分组", "Group"),
                linked(&h.group_id, self.t("未分组", "Ungrouped")),
            ))
            .child(fact(I::Tags, self.t("标签", "Tags"), tags))
    }

    pub(super) fn dashboard_view(&self, w: &Window, cx: &Cx) -> Div {
        let dash = &self.dashboard;
        let query = dash.search.read(cx).value().trim().to_lowercase();
        let mut hosts: Vec<_> = self
            .records
            .iter()
            .filter_map(|r| match &r.data {
                Data::Host(h) => Some((r.id.as_str(), h)),
                _ => None,
            })
            .collect();
        let total = hosts.len();
        let detail = dash.detail.as_ref().and_then(|id| dash.active.get(id));
        let count = dash.count();
        let width = f32::from(w.viewport_size().width) - 185.;
        let narrow = width < 755.;
        let (columns, card_width) =
            card_grid(width - 40. - if detail.is_some() { 348. } else { 0. });
        let filters = row()
            .gap_1()
            .flex_shrink_0()
            .px_4()
            .pt_3()
            .text_size(px(12.))
            .children(
                [
                    ("all", Filter::All, self.t("全部", "All"), total),
                    ("live", Filter::Live, self.t("监控中", "Monitoring"), count),
                    (
                        "idle",
                        Filter::Idle,
                        self.t("未监控", "Idle"),
                        total.saturating_sub(count),
                    ),
                ]
                .map(|(id, f, label, n)| {
                    let active = f == dash.filter;
                    row()
                        .id(id)
                        .role(Role::Button)
                        .aria_label(label)
                        .cursor_pointer()
                        .h(px(30.))
                        .rounded_full()
                        .px_3()
                        .text_color(rgb(if active { TEXT } else { MUTED }))
                        .when(active, |e| e.bg(rgb(RAISED)))
                        .hover(|s| s.bg(rgb(SIDE)))
                        .child(label)
                        .child(
                            div()
                                .text_color(rgb(if f == Filter::Live && n > 0 {
                                    MINT
                                } else {
                                    MUTED
                                }))
                                .child(n.to_string()),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dashboard.filter = f;
                            this.dashboard.scroll.set_offset(Default::default());
                            this.dashboard.detail = None;
                            cx.notify();
                        }))
                }),
            );
        let head = row()
            .h(px(54.))
            .flex_shrink_0()
            .px_4()
            .bg(rgb(SIDE))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.t("仪表盘", "Dashboard")),
            )
            .child(div().flex_1())
            .child(
                row()
                    .w(px(if narrow { 210. } else { 258. }))
                    .h(px(32.))
                    .pl_2()
                    .bg(rgb(BG))
                    .rounded(px(10.))
                    .child(glyph(I::Search, 15., MUTED))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&dash.search).appearance(false).cleanable(true)),
                    ),
            )
            .when(count > 0, |e| {
                e.child(
                    button(
                        "stop-all-watches",
                        I::Square,
                        self.t("全部停止", "Stop all"),
                    )
                    .role(Role::Button)
                    .aria_label(self.t("全部停止", "Stop all"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dashboard.active.clear();
                        this.dashboard.filter = Filter::All;
                        this.dashboard.detail = None;
                        cx.notify();
                    })),
                )
            });
        hosts.retain(|(id, h)| {
            dash.filter.includes(dash.active.contains_key(*id)) && matches_host(h, &query)
        });
        hosts.sort_by_cached_key(|(_, h)| h.display_name().to_lowercase());
        let mut content = col()
            .id("dashboard-scroll")
            .flex_1()
            .p_4()
            .gap_3()
            .track_scroll(&dash.scroll)
            .overflow_y_scroll();
        if hosts.is_empty() {
            content =
                content.child(
                    col()
                        .flex_1()
                        .justify_center()
                        .items_center()
                        .gap_3()
                        .child(glyph(I::Server, 36., MUTED))
                        .child(if total == 0 {
                            self.t("添加主机后即可按需监控", "Add a host to start monitoring")
                        } else {
                            self.t("没有匹配的主机", "No matching hosts")
                        })
                        .when(total == 0, |e| {
                            e.child(
                                button("dashboard-add", I::Plus, self.t("新建主机", "New host"))
                                    .bg(rgb(RAISED))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.open(Page::Host(None), w, cx)
                                    })),
                            )
                        }),
                );
        } else {
            for chunk in hosts.chunks(columns) {
                content = content.child(
                    row().flex_shrink_0().gap(px(GAP)).children(
                        chunk
                            .iter()
                            .map(|(id, h)| self.watch_card(id, h, card_width, cx)),
                    ),
                );
            }
        }
        let mut body = div().flex().flex_1().min_h_0().child(content);
        if let Some(watch) = detail {
            body = body.child(
                col()
                    .flex_shrink_0()
                    .w(px(332.))
                    .bg(rgb(SIDE))
                    .mt_4()
                    .mr_4()
                    .mb_4()
                    .rounded(px(15.))
                    .overflow_hidden()
                    .child(
                        row()
                            .flex_shrink_0()
                            .pl_3()
                            .pr_2()
                            .pt_2()
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(watch.host.display_name().to_string()),
                            )
                            .child(
                                button("hide-details", I::X, "")
                                    .role(Role::Button)
                                    .aria_label(self.t("关闭详情", "Close details"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dashboard.detail = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(col().flex_1().child(watch.monitor.clone())),
            );
        }
        col()
            .flex_1()
            .h_full()
            .child(head)
            .child(filters)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{Filter, GAP, Host, card_grid, matches_host, rate, uptime};

    #[test]
    fn portrait_cards_fit_even_with_details_at_minimum_window_width() {
        for width in 890..=3000 {
            for panel in [0., 348.] {
                let space = width as f32 - 185. - 40. - panel;
                let (cols, size) = card_grid(space);
                assert!((276.0..=330.).contains(&size));
                assert!(size * cols as f32 + GAP * (cols - 1) as f32 <= space + 0.01);
            }
        }
        assert_eq!(card_grid(1055.).0, 3);
        assert_eq!(card_grid(707.).0, 2);
        assert_eq!(card_grid(567.).0, 2);
    }
    #[test]
    fn filters_partition_saved_hosts() {
        for live in [true, false] {
            assert!(Filter::All.includes(live));
            assert_eq!(Filter::Live.includes(live), live);
            assert_eq!(Filter::Idle.includes(live), !live);
        }
        assert_eq!(uptime(93600, true), "已运行 1 天 2 时");
        assert_eq!(uptime(3660, false), "Up 1h 1m");
    }
    #[test]
    fn dashboard_search_is_independent_of_host_group() {
        let h = Host {
            label: "Build".into(),
            host: "ci.example".into(),
            group_id: Some("demo".into()),
            tags: vec!["开发".into()],
            ..Default::default()
        };
        for q in ["", "build", "ci.", "开发"] {
            assert!(matches_host(&h, q))
        }
        assert!(!matches_host(&h, "other"));
        assert_eq!(rate(None), "—");
        assert_eq!(rate(Some(0.)), "0.0 B/s");
    }
}
