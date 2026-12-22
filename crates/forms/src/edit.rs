//! Validation and persistence. Imports never execute SSH directives or load
//! private key files. An imported identity path requires a separate user choice.
use super::*;
use std::{collections::HashSet, net::IpAddr};

pub(super) fn in_use(id: &str, all: &[Record]) -> bool {
    all.iter().any(|record| match &record.data {
        Data::Host(h) => {
            h.group_id.as_deref() == Some(id)
                || h.identity_id.as_deref() == Some(id)
                || h.jump_id.as_deref() == Some(id)
                || h.startup_snippet_id.as_deref() == Some(id)
        }
        Data::Forward(f) => f.host_id == id,
        _ => false,
    })
}

pub(super) fn looks_like_key(text: &str) -> bool {
    if text.len() > 128 * 1024 {
        return false;
    }
    let text = text.trim();
    [
        "OPENSSH PRIVATE KEY",
        "PRIVATE KEY",
        "ENCRYPTED PRIVATE KEY",
        "RSA PRIVATE KEY",
        "EC PRIVATE KEY",
    ]
    .iter()
    .any(|kind| {
        text.starts_with(&format!("-----BEGIN {kind}-----"))
            && text.ends_with(&format!("-----END {kind}-----"))
            && text.lines().count() >= 3
    })
}

fn address(s: &str) -> bool {
    s.parse::<IpAddr>().is_ok()
        || (!s.is_empty()
            && s.len() <= 253
            && !s.starts_with('-')
            && s.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.')))
}

fn port(s: &str) -> Option<u16> {
    s.parse()
        .ok()
        .filter(|&v| v != 0 && s.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) struct Preview {
    text: String,
    pub report: termferry_model::ImportReport,
}

impl Preview {
    pub fn parse(text: String) -> Self {
        let report = termferry_model::import_ssh_config(&text);
        Self { text, report }
    }
    pub fn selection(&self, all: &[Record]) -> Vec<bool> {
        let mut names: HashSet<_> = all
            .iter()
            .filter_map(|r| {
                if let Data::Host(h) = &r.data {
                    Some(h.display_name().to_lowercase())
                } else {
                    None
                }
            })
            .collect();
        self.report
            .hosts
            .iter()
            .map(|h| {
                h.port > 0 && address(&h.host) && names.insert(h.display_name().to_lowercase())
            })
            .collect()
    }
}

impl Panel {
    /// Observe the panel for changes. No credential fields are read for previews.
    pub fn editing_host_id(&self) -> Option<&str> {
        if let Page::Host(Some(id)) = &self.page {
            Some(id)
        } else {
            None
        }
    }
    pub fn host_preview(&self, cx: &App) -> Option<Host> {
        if !matches!(self.page, Page::Host(_)) {
            return None;
        }
        self.draft.as_ref().map(|d| d.host_details(cx))
    }
}

impl Draft {
    pub fn load(
        panel: &Panel,
        original: Option<Record>,
        window: &mut Window,
        cx: &mut Context<Panel>,
    ) -> Result<Self, &'static str> {
        let mut d = Draft::default();
        let mut focus = "label";
        let mut content = None;
        let mut values = Vec::new();
        let label = original
            .as_ref()
            .map(|r| r.label().to_string())
            .unwrap_or_default();
        let old = original.as_ref().map(|r| &r.data);
        let mismatch = panel.stale();
        match panel.page {
            Page::Host(_) => {
                let h = match old {
                    Some(Data::Host(h)) => h.clone(),
                    None => Host::default(),
                    _ => return Err(mismatch),
                };
                d.base = h.clone();
                d.group = h.group_id;
                d.identity = h.identity_id;
                focus = "address";
                values.extend([
                    ("address", h.host),
                    ("port", h.port.to_string()),
                    ("label", h.label),
                    ("tags", h.tags.join(", ")),
                    ("username", h.username),
                    ("identity-name", String::new()),
                    ("direct-password", String::new()),
                    ("key-path", String::new()),
                ]);
                content = Some(h.note);
            }
            Page::Group(_) => {
                if !matches!(old, None | Some(Data::Group(_))) {
                    return Err(mismatch);
                }
                values.push(("label", label));
            }
            Page::Keys => {
                let i = match old {
                    Some(Data::Identity(i)) => i.clone(),
                    None => Identity::default(),
                    _ => return Err(mismatch),
                };
                d.auth = i.kind;
                d.initial_auth = i.kind;
                values.extend([
                    ("label", label),
                    ("username", i.username),
                    ("key-path", i.key_path),
                ]);
            }
            Page::Forwards => {
                let f = match old {
                    Some(Data::Forward(f)) => f.clone(),
                    None => Forward {
                        bind_host: "127.0.0.1".into(),
                        target_host: "127.0.0.1".into(),
                        ..Default::default()
                    },
                    _ => return Err(mismatch),
                };
                d.kind = f.kind;
                if !f.host_id.is_empty() {
                    d.host = Some(f.host_id);
                }
                let display_port = |n: u16| if n == 0 { String::new() } else { n.to_string() };
                values.extend([
                    ("label", label),
                    ("bind", f.bind_host),
                    ("bind-port", display_port(f.bind_port)),
                    ("target", f.target_host),
                    ("target-port", display_port(f.target_port)),
                ]);
            }
            Page::Snippets => {
                values.push(("label", label));
                content = Some(match old {
                    Some(Data::Snippet(s)) => s.command.clone(),
                    None => String::new(),
                    _ => return Err(mismatch),
                });
            }
            Page::Import => content = Some(String::new()),
            _ => return Err(mismatch),
        }
        if matches!(panel.page, Page::Host(_) | Page::Keys) {
            values.extend([("password", String::new()), ("passphrase", String::new())]);
        }
        for (field, value) in values {
            let secret = matches!(field, "password" | "direct-password" | "passphrase");
            let prompt = match field {
                "address" => panel.t("IP 或主机名", "IP or hostname"),
                "direct-password" => panel.t("密码", "Password"),
                "username" if matches!(panel.page, Page::Host(_)) => panel.t("用户名", "Username"),
                "port" => "22",
                "username" => panel.t("连接时询问", "Ask at login"),
                "tags" => panel.t("标签（用逗号分隔）", "Tags (comma-separated)"),
                "label" if matches!(panel.page, Page::Host(_)) => panel.t("标签名称", "Label"),
                "bind-port" | "target-port" => "1–65535",
                "key-path" => panel.t("选择本地文件", "Pick a local file"),
                _ => "",
            };
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(prompt)
                    .masked(secret)
                    .default_value(value)
            });
            if field == focus {
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            d.initial.insert(field, input.read(cx).value());
            cx.subscribe(&input, |panel, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    panel.changed(cx);
                }
            })
            .detach();
            d.fields.insert(field, input);
        }
        d.body = content.map(|value| {
            let rows = if matches!(panel.page, Page::Host(_)) {
                2
            } else {
                8
            };
            let body = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(rows)
                    .default_value(value)
            });
            d.initial.insert("body", body.read(cx).value());
            cx.subscribe(&body, |panel, _, evt: &InputEvent, cx| {
                if matches!(evt, InputEvent::Change) {
                    if let Some(d) = &mut panel.draft {
                        d.preview = None;
                    }
                    panel.changed(cx);
                }
            })
            .detach();
            body
        });
        d.original = original;
        Ok(d)
    }

    // Compare with the initial controls so undo, reselecting the same item and
    // closing the inline editor do not leave a spurious discard prompt.
    pub(super) fn refresh_dirty(&mut self, cx: &App) {
        let old = self.original.as_ref().map(|r| &r.data);
        let defaults = Host::default();
        let host = match old {
            Some(Data::Host(h)) => h,
            _ => &defaults,
        };
        let (kind, target) = match old {
            Some(Data::Forward(f)) => (f.kind, f.host_id.as_str()),
            _ => (ForwardKind::default(), ""),
        };
        self.dirty = self.inline
            || !self.key.is_empty()
            || (self.auth != self.initial_auth && !self.fields.contains_key("address"))
            || self.kind != kind
            || self.host.as_deref().unwrap_or_default() != target
            || self.group != self.base.group_id
            || self.identity != self.base.identity_id
            || self.base.os_icon != host.os_icon
            || self.base.backspace != host.backspace
            || self.base.theme != host.theme
            || self.base.jump_id != host.jump_id
            || self.base.startup_snippet_id != host.startup_snippet_id
            || self.fields.iter().any(|(id, input)| {
                // Masked inputs start empty. Check lengths before allocating
                // text so dirty tracking never copies a typed secret.
                let initial = &self.initial[id];
                let field = input.read(cx);
                field.text().len() != initial.len()
                    || (!initial.is_empty() && field.value() != *initial)
            })
            || self.body.as_ref().is_some_and(|body| {
                let initial = &self.initial["body"];
                let field = body.read(cx);
                field.text().len() != initial.len()
                    || (!initial.is_empty() && field.value() != *initial)
            });
    }

    pub fn body_text(&self, cx: &App) -> String {
        self.body
            .as_ref()
            .map(|v| v.read(cx).value().to_string())
            .unwrap_or_default()
    }

    fn raw(&self, id: &str, cx: &App) -> String {
        self.fields
            .get(id)
            .map(|v| v.read(cx).value().to_string())
            .unwrap_or_default()
    }

    pub fn old_identity(&self) -> Option<&Identity> {
        match self.original.as_ref().map(|r| &r.data) {
            Some(Data::Identity(i)) if i.kind == self.auth => Some(i),
            _ => None,
        }
    }

    fn identity(&self, p: &Panel, label: String, cx: &App) -> Result<Identity, &'static str> {
        let old = self.old_identity();
        let mut next = Identity {
            label,
            username: self.raw("username", cx).trim().to_owned(),
            kind: self.auth,
            ..Default::default()
        };
        match self.auth {
            AuthKind::Password => {
                next.password = self.raw("password", cx);
                if next.password.is_empty() {
                    next.password = old.map(|i| i.password.clone()).unwrap_or_default();
                }
                if next.password.is_empty() {
                    return Err(p.t("请填写密码", "Enter a password"));
                }
            }
            AuthKind::Key | AuthKind::KeyFile => {
                if self.auth == AuthKind::Key {
                    next.private_key = if !self.key.is_empty() {
                        self.key.clone()
                    } else {
                        old.map(|i| i.private_key.clone()).unwrap_or_default()
                    };
                    if !looks_like_key(&next.private_key) {
                        return Err(p.t("请先导入私钥", "Import a private key first"));
                    }
                } else {
                    next.key_path = self.raw("key-path", cx).trim().into();
                    if next.key_path.is_empty() {
                        return Err(p.t("请输入本机密钥路径", "Enter the local key path"));
                    }
                }
                next.passphrase = self.raw("passphrase", cx);
                if let Some(i) = old
                    && next.passphrase.is_empty()
                    && self.key.is_empty()
                    && i.key_path == next.key_path
                {
                    next.passphrase = i.passphrase.clone();
                }
            }
            AuthKind::Interactive => {}
        }
        Ok(next)
    }

    pub(super) fn is_jump_source(&self, all: &[Record]) -> bool {
        self.original.as_ref().is_some_and(|edited| {
            all.iter()
                .any(|r| matches!(&r.data, Data::Host(h) if h.jump_id.as_ref()==Some(&edited.id)))
        })
    }

    pub(super) fn valid_jump(&self, candidate: &Record) -> bool {
        matches!(&candidate.data,Data::Host(h) if h.jump_id.is_none())
            && self
                .original
                .as_ref()
                .is_none_or(|edited| candidate.id != edited.id)
    }

    fn host_details(&self, cx: &App) -> Host {
        let get = |name: &str| self.raw(name, cx).trim().to_string();
        let mut seen = HashSet::new();
        let tags = get("tags")
            .split([',', '，'])
            .map(str::trim)
            .filter(|s| !s.is_empty() && seen.insert(s.to_lowercase()))
            .map(str::to_owned)
            .collect();
        Host {
            host: get("address"),
            label: get("label"),
            port: port(&get("port")).unwrap_or(22),
            username: get("username"),
            group_id: self.group.clone(),
            identity_id: if self.inline {
                None
            } else {
                self.identity.clone()
            },
            tags,
            note: self.body_text(cx),
            ..self.base.clone()
        }
    }

    pub fn save(&self, p: &Panel, cx: &App) -> Result<String, &'static str> {
        let all = p.records()?;
        if let Some(old) = &self.original {
            if !all.contains(old) {
                return Err(p.stale());
            }
            if p.active.contains(&old.id) {
                return Err(p.t("请先停止转发", "Stop forwarding first"));
            }
        }
        let get = |name: &str| self.raw(name, cx).trim().to_string();
        let label = get("label");
        if label.is_empty() && !matches!(p.page, Page::Host(_)) {
            return Err(p.t("请输入名称", "A name is required"));
        }
        let invalid_port = p.t("端口范围为 1 到 65535", "Enter a port from 1 to 65535");
        let invalid_address = p.t(
            "请填写主机名或 IP，不含用户名和端口",
            "Enter a hostname or IP without user or port",
        );
        let mut batch = Vec::new();
        let data = match p.page {
            Page::Host(_) => {
                let host = get("address");
                if !address(&host) {
                    return Err(invalid_address);
                }
                if let Some(id) = &self.group
                    && !all
                        .iter()
                        .any(|r| &r.id == id && matches!(r.data, Data::Group(_)))
                {
                    return Err(p.t("请选择可用的分组", "Select an available group"));
                }
                if let Some(id) = &self.base.jump_id
                    && (self.is_jump_source(&all)
                        || !all.iter().any(|r| &r.id == id && self.valid_jump(r)))
                {
                    return Err(p.t(
                        "请选择可直连的跳板机，仅支持一层跳转",
                        "Choose a direct jump host. Only one hop is supported.",
                    ));
                }
                if let Some(id) = &self.base.startup_snippet_id
                    && !all
                        .iter()
                        .any(|r| &r.id == id && matches!(r.data, Data::Snippet(_)))
                {
                    return Err(p.t(
                        "请选择可用的启动片段",
                        "Select an available startup snippet",
                    ));
                }
                let direct = if !self.inline && self.identity.is_none() {
                    self.raw("direct-password", cx)
                } else {
                    String::new()
                };
                let identity_id = if self.inline || !direct.is_empty() {
                    let mut name = if self.inline {
                        get("identity-name")
                    } else {
                        String::new()
                    };
                    if name.is_empty() {
                        name = if label.is_empty() {
                            host.clone()
                        } else {
                            label.clone()
                        };
                    }
                    let credentials = if self.inline {
                        self.identity(p, name, cx)?
                    } else {
                        Identity {
                            label: name,
                            username: get("username"),
                            kind: AuthKind::Password,
                            password: direct,
                            ..Default::default()
                        }
                    };
                    let identity = Record::new(Data::Identity(credentials));
                    let id = identity.id.clone();
                    batch.push(identity);
                    Some(id)
                } else {
                    if let Some(id) = &self.identity {
                        // An identity may be absent if secret syncing is disabled.
                        // Preserve that link while editing unrelated host fields.
                        let unchanged = matches!(self.original.as_ref().map(|r|&r.data),
                            Some(Data::Host(h)) if h.identity_id.as_ref()==Some(id));
                        if !unchanged
                            && !all
                                .iter()
                                .any(|r| &r.id == id && matches!(r.data, Data::Identity(_)))
                        {
                            return Err(p.t("身份已不可用", "This identity is no longer available"));
                        }
                    }
                    self.identity.clone()
                };
                Data::Host(Host {
                    port: port(&get("port")).ok_or(invalid_port)?,
                    identity_id,
                    ..self.host_details(cx)
                })
            }
            Page::Group(_) => {
                if all.iter().any(|r| matches!(&r.data, Data::Group(g) if g.label.to_lowercase()==label.to_lowercase())
                    && self.original.as_ref()!=Some(r)) {
                    return Err(p.t("已存在同名分组","A group with this name already exists"));
                }
                Data::Group(Group { label })
            }
            Page::Keys => Data::Identity(self.identity(p, label, cx)?),
            Page::Snippets => {
                let command = self.body_text(cx);
                if command.trim().is_empty() {
                    return Err(p.t("请输入命令", "Enter a command"));
                }
                Data::Snippet(Snippet { label, command })
            }
            Page::Forwards => {
                let host_id = self
                    .host
                    .clone()
                    .filter(|id| {
                        all.iter()
                            .any(|r| r.id == *id && matches!(r.data, Data::Host(_)))
                    })
                    .ok_or(p.t("请选择 SSH 主机", "Select an SSH host"))?;
                let bind_host = get("bind");
                if !bind_host
                    .parse::<IpAddr>()
                    .is_ok_and(|addr| addr.is_loopback())
                {
                    return Err(p.t("仅允许回环 IP", "Only loopback IP addresses are allowed"));
                }
                let (target_host, target_port) = if self.kind == ForwardKind::Dynamic {
                    (String::new(), 0)
                } else {
                    let name = get("target");
                    if !address(&name) {
                        return Err(invalid_address);
                    }
                    (name, port(&get("target-port")).ok_or(invalid_port)?)
                };
                Data::Forward(Forward {
                    label,
                    host_id,
                    kind: self.kind,
                    bind_host,
                    bind_port: port(&get("bind-port")).ok_or(invalid_port)?,
                    target_host,
                    target_port,
                })
            }
            _ => return Err(p.stale()),
        };
        let mut record = Record::new(data);
        if let Some(old) = &self.original {
            record.id = old.id.clone();
        }
        let id = record.id.clone();
        batch.push(record);
        p.store.put_many(&batch).map_err(|_| {
            p.t(
                "保存失败，请检查本地数据",
                "Could not save. Check local storage",
            )
        })?;
        Ok(id)
    }

    pub fn commit_import(&self, p: &Panel, cx: &App) -> Result<(), &'static str> {
        let preview = self
            .preview
            .as_ref()
            .filter(|s| s.text == self.body_text(cx))
            .ok_or(p.t("请重新预览", "Refresh the preview first"))?;
        let chosen = preview.selection(&p.records()?);
        let rows: Vec<_> = preview
            .report
            .hosts
            .iter()
            .zip(chosen)
            .filter(|(_, ok)| *ok)
            .map(|(h, _)| Record::new(Data::Host(h.clone())))
            .collect();
        if rows.is_empty() {
            return Err(p.t("没有可导入的主机", "No new hosts to import"));
        }
        p.store
            .put_many(&rows)
            .map_err(|_| p.t("导入失败", "Import failed"))
    }
}

impl Panel {
    pub(super) fn choose_file(
        &self,
        use_for: FileUse,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = &self.draft else { return };
        let target = d.fields.get("key-path").map(|f| f.entity_id());
        let target_body = d.body.as_ref().map(|f| f.entity_id());
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.t("打开", "Open").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let value = match prompt.await {
                Ok(Ok(None)) => return,
                Ok(Ok(Some(mut files))) => {
                    let Some(path) = files.pop() else { return };
                    cx.background_executor()
                        .spawn(async move {
                            if !path.is_file() {
                                return None;
                            }
                            if use_for == FileUse::KeyPath {
                                return path.to_str().map(str::to_string);
                            }
                            use std::io::Read;
                            let mut text = String::new();
                            let limit = if use_for == FileUse::Config {
                                512 * 1024
                            } else {
                                128 * 1024
                            };
                            let n = std::fs::File::open(path)
                                .ok()?
                                .take(limit + 1)
                                .read_to_string(&mut text)
                                .ok()?;
                            if n as u64 > limit {
                                return None;
                            }
                            if use_for == FileUse::Config {
                                if text.contains("PRIVATE KEY-----") {
                                    return None;
                                }
                            } else if !looks_like_key(&text) {
                                return None;
                            }
                            Some(text)
                        })
                        .await
                }
                _ => None,
            };
            let _ = this.update_in(cx, move |panel, w, cx| {
                let Some(d) = &mut panel.draft else { return };
                if d.fields.get("key-path").map(|f| f.entity_id()) != target
                    || d.body.as_ref().map(|f| f.entity_id()) != target_body
                {
                    return;
                }
                if let Some(text) = value {
                    match use_for {
                        FileUse::Identity => d.key = text,
                        FileUse::KeyPath => {
                            if let Some(field) = d.fields.get("key-path") {
                                field.update(cx, |f, cx| f.set_value(text, w, cx));
                            }
                        }
                        FileUse::Config => {
                            if let Some(field) = &d.body {
                                d.preview = None;
                                field.update(cx, |f, cx| f.set_value(text, w, cx));
                            }
                        }
                    }
                    panel.changed(cx);
                } else {
                    panel.feedback = Some((
                        panel
                            .t(
                                "无法读取，请检查文件格式和大小。",
                                "Could not read the file. Check format and size.",
                            )
                            .to_owned(),
                        true,
                    ));
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn endpoint_fields_are_unambiguous() {
        for value in ["host.example", "dev-1", "::1", "127.0.0.1"] {
            assert!(address(value));
        }
        for value in ["ssh dev", "user@host", "host:22", ""] {
            assert!(!address(value));
        }
        assert_eq!(port("0"), None);
        assert_eq!(port("65536"), None);
        assert_eq!(port("65535"), Some(65535));
    }

    #[::core::prelude::v1::test]
    fn imports_protect_existing_aliases_and_reject_duplicates() {
        let existing = Record::new(Data::Host(Host {
            host: "host-a".into(),
            label: "OLD".into(),
            ..Default::default()
        }));
        let preview = Preview::parse(
            "Host old\n HostName host-b\nHost new\n HostName host-c\nHost NEW\n HostName host-d"
                .into(),
        );
        let selected = preview.selection(&[existing]);
        assert_eq!(selected.iter().filter(|b| **b).count(), 1);
        assert!(!selected[0]);
    }

    #[::core::prelude::v1::test]
    fn jump_hosts_must_be_direct_and_distinct() {
        let bastion = Record::new(Data::Host(Host::default()));
        let nested = Record::new(Data::Host(Host {
            jump_id: Some(bastion.id.clone()),
            ..Default::default()
        }));
        assert!(Draft::default().valid_jump(&bastion));
        assert!(!Draft::default().valid_jump(&nested));
        let editing = Draft {
            original: Some(bastion.clone()),
            ..Default::default()
        };
        assert!(!editing.valid_jump(&bastion));
        assert!(editing.is_jump_source(&[nested]));
    }

    #[::core::prelude::v1::test]
    fn related_records_are_protected() {
        let h = Record::new(Data::Host(Host {
            identity_id: Some("identity".into()),
            group_id: Some("group".into()),
            jump_id: Some("jump".into()),
            startup_snippet_id: Some("startup".into()),
            ..Default::default()
        }));
        let f = Record::new(Data::Forward(Forward {
            host_id: h.id.clone(),
            ..Default::default()
        }));
        let all = [h.clone(), f];
        for id in ["identity", "group", "jump", "startup", &h.id] {
            assert!(in_use(id, &all));
        }
        assert!(!in_use("different", &all));
    }
}
