//! Native SFTP panel. The desktop owns authentication and the shared SSH transport.
//! The dual-pane browser isolates transfers and listings on their own channels.
//! Each terminal sidebar reuses one read-only SFTP channel for navigation.
mod actions;
mod drag;
mod fs;
mod transfer;
mod view;

pub use view::directory::{Directory, OpenInSftp};

use fs::{Kind, Listing, Side};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use std::{collections::VecDeque, path::Path};
use termferry_model::RecordData;
use termferry_ssh::Session;
use termferry_vault::Store;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use transfer::{Decision, Job, Notice, Run};

pub enum Event {
    Connect(String),
}
impl EventEmitter<Event> for Files {}

struct Pane {
    path: Entity<InputState>,
    filter: Entity<InputState>,
    serial: usize,
    loading: bool,
    listing: Listing,
    selected: Option<usize>,
    error: Option<String>,
    sort: Sort,
    reverse: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Name,
    Size,
    Modified,
}

impl Pane {
    fn new(window: &mut Window, cx: &mut Context<Files>, side: Side) -> Self {
        let path = cx.new(|cx| InputState::new(window, cx));
        let filter = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(
            &path,
            window,
            move |this, field, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && !field.read(cx).is_composing()
                {
                    let dir = field.read(cx).value().to_string();
                    if !dir.is_empty() {
                        this.load(side, dir, false, window, cx)
                    }
                }
            },
        )
        .detach();
        cx.subscribe(&filter, move |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.prompt = None;
                this.pane_mut(side).selected = None;
                cx.notify();
            }
        })
        .detach();
        Self {
            path,
            filter,
            serial: 0,
            loading: false,
            listing: Listing {
                path: String::new(),
                entries: Vec::new(),
                skipped: 0,
            },
            selected: None,
            error: None,
            sort: Sort::Name,
            reverse: false,
        }
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Files>) {
        self.serial += 1;
        self.loading = false;
        self.error = None;
        self.selected = None;
        self.listing = Listing {
            path: String::new(),
            entries: Vec::new(),
            skipped: 0,
        };
        self.path.update(cx, |f, cx| f.set_value("", window, cx));
        self.filter.update(cx, |f, cx| f.set_value("", window, cx));
    }
}

struct Active {
    job: Job,
    cancel: CancellationToken,
    name: String,
    bytes: u64,
    total: u64,
    conflict: Option<(String, bool, oneshot::Sender<Decision>)>,
}
impl Drop for Active {
    fn drop(&mut self) {
        self.cancel.cancel()
    }
}

struct HostRow {
    id: String,
    label: String,
    address: String,
    icon: String,
}

pub struct Files {
    view: view::ViewState,
    export: Option<drag::Activity>,
    #[cfg(target_os = "linux")]
    staged: Option<drag::Staged>,
    store: Store,
    zh: bool,
    local: Pane,
    remote: Pane,
    hosts: Vec<HostRow>,
    host_id: Option<String>,
    session: Option<Session>,
    connecting: bool,
    queue: VecDeque<Job>,
    current: Option<Active>,
    retry: Option<Job>,
    status: String,
    success_timer: Option<Task<()>>,
    mkdir: Option<Side>,
    new_name: Entity<InputState>,
    prompt: Option<actions::Prompt>,
    answer: Entity<InputState>,
    working: bool,
    creating: usize,
    cleanup_failed: bool,
    show_hidden: bool,
    confirm_delete: bool,
    associations: std::collections::BTreeMap<String, String>,
}

impl Files {
    pub fn new(store: Store, zh: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new_name = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(
            &new_name,
            window,
            |this, field, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && !field.read(cx).is_composing()
                {
                    this.create_folder(window, cx)
                }
            },
        )
        .detach();
        let mut this = Self {
            view: view::ViewState::default(),
            export: None,
            #[cfg(target_os = "linux")]
            staged: None,
            store,
            zh,
            local: Pane::new(window, cx, Side::Local),
            remote: Pane::new(window, cx, Side::Remote),
            hosts: Vec::new(),
            host_id: None,
            session: None,
            connecting: false,
            queue: VecDeque::new(),
            current: None,
            retry: None,
            status: String::new(),
            success_timer: None,
            mkdir: None,
            new_name,
            prompt: None,
            answer: cx.new(|cx| InputState::new(window, cx)),
            working: false,
            creating: 0,
            cleanup_failed: false,
            show_hidden: false,
            confirm_delete: true,
            associations: Default::default(),
        };
        this.refresh_hosts(cx);
        let path = std::env::home_dir()
            .and_then(|p| p.into_os_string().into_string().ok())
            .unwrap_or_else(|| ".".into());
        this.load(Side::Local, path, false, window, cx);
        this
    }

    pub fn busy(&self) -> bool {
        self.has_file_operation() || self.transfer_count() != 0
    }

    pub fn transfer_count(&self) -> usize {
        self.queue.len() + usize::from(self.current.is_some()) + usize::from(self.export.is_some())
    }

    pub fn has_file_operation(&self) -> bool {
        self.working || self.creating > 0
    }

    pub fn cleanup_failed(&self) -> bool {
        self.cleanup_failed
    }

    pub fn prepare_exit(&mut self, cx: &mut Context<Self>) {
        self.cleanup_failed = false;
        self.cancel_all(cx);
    }

    pub fn cancel_all(&mut self, cx: &mut Context<Self>) {
        if let Some(x) = &self.export {
            x.cancel.cancel()
        }
        self.queue.clear();
        self.retry = None;
        if let Some(active) = &self.current {
            active.cancel.cancel()
        }
        cx.notify();
    }

    pub fn set_language(&mut self, zh: bool, cx: &mut Context<Self>) {
        self.zh = zh;
        cx.notify()
    }
    fn tr(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.zh { zh } else { en }
    }

    pub fn refresh_hosts(&mut self, cx: &mut Context<Self>) {
        match self.store.list() {
            Ok(records) => {
                self.hosts = records
                    .into_iter()
                    .filter_map(|record| {
                        let RecordData::Host(h) = record.data else {
                            return None;
                        };
                        Some(HostRow {
                            icon: if h.os_icon.is_empty() {
                                self.store
                                    .preference(&termferry_model::os_cache_key(&h))
                                    .ok()
                                    .flatten()
                                    .unwrap_or_default()
                            } else {
                                h.os_icon.clone()
                            },
                            id: record.id,
                            label: h.display_name().to_owned(),
                            address: format!("{}:{}", h.host, h.port),
                        })
                    })
                    .collect();
                self.hosts
                    .sort_by_cached_key(|row| row.label.to_lowercase());
            }
            Err(e) => self.remote.error = Some(e.to_string()),
        }
        cx.notify();
    }

    pub fn connected(
        &mut self,
        id: String,
        session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connecting = false;
        if self.busy() {
            return;
        }
        // Returning from the same terminal should keep the directory, selection and history.
        if self.host_id.as_deref() == Some(id.as_str())
            && !session.is_closed()
            && self
                .session
                .as_ref()
                .is_some_and(|old| old.same_transport(&session))
            && self.remote.error.is_none()
        {
            cx.notify();
            return;
        }
        self.attach_at(id, session, ".".into(), window, cx);
    }

    /// An explicit jump from the terminal sidebar must not replace a live
    /// transfer, paused retry, or pending host selection.
    pub fn open_directory(
        &mut self,
        id: String,
        session: Session,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.retry.is_some() {
            // Keep the original failure details beside the Retry button.
            return;
        }
        if self.busy() || self.connecting {
            self.status = self
                .tr(
                    "请先完成当前 SFTP 操作",
                    "Finish the current SFTP operation first",
                )
                .into();
            cx.notify();
            return;
        }
        if session.is_closed() || !view::directory::valid_path(&path) {
            self.status = self
                .tr("无法打开远端目录", "Cannot open remote folder")
                .into();
            cx.notify();
            return;
        }
        self.attach_at(id, session, path, window, cx);
    }

    fn attach_at(
        &mut self,
        id: String,
        session: Session,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompt = None;
        self.mkdir = None;
        self.prepare_remote_view(&session);
        self.remote.reset(window, cx);
        self.host_id = Some(id);
        self.session = Some(session);
        self.retry = None;
        self.status.clear();
        self.load(Side::Remote, path, false, window, cx);
    }

    pub fn failed(&mut self, message: String, cx: &mut Context<Self>) {
        self.connecting = false;
        self.remote.error = (!message.is_empty()).then_some(message);
        cx.notify();
    }

    fn disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            self.status = self
                .tr(
                    "请等待传输结束或取消队列",
                    "Finish the transfer or cancel the queue first",
                )
                .into();
            cx.notify();
            return;
        }
        self.session = None;
        self.host_id = None;
        self.prompt = None;
        self.remote.reset(window, cx);
        self.retry = None;
        self.mkdir = None;
        self.status.clear();
        self.refresh_hosts(cx);
    }

    fn pane(&self, side: Side) -> &Pane {
        if side == Side::Local {
            &self.local
        } else {
            &self.remote
        }
    }
    fn pane_mut(&mut self, side: Side) -> &mut Pane {
        if side == Side::Local {
            &mut self.local
        } else {
            &mut self.remote
        }
    }

    fn load(
        &mut self,
        side: Side,
        path: String,
        mkdir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = if side == Side::Remote {
            let Some(session) = self.session.clone() else {
                return;
            };
            Some(session)
        } else {
            None
        };
        if mkdir {
            self.creating += 1;
        }
        self.prompt = None;
        let pane = self.pane_mut(side);
        pane.serial += 1;
        pane.loading = true;
        pane.error = None;
        let serial = pane.serial;
        let task = tokio::spawn(async move {
            let s = match session {
                Some(s) => Some(s.sftp().await?),
                None => None,
            };
            if mkdir {
                if let Some(ref s) = s {
                    s.create_dir(&path).await?
                } else {
                    tokio::fs::create_dir(&path).await?
                }
            }
            fs::list(s.as_ref(), path).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            _ = cx.update(|window, cx| {
                this.update(cx, move |this, cx| {
                    if mkdir {
                        this.creating -= 1;
                        this.cleanup_failed |= result.is_err();
                        cx.notify();
                    }
                    let pane = this.pane_mut(side);
                    if serial != pane.serial {
                        return;
                    }
                    pane.loading = false;
                    match result {
                        Ok(listing) => {
                            if pane.listing.path != listing.path {
                                pane.filter.update(cx, |f, cx| f.set_value("", window, cx));
                            }
                            pane.path
                                .update(cx, |f, cx| f.set_value(listing.path.clone(), window, cx));
                            pane.listing = listing;
                            pane.selected = None;
                        }
                        Err(e) => {
                            pane.error = Some(e.to_string());
                            if !pane.listing.path.is_empty() {
                                pane.path.update(cx, |f, cx| {
                                    f.set_value(pane.listing.path.clone(), window, cx)
                                });
                            }
                        }
                    }
                    cx.notify();
                })
            });
        })
        .detach();
        cx.notify();
    }

    fn reload(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane(side);
        if !pane.loading {
            let path = if pane.listing.path.is_empty() {
                ".".to_string()
            } else {
                pane.listing.path.clone()
            };
            self.load(side, path, false, window, cx);
        }
    }

    fn create_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(side) = self.mkdir else { return };
        let name = self.new_name.read(cx).value();
        if let Ok(path) = side.join(&self.pane(side).listing.path, &name) {
            self.mkdir = None;
            self.load(side, path, true, window, cx);
        } else {
            self.pane_mut(side).error = Some(
                if self.zh {
                    "文件夹名称无效"
                } else {
                    "Invalid folder name"
                }
                .into(),
            );
            cx.notify();
        }
    }

    fn activate(&mut self, side: Side, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane(side);
        let Some(entry) = pane.listing.entries.get(i) else {
            return;
        };
        if entry.meta.kind == Kind::Dir {
            if let Ok(path) = side.join(&pane.listing.path, &entry.name) {
                self.load(side, path, false, window, cx);
            }
        } else if entry.meta.kind == Kind::File {
            self.enqueue(
                side,
                pane.listing.path.clone(),
                entry.name.clone(),
                window,
                cx,
            )
        }
    }

    fn enqueue(
        &mut self,
        side: Side,
        from: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.working || self.export.is_some() {
            return;
        }
        self.prompt = None;
        let target = self.pane(side.other());
        if self.session.is_none() || target.listing.path.is_empty() || target.loading {
            self.status = self
                .tr("请先选择目标目录", "Select a destination folder first")
                .into();
        } else if self.queue.len() >= 256 {
            self.status = self.tr("队列已满", "Queue full").into();
        } else {
            self.queue.push_back(Job {
                side,
                from,
                to: target.listing.path.clone(),
                name,
            });
            self.begin_next(window, cx);
        }
        cx.notify();
    }

    fn drop_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if path.is_absolute()
            && let (Some(dir), Some(name)) = (
                path.parent().and_then(Path::to_str),
                path.file_name()
                    .and_then(|f| f.to_str())
                    .filter(|n| fs::safe_name(n)),
            )
        {
            self.enqueue(Side::Local, dir.into(), name.into(), window, cx)
        } else {
            self.status = self.tr("不支持此路径", "Unsupported path").into();
            cx.notify();
        }
    }

    fn dismiss_success(&mut self, cx: &mut Context<Self>) {
        let message = self.status.clone();
        self.success_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(2600))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.status == message && this.retry.is_none() && !this.busy() {
                    this.status.clear();
                    cx.notify();
                }
            });
        }));
    }

    fn begin_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current.is_some() || self.retry.is_some() {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        let Some(job) = self.queue.pop_front() else {
            return;
        };
        let (notify, mut receiver) = mpsc::channel(8);
        let cancel = CancellationToken::new();
        self.status.clear();
        self.current = Some(Active {
            job: job.clone(),
            name: job.name.clone(),
            cancel: cancel.clone(),
            bytes: 0,
            total: 0,
            conflict: None,
        });
        let task = tokio::spawn(async move {
            let run = Run { notify, cancel };
            let sftp = session.sftp().await?;
            run.transfer(&sftp, job).await
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Some(msg) = receiver.recv().await {
                if this
                    .update(cx, |this, cx| {
                        if let Some(active) = &mut this.current {
                            match msg {
                                Notice::Progress { name, done, total } => {
                                    active.name = name;
                                    active.bytes = done;
                                    active.total = total
                                }
                                Notice::Exists {
                                    name,
                                    replace,
                                    reply,
                                } => active.conflict = Some((name, replace, reply)),
                            }
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            _ = cx.update(|window, cx| {
                this.update(cx, move |this, cx| {
                    let Some(active) = this.current.take() else {
                        return;
                    };
                    let side = active.job.side.other();
                    let complete = result.as_ref().is_ok_and(|s| s.skipped == 0);
                    this.status = match result {
                        Ok(s) => {
                            if this.zh {
                                format!(
                                    "已传输 {} 个文件 · {} · 跳过 {}",
                                    s.files,
                                    view::size(s.bytes),
                                    s.skipped
                                )
                            } else {
                                format!(
                                    "{} files transferred · {} · {} skipped",
                                    s.files,
                                    view::size(s.bytes),
                                    s.skipped
                                )
                            }
                        }
                        Err(e) if active.cancel.is_cancelled() && e.to_string() == "Cancelled" => {
                            this.tr(
                                "已取消，已完成的文件保留",
                                "Cancelled. Completed files retained.",
                            )
                            .into()
                        }
                        Err(e) => {
                            this.cleanup_failed = true;
                            this.retry = Some(active.job.clone());
                            format!("{} · {e:#}", active.job.name)
                        }
                    };
                    if complete && this.queue.is_empty() {
                        this.dismiss_success(cx);
                    }
                    if this.pane(side).listing.path == active.job.to {
                        this.reload(side, window, cx)
                    }
                    if this.retry.is_none() {
                        this.begin_next(window, cx)
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }

    fn resolve(&mut self, decision: Decision, cx: &mut Context<Self>) {
        if let Some((_, _, reply)) = self.current.as_mut().and_then(|a| a.conflict.take()) {
            _ = reply.send(decision);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
