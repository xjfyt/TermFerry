use super::{
    Association, Data, Device, HostEdit, Library, MobileHost, PREF, Profile, desktop_id, input,
};
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeMap, BTreeSet};
use termferry_model::{Group, Record, Snippet};
use termferry_vault::Store;

// Never infer deletion from a missing desktop-only record. Dependency checks
// include hidden hosts and forwards, not just what the user can see on mobile.
#[derive(Default)]
struct Changes {
    groups: BTreeMap<String, Option<String>>,
    protected: BTreeSet<String>,
    changed_routes: BTreeSet<String>,
    edits: Vec<Record>,
    deletions: Vec<String>,
}

impl Changes {
    fn new(library: &Library) -> Self {
        let mut changes = Self::default();
        for (id, data) in &library.records {
            if let Ok(uuid) = uuid::Uuid::parse_str(id)
                && uuid.to_string() != *id
            {
                // A noncanonical desktop record stays hidden. Do not create
                // another record using its compact ID during mobile import.
                changes.protected.insert(uuid.to_string());
            }
            match data {
                Data::Group(g) => {
                    // A pre-existing link to a duplicate name is preserved.
                    // A new assignment must resolve to exactly one group.
                    changes
                        .groups
                        .entry(g.label.clone())
                        .and_modify(|v| *v = None)
                        .or_insert_with(|| Some(id.clone()));
                }
                Data::Host(h) => {
                    changes.protected.extend(h.jump_id.iter().cloned());
                    changes
                        .protected
                        .extend(h.startup_snippet_id.iter().cloned());
                }
                Data::Forward(f) => {
                    changes.protected.insert(f.host_id.clone());
                }
                _ => {}
            }
        }
        changes
    }

    fn group(&mut self, name: &str) -> Result<Option<String>> {
        if name.is_empty() {
            return Ok(None);
        }
        if let Some(choice) = self.groups.get(name) {
            return Ok(Some(choice.clone().context("Ambiguous group")?));
        }
        let group = Record::new(Data::Group(Group { label: name.into() }));
        let choice = Some(group.id.clone());
        self.groups.insert(name.into(), choice.clone());
        self.edits.push(group);
        Ok(choice)
    }

    fn check(&self, library: &Library, id: &str, existing: bool) -> Result<()> {
        ensure!(
            !library.conflicts.contains(id),
            "Resolve the conflict first"
        );
        ensure!(
            existing || (!library.records.contains_key(id) && !self.protected.contains(id)),
            "ID already reserved"
        );
        Ok(())
    }

    fn host(
        &mut self,
        library: &Library,
        h: &MobileHost,
        old: Option<&MobileHost>,
        binding: Option<&Association>,
        edit: Option<&HostEdit>,
    ) -> Result<()> {
        let id = desktop_id(&h.id)?;
        self.check(library, &id, old.is_some())?;
        let mut dest = match library.records.get(&id) {
            Some(Data::Host(host)) => host.clone(),
            _ => Default::default(),
        };
        if old.is_none_or(|v| v.binding() != h.binding()) {
            ensure!(!self.protected.contains(&id), "Host is in use");
            self.changed_routes.insert(h.id.clone());
            // An edit to a destination must not send the old login or run a
            // command on the new machine the next time desktop connects.
            dest.identity_id = None;
            dest.startup_snippet_id = None;
            // Preserve the desktop spelling (e.g. bracketed IPv6) when only
            // the username, jump or port has changed.
            if old.is_none_or(|v| v.host != h.host) {
                dest.host.clone_from(&h.host);
            }
            dest.username.clone_from(&h.username);
            dest.port = h.port;
            dest.jump_id = h.jump_id.as_deref().map(desktop_id).transpose()?;
        }
        if let Some(group) = edit.and_then(|e| e.group_id.as_deref()) {
            // The editor may distinguish folders with identical names. The
            // ID and the profile label must still describe the same folder.
            if group.is_empty() {
                ensure!(h.group.is_empty(), "Group label mismatch");
                dest.group_id = None;
            } else {
                let group = desktop_id(group)?;
                ensure!(
                    !library.conflicts.contains(&group)
                        && input::display_label(&h.group, 64)
                        && matches!(library.records.get(&group), Some(Data::Group(g)) if g.label == h.group),
                    "Group mismatch"
                );
                dest.group_id = Some(group);
            }
        } else if old.is_none_or(|v| h.group != v.group) {
            dest.group_id = self.group(&h.group)?;
        }
        if let Some(edit) = edit {
            edit.apply(&mut dest)?;
        }
        if let Some(binding) = binding {
            ensure!(
                h.jump_id.is_none(),
                "Cannot use a direct credential on a jump route"
            );
            let selected = binding.identity_id.as_deref().map(desktop_id).transpose()?;
            if let Some(identity_id) = &selected {
                let identity = library
                    .usable(identity_id)
                    .context("Identity unavailable")?;
                // Inheriting a new username would also change every dependent
                // jump route. Editing a protected route requires desktop review.
                if h.username.is_empty() && !identity.username.is_empty() {
                    ensure!(!self.protected.contains(&id), "Host is in use");
                    dest.startup_snippet_id = None;
                }
            }
            dest.username.clone_from(&h.username);
            dest.identity_id = selected;
        }
        dest.label.clone_from(&h.label);
        let data = Data::Host(dest);
        if library.records.get(&id) != Some(&data) {
            self.edits.push(Record { id, data });
        }
        Ok(())
    }

    fn device(&self, next: Profile) -> Result<Device> {
        for key in next.pins.keys() {
            if let Some(jump) = input::jump(key) {
                ensure!(!self.changed_routes.contains(jump), "Recheck the jump host");
            }
        }
        let mut device = Device {
            font: next.font,
            language: next.language,
            resume: next.resume,
            pins: next.pins,
            ..Default::default()
        };
        let mut bindings: BTreeSet<_> = device
            .pins
            .keys()
            .filter_map(|key| input::jump(key))
            .collect();
        bindings.extend(device.resume.iter().map(String::as_str));
        for h in &next.hosts {
            if device.resume.contains(&h.id)
                && let Some(via) = &h.jump_id
            {
                bindings.insert(via);
            }
        }
        for h in &next.hosts {
            if bindings.contains(h.id.as_str()) {
                device.bindings.insert(h.id.clone(), h.binding());
            }
            if h.favorite {
                device.favorites.insert(h.id.clone());
            }
        }
        Ok(device)
    }
}

impl Library {
    pub(super) fn write(
        &self,
        store: &Store,
        next: Profile,
        binding: Option<Association>,
        edit: Option<&HostEdit>,
    ) -> Result<()> {
        let current = self.project(store).data;
        // New direct trust is always an explicit, generation-checked operation.
        // Never let an ordinary profile save install account pins as local fallbacks.
        for (key, value) in &next.pins {
            ensure!(
                input::jump(key).is_some() || current.pins.get(key) == Some(value),
                "Use the account trust operation"
            );
        }
        ensure!(
            binding
                .as_ref()
                .is_none_or(|b| next.hosts.iter().any(|h| h.id == b.host_id)),
            "Missing host for identity"
        );
        if let Some(edit) = edit {
            ensure!(
                next.hosts.iter().any(|h| h.id == edit.host_id)
                    && binding.as_ref().is_none_or(|b| b.host_id == edit.host_id),
                "Invalid edit target"
            );
        }
        let mut hosts: BTreeMap<_, _> = current.hosts.iter().map(|h| (&h.id, h)).collect();
        let mut snippets: BTreeMap<_, _> = current.snippets.iter().map(|s| (&s.id, s)).collect();
        let mut changes = Changes::new(self);
        for h in &next.hosts {
            let old = hosts.remove(&h.id);
            let link = binding.as_ref().filter(|b| b.host_id == h.id);
            let patch = edit.filter(|e| e.host_id == h.id);
            if old != Some(h) || link.is_some() || patch.is_some() {
                changes.host(self, h, old, link, patch)?;
            }
        }
        for s in &next.snippets {
            let old = snippets.remove(&s.id);
            if old == Some(s) {
                continue;
            }
            let id = desktop_id(&s.id)?;
            changes.check(self, &id, old.is_some())?;
            ensure!(
                !changes.protected.contains(&id) || old.is_some_and(|v| v.command == s.command),
                "Snippet runs at startup"
            );
            changes.edits.push(Record {
                id,
                data: Data::Snippet(Snippet {
                    label: s.name.clone(),
                    command: s.command.clone(),
                }),
            });
        }
        for key in hosts.keys().chain(snippets.keys()) {
            let id = desktop_id(key)?;
            changes.check(self, &id, true)?;
            ensure!(!changes.protected.contains(&id), "Record is in use");
            changes.deletions.push(id);
        }
        let pref = serde_json::to_string(&changes.device(next)?)?;
        store.apply_batch(&changes.edits, &changes.deletions, Some((PREF, &pref)))
    }
}
