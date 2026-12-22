//! Vault editors. Channels, SSH authentication and tunnels belong to the shell.
use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;
use termferry_model::{
    AuthKind, Forward, ForwardKind, Group, Host, Identity, Record, RecordData as Data, Snippet,
};
use termferry_vault::Store;

mod edit;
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
}

impl EventEmitter<Event> for Panel {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Group,
    Identity,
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
    fields: HashMap<&'static str, Entity<InputState>>,
    body: Option<Entity<TextareaState>>,
    auth: AuthKind,
    kind: ForwardKind,
    group: Option<String>,
    identity: Option<String>,
    host: Option<String>,
    inline: bool,
    key: String,
    preview: Option<edit::Preview>,
    picker: Option<Pick>,
}

pub struct Panel {
    page: Page,
    store: Store,
    zh: bool,
    draft: Option<Draft>,
    active: Vec<String>,
    logs: Vec<(String, String)>,
    search: Entity<InputState>,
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
            InputState::new(window, cx).placeholder(if zh { "搜索…" } else { "Search…" })
        });
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let mut this = Self {
            page,
            store,
            zh,
            search,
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

    pub fn set_defaults(&mut self, group_id: Option<String>, cx: &mut Context<Self>) {
        if matches!(self.page, Page::Host(None))
            && let Some(draft) = &mut self.draft
        {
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

    fn close_editor(&mut self, cx: &mut Context<Self>) {
        self.draft = None;
        if matches!(self.page, Page::Host(_) | Page::Group(_) | Page::Import) {
            cx.emit(Event::Close);
        }
    }

    fn run(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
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
            }
            Action::Save(connect) => {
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
                if !edit::looks_like_key(&key) {
                    return Err(self.t(
                        "请复制完整的 OpenSSH 或 PEM 私钥",
                        "Copy a complete OpenSSH or PEM private key",
                    ));
                }
                if let Some(d) = &mut self.draft {
                    d.key = key;
                    d.dirty = true;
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
                if !matches!(&action, Action::Pick(_) | Action::Preview) {
                    d.dirty = true;
                }
                match action {
                    Action::Pick(p) => d.picker = (d.picker != Some(p)).then_some(p),
                    Action::Choose(p, id) => {
                        match p {
                            Pick::Group => d.group = id,
                            Pick::Identity => {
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
                        }
                        d.picker = None;
                    }
                    Action::ToggleInline => {
                        d.inline = !d.inline;
                        d.picker = None;
                    }
                    Action::Auth(kind) => d.auth = kind,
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
                    }
                    _ => unreachable!(),
                }
            }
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
