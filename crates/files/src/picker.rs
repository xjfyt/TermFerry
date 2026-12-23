//! Host selection is independent of the live remote directory. Keep its
//! session, history and filter intact until another connection succeeds.
use super::*;
use std::collections::HashMap;
use termferry_model::{Host, Record, RecordData};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Select,
    Connecting,
    Files,
}

pub(super) struct HostRow {
    pub id: String,
    pub label: String,
    pub address: String,
    pub icon: String,
    group: Option<String>,
    keywords: String,
}

pub(super) struct GroupRow {
    pub id: String,
    pub label: String,
    pub count: usize,
}

#[derive(Default)]
pub(super) struct Catalog {
    pub hosts: Vec<HostRow>,
    pub groups: Vec<GroupRow>,
}

impl Catalog {
    fn new(records: Vec<Record>, icon: impl Fn(&Host) -> String) -> Self {
        let mut catalog = Self::default();
        let mut groups = HashMap::new();
        for r in records {
            match r.data {
                RecordData::Group(g) => {
                    groups.insert(r.id.clone(), catalog.groups.len());
                    catalog.groups.push(GroupRow {
                        id: r.id,
                        label: g.label,
                        count: 0,
                    });
                }
                RecordData::Host(h) => {
                    let mut address = String::new();
                    if !h.username.is_empty() {
                        address.push_str(&h.username);
                        address.push('@');
                    }
                    if h.host.contains(':') && !h.host.starts_with('[') {
                        address.push_str(&format!("[{}]:{}", h.host, h.port));
                    } else {
                        address.push_str(&format!("{}:{}", h.host, h.port));
                    }
                    let label = h.display_name().to_owned();
                    let keywords =
                        format!("{label}\n{address}\n{}", h.tags.join("\n")).to_lowercase();
                    catalog.hosts.push(HostRow {
                        id: r.id,
                        label,
                        address,
                        icon: icon(&h),
                        group: h.group_id,
                        keywords,
                    });
                }
                _ => {}
            }
        }
        for h in &mut catalog.hosts {
            if let Some(idx) = h.group.as_ref().and_then(|id| groups.get(id)) {
                catalog.groups[*idx].count += 1;
            } else {
                // Group and host records can arrive in different sync batches.
                h.group = None;
            }
        }
        catalog
            .groups
            .sort_by_cached_key(|g| g.label.to_lowercase());
        catalog.hosts.sort_by_cached_key(|h| h.label.to_lowercase());
        catalog
    }

    pub fn visible(&self, group: Option<&str>, query: &str) -> impl Iterator<Item = &HostRow> {
        self.hosts.iter().filter(move |h| {
            (group.is_none() && !query.is_empty() || h.group.as_deref() == group)
                && h.keywords.contains(query)
        })
    }
}

pub(super) struct HostPicker {
    pub stage: Stage,
    pub catalog: Catalog,
    pub group: Option<String>,
    pub search: Entity<InputState>,
    pub scroll: ScrollHandle,
    pub error: Option<String>,
}

impl HostPicker {
    pub fn new(w: &mut Window, cx: &mut Context<Files>) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.picker.scroll.set_offset(Default::default());
                cx.notify();
            }
        })
        .detach();
        Self {
            stage: Stage::Select,
            catalog: Catalog::default(),
            group: None,
            search,
            scroll: ScrollHandle::new(),
            error: None,
        }
    }
}

impl Files {
    pub fn refresh_hosts(&mut self, cx: &mut Context<Self>) {
        match self.store.list() {
            Ok(records) => {
                let catalog = Catalog::new(records, |h| self.store.os_icon(h));
                self.picker.group = self
                    .picker
                    .group
                    .take()
                    .filter(|id| catalog.groups.iter().any(|g| &g.id == id));
                self.picker.catalog = catalog;
            }
            Err(e) => self.picker.error = Some(e.to_string()),
        }
        cx.notify();
    }

    pub fn can_switch_host(&self) -> bool {
        !self.busy() && self.retry.is_none() && self.picker.stage != Stage::Connecting
    }

    /// Called when the desktop starts an SSH attempt from any entry point.
    pub fn connecting(&mut self, cx: &mut Context<Self>) {
        self.dismiss_menu(cx);
        self.prompt = None;
        self.mkdir = None;
        self.picker.stage = Stage::Connecting;
        self.picker.error = None;
        cx.notify();
    }

    pub fn failed(&mut self, message: String, cx: &mut Context<Self>) {
        if self.picker.stage == Stage::Connecting {
            self.picker.stage = Stage::Select;
        }
        self.picker.error = (!message.is_empty()).then_some(message);
        cx.notify();
    }

    pub(super) fn close_picker(&mut self, cx: &mut Context<Self>) {
        self.picker.stage = Stage::Files;
        self.picker.group = None;
        self.picker.error = None;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termferry_model::Group;

    #[::core::prelude::v1::test]
    fn picker_groups_keep_orphans_visible_and_search_across_groups() {
        let group = Record::new(RecordData::Group(Group {
            label: "Demo".into(),
        }));
        let host = |name: &str, group_id| {
            Record::new(RecordData::Host(Host {
                host: format!("{name}.example"),
                label: name.into(),
                group_id,
                username: "demo".into(),
                ..Host::default()
            }))
        };
        let catalog = Catalog::new(
            vec![
                host("Beta", Some(group.id.clone())),
                host("Alpha", None),
                host("Delta", Some("missing".into())),
                group.clone(),
            ],
            |_| "linux".into(),
        );
        let names = |group, query| {
            catalog
                .visible(group, query)
                .map(|h| h.label.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(catalog.groups[0].count, 1);
        assert_eq!(names(None, ""), ["Alpha", "Delta"]);
        assert_eq!(names(None, "beta.example:22"), ["Beta"]);
        assert_eq!(names(None, "demo@delta"), ["Delta"]);
        assert_eq!(names(Some(group.id.as_str()), ""), ["Beta"]);
        assert!(names(Some(group.id.as_str()), "alpha").is_empty());
    }
}
