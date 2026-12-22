//! A batch is an explicit snapshot of the visible hosts, never a standing rule.
//! Authentication stays in the normal per-host SSH flow, including jump hosts.
use super::*;
use std::collections::{HashSet, VecDeque};

const PARALLEL: usize = 4;

#[derive(Default)]
pub(super) struct Queue {
    order: VecDeque<String>,
    pub(super) ids: HashSet<String>,
}

impl Queue {
    fn push(&mut self, id: &str) {
        if self.ids.insert(id.to_owned()) {
            self.order.push_back(id.to_owned());
        }
    }

    fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.order.retain(|id| {
            if keep(id) {
                return true;
            }
            self.ids.remove(id);
            false
        });
    }

    fn take(&mut self, pending: usize) -> Option<String> {
        if pending >= PARALLEL {
            return None;
        }
        let id = self.order.pop_front()?;
        self.ids.remove(&id);
        Some(id)
    }
}

#[derive(Default, Clone, PartialEq)]
pub(super) enum Group {
    #[default]
    All,
    Ungrouped,
    Named(String),
}

impl Group {
    pub(super) fn includes(&self, h: &Host) -> bool {
        match self {
            Self::All => true,
            Self::Ungrouped => h.group_id.is_none(),
            Self::Named(id) => h.group_id.as_ref() == Some(id),
        }
    }
}

// No passwords / private keys copied to the queue. A changed endpoint,
// jump host or identity invalidates the queued request on store reload.
fn same_route(before: &[Record], after: &[Record], id: &str) -> bool {
    fn find<'a>(records: &'a [Record], key: &str) -> Option<&'a Record> {
        records.iter().find(|r| r.id == key)
    }
    let host = |key: &str| {
        let old = find(before, key)?;
        let Data::Host(h) = &old.data else {
            return None;
        };
        (Some(old) == find(after, key)
            && h.identity_id
                .as_ref()
                .is_none_or(|key| find(before, key) == find(after, key)))
        .then_some(h)
    };
    host(id).is_some_and(|h| h.jump_id.as_ref().is_none_or(|key| host(key).is_some()))
}

impl Dashboard {
    pub(crate) fn reconcile_queue(&mut self, before: &[Record], after: &[Record]) {
        self.queue.retain(|id| same_route(before, after, id));
    }
    pub(super) fn queued(&self, id: &str) -> bool {
        self.queue.ids.contains(id)
    }
    pub(super) fn unqueue(&mut self, id: &str) {
        self.queue.retain(|key| key != id);
    }
    pub(super) fn choose_group(&mut self, group: Group) {
        self.group = group;
        self.detail = None;
        self.scroll.set_offset(Default::default());
    }
}

impl Desktop {
    pub(super) fn watching(&self, id: &str) -> bool {
        self.dashboard.queued(id) || self.dashboard.active_for(id) || self.monitor_connecting(id)
    }

    // The desktop tick also runs when the user moves to another tab. Count
    // unanswered prompts towards the limit so a large group cannot open
    // hundreds of simultaneous fingerprint or password requests.
    pub(crate) fn advance_monitors(&mut self, w: &mut Window, cx: &mut Cx) {
        // Coalesce redraws across the fleet. Status changes and input events
        // are immediate, sampling charts refresh at most once per tick.
        if std::mem::take(&mut self.dashboard.samples_changed)
            && self.view == View::Vault
            && self.side == Side::Dashboard
        {
            cx.notify();
        }
        if self.dashboard.queue.order.is_empty() || self.closing.is_some() {
            return;
        }
        let mut pending = self
            .pending
            .iter()
            .filter(|p| p.monitor_id().is_some())
            .count();
        while let Some(id) = self.dashboard.queue.take(pending) {
            if self.dashboard.active_for(&id) || self.monitor_connecting(&id) {
                continue;
            }
            let Some(host) = self.records.iter().find_map(|r| match &r.data {
                Data::Host(h) if r.id == id => Some(h.clone()),
                _ => None,
            }) else {
                continue;
            };
            self.start_background_monitor(id, host, w, cx);
            pending += 1;
        }
    }

    fn apply_batch(&mut self, ids: &[String], start: bool, w: &mut Window, cx: &mut Cx) {
        if start {
            for id in ids {
                if !self.watching(id) {
                    self.dashboard.queue.push(id);
                }
            }
            if self.dashboard.filter == Filter::Idle {
                self.dashboard.filter = Filter::All;
            }
            self.advance_monitors(w, cx);
        } else {
            let targets: HashSet<_> = ids.iter().cloned().collect();
            self.dashboard.queue.retain(|id| !targets.contains(id));
            self.pending
                .retain(|p| p.monitor_id().is_none_or(|id| !targets.contains(id)));
            for id in ids {
                self.dashboard.stop(id);
            }
            if self.dashboard.filter == Filter::Live {
                self.dashboard.filter = Filter::All;
            }
        }
        cx.notify();
    }

    pub(super) fn batch_actions(&self, hosts: &[(&str, &Host)], searching: bool, cx: &Cx) -> Div {
        let mut bar = row().flex_shrink_0().gap_1().text_size(px(12.));
        let grouped = self.dashboard.group != Group::All;
        for start in [true, false] {
            let ids: Vec<_> = hosts
                .iter()
                .filter(|(id, _)| self.watching(id) != start)
                .map(|(id, _)| (*id).to_owned())
                .collect();
            if ids.is_empty() {
                continue;
            }
            let (action, label, color, icon) = if start {
                let label = if searching {
                    self.t("开启匹配项", "Start matches")
                } else if grouped {
                    self.t("开启本组", "Start group")
                } else {
                    self.t("全部开启", "Start all")
                };
                ("start-all-watches", label, MINT, I::Play)
            } else {
                let label = if searching {
                    self.t("停止匹配项", "Stop matches")
                } else if grouped {
                    self.t("停止本组", "Stop group")
                } else {
                    self.t("全部停止", "Stop all")
                };
                ("stop-all-watches", label, 0xff9ca6, I::Square)
            };
            let label = format!("{label} · {}", ids.len());
            let hint = if start {
                self.t(
                    "仅启动当前范围内未监控的主机，逐台核验 SSH 身份",
                    "Start idle hosts in this view with individual SSH verification",
                )
            } else {
                self.t(
                    "停止当前范围的监控并取消排队，保留 SSH 终端",
                    "Stop monitoring and cancel queued hosts in this view. Keep SSH terminals open.",
                )
            };
            bar = bar.child(
                row()
                    .id(action)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .cursor_pointer()
                    .gap_1()
                    .px_2()
                    .h(px(31.))
                    .rounded(px(10.))
                    .text_color(rgb(color))
                    .bg(rgb(color).alpha(0.1))
                    .hover(move |s| s.bg(rgb(color).alpha(0.18)))
                    .active(move |s| s.bg(rgb(color).alpha(0.25)))
                    .tooltip(chrome::tip(hint))
                    .child(glyph(icon, 14., color))
                    .child(label)
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.apply_batch(&ids, start, w, cx)),
                    ),
            );
        }
        bar
    }

    pub(super) fn group_bar(&self, hosts: &[(&str, &Host)], cx: &Cx) -> Option<Div> {
        let mut counts = HashMap::new();
        for (_, h) in hosts {
            *counts.entry(h.group_id.as_deref()).or_insert(0usize) += 1;
        }
        let mut groups: Vec<_> = self
            .records
            .iter()
            .filter_map(|r| {
                let Data::Group(g) = &r.data else { return None };
                let count = counts
                    .get(&Some(r.id.as_str()))
                    .copied()
                    .unwrap_or_default();
                let key = Group::Named(r.id.clone());
                (count > 0 || key == self.dashboard.group).then_some((key, g.label.as_str(), count))
            })
            .collect();
        if groups.is_empty() && self.dashboard.group == Group::All {
            return None;
        }
        groups.sort_by_cached_key(|(_, label, _)| label.to_lowercase());
        groups.insert(
            0,
            (Group::All, self.t("全部分组", "All groups"), hosts.len()),
        );
        if counts.contains_key(&None) || self.dashboard.group == Group::Ungrouped {
            groups.push((
                Group::Ungrouped,
                self.t("未分组", "Ungrouped"),
                counts.get(&None).copied().unwrap_or_default(),
            ));
        }
        Some(
            row().px_4().pt_2().flex_shrink_0().child(
                row()
                    .id("monitor-groups")
                    .flex_wrap()
                    .max_h(px(56.))
                    .overflow_y_scroll()
                    .min_w_0()
                    .gap_1()
                    .children(
                        groups
                            .into_iter()
                            .enumerate()
                            .map(|(i, (key, label, count))| {
                                let selected = key == self.dashboard.group;
                                row()
                                    .id(("monitor-group", i))
                                    .role(Role::Button)
                                    .aria_label(label.to_owned())
                                    .cursor_pointer()
                                    .h(px(26.))
                                    .px_2()
                                    .gap_1()
                                    .max_w(px(176.))
                                    .flex_shrink_0()
                                    .rounded(px(8.))
                                    .text_size(px(12.))
                                    .text_color(rgb(if selected { ACCENT } else { MUTED }))
                                    .when(selected, |e| e.bg(rgb(ACCENT).alpha(0.12)))
                                    .hover(|s| s.bg(rgb(ACCENT).alpha(0.16)))
                                    .tooltip(chrome::tip(label.to_owned()))
                                    .child(div().truncate().child(label.to_owned()))
                                    .child(div().flex_shrink_0().child(count.to_string()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dashboard.choose_group(key.clone());
                                        cx.notify();
                                    }))
                            }),
                    ),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termferry_model::Identity;

    #[::core::prelude::v1::test]
    fn queue_bounds_in_flight_attempts_and_keeps_group_order() {
        let mut q = Queue::default();
        for id in ["a", "b", "b", "c", "d", "e"] {
            q.push(id);
        }
        assert_eq!(q.ids.len(), 5);
        for (pending, expected) in ["a", "b", "c", "d"].into_iter().enumerate() {
            assert_eq!(q.take(pending).as_deref(), Some(expected));
        }
        assert!(q.take(PARALLEL).is_none());
        assert!(q.take(PARALLEL + 2).is_none());
        assert_eq!(q.take(PARALLEL - 1).as_deref(), Some("e"));
        assert!(q.ids.is_empty() && q.order.is_empty());
    }

    #[::core::prelude::v1::test]
    fn stopping_a_filtered_group_cancels_only_its_queued_hosts() {
        let mut q = Queue::default();
        let hosts = [
            (
                "a",
                Host {
                    label: "Web".into(),
                    group_id: Some("one".into()),
                    ..Default::default()
                },
            ),
            (
                "b",
                Host {
                    label: "Worker".into(),
                    group_id: Some("one".into()),
                    ..Default::default()
                },
            ),
            (
                "c",
                Host {
                    label: "Web".into(),
                    group_id: Some("two".into()),
                    ..Default::default()
                },
            ),
            (
                "d",
                Host {
                    label: "Web".into(),
                    ..Default::default()
                },
            ),
        ];
        let mut targets = HashSet::new();
        for (id, host) in &hosts {
            q.push(id);
            assert!(Group::All.includes(host));
            assert_eq!(Group::Ungrouped.includes(host), *id == "d");
            if Group::Named("one".into()).includes(host) && matches_host(host, "web") {
                targets.insert(*id);
            }
        }
        q.retain(|id| !targets.contains(id));
        assert!(!q.ids.contains("a"));
        assert_eq!(q.order.into_iter().collect::<Vec<_>>(), ["b", "c", "d"]);
    }

    #[::core::prelude::v1::test]
    fn queue_invalidates_changed_routes_but_ignores_unrelated_updates() {
        let host = Record {
            id: "host".into(),
            data: Data::Host(Host {
                jump_id: Some("jump".into()),
                ..Default::default()
            }),
        };
        let jump = Record {
            id: "jump".into(),
            data: Data::Host(Host {
                identity_id: Some("identity".into()),
                ..Default::default()
            }),
        };
        let identity = Record {
            id: "identity".into(),
            data: Data::Identity(Identity::default()),
        };
        let original = vec![host, jump, identity];
        let mut unrelated = original.clone();
        unrelated.push(Record::new(Data::Host(Host::default())));
        assert!(same_route(&original, &unrelated, "host"));
        for i in 0..3 {
            let mut changed = original.clone();
            match &mut changed[i].data {
                Data::Host(h) => h.host = "changed.example".into(),
                Data::Identity(person) => person.username = "other".into(),
                _ => unreachable!(),
            }
            assert!(!same_route(&original, &changed, "host"));
            changed.remove(i);
            assert!(!same_route(&original, &changed, "host"));
        }
    }
}
