//! Local, manually started SSH monitors. Only the user's explicit action
//! creates a transport. A saved host is never probed just to render a card.
use super::*;
use crate::monitor::{Monitor, capacity, percent};
use ssh::ResourceMetrics;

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

fn bar(name: &'static str, value: Option<f64>, color: u32) -> Div {
    let label = value.map_or_else(|| "—".into(), |v| format!("{v:.0}%"));
    let color = if value.is_some_and(|x| x >= 90.) {
        AMBER
    } else {
        color
    };
    col()
        .flex_1()
        .gap(px(6.))
        .child(
            row()
                .gap_1()
                .child(div().flex_1().text_color(rgb(MUTED)).child(name))
                .child(div().text_color(rgb(color)).child(label)),
        )
        .child(
            div()
                .h(px(5.))
                .rounded_full()
                .bg(rgb(RAISED))
                .when_some(value, |e, v| {
                    e.child(
                        div()
                            .rounded_full()
                            .h_full()
                            .bg(rgb(color))
                            .w(relative((v / 100.).clamp(0., 1.) as f32)),
                    )
                }),
        )
}
fn rate(n: Option<f64>) -> String {
    n.map_or_else(|| "—".into(), |n| format!("{}/s", capacity(n)))
}
fn rates(
    icon: I,
    name: &'static str,
    labels: [&str; 2],
    incoming: Option<f64>,
    outgoing: Option<f64>,
) -> Div {
    row()
        .gap_1()
        .child(glyph(icon, 14., MUTED))
        .child(div().text_color(rgb(MUTED)).child(name))
        .child(
            div()
                .flex_1()
                .text_right()
                .child(format!("{} {}", labels[0], rate(incoming))),
        )
        .child(
            div()
                .flex_1()
                .text_right()
                .child(format!("{} {}", labels[1], rate(outgoing))),
        )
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
        self.dashboard.scroll.set_offset(Default::default());
        cx.notify();
    }

    fn watch_card(&self, id: &str, h: &Host, cx: &Cx) -> Div {
        let zh = self.prefs.zh;
        let watch = self.dashboard.active.get(id);
        let metrics = watch.and_then(|w| w.monitor.read(cx).latest());
        let detail = self.dashboard.detail.as_deref() == Some(id);
        let failure = self.dashboard.failures.get(id);
        let address = if h.host.contains(':') {
            format!("[{}]:{}", h.host, h.port)
        } else {
            format!("{}:{}", h.host, h.port)
        };
        let (status, color) = match (metrics, watch.is_some(), failure) {
            (Some(m), _, _) => (
                m.uptime_secs.map_or_else(
                    || self.t("实时", "Live").to_string(),
                    |secs| {
                        let (days, hours, minutes) =
                            (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
                        match (zh, days) {
                            (true, 0) => format!("已运行 {hours} 时 {minutes} 分"),
                            (false, 0) => format!("Up {hours}h {minutes}m"),
                            (true, _) => format!("已运行 {days} 天 {hours} 时"),
                            (false, _) => format!("Up {days}d {hours}h"),
                        }
                    },
                ),
                MINT,
            ),
            (_, true, _) => (self.t("采样中…", "Sampling…").into(), ACCENT),
            (_, _, Some(true)) => (self.t("仅支持 Linux", "Linux only").into(), AMBER),
            (_, _, Some(false)) => (self.t("采样中断", "Unavailable").into(), AMBER),
            _ => (self.t("未连接", "Disconnected").into(), MUTED),
        };
        let mut card = col()
            .w_full()
            .gap_3()
            .rounded(px(16.))
            .p(px(14.))
            .text_size(px(12.))
            .bg(rgb(SIDE))
            .border_1()
            .border_color(rgb(if detail { ACCENT } else { SIDE }))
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
                            .child(div().truncate().text_color(rgb(MUTED)).child(address)),
                    )
                    .child(
                        row()
                            .gap_1()
                            .text_color(rgb(color))
                            .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
                            .child(status),
                    ),
            );
        if watch.is_some() {
            card = card.child(self.watch_metrics(metrics.unwrap_or_default()));
        }
        let key = id.to_owned();
        let label = if watch.is_some() {
            self.t("停止", "Stop")
        } else if failure.is_some() {
            self.t("重试", "Retry")
        } else {
            self.t("开始监控", "Monitor")
        };
        let mut actions = row()
            .gap_1()
            .child(
                button(format!("ssh-{id}"), I::Terminal, "SSH")
                    .role(Role::Button)
                    .aria_label(format!("SSH · {}", h.display_name()))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.connect_id(&key, Placement::New, w, cx)
                    })),
            )
            .child(div().flex_1());
        if watch.is_some() {
            let key = id.to_owned();
            let desc = if detail {
                self.t("收起", "Hide")
            } else {
                self.t("详情", "Details")
            };
            actions = actions.child(
                button(format!("details-{id}"), I::PanelRight, desc)
                    .role(Role::Button)
                    .aria_label(format!("{} · {}", desc, h.display_name()))
                    .when(detail, |e| e.bg(rgb(RAISED)))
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

    fn watch_metrics(&self, m: ResourceMetrics) -> Div {
        col()
            .gap_2()
            .p(px(11.))
            .rounded(px(11.))
            .bg(rgb(BG))
            .child(
                row()
                    .gap_3()
                    .child(bar("CPU", m.cpu_percent, ACCENT))
                    .child(bar(
                        self.t("内存", "RAM"),
                        percent(m.memory_used, m.memory_total),
                        MINT,
                    ))
                    .child(bar(
                        self.t("磁盘 /", "Disk /"),
                        percent(m.disk_used, m.disk_total),
                        AMBER,
                    )),
            )
            .when_some(m.gpu_percent, |e, v| e.child(bar("GPU", Some(v), MINT)))
            .child(div().h(px(1.)).mt_1().bg(rgb(RAISED)))
            .child(rates(
                I::HardDrive,
                "I/O",
                [self.t("读", "R"), self.t("写", "W")],
                m.disk_read_per_sec,
                m.disk_write_per_sec,
            ))
            .child(rates(
                I::Network,
                self.t("网络", "Net"),
                ["↓", "↑"],
                m.rx_per_sec,
                m.tx_per_sec,
            ))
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
        let columns =
            (((width - 32. - if detail.is_some() { 344. } else { 0. }) / 332.) as u16).clamp(1, 5);
        let zh = self.prefs.zh;
        let caption = if zh {
            format!("{count} 台监控中  /  共 {total} 台")
        } else {
            format!("{count} monitoring  /  {total} total")
        };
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
                        this.dashboard.detail = None;
                        cx.notify();
                    })),
                )
            });
        hosts.retain(|(_, h)| matches_host(h, &query));
        hosts.sort_by_cached_key(|(id, h)| {
            (
                !dash.active.contains_key(*id),
                h.display_name().to_lowercase(),
            )
        });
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
            for active in [true, false] {
                let cards: Vec<_> = hosts
                    .iter()
                    .filter(|(id, _)| dash.active.contains_key(*id) == active)
                    .collect();
                if cards.is_empty() {
                    continue;
                }
                let title = if active {
                    self.t("正在监控", "Monitoring")
                } else {
                    self.t("未监控", "Not monitored")
                };
                content = content
                    .child(
                        row()
                            .flex_shrink_0()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(div().text_color(rgb(MUTED)).child(cards.len().to_string())),
                    )
                    .child(
                        div()
                            .grid()
                            .flex_shrink_0()
                            .grid_cols(columns)
                            .gap_3()
                            .w_full()
                            .children(cards.into_iter().map(|(id, h)| self.watch_card(id, h, cx))),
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
            .child(
                row()
                    .flex_shrink_0()
                    .px_4()
                    .pt_3()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(div().flex_1().child(caption))
                    .child(if count == 0 {
                        self.t(
                            "点击开始监控后才会连接",
                            "Hosts connect only when you start monitoring",
                        )
                    } else {
                        self.t(
                            "切换页面后继续监控，退出应用时停止",
                            "Monitoring continues until stopped or the app quits",
                        )
                    }),
            )
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{Host, matches_host, rate};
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
