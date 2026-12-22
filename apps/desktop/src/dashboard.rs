//! Local, manually started SSH monitors. Only the user's explicit action
//! creates a transport. A saved host is never probed just to render a card.
use super::*;
mod batch;
mod cards;
use batch::{Group, Queue};
mod charts;
use crate::monitor::{Monitor, capacity, percent};

struct Watch {
    host: Host,
    jump: Option<Host>,
    monitor: Entity<Monitor>,
    _observer: Subscription,
}
enum Failure {
    Unsupported,
    Interrupted,
    Connection(String),
}
pub(super) struct Dashboard {
    pub(super) search: Field,
    active: HashMap<String, Watch>,
    failures: HashMap<String, Failure>,
    queue: Queue,
    samples_changed: bool,
    detail: Option<String>,
    scroll: ScrollHandle,
    filter: Filter,
    group: Group,
    compact: bool,
}
fn placeholder(zh: bool) -> &'static str {
    tr(zh, "搜索主机、分组或标签", "Search hosts, groups or tags")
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
            group: Group::All,
            queue: Queue::default(),
            samples_changed: false,
            compact: false,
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
    pub(super) fn active_for(&self, id: &str) -> bool {
        self.active.contains_key(id)
    }
    pub(super) fn count(&self) -> usize {
        self.active.len() + self.queue.ids.len()
    }
    pub(super) fn connect_failed(&mut self, id: String, error: String) {
        self.failures.insert(id, Failure::Connection(error));
    }
    pub(super) fn reconcile(&mut self, records: &[Record]) {
        self.active.retain(|id, watch| {
            workspace::unchanged(records, id, &watch.host, watch.jump.as_ref())
        });
        self.failures
            .retain(|id, _| records.iter().any(|r| &r.id == id));
        self.detail.take_if(|id| !self.active.contains_key(id));
        if let Group::Named(id) = &self.group
            && !records
                .iter()
                .any(|r| &r.id == id && matches!(r.data, Data::Group(_)))
        {
            self.group = Group::All;
        }
    }
    pub(super) fn escape(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.detail.take().is_none() {
            if self.group != Group::All {
                self.choose_group(Group::All);
            } else {
                self.search.update(cx, |s, cx| s.set_value("", w, cx));
            }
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

const GAP: f32 = 12.;
fn card_grid(space: f32) -> (usize, f32) {
    let columns = ((space + GAP) / (292. + GAP)).floor().max(1.) as usize;
    (
        columns,
        ((space + GAP) / columns as f32 - GAP).clamp(0., 390.),
    )
}

fn rate(n: Option<f64>) -> String {
    n.map_or_else(|| "—".into(), |n| format!("{}/s", capacity(n)))
}
fn total_rate(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    values.flatten().reduce(|a, b| a + b)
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
                this.dashboard.failures.insert(
                    key.clone(),
                    if m.unsupported() {
                        Failure::Unsupported
                    } else {
                        Failure::Interrupted
                    },
                );
                this.dashboard.stop(&key);
                cx.notify();
            } else if this.view == View::Vault && this.side == Side::Dashboard {
                this.dashboard.samples_changed = true;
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

    fn record_label(&self, id: &str) -> &str {
        self.records
            .iter()
            .find(|r| r.id == id)
            .map_or("—", Record::label)
    }

    fn fleet_summary(&self, width: f32, visible: &[(&str, &Host)], cx: &Cx) -> Div {
        let samples: Vec<_> = visible
            .iter()
            .filter_map(|(id, _)| self.dashboard.active.get(*id))
            .filter_map(|w| w.monitor.read(cx).latest())
            .collect();
        let metric = |label: &'static str, value: String, color: u32| {
            row()
                .gap_1()
                .text_size(px(12.))
                .child(div().text_color(rgb(MUTED)).child(label))
                .child(
                    div()
                        .text_color(rgb(color))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(value),
                )
        };
        let pct = |v: Option<f64>| v.map_or_else(|| "—".into(), |n| format!("{n:.1}%"));
        let avg = |values: Vec<f64>| {
            pct((!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64))
        };
        let cpu = avg(samples.iter().filter_map(|s| s.cpu_percent).collect());
        let ram = avg(samples
            .iter()
            .filter_map(|s| percent(s.memory_used, s.memory_total))
            .collect());
        row()
            .gap_3()
            .child(metric(self.t("平均 CPU", "Avg CPU"), cpu, ACCENT))
            .child(metric(self.t("平均内存", "Avg RAM"), ram, MINT))
            .when(width >= 890., |el| {
                el.child(metric(
                    "↓",
                    rate(total_rate(samples.iter().map(|s| s.rx_per_sec))),
                    ACCENT,
                ))
                .child(metric(
                    "↑",
                    rate(total_rate(samples.iter().map(|s| s.tx_per_sec))),
                    MINT,
                ))
            })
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
        hosts.retain(|(_, h)| {
            matches_host(h, &query)
                || h.group_id
                    .as_ref()
                    .is_some_and(|id| self.record_label(id).to_lowercase().contains(&query))
        });
        let group_bar = self.group_bar(&hosts, cx);
        hosts.retain(|(_, h)| dash.group.includes(h));
        let shown = hosts.len();
        let detail = dash.detail.as_ref().and_then(|id| dash.active.get(id));
        let count = hosts.iter().filter(|(id, _)| self.watching(id)).count();
        let width = f32::from(w.viewport_size().width) - 185.;
        let narrow = width < 820.;
        let space = width - 40. - if detail.is_some() { 348. } else { 0. };
        let (columns, card_width) = card_grid(space);
        let filters = row()
            .gap_1()
            .flex_shrink_0()
            .px_4()
            .pt_3()
            .text_size(px(12.))
            .children(
                [
                    ("all", Filter::All, self.t("全部", "All"), shown),
                    ("live", Filter::Live, self.t("监控中", "Monitoring"), count),
                    (
                        "idle",
                        Filter::Idle,
                        self.t("未监控", "Idle"),
                        shown.saturating_sub(count),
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
        let filters = filters.child(div().flex_1()).when(count > 0, |el| {
            el.child(self.fleet_summary(width, &hosts, cx))
        });
        hosts.retain(|(id, _)| dash.filter.includes(self.watching(id)));
        hosts.sort_by_cached_key(|(_, h)| h.display_name().to_lowercase());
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
                    .w(px(if narrow { 164. } else { 248. }))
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
            .child(
                row()
                    .gap(px(2.))
                    .p(px(2.))
                    .bg(rgb(BG))
                    .rounded(px(10.))
                    .children(
                        [
                            (
                                "watch-grid",
                                I::LayoutGrid,
                                false,
                                self.t("卡片视图", "Cards"),
                            ),
                            ("watch-list", I::List, true, self.t("列表视图", "List")),
                        ]
                        .map(|(id, icon, compact, title)| {
                            let active = dash.compact == compact;
                            row()
                                .id(id)
                                .cursor_pointer()
                                .size(px(28.))
                                .justify_center()
                                .rounded(px(8.))
                                .when(active, |el| el.bg(rgb(RAISED)))
                                .hover(|s| s.bg(rgb(RAISED).alpha(0.6)))
                                .role(Role::Button)
                                .aria_label(title)
                                .tooltip(chrome::tip(title))
                                .child(glyph(icon, 15., if active { TEXT } else { MUTED }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.dashboard.compact = compact;
                                    this.dashboard.scroll.set_offset(Default::default());
                                    cx.notify()
                                }))
                        }),
                    ),
            )
            .child(self.batch_actions(&hosts, !query.is_empty(), cx));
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
        } else if dash.compact {
            content = content
                .gap_2()
                .children(hosts.iter().map(|(id, h)| self.watch_row(id, h, space, cx)));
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
        col().flex_1().h_full().bg(rgb(SIDE)).child(head).child(
            col()
                .flex_1()
                .bg(rgb(BG))
                .rounded_tl(px(16.))
                .overflow_hidden()
                .child(filters)
                .children(group_bar)
                .child(body),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Filter, GAP, Host, card_grid, matches_host, rate, total_rate, uptime};

    #[test]
    fn portrait_cards_fit_even_with_details_at_minimum_window_width() {
        for width in 890..=3000 {
            for panel in [0., 348.] {
                let space = width as f32 - 185. - 40. - panel;
                let (cols, size) = card_grid(space);
                assert!((292.0..=390.).contains(&size));
                assert!(size * cols as f32 + GAP * (cols - 1) as f32 <= space + 0.01);
            }
        }
        assert_eq!(card_grid(1055.).0, 3);
        assert_eq!(card_grid(707.).0, 2);
        assert_eq!(card_grid(596.).0, 2);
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
        assert_eq!(total_rate([None, None].into_iter()), None);
        assert_eq!(total_rate([None, Some(0.), Some(7.)].into_iter()), Some(7.));
        assert_eq!(rate(None), "—");
        assert_eq!(rate(Some(0.)), "0.0 B/s");
    }
}
