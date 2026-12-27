//! The editor sends only fields the user changed. A normal profile save
//! cannot promote an automatically detected icon or write truncated tags.
use super::{Data, Host, Library, desktop_id, input};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use termferry_model::{OS_ICONS, TERMINAL_THEMES};
use termferry_vault::Store;

// Missing means unchanged. Clearing a value is explicit ("" or []), never null.
fn changed<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::sync) struct HostEdit {
    pub(super) host_id: String,
    #[serde(default, deserialize_with = "changed")]
    pub(super) group_id: Option<String>,
    #[serde(default, deserialize_with = "changed")]
    tags: Option<Vec<String>>,
    #[serde(default, deserialize_with = "changed")]
    note: Option<String>,
    #[serde(default, deserialize_with = "changed")]
    os_icon: Option<String>,
    #[serde(default, deserialize_with = "changed")]
    theme: Option<String>,
    #[serde(default, deserialize_with = "changed")]
    backspace: Option<String>,
}

impl HostEdit {
    pub(super) fn apply(&self, host: &mut Host) -> Result<()> {
        if let Some(tags) = &self.tags {
            ensure!(input::tags(&host.tags) && input::tags(tags), "Invalid tags");
            host.tags.clone_from(tags);
        }
        if let Some(note) = &self.note {
            ensure!(input::note(&host.note) && input::note(note), "Invalid note");
            host.note.clone_from(note);
        }
        if let Some(icon) = &self.os_icon {
            ensure!(
                icon.is_empty() || OS_ICONS.iter().any(|&(id, _)| icon == id),
                "Unknown icon"
            );
            host.os_icon.clone_from(icon);
        }
        if let Some(theme) = &self.theme {
            ensure!(
                theme.is_empty() || TERMINAL_THEMES.iter().any(|&(id, _)| theme == id),
                "Unknown theme"
            );
            host.theme.clone_from(theme);
        }
        if let Some(key) = &self.backspace {
            ensure!(
                matches!(key.as_str(), "" | "bs" | "del"),
                "Invalid backspace"
            );
            host.backspace.clone_from(key);
        }
        Ok(())
    }
}

// A note may contain free text unrelated to connecting. Retrieve just one
// after approval and generation checks, never during a background status poll.
pub(in crate::sync) fn details(store: &Store, host_id: &str) -> Result<Value> {
    let library = Library::load(store)?;
    let id = desktop_id(host_id)?;
    let Some(Data::Host(host)) = library.records.get(&id) else {
        bail!("Missing host")
    };
    ensure!(
        !library.conflicts.contains(&id) && library.host(&id, host).is_ok(),
        "Host is not editable"
    );
    if input::note(&host.note) {
        Ok(json!({"ok":true,"note":host.note}))
    } else {
        Ok(json!({"ok":true,"note":"","noteLocked":true}))
    }
}
