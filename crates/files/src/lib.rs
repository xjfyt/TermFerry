//! Native SFTP panel. The desktop owns authentication and the shared SSH transport.
//! The dual-pane browser isolates transfers and listings on their own channels.
//! Each terminal sidebar reuses one read-only SFTP channel for navigation.
mod actions;
mod drag;
mod fs;
mod picker;
mod transfer;
mod view;

pub use view::directory::{Directory, OpenInSftp};

use fs::{Kind, Listing, Side};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use picker::{HostPicker, Stage};
use std::{collections::VecDeque, path::Path};
use termferry_ssh::Session;
use termferry_vault::Store;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use transfer::{Decision, Job, Notice, Run};

/// A window position is independent of the filesystem currently displayed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Left,
    Right,
}

impl Panel {
    fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

pub enum Event {
    Connect(Panel, String),
    Cancel(Panel),
}
impl EventEmitter<Event> for Files {}

struct Pane {
    picker: HostPicker,
    attached: bool,
    host_id: Option<String>,
    session: Option<Session>,
    local_path: Option<String>,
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
    Kind,
}

impl Pane {
    fn kind(&self) -> Side {
        if self.session.is_some() {
            Side::Remote
        } else {
            Side::Local
        }
    }

    fn ready(&self) -> bool {
        self.attached
            && self.picker.stage == Stage::Files
            && !self.loading
            && !self.listing.path.is_empty()
    }

    fn new(window: &mut Window, cx: &mut Context<Files>, side: Panel) -> Self {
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
                if this.prompt.as_ref().is_some_and(|p| p.side == side) {
                    this.prompt = None;
                }
                this.pane_mut(side).selected = None;
                cx.notify();
            }
        })
        .detach();
        let mut picker = HostPicker::new(window, cx);
        let attached = side == Panel::Left;
        if attached {
            picker.stage = Stage::Files;
        }
        Self {
            attached,
            picker,
            host_id: None,
            session: None,
            local_path: None,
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

// Retrying a queued job must keep both original transports and directories.
#[derive(Clone)]
struct Queued {
    job: Job,
    destination: Panel,
    source: Option<Session>,
    target: Option<Session>,
}

struct Active {
    transfer: Queued,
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

pub struct Files {
    view: view::ViewState,
    export: Option<drag::Activity>,
    #[cfg(target_os = "linux")]
    staged: Option<drag::Staged>,
    store: Store,
    zh: bool,
    panes: [Pane; 2],
    queue: VecDeque<Queued>,
    current: Option<Active>,
    retry: Option<Queued>,
    status: String,
    success_timer: Option<Task<()>>,
    mkdir: Option<Panel>,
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

// Both remote directory paths have already been canonicalized by SFTP.
fn recursive_remote_copy(from: &str, name: &str, to: &str) -> bool {
    let to = to.trim_end_matches('/');
    let from = from.trim_end_matches('/');
    let source = format!("{from}/{name}");
    to == from
        || to == source
        || to
            .strip_prefix(&source)
            .is_some_and(|tail| tail.starts_with('/'))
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
            panes: [Panel::Left, Panel::Right].map(|side| Pane::new(window, cx, side)),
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
        this.load(Panel::Left, Self::local_home(), false, window, cx);
        this
    }

    fn local_home() -> String {
        std::env::home_dir()
            .and_then(|p| p.into_os_string().into_string().ok())
            .unwrap_or_else(|| ".".into())
    }

    fn can_operate(&self) -> bool {
        !self.busy()
            && self.retry.is_none()
            && self
                .panes
                .iter()
                .all(|p| p.picker.stage != Stage::Connecting)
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

    fn switch_local(&mut self, side: Panel, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_switch_host(side) {
            return;
        }
        let pane = self.pane(side);
        if pane.attached && pane.session.is_none() {
            self.close_picker(side, cx);
            return;
        }
        let path = pane.local_path.clone().unwrap_or_else(Self::local_home);
        self.attach_at(side, None, path, w, cx);
    }

    pub fn connected(
        &mut self,
        side: Panel,
        id: String,
        session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.pane(side);
        if self.busy() || self.retry.is_some() {
            if pane.picker.stage == Stage::Connecting {
                self.failed(side, String::new(), cx);
            }
            return;
        }
        // Returning from the same terminal keeps the directory, selection and history.
        if pane.host_id.as_deref() == Some(id.as_str())
            && !session.is_closed()
            && pane
                .session
                .as_ref()
                .is_some_and(|old| old.same_transport(&session))
            && pane.error.is_none()
        {
            self.close_picker(side, cx);
            return;
        }
        self.attach_at(side, Some((id, session)), ".".into(), window, cx);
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
        if !self.can_switch_host(Panel::Right) {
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
        self.attach_at(Panel::Right, Some((id, session)), path, window, cx);
    }

    fn attach_at(
        &mut self,
        side: Panel,
        remote: Option<(String, Session)>,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt.as_ref().is_some_and(|p| p.side == side) {
            self.prompt = None;
        }
        if self.mkdir == Some(side) {
            self.mkdir = None;
        }
        self.close_picker(side, cx);
        let (id, session) = remote.unzip();
        self.prepare_panel_view(side, session.as_ref());
        let pane = self.pane_mut(side);
        if pane.attached && pane.session.is_none() && !pane.listing.path.is_empty() {
            pane.local_path = Some(pane.listing.path.clone());
        }
        pane.reset(window, cx);
        pane.attached = true;
        pane.host_id = id;
        pane.session = session;
        self.status.clear();
        self.load(side, path, false, window, cx);
    }

    fn pane(&self, side: Panel) -> &Pane {
        &self.panes[side as usize]
    }
    fn pane_mut(&mut self, side: Panel) -> &mut Pane {
        &mut self.panes[side as usize]
    }

    fn load(
        &mut self,
        side: Panel,
        path: String,
        mkdir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.pane(side);
        if !pane.attached || pane.picker.stage != Stage::Files {
            return;
        }
        let session = pane.session.clone();
        if mkdir {
            self.creating += 1;
        }
        if self.prompt.as_ref().is_some_and(|p| p.side == side) {
            self.prompt = None;
        }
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

    fn reload(&mut self, side: Panel, window: &mut Window, cx: &mut Context<Self>) {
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
        if let Ok(path) = self
            .pane(side)
            .kind()
            .join(&self.pane(side).listing.path, &name)
        {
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

    fn activate(&mut self, side: Panel, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane(side);
        let Some(entry) = pane.listing.entries.get(i) else {
            return;
        };
        if entry.meta.kind == Kind::Dir {
            if let Ok(path) = pane.kind().join(&pane.listing.path, &entry.name) {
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
        side: Panel,
        from: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = self.pane(side);
        if !source.ready() || source.listing.path != from {
            return;
        }
        self.queue_copy(side.other(), source.session.clone(), from, name, window, cx);
    }

    fn queue_copy(
        &mut self,
        destination: Panel,
        source: Option<Session>,
        from: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.working
            || self.export.is_some()
            || self
                .panes
                .iter()
                .any(|p| p.picker.stage == Stage::Connecting)
        {
            return;
        }
        self.prompt = None;
        let target = self.pane(destination);
        if !target.ready() {
            self.status = self
                .tr("请先选择目标目录", "Select a destination folder first")
                .into();
        } else if self.queue.len() >= 256 {
            self.status = self.tr("队列已满", "Queue full").into();
        } else if let (Some(src), Some(dst)) = (&source, &target.session)
            && src.same_host_key(dst)
            && recursive_remote_copy(&from, &name, &target.listing.path)
        {
            self.status = self
                .tr(
                    "无法复制到原目录或自身的子目录",
                    "Cannot copy to the same folder or into itself",
                )
                .into();
        } else {
            self.queue.push_back(Queued {
                job: Job {
                    side: if source.is_some() {
                        Side::Remote
                    } else {
                        Side::Local
                    },
                    from,
                    to: target.listing.path.clone(),
                    name,
                },
                destination,
                source,
                target: target.session.clone(),
            });
            self.begin_next(window, cx);
        }
        cx.notify();
    }

    fn drop_path(
        &mut self,
        destination: Panel,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if path.is_absolute()
            && let (Some(dir), Some(name)) = (
                path.parent().and_then(Path::to_str),
                path.file_name()
                    .and_then(|f| f.to_str())
                    .filter(|n| fs::safe_name(n)),
            )
        {
            self.queue_copy(destination, None, dir.into(), name.into(), window, cx)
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
        let Some(transfer) = self.queue.pop_front() else {
            return;
        };
        let (notify, mut receiver) = mpsc::channel(8);
        let cancel = CancellationToken::new();
        self.status.clear();
        self.current = Some(Active {
            name: transfer.job.name.clone(),
            transfer: transfer.clone(),
            cancel: cancel.clone(),
            bytes: 0,
            total: 0,
            conflict: None,
        });
        let task = tokio::spawn(async move {
            let run = Run { notify, cancel };
            let channel = |session: Option<Session>| async move {
                match session {
                    Some(session) => session.sftp().await.map(Some),
                    None => Ok(None),
                }
            };
            let (source, target) =
                tokio::try_join!(channel(transfer.source), channel(transfer.target))?;
            run.copy_between(source.as_ref(), target.as_ref(), transfer.job)
                .await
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
                    let side = active.transfer.destination;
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
                            this.retry = Some(active.transfer.clone());
                            format!("{} · {e:#}", active.transfer.job.name)
                        }
                    };
                    if complete && this.queue.is_empty() {
                        this.dismiss_success(cx);
                    }
                    if this.pane(side).listing.path == active.transfer.job.to {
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

#[cfg(test)]
mod panel_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn remote_copy_guard_checks_whole_components() {
        assert!(recursive_remote_copy("/", "data", "/data/backups"));
        assert!(recursive_remote_copy("/tmp", "a", "/tmp/"));
        assert!(recursive_remote_copy("/tmp", "a", "/tmp/a"));
        assert!(!recursive_remote_copy("/tmp", "a", "/tmp/ab"));
        assert!(!recursive_remote_copy("/tmp", "a", "/backup"));
    }
}
