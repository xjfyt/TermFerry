//! Keep the original native database and key for upgrades. Its encrypted,
//! device-only preferences remember which server to reopen. Additional server
//! files have opaque names so neither URLs nor profile data reach filenames.
use super::{Account, INVALID, Reply};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use termferry_vault::{Store, normalize_sync_server};
use uuid::Uuid;
use zeroize::Zeroizing;

const DIRECTORY: &str = "mobile.servers.v1";

#[derive(Serialize, Deserialize)]
struct Directory {
    primary: String,
    selected: String,
    // Canonical URL to a random suffix in the native no-backup directory.
    others: BTreeMap<String, String>,
}

impl Directory {
    fn read(root: &Store) -> Result<Self> {
        let bound = root.status().server;
        if let Some(saved) = root.preference(DIRECTORY)? {
            let directory: Self = serde_json::from_str(&saved)?;
            ensure!(
                !directory.primary.is_empty()
                    && !directory.selected.is_empty()
                    && (bound.is_empty() || bound == directory.primary),
                "Invalid server directory"
            );
            return Ok(directory);
        }
        // Before the first explicit selection the existing installation is
        // authoritative, even when the product default points elsewhere.
        Ok(Self {
            primary: bound.clone(),
            selected: bound,
            others: BTreeMap::new(),
        })
    }

    fn active(&self, root: &Store, path: &Path, create: bool) -> Result<Store> {
        if self.selected == self.primary {
            return Ok(root.clone());
        }
        ensure!(!root.status().logged_in, "Primary account still signed in");
        let id = Uuid::parse_str(self.others.get(&self.selected).context("Missing server")?)?;
        // Match the filename prefix checked by both native key stores.
        let child = path.with_added_extension(id.simple().to_string());
        if create {
            std::fs::File::create_new(&child)?;
        }
        root.open_mobile_server(&child, &self.selected, create)
    }
}

fn canonical(server: &str) -> Reply<String> {
    if server.len() > 2048 {
        return Err(INVALID);
    }
    let url = normalize_sync_server(server).map_err(|_| INVALID)?;
    if url.len() > 2048 {
        return Err(INVALID);
    }
    Ok(url)
}

impl Account {
    pub(super) fn open(path: PathBuf, key: Zeroizing<[u8; 32]>) -> Result<Self> {
        let root = Store::open_mobile(&path, key.clone())?;
        let directory = Directory::read(&root)?;
        let store = directory.active(&root, &path, false)?;
        Ok(Self {
            path,
            key,
            selected_server: directory.selected,
            store,
            job: None,
            devices: Vec::new(),
            fault: None,
            device_fault: None,
        })
    }

    pub(super) fn server<'a>(&'a self, bound: &'a str) -> &'a str {
        if bound.is_empty() {
            &self.selected_server
        } else {
            bound
        }
    }

    pub(super) fn check_login_server(&self, server: &str) -> Reply<()> {
        let server = canonical(server)?;
        let bound = self.store.status().server;
        if (!self.selected_server.is_empty() && server != self.selected_server)
            || (!bound.is_empty() && server != bound)
        {
            return Err("account");
        }
        Ok(())
    }

    pub(super) fn switch_server(&mut self, server: &str) -> Reply<()> {
        if self.store.status().logged_in {
            return Err("account");
        }
        let server = canonical(server)?;
        self.select(server).map_err(|_| "storage")?;
        self.devices.clear();
        self.fault = None;
        self.device_fault = None;
        Ok(())
    }

    fn select(&mut self, server: String) -> Result<()> {
        let root = Store::open_mobile(&self.path, self.key.clone())?;
        let mut directory = Directory::read(&root)?;
        if directory.primary.is_empty() {
            directory.primary.clone_from(&server);
        }
        let create = server != directory.primary && !directory.others.contains_key(&server);
        if create {
            directory
                .others
                .insert(server.clone(), Uuid::new_v4().to_string());
        }
        directory.selected = server;
        let store = directory.active(&root, &self.path, create)?;
        ensure!(
            !store.status().logged_in,
            "Sign out before switching accounts"
        );
        // Commit the selector only once the destination has been unlocked.
        // A failed switch leaves both the previous selector and store intact.
        root.set_preference(DIRECTORY, &serde_json::to_string(&directory)?)?;
        self.store = store;
        self.selected_server = directory.selected;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::Action;
    use termferry_vault::DEFAULT_SYNC_SERVER;

    const PRIMARY: &str = "https://sync.example";
    const OTHER: &str = "https://sync.example/second";

    #[test]
    fn upgrade_keeps_the_original_vault_and_switching_is_reversible() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("sync.sqlite3");
        let key = Zeroizing::new([4; 32]);
        let old = Store::open_mobile(&path, key.clone())?;
        let device = old.status().device_id;
        old.set_preference("fixture", "first")?;
        drop(old);
        let mut account = Account::open(path.clone(), key.clone())?;
        let state = account.handle(Action::Status).unwrap();
        assert_eq!(state["defaultServer"], DEFAULT_SYNC_SERVER);
        assert_eq!(state["server"], "");
        assert_eq!(state["deviceId"], device);
        assert_eq!(account.check_login_server(PRIMARY), Ok(()));

        let state = account
            .handle(Action::SwitchServer {
                server: " https://SYNC.EXAMPLE:443/// ".into(),
            })
            .unwrap();
        assert_eq!(state["server"], PRIMARY);
        assert_eq!(state["deviceId"], device);
        assert_eq!(account.check_login_server(OTHER), Err("account"));
        assert_eq!(account.check_login_server("https://SYNC.example/"), Ok(()));
        account.switch_server(OTHER).unwrap();
        let other_device = account.store.status().device_id;
        assert_ne!(device, other_device);
        assert_eq!(account.store.preference("fixture")?, None);
        account.store.set_preference("fixture", "second")?;
        drop(account);

        let mut account = Account::open(path, key)?;
        assert_eq!(account.state().unwrap()["server"], OTHER);
        assert_eq!(account.check_login_server(PRIMARY), Err("account"));
        assert_eq!(account.store.status().device_id, other_device);
        account.switch_server(PRIMARY).unwrap();
        assert_eq!(account.store.status().device_id, device);
        assert_eq!(
            account.store.preference("fixture")?.as_deref(),
            Some("first")
        );
        account.switch_server(OTHER).unwrap();
        assert_eq!(
            account.store.preference("fixture")?.as_deref(),
            Some("second")
        );
        Ok(())
    }

    #[test]
    fn invalid_servers_and_missing_databases_never_replace_the_active_vault() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("sync.sqlite3");
        let key = Zeroizing::new([5; 32]);
        let mut account = Account::open(path.clone(), key.clone())?;
        let original = account.store.status().device_id;
        account.switch_server(PRIMARY).unwrap();
        for invalid in [
            "http://sync.example",
            "https://user@sync.example",
            "https://sync.example?param",
            "https://sync.example#fragment",
            "https://sync.example:0",
            "file:///data",
            "https://sync.example/\\bad",
            "",
        ] {
            assert_eq!(account.switch_server(invalid), Err(INVALID));
        }
        account.switch_server(OTHER).unwrap();
        account.switch_server(PRIMARY).unwrap();
        let directory = Directory::read(&account.store)?;
        let id = Uuid::parse_str(&directory.others[OTHER])?;
        let child = path.with_added_extension(id.simple().to_string());
        // Neither another server's address nor the native key alone unlocks it.
        assert!(
            account
                .store
                .open_mobile_server(&child, PRIMARY, false)
                .is_err()
        );
        assert!(Store::open_mobile(&child, key.clone()).is_err());
        std::fs::rename(&child, dir.path().join("unavailable"))?;
        assert_eq!(account.switch_server(OTHER), Err("storage"));
        assert!(!child.exists());
        assert_eq!(account.store.status().device_id, original);
        drop(account);
        let account = Account::open(path, key)?;
        assert_eq!(account.state().unwrap()["server"], PRIMARY);
        assert_eq!(account.store.status().device_id, original);
        Ok(())
    }
}
