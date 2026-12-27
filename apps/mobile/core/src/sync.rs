//! One encrypted account per server, separate from the standalone
//! library. Only the native hosts can supply the key and database path.
mod projection;
mod review;
mod servers;

use std::{
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use termferry_vault::{Device, Store};
use tokio::sync::oneshot::{self, Receiver, Sender, error::TryRecvError};
use zeroize::{Zeroize, Zeroizing};

type Reply<T> = Result<T, &'static str>;
const INVALID: &str = "invalid";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    path: PathBuf,
    key: String,
    request: Command,
}

#[derive(Deserialize)]
struct Command {
    op: String,
    #[serde(flatten)]
    action: Action,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Connection {
    #[serde(rename = "hostId")]
    host_id: String,
    #[serde(rename = "identityId", default, deserialize_with = "selected_identity")]
    identity_id: Option<String>,
    generation: Option<u64>,
    pub id: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub fingerprint: String,
    pub cols: u16,
    pub rows: u16,
}

// A null or malformed explicit selection must never fall back to a linked
// credential. Omitting the field is the only way to request the default.
fn selected_identity<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinEdit {
    generation: u64,
    host: String,
    port: u16,
    fingerprint: String,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Action {
    Status,
    SwitchServer {
        server: String,
    },
    Login {
        server: String,
        name: String,
        #[serde(default)]
        port: u16,
    },
    Run,
    Cancel,
    Logout,
    Devices,
    Approve {
        id: String,
        pairing: String,
    },
    Revoke {
        id: String,
    },
    Recover {
        code: String,
    },
    Recovery {
        language: String,
    },
    Save {
        generation: u64,
        data: Box<projection::Profile>,
        binding: Option<projection::Association>,
        #[serde(rename = "hostEdit")]
        host_edit: Option<Box<projection::HostEdit>>,
    },
    HostDetails {
        generation: u64,
        #[serde(rename = "hostId")]
        host_id: String,
    },
    Trust(PinEdit),
    ForgetPin(PinEdit),
    AcceptRemote {
        id: String,
        generation: u64,
    },
    Connect(Connection),
}

struct Job {
    devices: bool,
    cancel: Option<Sender<()>>,
    open: Receiver<String>,
    result: Receiver<Reply<Option<Vec<Device>>>>,
}

struct Account {
    path: PathBuf,
    key: Zeroizing<[u8; 32]>,
    selected_server: String,
    store: Store,
    job: Option<Job>,
    devices: Vec<Device>,
    fault: Option<&'static str>,
    device_fault: Option<&'static str>,
}

pub(super) fn submit(bytes: &[u8]) -> Reply<String> {
    static ACCOUNT: OnceLock<Mutex<Option<Account>>> = OnceLock::new();
    if bytes.len() > 6 * 1024 * 1024 + 16384 {
        return Err(INVALID);
    }
    let Envelope {
        path,
        mut key,
        request,
    } = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if request.op != "sync" || !path.is_absolute() {
        return Err(INVALID);
    }
    let mut secret = Zeroizing::new([0; 32]);
    let length = STANDARD.decode_slice(&key, secret.as_mut_slice());
    key.zeroize();
    if length != Ok(32) {
        return Err(INVALID);
    }
    let mut account = ACCOUNT
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| "storage")?;
    if account.is_none() {
        *account = Some(Account::open(path.clone(), secret.clone()).map_err(|_| "storage")?);
    }
    let account = account.as_mut().ok_or("storage")?;
    if account.path != path || account.key != secret {
        return Err("storage");
    }
    account
        .handle(request.action)
        .map(|value| value.to_string())
}

impl Account {
    // Never wait for a network task on the platform bridge. Each job owns
    // its own channels so a cancelled opener cannot leak into another login.
    fn poll(&mut self, allow_open: bool) -> Option<String> {
        let job = self.job.as_mut()?;
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) if allow_open && job.cancel.is_some() => {
                return job.open.try_recv().ok();
            }
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Closed) => Err("network"),
        };
        let devices = job.devices;
        self.job = None;
        match result {
            Ok(Some(devices)) => self.devices = devices,
            Ok(None) => (),
            Err(error) if devices => self.device_fault = Some(error),
            Err(error) => self.fault = Some(error),
        }
        if !self.store.status().approved {
            self.devices.clear();
        }
        None
    }

    fn start(&mut self, action: Action) -> Reply<()> {
        let devices = matches!(
            action,
            Action::Devices | Action::Approve { .. } | Action::Revoke { .. }
        );
        let (open, url) = oneshot::channel();
        let (cancel, stop) = oneshot::channel();
        let (done, result) = oneshot::channel();
        let store = self.store.clone();
        crate::bridge::runtime()?.spawn(async move {
            let result = tokio::select! {
                biased;
                _ = stop => Err("cancelled"),
                result = network(store,action,open) => result,
            };
            let _ = done.send(result);
        });
        // Checking a device roster must neither erase a previous sync
        // failure nor turn a successful pull into a persistent sync alert.
        self.device_fault = None;
        if !devices {
            self.fault = None;
        }
        self.job = Some(Job {
            devices,
            cancel: Some(cancel),
            open: url,
            result,
        });
        Ok(())
    }

    fn handle(&mut self, action: Action) -> Reply<Value> {
        if matches!(action, Action::Cancel)
            && let Some(job) = self.job.as_mut()
            && let Some(cancel) = job.cancel.take()
        {
            let _ = cancel.send(());
        }
        let url = self.poll(matches!(action, Action::Status));
        if self.job.is_some() {
            if !matches!(action, Action::Status | Action::Cancel) {
                return Err("busy");
            }
            let mut reply = json!({"ok":true,"busy":true});
            if let Some(url) = url
                && !matches!(action, Action::Cancel)
            {
                reply["openUrl"] = Value::String(url);
            }
            return Ok(reply);
        }
        let s = self.store.status();
        match action {
            Action::Status | Action::Cancel => (),
            Action::SwitchServer { server } => self.switch_server(&server)?,
            Action::Logout => {
                let _runtime = crate::bridge::runtime()?.enter();
                self.store.logout().map_err(|_| "storage")?;
                self.devices.clear();
                self.fault = None;
                self.device_fault = None;
            }
            Action::Save {
                generation,
                data,
                binding,
                host_edit,
            } if s.approved => {
                if generation != self.store.generation() {
                    return Err("stale");
                }
                projection::save(&self.store, *data, binding, host_edit.as_deref())
                    .map_err(|_| "save")?;
            }
            Action::HostDetails {
                generation,
                host_id,
            } if s.approved => {
                if generation != self.store.generation() {
                    return Err("stale");
                }
                return projection::details(&self.store, &host_id).map_err(|_| "vault");
            }
            Action::Trust(ref pin) | Action::ForgetPin(ref pin) if s.approved => {
                if pin.generation != self.store.generation() {
                    return Err("stale");
                }
                projection::edit_pin(&self.store, pin, matches!(action, Action::ForgetPin(_)))
                    .map_err(|_| "save")?;
            }
            Action::AcceptRemote { id, generation } if s.approved => {
                if generation != self.store.generation() {
                    return Err("stale");
                }
                self.store.resolve(&id, false).map_err(|_| "stale")?;
            }
            Action::Connect(c) if s.approved => {
                if c.identity_id.is_some() && c.generation.is_none() {
                    return Err(INVALID);
                }
                if c.generation.is_some_and(|g| g != self.store.generation()) {
                    return Err("stale");
                }
                let identity = projection::credential(&self.store, &c).map_err(|_| "vault")?;
                crate::bridge::connect_account(c, identity)?;
                return Ok(json!({"ok":true}));
            }
            Action::Recovery { language }
                if s.approved && !s.delegated && matches!(language.as_str(), "zh" | "en") =>
            {
                // The native bridge must consume this before crossing into JS.
                let code = self.store.recovery_code().map_err(|_| "vault")?;
                return Ok(json!({"ok":true,"recoveryCode":code}));
            }
            Action::Login {
                ref server,
                ref name,
                port,
            } if !s.approved => {
                if server.len() > 2048
                    || name.trim().is_empty()
                    || name.len() > 100
                    || name.contains(char::is_control)
                    || (port != 0 && port < 1024)
                {
                    return Err(INVALID);
                }
                self.check_login_server(server)?;
                self.start(action)?;
            }
            Action::Run | Action::Recover { .. } if s.logged_in => self.start(action)?,
            Action::Devices | Action::Approve { .. } | Action::Revoke { .. } if s.approved => {
                self.devices.clear();
                self.start(action)?;
            }
            _ => return Err("vault"),
        }
        self.state()
    }

    fn state(&self) -> Reply<Value> {
        if self.job.is_some() {
            return Ok(json!({"ok":true,"busy":true}));
        }
        let s = self.store.status();
        let mut reply = json!({
            "ok":true,"busy":false,"loggedIn":s.logged_in,"approved":s.approved,
            "defaultServer":termferry_vault::DEFAULT_SYNC_SERVER,
            "server":self.server(&s.server),"name":s.name,"deviceId":s.device_id,
            "managed":s.managed,"delegated":s.delegated,
            "generation":self.store.generation(),"fault":self.fault,"deviceFault":self.device_fault,
        });
        if s.logged_in {
            reply["pairing"] = json!(s.pairing_code);
        }
        if s.approved {
            let snapshot = projection::snapshot(&self.store).map_err(|_| "storage")?;
            // An upgrade may have retired a duplicate device pin.
            reply["generation"] = json!(self.store.generation());
            reply["data"] = json!(snapshot.data);
            reply["skipped"] = json!(snapshot.skipped);
            reply["skippedHosts"] = json!(snapshot.skipped_hosts);
            reply["skippedSnippets"] = json!(snapshot.skipped_snippets);
            reply["readOnlyHosts"] = json!(snapshot.read_only_hosts);
            reply["groups"] = json!(snapshot.groups);
            reply["hostMeta"] = json!(snapshot.host_meta);
            reply["identities"] = json!(snapshot.identities);
            reply["identityList"] = json!(snapshot.identity_list);
            reply["knownHosts"] = json!(snapshot.trust.known_hosts);
            reply["accountPins"] = json!(snapshot.trust.account_pins);
            reply["pinConflicts"] = json!(snapshot.trust.pin_conflicts);
            reply["pending"] = json!(s.pending);
            reply["conflicts"] = json!(s.conflicts);
            if s.conflicts > 0 {
                let conflicts = self.store.conflicts().map_err(|_| "storage")?;
                reply["review"] = Value::Array(conflicts.iter().map(review::describe).collect());
            }
            reply["lastSync"] = json!(s.last_sync);
            reply["devices"] = Value::Array(
                self.devices
                    .iter()
                    .map(|d| {
                        json!({
                            "id":d.id,"name":d.name,"platform":d.platform,"version":d.version,
                            "approved":d.approved,"revoked":d.revoked,"lastActive":d.last_active,
                            "pairing":d.pairing_code,
                        })
                    })
                    .collect(),
            );
        }
        Ok(reply)
    }
}

// Map transport failures to a closed set of localizable states. No raw
// auth response, URL query, key or server error goes back to the page.
fn fault(error: anyhow::Error) -> &'static str {
    use termferry_vault::SyncFailure;
    if let Some(cause) = SyncFailure::classify(&error) {
        return match cause {
            SyncFailure::Transport => "network",
            SyncFailure::Timeout => "networkTimeout",
            SyncFailure::Tls => "tls",
            SyncFailure::Unauthorized => "revoked",
            SyncFailure::RateLimited => "serverBusy",
            SyncFailure::Server => "serverError",
            SyncFailure::Response => "serverResponse",
            SyncFailure::Storage => "storage",
            SyncFailure::Records => "records",
            SyncFailure::Concurrent => "concurrent",
        };
    }
    let detail = error.to_string();
    if detail.contains("timed out") {
        "timeout"
    } else if detail.contains("another server")
        || detail.contains("account differs")
        || detail.contains("different vault")
    {
        "account"
    } else if detail.contains("bind OAuth") {
        "port"
    } else if detail.contains("revoked")
        || detail.contains("Session expired")
        || detail.contains("not authorized")
    {
        "revoked"
    } else {
        "serverResponse"
    }
}

// An invalid code or rejected pairing has its own UI. A service outage
// during that operation should not tell the user their code was wrong.
fn authorization_fault(error: anyhow::Error, rejected: &'static str) -> &'static str {
    use termferry_vault::SyncFailure;
    match SyncFailure::classify(&error) {
        None | Some(SyncFailure::Unauthorized | SyncFailure::Response) => rejected,
        _ => fault(error),
    }
}

// Only run this for the vault's replay-safe incremental sync. A network
// change can break the first request. Do not immediately repeat a long
// timeout, a rejected response or a non-idempotent account operation.
async fn run_sync<F: Future<Output = anyhow::Result<()>>>(mut run: impl FnMut() -> F) -> Reply<()> {
    use termferry_vault::SyncFailure;
    use tokio::time::{Duration, Instant, sleep};
    let start = Instant::now();
    if let Err(error) = run().await {
        if start.elapsed() >= Duration::from_secs(8)
            || !matches!(
                SyncFailure::classify(&error),
                Some(SyncFailure::Transport | SyncFailure::Timeout)
            )
        {
            return Err(fault(error));
        }
        sleep(Duration::from_millis(350)).await;
        run().await.map_err(fault)?;
    }
    Ok(())
}

async fn network(store: Store, action: Action, open: Sender<String>) -> Reply<Option<Vec<Device>>> {
    match action {
        Action::Login { server, name, port } => {
            store
                .login_with_callback_port(&server, &name, port, |url| {
                    open.send(url.to_owned())
                        .map_err(|_| anyhow::anyhow!("Cancelled"))
                })
                .await
                .map_err(fault)?;
        }
        Action::Run => run_sync(|| store.sync()).await?,
        Action::Recover { code } => {
            let code = Zeroizing::new(code);
            if code.len() > 128 {
                return Err("recovery");
            }
            store
                .recover(&code)
                .await
                .map_err(|error| authorization_fault(error, "recovery"))?;
            store.sync().await.map_err(fault)?;
        }
        Action::Devices => return store.devices().await.map(Some).map_err(fault),
        Action::Approve { id, pairing } => {
            let status = store.status();
            if status.delegated || status.device_id == id {
                return Err("approval");
            }
            let device = store
                .devices()
                .await
                .map_err(fault)?
                .into_iter()
                .find(|d| {
                    d.id == id
                        && !d.revoked
                        && !d.approved
                        && !pairing.is_empty()
                        && d.pairing_code == pairing
                })
                .ok_or("approval")?;
            store
                .approve(&device)
                .await
                .map_err(|error| authorization_fault(error, "approval"))?;
            return store.devices().await.map(Some).map_err(fault);
        }
        Action::Revoke { id } => {
            if store.status().device_id == id {
                return Err("approval");
            }
            store.revoke(&id).await.map_err(fault)?;
            return store.devices().await.map(Some).map_err(fault);
        }
        _ => return Err(INVALID),
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;
    use termferry_vault::SyncFailure;

    #[tokio::test]
    async fn retries_once_for_an_interrupted_sync_and_keeps_the_latest_result() {
        let mut attempts = 0;
        let result = run_sync(|| {
            attempts += 1;
            ready(if attempts == 1 {
                Err(anyhow::Error::msg(SyncFailure::Transport))
            } else {
                Ok(())
            })
        })
        .await;
        assert_eq!(result, Ok(()));
        assert_eq!(attempts, 2);

        let mut attempts = 0;
        let result = run_sync(|| {
            attempts += 1;
            ready(Err(anyhow::Error::msg(if attempts == 1 {
                SyncFailure::Timeout
            } else {
                SyncFailure::Transport
            })))
        })
        .await;
        assert_eq!(result, Err("network"));
        assert_eq!(attempts, 2);
    }

    #[tokio::test]
    async fn rejected_responses_and_record_failures_are_redacted_without_retry() {
        for (cause, code) in [
            (SyncFailure::Unauthorized, "revoked"),
            (SyncFailure::RateLimited, "serverBusy"),
            (SyncFailure::Server, "serverError"),
            (SyncFailure::Response, "serverResponse"),
            (SyncFailure::Records, "records"),
            (SyncFailure::Tls, "tls"),
            (SyncFailure::Storage, "storage"),
            (SyncFailure::Concurrent, "concurrent"),
        ] {
            let mut attempts = 0;
            let result = run_sync(|| {
                attempts += 1;
                ready(Err(anyhow::Error::msg(cause).context("sensitive.example")))
            })
            .await;
            assert_eq!(result, Err(code));
            assert_eq!(attempts, 1);
        }
    }

    fn client() -> Account {
        Account {
            path: PathBuf::new(),
            key: Zeroizing::new([0; 32]),
            selected_server: String::new(),
            store: Store::ephemeral().unwrap(),
            job: None,
            devices: Vec::new(),
            fault: None,
            device_fault: None,
        }
    }

    #[test]
    fn concurrent_operation_cannot_consume_browser_link() {
        let mut account = client();
        let (open, url) = oneshot::channel();
        let (cancel, _stop) = oneshot::channel();
        let (done, result) = oneshot::channel();
        account.job = Some(Job {
            devices: false,
            cancel: Some(cancel),
            open: url,
            result,
        });
        open.send("https://login.example/authorize".into()).unwrap();
        assert_eq!(account.handle(Action::Logout), Err("busy"));
        let status = account.handle(Action::Status).unwrap();
        assert_eq!(status["openUrl"], "https://login.example/authorize");
        assert_eq!(status["busy"], true);
        assert!(
            account
                .handle(Action::Status)
                .unwrap()
                .get("openUrl")
                .is_none()
        );
        assert!(done.send(Err("cancelled")).is_ok());
        let result = account.handle(Action::Status).unwrap();
        assert_eq!(result["fault"], "cancelled");
        assert_eq!(result["busy"], false);
        for private in [
            "data",
            "identities",
            "devices",
            "pairing",
            "openUrl",
            "key",
            "recoveryCode",
            "token",
        ] {
            assert!(result.get(private).is_none());
        }
    }

    #[test]
    fn cancel_discards_unsent_url_and_locked_vault_hides_records() {
        let mut account = client();
        let (open, url) = oneshot::channel();
        let (cancel, mut stop) = oneshot::channel();
        let (done, result) = oneshot::channel();
        account.job = Some(Job {
            devices: false,
            cancel: Some(cancel),
            open: url,
            result,
        });
        open.send("https://login.example/authorize".into()).unwrap();
        let state = account.handle(Action::Cancel).unwrap();
        assert!(state.get("openUrl").is_none());
        assert_eq!(stop.try_recv(), Ok(()));
        assert!(done.send(Err("cancelled")).is_ok());
        assert!(
            account
                .handle(Action::Status)
                .unwrap()
                .get("data")
                .is_none()
        );
        for action in [
            Action::Run,
            Action::Devices,
            Action::Recovery {
                language: "zh".into(),
            },
        ] {
            assert_eq!(account.handle(action), Err("vault"));
        }
        assert_eq!(
            account.handle(Action::Login {
                server: "https://sync.example".into(),
                name: "Tablet".into(),
                port: 80
            }),
            Err(INVALID)
        );
    }
}
