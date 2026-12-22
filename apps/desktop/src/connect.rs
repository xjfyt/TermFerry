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

mod progress;
use progress::{Phase, Stage};

type Sender = mpsc::UnboundedSender<Update>;

enum Connected {
    Terminal(ssh::Pty, ssh::Session),
    Files(ssh::Session),
    Monitor(ssh::Session),
    Tunnel(String, ssh::Tunnel, ssh::Session),
}
enum Challenge {
    Fingerprint(String),
    Username,
    Password,
    Interactive,
}

struct Question {
    challenge: Challenge,
    description: String,
    fields: Vec<(String, bool)>,
    answer: oneshot::Sender<Vec<String>>,
}
enum Update {
    Stage(Stage),
    Question(Question),
    Ready(Result<Connected>),
}
struct Prompt {
    copied: bool,
    question: Question,
    inputs: Vec<Field>,
}
pub(super) struct Pending {
    host: Host,
    jump: Option<Host>,
    id: String,
    target: Placement,
    worker: JoinHandle<()>,
    attempt: Arc<()>,
    stage: Stage,
    prompt: Option<Prompt>,
}
impl Pending {
    pub(super) fn waiting_for_input(&self) -> bool {
        self.prompt.is_some()
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.worker.abort()
    }
}

async fn ask(
    tx: &Sender,
    challenge: Challenge,
    description: String,
    fields: Vec<(String, bool)>,
) -> Result<Vec<String>> {
    let (answer, rx) = oneshot::channel();
    ensure!(
        tx.send(Update::Question(Question {
            challenge,
            description,
            fields,
            answer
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
        let fingerprint = if let Some(saved) = known.pop() {
            saved
        } else {
            progress(Phase::Probe);
            let fingerprint = match via {
                Some(jump) => jump.probe_via(&h.host, h.port).await?,
                None => ssh::probe(&h.host, h.port).await?,
            };
            ask(
                tx,
                Challenge::Fingerprint(fingerprint.clone()),
                format!("{role} · {}:{}", h.host, h.port),
                vec![],
            )
            .await?;
            progress(Phase::SaveKey);
            ensure!(
                pins()?.is_empty(),
                "{}",
                tr(
                    zh,
                    "主机指纹有变更，请重新连接并核对。",
                    "Host keys changed. Reconnect to verify."
                )
            );
            self.store.put(&Record::new(Data::KnownHost(KnownHost {
                host: h.host.clone(),
                port: h.port,
                fingerprint: fingerprint.clone(),
            })))?;
            fingerprint
        };
        progress(Phase::Identity);
        let id = identity.unwrap_or_default();
        let mut username = if h.username.is_empty() {
            id.username
        } else {
            h.username
        };
        if username.is_empty() {
            username = ask(
                tx,
                Challenge::Username,
                format!("{role} · {}:{}", h.host, h.port),
                vec![(tr(zh, "用户名", "Username").into(), true)],
            )
            .await?
            .remove(0)
            .trim()
            .to_owned();
            ensure!(
                !username.is_empty(),
                "{}",
                tr(zh, "请输入用户名", "Username is required")
            );
        }
        let passphrase = (!id.passphrase.is_empty()).then_some(id.passphrase);
        let temporary = matches!(id.kind, AuthKind::Password) && id.password.is_empty();
        let auth = match id.kind {
            AuthKind::Password => {
                let password = if id.password.is_empty() {
                    ask(
                        tx,
                        Challenge::Password,
                        format!("{role} · {}@{}:{}", username, h.host, h.port),
                        vec![(tr(zh, "密码", "Password").into(), false)],
                    )
                    .await?
                    .remove(0)
                } else {
                    id.password
                };
                ssh::Auth::Password(password)
            }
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
                            challenge: Challenge::Interactive,
                            description: format!(
                                "{login}\n{}\n{}",
                                challenge.name, challenge.instructions
                            ),
                            fields: challenge.prompts,
                            answer,
                        }));
                    }
                    rx
                }))
            }
        };
        let current = pins()?;
        ensure!(
            current.iter().all(|p| p == &fingerprint) && !current.is_empty(),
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
            Placement::Files => Ok(Connected::Files(session)),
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
            let identity = h.identity_id.as_ref().and_then(|id| {
                self.records.iter().find_map(|r| match &r.data {
                    Data::Identity(person) if &r.id == id => Some(person.clone()),
                    _ => None,
                })
            });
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
        if self.pending.is_some() || self.edit_guard(cx) {
            return;
        }
        let route = self.resolve_route(&id, &host);
        let (destination, jump) = match route {
            Ok(route) => route,
            Err(error) => {
                self.connection_error(&target, error.to_string(), cx);
                return;
            }
        };
        let req = Request {
            keepalive: self.prefs.keepalive,
            term: self.prefs.term.clone(),
            pool: self.pool.clone(),
            store: self.store.clone(),
            target: target.clone(),
            zh: self.prefs.zh,
        };
        let jump_snapshot = jump.as_ref().map(|j| j.host.clone());
        let (tx, mut receiver) = mpsc::unbounded_channel();
        let worker = tokio::spawn(async move {
            let result = req.run(destination, jump, &tx).await;
            let _ = tx.send(Update::Ready(result));
        });
        self.overlay = Overlay::None;
        let attempt = Arc::new(());
        let zh = self.prefs.zh;
        self.pending = Some(Pending {
            attempt: attempt.clone(),
            stage: Stage {
                phase: Phase::KnownHosts,
                is_jump: jump_snapshot.is_some(),
            },
            host,
            jump: jump_snapshot,
            id,
            target,
            worker,
            prompt: None,
        });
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
                        if this
                            .pending
                            .as_ref()
                            .is_none_or(|p| !Arc::ptr_eq(&p.attempt, &attempt))
                        {
                            return false;
                        }
                        this.handle_update(update, window, cx);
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
        w.focus(&self.root, cx);
        cx.notify();
    }

    fn connection_error(&mut self, target: &Placement, error: String, cx: &mut Cx) {
        if matches!(target, Placement::Files) {
            self.files.update(cx, |f, cx| f.failed(error.clone(), cx));
        }
        self.overlay = Overlay::Error(error);
        cx.notify()
    }

    pub(super) fn cancel(&mut self, w: &mut Window, cx: &mut Cx) {
        if let Some(pending) = self.pending.take()
            && matches!(pending.target, Placement::Files)
        {
            self.files.update(cx, |f, cx| f.failed(String::new(), cx));
        }
        self.overlay = Overlay::None;
        self.restore_focus(w, cx);
        cx.notify()
    }

    fn answer(&mut self, w: &mut Window, cx: &mut Cx) {
        if let Some(prompt) = self.pending.as_mut().and_then(|p| p.prompt.take()) {
            let answers = prompt
                .inputs
                .iter()
                .map(|i| i.read(cx).value().to_string())
                .collect();
            let _ = prompt.question.answer.send(answers);
            w.focus(&self.root, cx);
            cx.notify();
        }
    }

    fn handle_update(&mut self, update: Update, w: &mut Window, cx: &mut Cx) {
        match update {
            Update::Stage(stage) => {
                if let Some(p) = self.pending.as_mut() {
                    if p.stage == stage {
                        return;
                    }
                    p.stage = stage;
                }
            }
            Update::Question(question) => {
                let mut inputs = Vec::new();
                for (label, visible) in &question.fields {
                    let field = cx.new(|cx| {
                        InputState::new(w, cx)
                            .placeholder(label.clone())
                            .masked(!*visible)
                    });
                    cx.subscribe_in(&field, w, |this, field, ev: &InputEvent, w, cx| {
                        if matches!(ev, InputEvent::PressEnter { .. })
                            && !field.read(cx).is_composing()
                        {
                            let Some(prompt) =
                                this.pending.as_ref().and_then(|p| p.prompt.as_ref())
                            else {
                                return;
                            };
                            let Some(idx) = prompt.inputs.iter().position(|i| i == field) else {
                                return;
                            };
                            if let Some(next) = prompt.inputs.get(idx + 1) {
                                w.focus(&next.focus_handle(cx), cx)
                            } else {
                                this.answer(w, cx)
                            }
                        }
                    })
                    .detach();
                    inputs.push(field);
                }
                if let Some(f) = inputs.first() {
                    w.focus(&f.focus_handle(cx), cx)
                }
                if let Some(p) = self.pending.as_mut() {
                    p.prompt = Some(Prompt {
                        question,
                        inputs,
                        copied: false,
                    })
                }
            }
            Update::Ready(result) => {
                let p = self.pending.take().expect("active connection");
                self.log(
                    p.host.display_name(),
                    if result.is_ok() {
                        "SSH open"
                    } else {
                        "SSH failed"
                    },
                );
                if matches!(result, Ok(Connected::Terminal(..) | Connected::Files(_)))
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
                        self.add_term(
                            term,
                            Some((p.id.clone(), p.host.clone(), session)),
                            p.jump.clone(),
                            p.target.clone(),
                            w,
                            cx,
                        );
                    }
                    Ok(Connected::Monitor(session)) => {
                        self.detect_remote_os(&p.host, &session);
                        self.start_watch(p.id.clone(), p.host.clone(), p.jump.clone(), session, cx);
                        self.restore_focus(w, cx);
                    }
                    Ok(Connected::Files(session)) => {
                        self.select(View::Files, w, cx);
                        self.files.update(cx, |f, cx| {
                            f.connected(p.id.clone(), session.clone(), w, cx)
                        });
                        self.detect_remote_os(&p.host, &session);
                    }
                    Ok(Connected::Tunnel(id, tunnel, session)) => {
                        self.detect_remote_os(&p.host, &session);
                        self.tunnels.insert(id, tunnel);
                        self.update_forwards(cx);
                    }
                    Err(err) => {
                        let phase = p.stage.phase.failure(self.prefs.zh);
                        let peer = p.active_host();
                        self.connection_error(
                            &p.target,
                            format!(
                                "{phase} · {}\n{}:{}\n{err:#}",
                                peer.display_name(),
                                peer.host,
                                peer.port
                            ),
                            cx,
                        )
                    }
                }
            }
        }
        cx.notify();
    }

    fn detect_remote_os(&self, host: &Host, session: &ssh::Session) {
        if !self.prefs.detect_os || !host.os_icon.is_empty() {
            return;
        }
        let key = termferry_model::os_cache_key(host);
        if !self
            .store
            .preference(&key)
            .is_ok_and(|v| v.is_none_or(|s| s.is_empty()))
        {
            return;
        }
        let store = self.store.clone();
        let session = session.clone();
        tokio::spawn(async move {
            if let Some(slug) = session.detect_os().await
                && !slug.is_empty()
                && store
                    .preference(&key)
                    .is_ok_and(|v| v.is_none_or(|s| s.is_empty()))
            {
                // A local preference update triggers the normal generation refresh.
                let _ = store.set_preference(&key, &slug);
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
