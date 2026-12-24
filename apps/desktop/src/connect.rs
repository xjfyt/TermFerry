//! All network steps run off the UI thread. Dropping Pending cancels both
//! the worker and any currently displayed trust/authentication prompt.
use super::*;
use anyhow::{Result, ensure};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use termferry_model::{AuthKind, Forward, ForwardKind, Identity, KnownHost, Log};
use tokio::sync::{mpsc, oneshot};

mod credentials;
mod progress;
use progress::{Phase, Stage};

type Sender = mpsc::UnboundedSender<Update>;

enum Connected {
    Terminal(ssh::Pty, ssh::Session),
    Files(FilePanel, ssh::Session),
    Monitor(ssh::Session),
    Tunnel(String, ssh::Tunnel, ssh::Session),
    Browser(usize, Box<browser::Link>, bool),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trust {
    Once,
    Remember,
}

impl Trust {
    fn still_valid(self, fingerprint: &str, pins: &[String]) -> bool {
        !fingerprint.is_empty()
            && (self == Self::Once || !pins.is_empty())
            && pins.iter().all(|pin| pin == fingerprint)
    }
}

struct Login {
    value: String,
    identity: Option<Identity>,
}

enum Challenge {
    Fingerprint(String, oneshot::Sender<Trust>),
    Username(oneshot::Sender<Login>),
    Password(oneshot::Sender<Login>),
    Interactive(oneshot::Sender<Vec<String>>),
}

struct Question {
    challenge: Challenge,
    description: String,
    fields: Vec<(String, bool)>,
}
enum Update {
    Stage(Stage),
    Question(Question),
    Ready(Result<Connected>),
}
struct Prompt {
    serial: usize,
    copied: bool,
    question: Question,
    inputs: Vec<Field>,
    search: Option<Field>,
    selected: Option<String>,
    keys_only: bool,
}
pub(super) struct Pending {
    pub(super) host: Host,
    jump: Option<Host>,
    pub(super) id: String,
    target: Placement,
    worker: JoinHandle<()>,
    background_monitor: bool,
    pub(super) attempt: usize,
    pub(super) order: usize,
    pub(super) error: Option<String>,
    anchor: Option<EntityId>,
    origin: View,
    origin_side: Side,
    stage: Stage,
    prompt: Option<Prompt>,
    history: Vec<Stage>,
    show_log: bool,
    copied_log: bool,
    temporary_ids: Vec<String>,
}
fn credential<'a>(records: &'a [Record], key: &str) -> Option<&'a Identity> {
    records.iter().find_map(|r| match &r.data {
        Data::Identity(i) if r.id == key => Some(i),
        _ => None,
    })
}

impl Prompt {
    fn ready(&self, records: &[Record], cx: &App) -> bool {
        let selected = self
            .selected
            .as_deref()
            .and_then(|key| credential(records, key));
        if self.selected.is_some() && selected.is_none() {
            return false;
        }
        match self.question.challenge {
            Challenge::Username(_) => {
                !self.inputs[0].read(cx).value().trim().is_empty()
                    || selected.is_some_and(|i| !i.username.trim().is_empty())
            }
            Challenge::Password(_) => {
                selected.is_some() || self.inputs[0].read(cx).text().len() != 0
            }
            _ => true,
        }
    }
}

impl Pending {
    pub(super) fn browser(&self) -> Option<usize> {
        if let Placement::Browser(id, ..) = self.target {
            Some(id)
        } else {
            None
        }
    }

    pub(super) fn file_panel(&self) -> Option<FilePanel> {
        match self.target {
            Placement::Files(side) => Some(side),
            _ => None,
        }
    }

    pub(super) fn composing(&self, cx: &App) -> bool {
        self.prompt.as_ref().is_some_and(|prompt| {
            prompt
                .inputs
                .iter()
                .chain(&prompt.search)
                .any(|i| i.read(cx).is_composing())
        })
    }

    pub(super) fn cycle_question(&self, back: bool, w: &mut Window, cx: &mut Cx) {
        let Some(prompt) = &self.prompt else { return };
        let fields: Vec<_> = prompt.inputs.iter().chain(&prompt.search).collect();
        let count = fields.len();
        if count > 0 {
            let next = fields
                .iter()
                .position(|f| f.focus_handle(cx).is_focused(w))
                .map_or(0, |i| (i + if back { count - 1 } else { 1 }) % count);
            w.focus(&fields[next].focus_handle(cx), cx);
        }
    }

    pub(super) fn monitor_id(&self) -> Option<&str> {
        (matches!(self.target, Placement::Monitor) && self.error.is_none())
            .then_some(self.id.as_str())
    }

    pub(super) fn focus(&self, cx: &App) -> Option<FocusHandle> {
        self.prompt
            .as_ref()?
            .inputs
            .first()
            .map(|f| f.focus_handle(cx))
    }
    pub(super) fn waiting_for_input(&self) -> bool {
        self.prompt.is_some()
    }
}
// Both panes can be connecting. Keep questions in arrival order even when
// an earlier attempt asks a second question while the other pane has focus.
fn next_file_prompt(pending: &[Pending]) -> Option<&Pending> {
    pending
        .iter()
        .filter_map(|p| {
            p.file_panel()?;
            Some((p.prompt.as_ref()?.serial, p))
        })
        .min_by_key(|(serial, _)| *serial)
        .map(|(_, p)| p)
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.worker.abort()
    }
}

async fn ask<T>(
    tx: &Sender,
    challenge: impl FnOnce(oneshot::Sender<T>) -> Challenge,
    description: String,
    fields: Vec<(String, bool)>,
) -> Result<T> {
    let (answer, rx) = oneshot::channel();
    ensure!(
        tx.send(Update::Question(Question {
            challenge: challenge(answer),
            description,
            fields,
        }))
        .is_ok(),
        "Cancelled"
    );
    Ok(rx.await?)
}

fn forward(rule: Forward) -> Result<ssh::Forward> {
    let bind = std::net::SocketAddr::new(rule.bind_host.parse()?, rule.bind_port);
    ensure!(bind.ip().is_loopback(), "Please bind to a loopback address");
    let host = rule.target_host;
    let port = rule.target_port;
    Ok(match rule.kind {
        ForwardKind::Local => ssh::Forward::Local { bind, host, port },
        ForwardKind::Remote => ssh::Forward::Remote { bind, host, port },
        ForwardKind::Dynamic => ssh::Forward::Dynamic { bind },
    })
}

struct Endpoint {
    host: Host,
    identity: Option<Identity>,
    scope: String,
}

fn jump_host<'a>(
    records: &'a [Record],
    id: &str,
    host: &Host,
    zh: bool,
) -> Result<Option<(&'a str, &'a Host)>> {
    let Some(jump_id) = &host.jump_id else {
        return Ok(None);
    };
    let Some((key, jump)) = records.iter().find_map(|r| match &r.data {
        Data::Host(h) if r.id == *jump_id => Some((r.id.as_str(), h)),
        _ => None,
    }) else {
        anyhow::bail!(
            "{}",
            tr(
                zh,
                "找不到跳板机，请检查主机配置。",
                "Jump host not found. Review the host settings."
            )
        )
    };
    ensure!(
        key != id && jump.jump_id.is_none(),
        "{}",
        tr(
            zh,
            "仅支持一层跳板，不允许循环连接。",
            "Only one jump is supported. Loops are not allowed."
        )
    );
    Ok(Some((key, jump)))
}

struct Request {
    keepalive: u64,
    term: String,
    pool: ssh::SessionPool,
    store: Store,
    target: Placement,
    zh: bool,
}

impl Request {
    async fn login(
        &self,
        endpoint: Endpoint,
        via: Option<&ssh::Session>,
        is_jump: bool,
        tx: &Sender,
    ) -> Result<ssh::Session> {
        let Endpoint {
            host: h,
            identity,
            scope,
        } = endpoint;
        let zh = self.zh;
        let role = if is_jump {
            tr(zh, "跳板机", "Jump host")
        } else {
            tr(zh, "目标主机", "Destination")
        };
        let progress = |phase| {
            let _ = tx.send(Update::Stage(Stage { phase, is_jump }));
        };
        progress(Phase::KnownHosts);
        let pins = || -> Result<Vec<String>> {
            Ok(self
                .store
                .list()?
                .into_iter()
                .filter_map(|r| match r.data {
                    Data::KnownHost(k)
                        if k.host.eq_ignore_ascii_case(&h.host) && h.port == k.port =>
                    {
                        Some(k.fingerprint)
                    }
                    _ => None,
                })
                .collect())
        };
        let mut known = pins()?;
        known.sort();
        known.dedup();
        ensure!(
            known.len() <= 1,
            "{}",
            tr(
                zh,
                "指纹冲突，请从命令面板打开「主机指纹」核对",
                "Conflicting host keys. Review Known Hosts."
            )
        );
        let (fingerprint, trust) = if let Some(saved) = known.pop() {
            (saved, Trust::Remember)
        } else {
            progress(Phase::Probe);
            let fingerprint = match via {
                Some(jump) => jump.probe_via(&h.host, h.port).await?,
                None => ssh::probe(&h.host, h.port).await?,
            };
            let trust = ask(
                tx,
                |reply| Challenge::Fingerprint(fingerprint.clone(), reply),
                format!("{role} · {}:{}", h.host, h.port),
                vec![],
            )
            .await?;
            if trust == Trust::Remember {
                progress(Phase::SaveKey);
                ensure!(
                    self.store.trust_host(KnownHost {
                        host: h.host.clone(),
                        port: h.port,
                        fingerprint: fingerprint.clone()
                    })?,
                    "{}",
                    tr(
                        zh,
                        "主机指纹有变更，请重新连接并核对。",
                        "Host keys changed. Reconnect to verify."
                    )
                );
            }
            (fingerprint, trust)
        };
        progress(Phase::Identity);
        // Ad hoc credentials belong to this attempt, never to the saved host's pool scope.
        let mut temporary = identity.is_none() || trust == Trust::Once;
        let mut id = identity.unwrap_or_default();
        let mut username = if h.username.is_empty() {
            id.username.clone()
        } else {
            h.username
        };
        if username.is_empty() {
            let login = ask(
                tx,
                Challenge::Username,
                format!("{role} · {}:{}", h.host, h.port),
                vec![(tr(zh, "用户名", "Username").into(), true)],
            )
            .await?;
            if let Some(selected) = login.identity {
                id = selected;
            }
            username = if login.value.trim().is_empty() {
                id.username.clone()
            } else {
                login.value.trim().to_owned()
            };
            ensure!(
                !username.trim().is_empty(),
                "{}",
                tr(zh, "请输入用户名", "Username is required")
            );
        }
        if id.kind == AuthKind::Password && id.password.is_empty() {
            temporary = true;
            let login = ask(
                tx,
                Challenge::Password,
                format!("{role} · {}@{}:{}", username, h.host, h.port),
                vec![(tr(zh, "密码", "Password").into(), false)],
            )
            .await?;
            if let Some(selected) = login.identity {
                id = selected;
            } else {
                id.password = login.value;
            }
        }
        let passphrase = (!id.passphrase.is_empty()).then_some(id.passphrase);
        temporary |= matches!(id.kind, AuthKind::Interactive);
        let auth = match id.kind {
            AuthKind::Password => ssh::Auth::Password(id.password),
            AuthKind::Key => ssh::Auth::Key {
                private_key: id.private_key,
                passphrase,
            },
            AuthKind::KeyFile => ssh::Auth::KeyFile {
                path: id.key_path.into(),
                passphrase,
            },
            AuthKind::Interactive => {
                let tx = tx.clone();
                let login = format!("{role} · {}@{}:{}", username, h.host, h.port);
                ssh::Auth::KeyboardInteractive(Arc::new(move |challenge| {
                    let (answer, rx) = oneshot::channel();
                    if challenge.prompts.is_empty() {
                        let _ = answer.send(vec![]);
                    } else {
                        let _ = tx.send(Update::Question(Question {
                            challenge: Challenge::Interactive(answer),
                            description: format!(
                                "{login}\n{}\n{}",
                                challenge.name, challenge.instructions
                            ),
                            fields: challenge.prompts,
                        }));
                    }
                    rx
                }))
            }
        };
        let current = pins()?;
        ensure!(
            trust.still_valid(&fingerprint, &current),
            "{}",
            tr(
                zh,
                "连接过程中主机指纹发生变化，已停止连接。",
                "Host key changed while connecting."
            )
        );
        let config = ssh::Config {
            host: h.host,
            port: h.port,
            username,
            fingerprint,
            auth,
        };
        progress(Phase::Session);
        match via {
            Some(jump) => jump.connect_via(&config, self.keepalive).await,
            None if temporary => ssh::connect_with_keepalive(&config, self.keepalive).await,
            None => {
                self.pool
                    .acquire_with_keepalive(&scope, &config, self.keepalive)
                    .await
            }
        }
    }

    async fn run(
        self,
        destination: Endpoint,
        jump: Option<Endpoint>,
        tx: &Sender,
    ) -> Result<Connected> {
        let via = match jump {
            Some(endpoint) => Some(self.login(endpoint, None, true, tx).await.map_err(|e| {
                e.context(tr(self.zh, "跳板机连接失败", "Jump host connection failed"))
            })?),
            None => None,
        };
        let session = self.login(destination, via.as_ref(), false, tx).await?;
        match self.target {
            Placement::Monitor => Ok(Connected::Monitor(session)),
            Placement::Files(side) => Ok(Connected::Files(side, session)),
            Placement::Browser(id, url, external) => {
                let _ = tx.send(Update::Stage(Stage {
                    phase: Phase::Forward,
                    is_jump: false,
                }));
                let link = browser::Link::open(&session, *url, external).await?;
                Ok(Connected::Browser(id, Box::new(link), external))
            }
            Placement::Forward(id, rule) => {
                let _ = tx.send(Update::Stage(Stage {
                    phase: Phase::Forward,
                    is_jump: false,
                }));
                Ok(Connected::Tunnel(
                    id,
                    session.forward(forward(rule)?).await?,
                    session,
                ))
            }
            _ => {
                let _ = tx.send(Update::Stage(Stage {
                    phase: Phase::Terminal,
                    is_jump: false,
                }));
                Ok(Connected::Terminal(
                    session.pty_with_term(80, 24, &self.term).await?,
                    session,
                ))
            }
        }
    }
}

impl Desktop {
    pub(super) fn connect_id(&mut self, id: &str, target: Placement, w: &mut Window, cx: &mut Cx) {
        let Some(host) = self.records.iter().find_map(|r| match &r.data {
            Data::Host(h) if r.id == id => Some(h.clone()),
            _ => None,
        }) else {
            self.connection_error(&target, self.t("找不到主机", "Host not found").into(), cx);
            return;
        };
        self.start_ssh(id.to_owned(), host, target, w, cx);
    }

    fn resolve_route(&self, id: &str, host: &Host) -> Result<(Endpoint, Option<Endpoint>)> {
        let device = self.store.status().device_id;
        let endpoint = |key: &str, h: &Host| -> Result<Endpoint> {
            let identity = h
                .identity_id
                .as_deref()
                .and_then(|id| credential(&self.records, id))
                .cloned();
            ensure!(
                h.identity_id.is_none() || identity.is_some(),
                "{} · {}",
                h.display_name(),
                self.t(
                    "找不到绑定身份，请先检查密钥与身份。",
                    "Missing identity. Review Keychain.",
                )
            );
            let scope = format!(
                "{device}:{key:?}:{:?}:{}",
                h.identity_id, self.credentials_epoch
            );
            Ok(Endpoint {
                host: h.clone(),
                identity,
                scope,
            })
        };
        let jump = jump_host(&self.records, id, host, self.prefs.zh)?
            .map(|(key, h)| endpoint(key, h))
            .transpose()?;
        Ok((endpoint(id, host)?, jump))
    }

    pub(super) fn start_ssh(
        &mut self,
        id: String,
        host: Host,
        target: Placement,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if self.edit_guard(cx) {
            return;
        }
        self.begin_ssh(id, host, target, false, w, cx)
    }

    pub(super) fn start_background_monitor(
        &mut self,
        id: String,
        host: Host,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        self.begin_ssh(id, host, Placement::Monitor, true, w, cx)
    }

    fn begin_ssh(
        &mut self,
        id: String,
        host: Host,
        target: Placement,
        background_monitor: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        // A file pane, watch or named forwarding rule has one owner. SSH
        // terminals, even for the same endpoint, always get separate attempts.
        if let Some(p) = self.pending.iter().find(|p| {
            p.error.is_none()
                && match (&p.target, &target) {
                    (Placement::Files(a), Placement::Files(b)) => a == b,
                    (Placement::Monitor, Placement::Monitor) => p.id == id,
                    (Placement::Browser(a, ..), Placement::Browser(b, ..)) => a == b,
                    (Placement::Forward(a, _), Placement::Forward(b, _)) => a == b,
                    _ => false,
                }
        }) {
            if p.file_panel().is_some() {
                self.select(View::Files, w, cx);
            } else if !background_monitor {
                self.select(View::Connecting(p.attempt), w, cx);
            }
            return;
        }
        if let Placement::Files(side) = target {
            if !self.files.read(cx).can_switch_host(side) {
                self.overlay = Overlay::Error(
                    self.t(
                        "请先完成当前 SFTP 操作",
                        "Finish the current SFTP operation first",
                    )
                    .into(),
                );
                cx.notify();
                return;
            }
            self.files.update(cx, |f, cx| f.connecting(side, cx));
        }
        let anchor = match target {
            Placement::Split(i, _) => self.tabs.get(i).map(|t| t.panes[t.active].term.entity_id()),
            Placement::Replace(i, k) => self
                .tabs
                .get(i)
                .and_then(|t| t.panes.get(k))
                .map(|p| p.term.entity_id()),
            _ => None,
        };
        if let Some(p) = self.pending.iter().find(|p| {
            anchor.is_some()
                && p.anchor == anchor
                && matches!(p.target, Placement::Replace(..))
                && matches!(target, Placement::Replace(..))
        }) {
            return self.select(View::Connecting(p.attempt), w, cx);
        }
        let route = self.resolve_route(&id, &host);
        let req = Request {
            keepalive: self.prefs.keepalive,
            term: self.prefs.term.clone(),
            pool: self.pool.clone(),
            store: self.store.clone(),
            target: target.clone(),
            zh: self.prefs.zh,
        };
        let jump_snapshot = route
            .as_ref()
            .ok()
            .and_then(|(_, jump)| jump.as_ref())
            .map(|j| j.host.clone());
        let (tx, mut receiver) = mpsc::unbounded_channel();
        let worker = tokio::spawn(async move {
            let result = match route {
                Ok((destination, jump)) => req.run(destination, jump, &tx).await,
                Err(e) => {
                    let _ = tx.send(Update::Stage(Stage {
                        phase: Phase::Identity,
                        is_jump: false,
                    }));
                    Err(e)
                }
            };
            let _ = tx.send(Update::Ready(result));
        });
        if !background_monitor {
            self.overlay = Overlay::None;
        }
        self.next_attempt += 1;
        let attempt = self.next_attempt;
        let zh = self.prefs.zh;
        let file_attempt = matches!(target, Placement::Files(_));
        let stage = Stage {
            phase: Phase::KnownHosts,
            is_jump: jump_snapshot.is_some(),
        };
        self.pending.push(Pending {
            attempt,
            order: if let Placement::Browser(id, ..) = target {
                id
            } else {
                attempt
            },
            anchor,
            origin: self.view,
            origin_side: self.side,
            error: None,
            stage,
            history: vec![stage],
            show_log: false,
            copied_log: false,
            temporary_ids: vec![],
            host,
            jump: jump_snapshot,
            id,
            target,
            worker,
            background_monitor,
            prompt: None,
        });
        if !background_monitor {
            let view = if file_attempt {
                View::Files
            } else {
                View::Connecting(attempt)
            };
            self.select(view, w, cx);
        }
        // Drive the UI directly from the worker. Fast paths can complete in
        // one frame, without a timer or an artificial animation delay.
        cx.spawn_in(w, async move |desktop, cx| {
            loop {
                let update = receiver.recv().await.unwrap_or_else(|| {
                    Update::Ready(Err(anyhow::anyhow!(tr(
                        zh,
                        "SSH 连接已中断",
                        "SSH connection interrupted"
                    ))))
                });
                let done = matches!(&update, Update::Ready(_));
                let applied = cx.update(|window, cx| {
                    desktop.update(cx, |this, cx| {
                        // A cancelled connection may already have queued a prompt or
                        // a session. Never apply it to the next attempt, even for
                        // the same host and tab.
                        let Some(slot) = this.pending.iter().position(|p| p.attempt == attempt)
                        else {
                            return false;
                        };
                        this.handle_update(slot, update, window, cx);
                        // Authentication may finish behind the quit prompt.
                        // Return to the new target if the user stays.
                        if let Some(dialog) = &mut this.closing
                            && !this.root.is_focused(window)
                        {
                            dialog.previous = window.focused(cx);
                            window.focus(&this.root, cx);
                        }
                        true
                    })
                });
                if done || !matches!(applied, Ok(Ok(true))) {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn connection_error(&mut self, target: &Placement, error: String, cx: &mut Cx) {
        if let Placement::Files(side) = target
            && self.view == View::Files
        {
            self.files.update(cx, |f, cx| f.failed(*side, error, cx));
        } else {
            self.overlay = Overlay::Error(error);
        }
        cx.notify()
    }

    // Edits and sync can now arrive while a login is waiting for input.
    // End that attempt instead of applying stale credentials to a new route.
    pub(super) fn reconcile_attempts(&mut self, records: &[Record], cx: &mut Cx) {
        self.dashboard.reconcile_queue(&self.records, records);
        let identity = |items: &[Record], key: &str| items.iter().position(|r| r.id == key);
        let message = self.t(
            "连接配置已变更，请重试。",
            "Connection settings changed. Retry to reload them.",
        );
        for p in &mut self.pending {
            if p.error.is_some() {
                continue;
            }
            let changed_identity = std::iter::once(&p.host)
                .chain(p.jump.iter())
                .filter_map(|h| h.identity_id.as_deref())
                .chain(p.temporary_ids.iter().map(String::as_str))
                .chain(p.prompt.as_ref().and_then(|q| q.selected.as_deref()))
                .any(|key| {
                    identity(&self.records, key).map(|i| &self.records[i])
                        != identity(records, key).map(|i| &records[i])
                });
            let changed_rule = match &p.target {
                Placement::Forward(id, rule) => !records
                    .iter()
                    .any(|r| &r.id == id && matches!(&r.data,Data::Forward(f) if f==rule)),
                _ => false,
            };
            if changed_identity
                || changed_rule
                || !workspace::unchanged(records, &p.id, &p.host, p.jump.as_ref())
            {
                p.worker.abort();
                p.error = Some(message.to_owned());
                p.prompt = None;
                if let Some(side) = p.file_panel() {
                    self.files
                        .update(cx, |f, cx| f.failed(side, message.to_owned(), cx));
                }
            }
        }
        self.pending
            .retain(|p| p.error.is_none() || p.file_panel().is_none());
    }
    pub(super) fn attempt(&self, id: usize) -> Option<&Pending> {
        self.pending.iter().find(|p| p.attempt == id)
    }
    pub(super) fn pending_files(&self, side: FilePanel) -> Option<usize> {
        self.pending
            .iter()
            .find(|p| p.file_panel() == Some(side) && p.error.is_none())
            .map(|p| p.attempt)
    }

    pub(super) fn waiting_file_prompt(&self) -> Option<&Pending> {
        next_file_prompt(&self.pending)
    }

    pub(super) fn file_prompt(&self) -> Option<&Pending> {
        if self.view != View::Files
            || self.settings.is_some()
            || self.closing.is_some()
            || !matches!(self.overlay, Overlay::None)
        {
            return None;
        }
        self.waiting_file_prompt()
    }
    pub(super) fn monitor_connecting(&self, id: &str) -> bool {
        self.pending.iter().any(|p| p.monitor_id() == Some(id))
    }
    fn locate_pane(&self, anchor: EntityId) -> Option<(usize, usize)> {
        self.tabs.iter().enumerate().find_map(|(i, t)| {
            t.panes
                .iter()
                .position(|p| p.term.entity_id() == anchor)
                .map(|k| (i, k))
        })
    }

    fn return_from_attempt(&mut self, p: &Pending, w: &mut Window, cx: &mut Cx) {
        if self.view != View::Connecting(p.attempt) {
            return;
        }
        if let Some(id) = p.browser() {
            self.view = View::Browser(id);
            self.restore_focus(w, cx);
            return;
        }
        if self.settings.is_some()
            || self.closing.is_some()
            || !matches!(self.overlay, Overlay::None)
        {
            self.view = View::Vault;
            return;
        }
        if let Some((i, _)) = p.anchor.and_then(|a| self.locate_pane(a)) {
            self.select(View::Terminal(i), w, cx)
        } else if p.origin_side == Side::Dashboard || matches!(p.target, Placement::Monitor) {
            self.show_dashboard(w, cx)
        } else if matches!(p.target, Placement::Forward(..)) {
            self.open(Page::Forwards, w, cx)
        } else if p.origin == View::Files {
            self.select(View::Files, w, cx)
        } else if let View::Terminal(i) = p.origin
            && i < self.tabs.len()
        {
            self.select(View::Terminal(i), w, cx)
        } else {
            self.select(View::Vault, w, cx)
        }
    }

    pub(super) fn cancel_attempt(&mut self, id: usize, w: &mut Window, cx: &mut Cx) {
        let Some(slot) = self.pending.iter().position(|p| p.attempt == id) else {
            return;
        };
        if self.view == View::Connecting(id)
            && let Some(panel) = &self.panel
        {
            if panel.read(cx).has_pending_edits() {
                panel.update(cx, |p, cx| p.escape(w, cx));
                return;
            }
            self.panel = None;
        }
        let p = self.pending.remove(slot);
        if let Some(side) = p.file_panel() {
            self.files
                .update(cx, |f, cx| f.failed(side, String::new(), cx));
            if self.view == View::Files
                && self.closing.is_none()
                && matches!(self.overlay, Overlay::None)
            {
                self.restore_focus(w, cx);
            }
        } else {
            self.return_from_attempt(&p, w, cx);
        }
        cx.notify()
    }
    pub(super) fn cancel(&mut self, w: &mut Window, cx: &mut Cx) {
        if matches!(self.overlay, Overlay::None)
            && let View::Connecting(id) = self.view
        {
            return self.cancel_attempt(id, w, cx);
        }
        self.overlay = Overlay::None;
        self.restore_focus(w, cx);
        cx.notify()
    }
    fn edit_attempt(&mut self, id: usize, w: &mut Window, cx: &mut Cx) {
        if self.view != View::Connecting(id) || self.panel.is_some() {
            return;
        }
        let Some(p) = self.attempt(id) else { return };
        let key = (!p.id.is_empty()).then(|| p.id.clone());
        let host = p.host.clone();
        let panel =
            cx.new(|cx| Panel::retry_host(key, &host, self.store.clone(), self.prefs.zh, w, cx));
        cx.observe(&panel, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(
            &panel,
            w,
            move |this, _, event: &termferry_forms::Event, w, cx| {
                if this.view != View::Connecting(id) {
                    return;
                }
                match event {
                    termferry_forms::Event::Changed => this.reload(cx),
                    termferry_forms::Event::Close => {
                        this.panel = None;
                        this.restore_focus(w, cx);
                        cx.notify();
                    }
                    termferry_forms::Event::Connect(key) => {
                        this.panel = None;
                        this.reload(cx);
                        if let Some(p) = this.pending.iter_mut().find(|p| p.attempt == id) {
                            p.id = key.clone();
                        }
                        this.retry_attempt(id, w, cx);
                    }
                    _ => {}
                }
            },
        )
        .detach();
        self.panel = Some(panel);
        cx.notify();
    }

    fn retry_attempt(&mut self, id: usize, w: &mut Window, cx: &mut Cx) {
        if self.view != View::Connecting(id) {
            return;
        }
        let Some(p) = self.attempt(id) else { return };
        let (key, h, target) = (p.id.clone(), p.host.clone(), self.placement_now(p));
        let order = p.order;
        let before = self.next_attempt;
        self.cancel_attempt(id, w, cx);
        if matches!(target, Placement::Monitor) && self.dashboard.active_for(&key) {
            return;
        }
        if let Placement::Forward(rule, _) = target {
            if !self.tunnels.contains_key(&rule) {
                self.toggle_forward(&rule, w, cx)
            }
        } else if key.is_empty() {
            self.start_ssh(key, h, target, w, cx)
        } else {
            self.connect_id(&key, target, w, cx)
        }
        // Retry has a fresh cancellation token but stays in the original tab.
        if self.next_attempt != before
            && let Some(next) = self.pending.last_mut()
        {
            next.order = order;
            self.scroll_tab(self.view);
        }
    }
    // A slow connection can outlive tab moves, splits and pane removal.
    fn placement_now(&self, p: &Pending) -> Placement {
        let Some(a) = p.anchor else {
            return p.target.clone();
        };
        match (self.locate_pane(a), &p.target) {
            (Some((i, k)), Placement::Replace(..)) => Placement::Replace(i, k),
            (Some((i, _)), Placement::Split(_, vertical)) => Placement::Split(i, *vertical),
            _ => Placement::New,
        }
    }
    fn question_mut(&mut self, id: usize, serial: usize) -> Option<&mut Prompt> {
        self.pending
            .iter_mut()
            .find(|p| p.attempt == id)?
            .prompt
            .as_mut()
            .filter(|q| q.serial == serial)
    }
    fn answer(
        &mut self,
        id: usize,
        serial: usize,
        trust: Option<Trust>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if (self.view != View::Connecting(id) && self.file_prompt().is_none_or(|p| p.attempt != id))
            || self.closing.is_some()
            || self.settings.is_some()
            || !matches!(self.overlay, Overlay::None)
        {
            return;
        }
        let Some(p) = self.pending.iter_mut().find(|p| p.attempt == id) else {
            return;
        };
        let Some(prompt) = p.prompt.as_ref() else {
            return;
        };
        if prompt.serial != serial
            || p.composing(cx)
            || !prompt.ready(&self.records, cx)
            || matches!(prompt.question.challenge, Challenge::Fingerprint(..)) != trust.is_some()
        {
            return;
        }
        let prompt = p.prompt.take().unwrap();
        let mut answers: Vec<_> = prompt
            .inputs
            .iter()
            .map(|i| i.read(cx).value().to_string())
            .collect();
        match prompt.question.challenge {
            Challenge::Fingerprint(_, reply) => {
                let _ = reply.send(trust.unwrap());
            }
            Challenge::Username(reply) | Challenge::Password(reply) => {
                let identity = prompt.selected.and_then(|key| {
                    let identity = credential(&self.records, &key)?.clone();
                    p.temporary_ids.push(key);
                    Some(identity)
                });
                let _ = reply.send(Login {
                    value: answers.remove(0),
                    identity,
                });
            }
            Challenge::Interactive(reply) => {
                let _ = reply.send(answers);
            }
        }
        self.restore_focus(w, cx);
        cx.notify();
    }

    fn handle_update(&mut self, slot: usize, update: Update, w: &mut Window, cx: &mut Cx) {
        if self.pending[slot].error.is_some() {
            return;
        }
        let attempt = self.pending[slot].attempt;
        let visible = self.view == View::Connecting(attempt);
        let unobstructed = self.settings.is_none()
            && self.closing.is_none()
            && matches!(self.overlay, Overlay::None);
        match update {
            Update::Stage(stage) => {
                if let Some(p) = self.pending.get_mut(slot) {
                    if p.stage == stage {
                        return;
                    }
                    p.stage = stage;
                    p.history.push(stage);
                }
            }
            Update::Question(question) => {
                self.next_question += 1;
                let serial = self.next_question;
                let mut inputs = Vec::new();
                for (label, visible) in &question.fields {
                    let field = cx.new(|cx| {
                        InputState::new(w, cx)
                            .placeholder(label.clone())
                            .masked(!*visible)
                    });
                    cx.subscribe_in(&field, w, move |this, field, ev: &InputEvent, w, cx| {
                        if matches!(ev, InputEvent::Change) {
                            if let Some(q) = this.question_mut(attempt, serial)
                                && matches!(q.question.challenge, Challenge::Password(_))
                            {
                                q.selected = None;
                            }
                            cx.notify();
                        }
                        if matches!(ev, InputEvent::PressEnter { .. })
                            && !field.read(cx).is_composing()
                        {
                            let Some(prompt) =
                                this.attempt(attempt).and_then(|p| p.prompt.as_ref())
                            else {
                                return;
                            };
                            let Some(idx) = prompt.inputs.iter().position(|i| i == field) else {
                                return;
                            };
                            if let Some(next) = prompt.inputs.get(idx + 1) {
                                w.focus(&next.focus_handle(cx), cx)
                            } else {
                                this.answer(attempt, serial, None, w, cx)
                            }
                        }
                    })
                    .detach();
                    inputs.push(field);
                }
                let pending = &self.pending[slot];
                let search = (pending.active_host().identity_id.is_none()
                    && matches!(
                        question.challenge,
                        Challenge::Username(_) | Challenge::Password(_)
                    ))
                .then(|| {
                    let placeholder = self.t("搜索身份或密钥", "Search identities or keys");
                    let field = cx.new(|cx| InputState::new(w, cx).placeholder(placeholder));
                    cx.subscribe(&field, move |this, _, ev: &InputEvent, cx| {
                        if matches!(ev, InputEvent::Change)
                            && let Some(q) = this.question_mut(attempt, serial)
                        {
                            q.selected = None;
                            cx.notify();
                        }
                    })
                    .detach();
                    field
                });
                self.pending[slot].prompt = Some(Prompt {
                    search,
                    selected: None,
                    keys_only: false,
                    serial,
                    question,
                    inputs,
                    copied: false,
                });
                if self.file_prompt().is_some_and(|p| p.attempt == attempt) {
                    self.files.update(cx, |files, cx| files.dismiss_menu(cx));
                    self.tab_menu = None;
                    self.restore_focus(w, cx);
                } else if visible && unobstructed {
                    self.restore_focus(w, cx);
                }
            }
            Update::Ready(result) => {
                let lost_file_prompt = self.file_prompt().is_some_and(|p| p.attempt == attempt);
                let mut p = self.pending.remove(slot);
                self.log(
                    p.host.display_name(),
                    if result.is_ok() {
                        "SSH open"
                    } else {
                        "SSH failed"
                    },
                );
                if matches!(result, Ok(Connected::Terminal(..) | Connected::Files(..)))
                    && !p.id.is_empty()
                    && self.prefs.logs
                {
                    self.recent.retain(|id| id != &p.id);
                    self.recent.insert(0, p.id.clone());
                    self.recent.truncate(24);
                    let _ = self
                        .store
                        .set_preference("desktop.recent", &self.recent.join(" "));
                }
                match result {
                    Ok(Connected::Terminal(pty, session)) => {
                        self.detect_remote_os(&p.host, &session);
                        let term = cx.new(|cx| Terminal::ssh(pty, cx));
                        let idx = self.add_term(
                            term,
                            Some((p.id.clone(), p.host.clone(), session)),
                            p.jump.clone(),
                            self.placement_now(&p),
                            p.order,
                            cx,
                        );
                        if self.return_view == View::Connecting(attempt) {
                            self.return_view = View::Terminal(idx)
                        }
                        if visible {
                            if unobstructed {
                                self.select(View::Terminal(idx), w, cx);
                            } else {
                                self.view = View::Terminal(idx);
                                self.last_tab = idx;
                            }
                        }
                    }
                    Ok(Connected::Browser(id, link, external)) => {
                        self.browser_ready(id, &p, *link, external, w, cx);
                    }
                    Ok(Connected::Monitor(session)) => {
                        self.detect_remote_os(&p.host, &session);
                        self.start_watch(p.id.clone(), p.host.clone(), p.jump.clone(), session, cx);
                        self.return_from_attempt(&p, w, cx);
                    }
                    Ok(Connected::Files(side, session)) => {
                        self.files.update(cx, |f, cx| {
                            f.connected(side, p.id.clone(), session.clone(), w, cx)
                        });
                        self.detect_remote_os(&p.host, &session);
                    }
                    Ok(Connected::Tunnel(id, tunnel, session)) => {
                        self.detect_remote_os(&p.host, &session);
                        self.tunnels.insert(id, tunnel);
                        self.update_forwards(cx);
                        self.return_from_attempt(&p, w, cx);
                    }
                    Err(err) => {
                        let phase = p.stage.phase.failure(self.prefs.zh);
                        let peer = p.active_host();
                        let error = format!("{phase} · {}:{}\n{err:#}", peer.host, peer.port);
                        if let Some(side) = p.file_panel() {
                            self.files.update(cx, |f, cx| f.failed(side, error, cx));
                        } else if p.background_monitor && !visible {
                            // Avoid leaving a tab for every unreachable host in a batch.
                            self.dashboard.connect_failed(p.id.clone(), error);
                        } else {
                            p.error = Some(error);
                            p.prompt = None;
                            self.pending.insert(slot, p);
                        }
                    }
                }
                if lost_file_prompt {
                    self.restore_focus(w, cx);
                }
            }
        }
        cx.notify();
    }

    fn detect_remote_os(&self, host: &Host, session: &ssh::Session) {
        if !self.prefs.detect_os || !host.os_icon.is_empty() {
            return;
        }
        if !self.store.os_icon(host).is_empty() {
            return;
        }
        let host = host.clone();
        let store = self.store.clone();
        let session = session.clone();
        tokio::spawn(async move {
            if let Some(slug) = session.detect_os().await {
                let _ = store.remember_os(&host, &slug);
            }
        });
    }

    pub(super) fn log(&self, label: &str, message: &str) {
        if !self.prefs.logs {
            return;
        }
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let _ = self.store.put(&Record::new(Data::Log(Log {
            label: label.into(),
            at,
            message: message.into(),
        })));
    }

    pub(super) fn toggle_forward(&mut self, id: &str, w: &mut Window, cx: &mut Cx) {
        if let Some(tunnel) = self.tunnels.remove(id) {
            tokio::spawn(async move {
                let _ = tunnel.close().await;
            });
            self.update_forwards(cx);
        } else if let Some(rule) = self.records.iter().find_map(|r| match &r.data {
            Data::Forward(rule) if r.id == id => Some(rule.clone()),
            _ => None,
        }) {
            self.connect_id(
                &rule.host_id.clone(),
                Placement::Forward(id.to_owned(), rule),
                w,
                cx,
            );
        }
    }

    pub(super) fn update_forwards(&self, cx: &mut Cx) {
        let ids = self.tunnels.keys().cloned().collect();
        if let Some(panel) = &self.panel {
            panel.update(cx, |p, cx| p.set_active_forwards(ids, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn trust_once_only_relaxes_the_storage_requirement() {
        let same = ["approved".to_string()];
        assert!(Trust::Once.still_valid("approved", &[]));
        assert!(!Trust::Remember.still_valid("approved", &[]));
        for trust in [Trust::Once, Trust::Remember] {
            assert!(trust.still_valid("approved", &same));
            assert!(!trust.still_valid("", &[]));
            assert!(!trust.still_valid("other", &same));
            assert!(!trust.still_valid("approved", &["approved".into(), "other".into()]));
        }
    }

    #[::core::prelude::v1::test]
    fn file_questions_stay_on_their_own_pane_and_keep_arrival_order() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let attempt = |target, id, serial| Pending {
            target,
            attempt: id,
            order: id,
            host: Host::default(),
            jump: None,
            id: String::new(),
            worker: runtime.spawn(std::future::pending()),
            background_monitor: false,
            error: None,
            anchor: None,
            origin: View::Files,
            origin_side: Side::Hosts,
            stage: Stage {
                phase: Phase::Probe,
                is_jump: false,
            },
            history: vec![],
            show_log: false,
            copied_log: false,
            temporary_ids: vec![],
            prompt: Some(Prompt {
                search: None,
                selected: None,
                keys_only: false,
                serial,
                copied: false,
                question: Question {
                    challenge: Challenge::Fingerprint(String::new(), oneshot::channel().0),
                    description: String::new(),
                    fields: vec![],
                },
                inputs: vec![],
            }),
        };
        let mut pending = vec![
            attempt(Placement::New, 1, 1),
            attempt(Placement::Files(FilePanel::Left), 2, 3),
            attempt(Placement::Files(FilePanel::Right), 3, 2),
        ];
        let active = |pending: &[Pending]| next_file_prompt(pending).and_then(Pending::file_panel);
        pending[2].prompt.as_mut().unwrap().question.description = "challenge-marker".into();
        assert!(!pending[2].log_text(false).contains("challenge-marker"));
        assert_eq!(active(&pending), Some(FilePanel::Right));
        pending[2].prompt.take();
        assert_eq!(active(&pending), Some(FilePanel::Left));
        pending.remove(1);
        assert_eq!(active(&pending), None);
        assert!(pending[0].waiting_for_input());
    }

    #[::core::prelude::v1::test]
    fn independent_prompts_allow_out_of_order_completion_and_cancel() {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let (a, mut ax) = mpsc::unbounded_channel();
                let (b, mut bx) = mpsc::unbounded_channel();
                let start = |tx: Sender| {
                    tokio::spawn(async move {
                        ask(&tx, Challenge::Interactive, String::new(), vec![]).await
                    })
                };
                let first = start(a);
                let second = start(b);
                let Some(Update::Question(q1)) = ax.recv().await else {
                    panic!()
                };
                let Some(Update::Question(q2)) = bx.recv().await else {
                    panic!()
                };
                let Challenge::Interactive(reply) = q2.challenge else {
                    panic!()
                };
                reply.send(vec!["second".into()]).unwrap();
                assert_eq!(second.await.unwrap().unwrap(), ["second"]);
                assert!(!first.is_finished());
                drop(q1);
                assert!(first.await.unwrap().is_err());
            });
    }
    #[::core::prelude::v1::test]
    fn missing_or_recursive_jumps_never_fall_back_to_direct() {
        let jump = Record::new(Data::Host(Host::default()));
        let host = Host {
            jump_id: Some(jump.id.clone()),
            ..Host::default()
        };
        assert!(jump_host(&[], "dst", &host, false).is_err());
        let records = [jump];
        assert!(jump_host(&records, &records[0].id, &host, false).is_err());
        assert!(jump_host(&records, "dst", &host, false).unwrap().is_some());
        let nested = Record::new(Data::Host(host));
        let dst = Host {
            jump_id: Some(nested.id.clone()),
            ..Host::default()
        };
        assert!(jump_host(&[nested], "dst", &dst, false).is_err());
    }

    #[::core::prelude::v1::test]
    fn forwarding_never_binds_externally() {
        let mut rule = Forward {
            bind_host: "0.0.0.0".into(),
            bind_port: 1080,
            kind: ForwardKind::Dynamic,
            ..Default::default()
        };
        assert!(forward(rule.clone()).is_err());
        rule.bind_host = "::1".into();
        assert!(forward(rule).is_ok());
    }
}
