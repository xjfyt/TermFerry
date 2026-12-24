//! Vault editors. Channels, SSH authentication and tunnels belong to the shell.
use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;
use termferry_model::{
    AuthKind, Forward, ForwardKind, Group, Host, Identity, Record, RecordData as Data, Snippet,
};
use termferry_vault::Store;

mod edit;
mod keys;
mod view;

#[derive(Clone, PartialEq, Eq)]
pub enum Page {
    Host(Option<String>),
    Group(Option<String>),
    Keys,
    Forwards,
    Snippets,
    KnownHosts,
    Logs,
    Import,
}

#[derive(Clone)]
pub enum Event {
    Close,
    Changed,
    Connect(String),
    Paste(String),
    Forward(String),
    Browser(String),
}

impl EventEmitter<Event> for Panel {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Group,
    Identity,
    Key,
    Host,
    Jump,
    Startup,
    Os,
    Backspace,
    Theme,
    Menu,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileUse {
    Config,
    Identity,
    KeyPath,
}

#[derive(Clone)]
enum Action {
    Back,
    Discard,
    Edit(Option<String>),
    Save(bool),
    Remove(String),
    ConfirmRemove(String),
    ToggleInline,
    Auth(AuthKind),
    Kind(ForwardKind),
    Pick(Pick),
    Choose(Pick, Option<String>),
    PasteKey,
    DerivePublic,
    SelectFile(FileUse),
    Preview,
    Commit,
    Copy(String),
    Emit(Event),
}

/// Values only live in the editor until Save. Reopening a form creates fresh
/// input entities (including undo histories), with existing secrets concealed.
#[derive(Default)]
struct Draft {
    original: Option<Record>,
    base: Host,
    dirty: bool,
    initial: HashMap<&'static str, SharedString>,
    fields: HashMap<&'static str, Entity<InputState>>,
    body: Option<Entity<TextareaState>>,
    auth: AuthKind,
    initial_auth: AuthKind,
    kind: ForwardKind,
    group: Option<String>,
    identity: Option<String>,
    host: Option<String>,
    inline: bool,
    keys: keys::Pair,
    file_task: Option<Task<()>>,
    preview: Option<edit::Preview>,
    picker: Option<Pick>,
    editor_scroll: ScrollHandle,
    credential_scroll: ScrollHandle,
}

pub struct Panel {
    retry: bool,
    page: Page,
    store: Store,
    zh: bool,
    draft: Option<Draft>,
    active: Vec<String>,
    logs: Vec<(String, String)>,
    host_search: Entity<InputState>,
    search: Entity<InputState>,
    list: bool,
    reverse: bool,
    searching: bool,
    confirm: Option<Record>,
    discard: bool,
    feedback: Option<(String, bool)>,
}

impl Panel {
    pub fn new(
        page: Page,
        store: Store,
        zh: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            let prompt = match (&page, zh) {
                (Page::Host(_), true) => "搜索名称或用户名",
                (Page::Host(_), false) => "Search name or username",
                (_, true) => "搜索…",
                (_, false) => "Search…",
            };
            InputState::new(window, cx).placeholder(prompt)
        });
        cx.subscribe(&search, |panel, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(d) = &panel.draft
                && matches!(d.picker, Some(Pick::Identity | Pick::Key))
            {
                d.credential_scroll.scroll_to_top_of_item(0);
            }
            cx.notify();
        })
        .detach();
        let host_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if zh {
                "名称、地址、用户名或分组"
            } else {
                "Name, address, user or group"
            })
        });
        cx.subscribe(&host_search, |p, _, _: &InputEvent, cx| {
            if let Some(d) = &p.draft {
                d.credential_scroll.scroll_to_top_of_item(0);
            }
            cx.notify();
        })
        .detach();
        let mut this = Self {
            host_search,
            retry: false,
            page,
            store,
            zh,
            search,
            list: false,
            reverse: false,
            searching: false,
            active: vec![],
            logs: vec![],
            draft: None,
            confirm: None,
            discard: false,
            feedback: None,
        };
        let edit = match &this.page {
            Page::Host(id) | Page::Group(id) => Some(id.clone()),
            Page::Import => Some(None),
            _ => None,
        };
        if let Some(id) = edit {
            this.run(Action::Edit(id), window, cx);
        }
        this
    }

    pub fn new_key(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Keys && self.draft.is_none() {
            self.run(Action::Edit(None), w, cx);
            if let Some(draft) = &mut self.draft {
                draft.initial_auth = AuthKind::Key;
            }
            self.run(Action::Auth(AuthKind::Key), w, cx);
        }
    }

    pub fn retry_host(
        key: Option<String>,
        host: &Host,
        store: Store,
        zh: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Self::new(Page::Host(key.clone()), store, zh, w, cx);
        panel.retry = true;
        if key.is_none()
            && let Some(d) = &mut panel.draft
        {
            for (name, value) in [
                ("address", host.host.clone()),
                ("port", host.port.to_string()),
                ("username", host.username.clone()),
            ] {
                d.fields[name].update(cx, |field, cx| field.set_value(value, w, cx));
            }
            d.refresh_dirty(cx);
        }
        panel
    }

    pub fn set_defaults(&mut self, group_id: Option<String>, cx: &mut Context<Self>) {
        if matches!(self.page, Page::Host(None))
            && let Some(draft) = &mut self.draft
        {
            draft.base.group_id = group_id.clone();
            draft.group = group_id;
            cx.notify();
        }
    }

    pub fn set_active_forwards(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if self.active != ids {
            self.active = ids;
            cx.notify();
        }
    }

    pub fn set_logs(&mut self, logs: Vec<(String, String)>, cx: &mut Context<Self>) {
        if self.logs != logs {
            self.logs = logs;
            cx.notify();
        }
    }

    pub fn set_language(&mut self, zh: bool, cx: &mut Context<Self>) {
        if self.zh != zh {
            self.zh = zh;
            cx.notify();
        }
    }

    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.zh { zh } else { en }
    }

    fn records(&self) -> Result<Vec<Record>, &'static str> {
        self.store
            .list()
            .map_err(|_| self.t("无法读取本地数据", "Could not read local data"))
    }

    pub fn has_pending_edits(&self) -> bool {
        self.draft.as_ref().is_some_and(|d| d.dirty)
    }

    pub fn focus_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page, Page::Host(_) | Page::Group(_) | Page::Import)
            || self.confirm.is_some()
            || self.discard
        {
            return;
        }
        self.searching = true;
        self.search.update(cx, |s, cx| {
            s.focus(w, cx);
            s.select_all(w, cx)
        });
        cx.notify()
    }

    pub fn is_composing(&self, cx: &App) -> bool {
        self.host_search.read(cx).is_composing()
            || self.search.read(cx).is_composing()
            || self.draft.as_ref().is_some_and(|d| {
                d.fields.values().any(|field| field.read(cx).is_composing())
                    || d.body
                        .as_ref()
                        .is_some_and(|body| body.read(cx).is_composing())
            })
    }

    /// Give the input method first refusal, then dismiss one layer.
    pub fn escape(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_composing(cx) {
            return;
        }
        if self.searching && self.search.focus_handle(cx).is_focused(w) {
            self.searching = false;
            self.search.update(cx, |s, cx| s.set_value("", w, cx));
            cx.notify();
            return;
        }
        if self.discard || self.confirm.is_some() {
            self.discard = false;
            self.confirm = None;
            cx.notify();
        } else if let Some(d) = &mut self.draft {
            if let Some(pick @ (Pick::Identity | Pick::Key)) = d.picker {
                self.run(Action::Pick(pick), w, cx);
            } else if d.picker.take().is_some() {
                cx.notify();
            } else {
                self.run(Action::Back, w, cx);
            }
        } else if self.searching {
            self.searching = false;
            self.search
                .update(cx, |input, cx| input.set_value("", w, cx));
            cx.notify();
        } else {
            cx.emit(Event::Close);
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        self.discard = false;
        self.feedback = None;
        if let Some(draft) = &mut self.draft {
            draft.keys.save_after = None;
            draft.picker = None;
            draft.refresh_dirty(cx);
        }
        cx.notify();
    }

    fn close_editor(&mut self, cx: &mut Context<Self>) {
        self.draft = None;
        if matches!(self.page, Page::Host(_) | Page::Group(_) | Page::Import) {
            cx.emit(Event::Close);
        }
    }

    fn run(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.draft.as_mut() {
            d.keys.save_after = None;
            if matches!(d.picker, Some(Pick::Identity | Pick::Key)) {
                // The picker search disappears. Keep keyboard shortcuts and IME
                // input attached to a field that survives the credential change.
                window.focus(&d.fields["username"].focus_handle(cx), cx);
            }
        }
        if !matches!(action, Action::Pick(_))
            && let Some(d) = &mut self.draft
        {
            d.picker = None;
        }
        self.feedback = None;
        self.discard = false;
        if !matches!(&action, Action::ConfirmRemove(_)) {
            self.confirm = None;
        }
        if let Err(message) = self.apply(action, window, cx) {
            self.feedback = Some((message.to_owned(), true));
        }
        cx.notify();
    }

    fn apply(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        match action {
            Action::Edit(_) | Action::Emit(Event::Paste(_)) if self.has_pending_edits() => {
                return Err(self.t(
                    "请先保存或取消当前编辑",
                    "Save or cancel the current edit first",
                ));
            }
            Action::Emit(ev) => cx.emit(ev),
            Action::Back if self.has_pending_edits() => self.discard = true,
            Action::Back | Action::Discard => self.close_editor(cx),
            Action::Edit(id) => {
                let previous = if let Some(id) = id {
                    if self.active.contains(&id) {
                        return Err(self.t("请先停止转发", "Stop the tunnel before editing"));
                    }
                    Some(self.records()?.into_iter().find(|r| r.id == id).ok_or(
                        self.t("记录已删除，请重新打开", "Record removed. Reopen this view"),
                    )?)
                } else {
                    None
                };
                self.draft = Some(Draft::load(self, previous, window, cx)?);
                self.verify_pair(false, cx);
            }
            Action::Save(connect) => {
                if let Some(d) = self.draft.as_mut() {
                    if d.file_task.is_some() {
                        return Err(self.t(
                            "正在读取文件，请稍候。",
                            "Please wait for the file to finish loading.",
                        ));
                    }
                    if d.auth == AuthKind::Key
                        && d.keys.check.is_some()
                        && (d.inline || self.page == Page::Keys)
                    {
                        d.keys.save_after = Some(connect);
                        return Ok(());
                    }
                }
                self.save_draft(connect, cx)?;
            }
            Action::Remove(id) | Action::ConfirmRemove(id) => {
                let all = self.records()?;
                let current = all
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or(self.t("记录已删除", "Already deleted"))?;
                if self.active.contains(&id) {
                    return Err(self.t("请先停止转发", "Stop the tunnel before deleting"));
                }
                if edit::in_use(&id, &all) {
                    return Err(self.t(
                        "仍有主机或规则引用该项，请先解除关联。",
                        "Remove linked hosts or rules first.",
                    ));
                }
                if let Some(d) = &self.draft
                    && d.original.as_ref() != Some(current)
                {
                    return Err(self.stale());
                }
                if self.confirm.as_ref() != Some(current) {
                    self.confirm = Some(current.clone());
                    return Ok(());
                }
                self.store
                    .delete(&id)
                    .map_err(|_| self.t("删除失败", "Could not delete"))?;
                self.confirm = None;
                cx.emit(Event::Changed);
                if self.draft.is_some() {
                    self.close_editor(cx);
                }
            }
            Action::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.feedback = Some((self.t("已复制", "Copied").into(), false));
            }
            Action::SelectFile(use_for) => self.choose_file(use_for, window, cx),
            Action::PasteKey => {
                let key = cx
                    .read_from_clipboard()
                    .and_then(|clip| clip.text())
                    .unwrap_or_default();
                let selected = keys::Selection::from_text(key).ok_or(self.t(
                    "请复制完整的 OpenSSH 公钥或 OpenSSH、PEM 私钥。",
                    "Copy an OpenSSH public key or an OpenSSH / PEM private key.",
                ))?;
                self.import_keys(selected, cx);
            }
            Action::DerivePublic => {
                if let Some(d) = self.draft.as_mut() {
                    d.keys.supplied = None;
                    d.keys.stored = None;
                    d.keys.reset_public = true;
                    d.refresh_dirty(cx);
                }
            }
            Action::Commit => {
                let Some(d) = self.draft.as_ref() else {
                    return Ok(());
                };
                d.commit_import(self, cx)?;
                cx.emit(Event::Changed);
                self.close_editor(cx);
            }
            action => {
                let Some(d) = &mut self.draft else {
                    return Ok(());
                };

                match action {
                    Action::Pick(p) => {
                        d.picker = (d.picker != Some(p)).then_some(p);
                        if d.picker == Some(Pick::Host) {
                            d.credential_scroll = ScrollHandle::new();
                            self.host_search.update(cx, |s, cx| {
                                s.set_value("", window, cx);
                                s.focus(window, cx);
                            });
                        }
                        if matches!(d.picker, Some(Pick::Identity | Pick::Key)) {
                            d.credential_scroll = ScrollHandle::new();
                            self.search.update(cx, |s, cx| {
                                s.set_value("", window, cx);
                                s.focus(window, cx);
                            });
                        }
                        return Ok(());
                    }
                    Action::Choose(p, id) => match p {
                        Pick::Group => d.group = id,
                        Pick::Identity | Pick::Key => {
                            d.file_task = None;
                            d.identity = id;
                            d.inline = false;
                        }
                        Pick::Host => d.host = id,
                        Pick::Jump => d.base.jump_id = id,
                        Pick::Startup => d.base.startup_snippet_id = id,
                        Pick::Os => d.base.os_icon = id.unwrap_or_default(),
                        Pick::Backspace => d.base.backspace = id.unwrap_or_default(),
                        Pick::Theme => d.base.theme = id.unwrap_or_default(),
                        Pick::Menu => (),
                    },
                    Action::ToggleInline => {
                        d.file_task = None;
                        d.inline = !d.inline;
                    }
                    Action::Auth(kind) => {
                        d.file_task = None;
                        d.auth = kind;
                        d.refresh_dirty(cx);
                        self.verify_pair(false, cx);
                        return Ok(());
                    }
                    Action::Kind(kind) => d.kind = kind,
                    Action::Preview => {
                        let text = d.body_text(cx);
                        if text.len() > 512 * 1024 {
                            return Err(self.t("配置上限为 512 KiB", "Config exceeds 512 KiB"));
                        }
                        if text.contains("PRIVATE KEY-----") {
                            return Err(self.t("请勿粘贴私钥", "Do not paste a private key here"));
                        }
                        d.preview = Some(edit::Preview::parse(text));
                        return Ok(());
                    }
                    _ => unreachable!(),
                }
                d.refresh_dirty(cx);
            }
        }
        Ok(())
    }

    fn save_draft(&mut self, connect: bool, cx: &mut Context<Self>) -> Result<(), &'static str> {
        let Some(draft) = self.draft.as_ref() else {
            return Ok(());
        };
        let id = draft.save(self, cx)?;
        cx.emit(Event::Changed);
        if connect {
            self.draft = None;
            cx.emit(Event::Connect(id));
        } else {
            self.close_editor(cx);
            self.feedback = Some((self.t("已保存", "Saved").into(), false));
        }

        Ok(())
    }

    fn stale(&self) -> &'static str {
        self.t(
            "数据已更改，请关闭后重新打开。",
            "Record changed. Reopen the editor to review.",
        )
    }
}
