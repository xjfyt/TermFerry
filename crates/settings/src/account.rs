use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

// Pre-fill the editable field only. Binding a vault to a server requires a successful login.
pub(super) fn sign_in_server(saved: &str) -> &str {
    match saved.trim() {
        "" => "https://servers.xjfyt.cn",
        server => server,
    }
}

fn can_reveal(status: &Status) -> bool {
    status.logged_in && status.approved && !status.delegated
}

fn can_approve(status: &Status) -> bool {
    can_reveal(status) && !status.managed
}

fn code_box(value: &str) -> Div {
    div()
        .rounded(px(CONTROL_RADIUS))
        .p_3()
        .bg(rgb(BG))
        .text_color(rgb(SUCCESS))
        .font_family(default_font())
        .text_size(px(13.))
        .child(value.to_owned())
}

impl Settings {
    fn conflict_side(&self, record: Option<&Record>) -> String {
        let Some(r) = record else {
            return self.t("已删除", "Deleted").to_owned();
        };
        let detail = match &r.data {
            RecordData::Host(h) => format!("{}@{}:{}", h.username, h.host, h.port),
            RecordData::Identity(i) => format!(
                "{} · {}",
                i.username,
                self.t("凭据已隐藏", "Hidden credentials")
            ),
            RecordData::KnownHost(k) => format!("{} · {}", k.port, k.fingerprint),
            RecordData::Forward(f) => {
                format!("{} → {}:{}", f.bind_port, f.target_host, f.target_port)
            }
            RecordData::Snippet(_) => self.t("命令片段", "Snippet").to_owned(),
            _ => String::new(),
        };
        format!("{}  {}", r.label(), detail)
    }

    fn conflicts(&self, cx: &Context<Self>) -> Div {
        let mut items = column().child(title(self.t("同步冲突", "Conflicting edits")));
        let generation = self.store.generation();
        for c in self.store.conflicts().unwrap_or_default() {
            let id = c.id;
            let id2 = id.clone();
            items = items.child(
                card()
                    .child(caption(self.t("本机", "Local")))
                    .child(self.conflict_side(c.local.as_ref()))
                    .child(caption(self.t("服务器", "Remote")))
                    .child(self.conflict_side(c.remote.as_ref()))
                    .child(
                        row()
                            .child(button(
                                cx,
                                format!("local-{id}"),
                                self.t("保留本机版本", "Keep local"),
                                RAISED,
                                move |s, _, _| {
                                    s.to_confirm =
                                        Some(Action::Resolve(id.clone(), true, generation))
                                },
                            ))
                            .child(button(
                                cx,
                                format!("remote-{id2}"),
                                self.t("使用服务器版本", "Keep remote"),
                                RAISED,
                                move |s, _, _| {
                                    s.to_confirm =
                                        Some(Action::Resolve(id2.clone(), false, generation))
                                },
                            )),
                    ),
            );
        }
        items
    }

    pub(super) fn account(&self, status: &Status, cx: &Context<Self>) -> Div {
        if !status.logged_in {
            let counts = self.store.sync_counts();
            let upload = status.sync_secrets;
            let sign_in = card()
                .child(title(self.t("登录 TermFerry", "Sign in to TermFerry")))
                .child(caption(self.t(
                    "请仅登录可信服务。系统浏览器将打开登录页。托管账户默认在登录后同步，账户和自建服务可使用已同步的记录及凭据。",
                    "Only sign in to a trusted server. Sign-in opens in your browser. Managed accounts sync by default and let your account and server use synced records and credentials.",
                )))
                .child(field(self.t("服务器地址", "Server URL"), &self.server))
                .child(field(self.t("设备名称", "Device name"), &self.name))
                .child(preferences::switch(
                    cx, "login-upload", self.t("登录后上传身份凭据", "Upload credentials after sign-in"),
                    upload, move |s,cx| {
                        if !s.store.status().logged_in {
                            let result = s.store.set_sync_secrets(!upload);
                            s.update_local(result, cx);
                        }
                    },
                ))
                .child(caption(self.t(
                    "托管模式下，已同步的主机默认允许 Web SSH。关闭上传不会撤回已同步的凭据。",
                    "Managed servers enable Web SSH by default for synced hosts. Pausing uploads leaves previously synced credentials in place.",
                )))
                .child(row().child(button(
                    cx,
                    "sign-in",
                    self.t("登录", "Sign in"),
                    PRIMARY,
                    |s, _, cx| {
                        let url = s.server.read(cx).value().trim().to_owned();
                        let name = s.name.read(cx).value().trim().to_owned();
                        if url.is_empty() || name.is_empty() {
                            s.show(
                                s.t(
                                    "请输入服务地址和设备名称。",
                                    "Enter a server URL and device name.",
                                ),
                                true,
                            );
                            return;
                        }
                        let store = s.store.clone();
                        s.run(
                            cx,
                            s.t("正在等待浏览器授权…", "Waiting for browser sign-in…"),
                            async move {
                                store.login(&url, &name).await?;
                                Ok(Output::Updated)
                            },
                        );
                    },
                )));
            let local = card()
                .child(title(self.t("本机资料", "On this computer")))
                .child(caption(if self.zh {
                    format!(
                        "{} 台主机  ·  {} 个分组  ·  {} 个密钥与身份",
                        counts.hosts.1, counts.groups.1, counts.identities.1
                    )
                } else {
                    format!(
                        "{} hosts  ·  {} groups  ·  {} keys & identities",
                        counts.hosts.1, counts.groups.1, counts.identities.1
                    )
                }));
            return section().child(sign_in).child(local);
        }

        let mut detail = section().child(
            card()
                .child(
                    row()
                        .justify_between()
                        .child(title(status.name.clone()).flex_1().min_w_0().truncate())
                        .child(button(
                            cx,
                            "logout",
                            self.t("退出登录", "Sign out"),
                            RAISED,
                            |s, _, _| s.to_confirm = Some(Action::Logout),
                        )),
                )
                .child(caption(status.server.clone()).truncate()),
        );
        if status.managed && status.approved {
            detail = detail.child(card()
                .child(title(self.t("托管同步", "Managed sync")))
                .child(caption(self.t(
                    "请在网页版「登录设备」管理新设备自动授权。账户和自建服务可以使用所有已上传的记录和身份凭据。",
                    "Manage automatic approval in Devices on the web. Your account and server can use all uploaded records and credentials."
                ))));
        }
        if !status.approved && status.delegated {
            return detail.child(card().child(title(self.t("正在准备同步","Preparing sync")))
                .child(caption(self.t("暂时无法读取同步记录，请检查服务连接后重试。","Synced records are not available yet. Check your server connection and retry.")))
                .child(row().child(button(cx,"retry-sync",self.t("重试","Retry"),PRIMARY,|s,_,cx|s.sync(cx)))));
        }
        if !status.approved {
            let (hint, label) = if status.managed {
                (self.t(
                    "请在网页版「登录设备」查看授权方式。如果已开启自动授权，请直接重新登录。否则请用下方配对码批准这台设备，再在 15 分钟内重新登录。",
                    "Check Devices in the web console. If automatic approval is on, sign in again. Otherwise approve this device with the code below and sign in again within 15 minutes.",
                ), self.t("重新登录", "Sign in again"))
            } else {
                (self.t("在可信设备的「设备」页核对以下配对码并批准，然后点刷新。",
                    "In Devices on a trusted computer, verify this code and approve. Then refresh."), self.t("刷新", "Refresh"))
            };
            return detail
                .child(
                    card()
                        .child(title(self.t("等待设备授权", "Waiting for approval")))
                        .child(caption(hint))
                        .child(code_box(&status.pairing_code))
                        .child(row().child(button(
                            cx,
                            "check-trust",
                            label,
                            PRIMARY,
                            |s, _, cx| {
                                let store = s.store.clone();
                                let device = store.status();
                                if !device.managed {
                                    return s.sync(cx);
                                }
                                s.run(
                                    cx,
                                    s.t("正在等待浏览器授权…", "Waiting for browser sign-in…"),
                                    async move {
                                        store.login(&device.server, &device.name).await?;
                                        Ok(Output::Updated)
                                    },
                                );
                            },
                        ))),
                )
                .child(
                    card()
                        .child(title(self.t("使用恢复码", "Use recovery code")))
                        .child(Input::new(&self.recovery).content_type(InputContentType::Password))
                        .child(row().child(button(
                            cx,
                            "recover",
                            self.t("恢复访问", "Restore access"),
                            RAISED,
                            |s, w, cx| {
                                let code =
                                    Zeroizing::new(s.recovery.read(cx).value().trim().to_owned());
                                s.recovery.update(cx, |r, cx| r.set_value("", w, cx));
                                let store = s.store.clone();
                                s.run(cx, s.t("正在恢复…", "Recovering…"), async move {
                                    store.recover(&code).await?;
                                    Ok(Output::Updated)
                                });
                            },
                        ))),
                );
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let minutes = (now.saturating_sub(status.last_sync)).max(0) / 60;
        let last = if status.last_sync == 0 {
            self.t("尚未完成", "Not yet").to_owned()
        } else if minutes == 0 {
            self.t("刚刚", "Just now").to_owned()
        } else if self.zh {
            format!("{minutes} 分钟前")
        } else {
            format!("{minutes} min ago")
        };
        let pending = status.pending;
        let secrets = status.sync_secrets;
        let mut sync = card()
            .child(
                row()
                    .justify_between()
                    .child(title(if status.managed {
                        self.t("自动同步", "Automatic sync")
                    } else {
                        self.t("加密同步", "Encrypted sync")
                    }))
                    .child(button(
                        cx,
                        "sync-now",
                        self.t("立即同步", "Sync now"),
                        PRIMARY,
                        |s, _, cx| s.sync(cx),
                    )),
            )
            .child(caption(if self.zh {
                format!("上次同步 {last}    ·    {pending} 条待提交")
            } else {
                format!("Last sync {last}    ·    {pending} pending")
            }))
            .child(preferences::switch(
                cx,
                "secrets",
                self.t("上传身份凭据", "Upload credentials"),
                secrets,
                move |s, _| s.to_confirm = Some(Action::ToggleSecrets(!secrets)),
            ));
        if status.error.is_some() {
            sync = sync.child(
                caption(self.t(
                    "同步遇到问题，请核对网络和登录状态后重试。",
                    "Sync failed. Check your network and sign-in, then retry.",
                ))
                .text_color(rgb(DANGER)),
            );
        }
        let counts = self.store.sync_counts();
        let mut totals = card().child(
            row()
                .justify_between()
                .child(title(self.t("同步明细", "Sync details")))
                .child(caption(self.t("已确认 / 本机总数", "Confirmed / Local"))),
        );
        for (label, (confirmed, total)) in [
            (self.t("主机", "Hosts"), counts.hosts),
            (self.t("分组", "Groups"), counts.groups),
            (self.t("密钥与身份", "Keys & identities"), counts.identities),
        ] {
            totals = totals.child(
                row().justify_between().child(label).child(
                    div()
                        .text_color(rgb(if confirmed == total && total > 0 {
                            SUCCESS
                        } else {
                            MUTED
                        }))
                        .child(format!("{confirmed} / {total}")),
                ),
            );
        }
        if counts.excluded > 0 {
            totals = totals.child(caption(format!(
                "{} · {}",
                self.t("引用本机密钥文件，不上传", "Local key paths, excluded"),
                counts.excluded
            )));
        }
        if counts.paused > 0 {
            totals = totals.child(caption(format!(
                "{} · {}",
                self.t("身份凭据上传已暂停", "Credential uploads paused"),
                counts.paused
            )));
        }
        totals=totals.child(caption(if status.managed {
                self.t("已确认表示服务器已接收本机当前版本。已同步的主机默认允许网页连接，可按主机关闭。","Confirmed means the server has this version. Synced hosts allow Web SSH by default. You can disable access per host.")
            } else {
                self.t("已确认表示服务器已接收本机当前版本。网页连接需要单独授权。","Confirmed means the server acknowledged this version. Browser access requires separate authorization.")
            }))
            .child(row().child(button(cx,"web-access",self.t("管理 Web SSH","Manage Web SSH"),RAISED,|s,w,cx|s.switch(Tab::Web,w,cx))));
        detail = detail.child(sync).child(totals).child(card()
            .child(row().justify_between().child(title(self.t("本机解锁","Local unlock")))
                .child(caption(self.t("自动","Automatic")).text_color(rgb(SUCCESS))))
            .child(caption(self.t("登录系统后直接打开资料。设备解锁文件只保存在本机，请勿与资料库一同分享。","Your OS account opens this profile automatically. Keep its device key local and separate from database exports."))));
        if status.conflicts > 0 {
            detail = detail.child(self.conflicts(cx));
        }
        if !can_reveal(status) {
            return detail;
        }
        detail.child(card().child(title(self.t("恢复码","Recovery code")))
            .child(caption(if status.managed {
                self.t("请将原始设备的恢复码离线保管。托管服务不可用时可能需要使用它。","Keep an offline copy of the original device’s recovery code in case managed sync becomes unavailable.")
            } else {
                self.t("请离线保管。若所有可信设备和恢复码都丢失，重新登录也无法解密数据。",
                "Keep an offline copy. Sign-in alone cannot decrypt your data if all trusted devices and the recovery code are lost.")
            }))
            .child(row().child(button(cx,"show-code",self.t("查看恢复码","Show recovery code"),RAISED,
                |s,_,_|s.to_confirm=Some(Action::Reveal)))))
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        self.run(cx, self.t("正在同步…", "Syncing…"), async move {
            store.sync().await?;
            Ok(Output::Updated)
        });
    }

    pub(super) fn show_code(&self, code: &str, cx: &Context<Self>) -> Div {
        card()
            .child(title(self.t("恢复码", "Recovery code")))
            .child(caption(self.t(
                "此码会在 60 秒后隐藏。复制时请注意剪贴板历史及跨设备同步。",
                "Hidden in 60 seconds. Copying may expose the code to clipboard history and sync.",
            )))
            .child(code_box(code))
            .child(
                row()
                    .child(button(
                        cx,
                        "hide",
                        self.t("隐藏", "Hide"),
                        PRIMARY,
                        |s, _, _| s.revealed = None,
                    ))
                    .child(button(
                        cx,
                        "copy-key",
                        self.t("复制到剪贴板", "Copy to clipboard"),
                        RAISED,
                        |s, _, cx| {
                            if let Some(code) = s.revealed.take() {
                                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                    code.to_string(),
                                ));
                                s.show(
                                    s.t(
                                        "已复制，请妥善保存后清除剪贴板。",
                                        "Copied. Store securely and clear your clipboard.",
                                    ),
                                    false,
                                );
                            }
                        },
                    )),
            )
    }

    pub(super) fn fetch_devices(&mut self, cx: &mut Context<Self>) {
        self.devices.clear();
        let store = self.store.clone();
        self.run(
            cx,
            self.t("正在刷新设备…", "Refreshing devices…"),
            async move { Ok(Output::Devices(store.devices().await?)) },
        );
    }

    pub(super) fn devices(&self, status: &Status, cx: &Context<Self>) -> Div {
        let mut details = section()
            .child(
                row()
                    .justify_between()
                    .child(title(self.t("登录设备", "Devices")))
                    .child(button(
                        cx,
                        "refresh-list",
                        self.t("刷新", "Refresh"),
                        RAISED,
                        |s, _, cx| s.fetch_devices(cx),
                    )),
            )
            .child(caption(if can_approve(status) {
                self.t("批准新设备前，请在两台设备上逐字核对配对码。",
                "Compare the pairing codes on both devices before approving.")
            } else {
                self.t("请在网页版「登录设备」管理托管同步授权。请撤销不再使用或无法识别的设备。",
                "Manage sync approvals in Devices on the web. Revoke access for unused or unfamiliar devices.")
            }));
        for d in &self.devices {
            let is_self = d.id == status.device_id;
            let trusted = d.approved && !d.revoked;
            let (state, color) = if d.revoked {
                (self.t("已撤销", "Revoked"), DANGER)
            } else if is_self {
                (self.t("当前设备", "This device"), SUCCESS)
            } else if trusted {
                (self.t("已信任", "Trusted"), SUCCESS)
            } else if can_approve(status) {
                (self.t("待批准", "Pending"), MUTED)
            } else {
                (self.t("未就绪", "Not ready"), MUTED)
            };
            let mut item = card()
                .child(
                    row()
                        .justify_between()
                        .child(title(d.name.clone()).flex_1().min_w_0().truncate())
                        .child(caption(state).text_color(rgb(color))),
                )
                .when(can_approve(status), |el| {
                    el.child(code_box(&d.pairing_code))
                });
            if !d.revoked && !is_self {
                let mut actions = row();
                if !trusted && can_approve(status) {
                    let device = d.clone();
                    actions = actions.child(button(
                        cx,
                        format!("approve-{}", d.id),
                        self.t("批准", "Approve"),
                        PRIMARY,
                        move |s, _, _| s.to_confirm = Some(Action::Approve(device.clone())),
                    ));
                }
                let device = d.clone();
                item = item.child(actions.child(button(
                    cx,
                    format!("revoke-{}", d.id),
                    self.t("撤销", "Revoke"),
                    RAISED,
                    move |s, _, _| s.to_confirm = Some(Action::Revoke(device.clone())),
                )));
            }
            details = details.child(item);
        }
        details
    }

    pub(super) fn confirmation(&self, action: &Action, cx: &Context<Self>) -> Div {
        let mut view = card();
        let warning=match action {
            Action::Approve(d)=>{
                view=view.child(title(d.name.clone())).child(code_box(&d.pairing_code));
                self.t("请与新设备上的配对码核对。一致才可继续。批准后，新设备将能解密同步数据。",
                    "Verify this exact pairing code on the new device. Approval allows the device to decrypt synced data.")
            }
            Action::Revoke(d)=>{
                view=view.child(title(d.name.clone())).when(can_approve(&self.store.status()),|el|el.child(code_box(&d.pairing_code)));
                self.t("停止此设备后续同步。已下载的凭据仍可使用，如有需要请在服务器轮换密钥。",
                    "Stop further sync. Downloaded credentials remain usable. Rotate keys on affected servers if needed.")
            }
            Action::Reveal=>self.t("恢复码可以解锁加密数据。请停止共享屏幕，并在私密环境下查看。",
                "The recovery code can unlock encrypted data. Stop screen sharing before revealing it."),
            Action::ToggleSecrets(true) if self.store.status().managed => self.t(
                "开启后，本机会上传身份、密码和可导出的密钥。账户及自建服务可以使用这些凭据建立连接。",
                "Upload identities, passwords and exportable keys. Your account and server can use these credentials to connect."),
            Action::ToggleSecrets(true)=>self.t("允许本机加密上传身份、密码和可导出的密钥。其它受信设备可以解密这些信息。",
                "Upload encrypted credentials, passwords and exportable keys. Other trusted devices can decrypt them."),
            Action::ToggleSecrets(false)=>self.t("关闭后不再上传本机凭据。已上传的副本仍会保留，本机仍可接收其它设备同步的凭据。",
                "Stops future uploads from this device. Uploaded copies remain, and this device still receives credentials from others."),
            Action::Resolve(_,local,_)=> if *local {
                self.t("以本机版本覆盖服务器版本，包括删除操作。","Replace the remote version with this device’s version, including deletions.")
            } else {
                self.t("以服务器版本替换本机修改，包括删除操作。","Replace local edits with the remote version, including deletions.")
            },
            Action::Logout=>self.t("停止同步并退出登录，本地数据将保留。",
                "Stop sync and sign out. Local data will remain."),
            Action::ManagedAccess{target,enable}=>{
                view = view.child(title(target.label.clone())).child(target.address());
                if !target.group.is_empty() {view=view.child(caption(target.group.clone()));}
                if *enable {
                    self.t("恢复此主机的网页访问。服务端可使用已同步的凭据连接，首次连接时请核对指纹。",
                        "Restore browser access using synced credentials on your server. Verify the host fingerprint on first connection.")
                } else if target.managed == Some(false) {
                    self.t("这是旧版独立授权。关闭后将断开网页会话，待主机同步至托管服务后才能恢复默认访问。",
                        "This is a legacy grant. Disabling it disconnects Web SSH sessions. The host must sync to the managed server before default access can be restored.")
                } else {
                    self.t("关闭此主机的网页访问并断开相关网页会话。不影响桌面连接或数据同步。",
                        "Disable browser access and disconnect active Web SSH sessions for this host. Desktop access and sync are unchanged.")
                }
            }
            Action::Publish(t)|Action::Withdraw(t)=>{
                view=view.child(title(t.label.clone())).child(t.address()).child(caption(t.group.clone()))
                    .child(code_box(&t.fingerprint))
                    .child(format!("{}  ·  {}",self.t("网关身份","Gateway identity"),t.identity));
                if matches!(action,Action::Publish(_)){
                    self.t("以上信息将以可读形式交给自建服务，网关将能访问此主机和会话内容。不会上传桌面私钥。重新授权将断开旧会话。",
                        "These details will be readable by your service. The gateway can access this host and session contents. No desktop key is sent. Republishing disconnects existing sessions.")
                }else{
                    self.t("撤销网页授权并断开此主机的网页会话。","Revoke browser access and disconnect this host’s Web sessions.")
                }
            }
        };
        let destructive = matches!(
            action,
            Action::Revoke(_)
                | Action::Logout
                | Action::Withdraw(_)
                | Action::ManagedAccess { enable: false, .. }
        );
        view.child(warning).child(
            row()
                .child(button(
                    cx,
                    "confirm",
                    self.t("确认", "Confirm"),
                    if destructive { ALERT } else { PRIMARY },
                    |s, _, cx| s.apply_action(cx),
                ))
                .child(button(
                    cx,
                    "cancel",
                    self.t("取消", "Cancel"),
                    RAISED,
                    |s, _, _| s.to_confirm = None,
                )),
        )
    }

    fn apply_action(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.to_confirm.take() else {
            return;
        };
        let store = self.store.clone();
        let status = store.status();
        if (matches!(&action, Action::Approve(_)) && !can_approve(&status))
            || (matches!(&action, Action::Reveal) && !can_reveal(&status))
        {
            self.show(
                self.t(
                    "设备状态已更新，请刷新。",
                    "Device status changed. Refresh to continue.",
                ),
                true,
            );
            return;
        }
        match action {
            Action::Logout => {
                self.devices.clear();
                self.targets = None;
                self.update_local(store.logout(), cx);
            }
            Action::Reveal => {
                if let Ok(code) = store.recovery_code() {
                    self.revealed = Some(Zeroizing::new(code));
                    self.reveal_generation += 1;
                    let generation = self.reveal_generation;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_secs(60))
                            .await;
                        _ = this.update(cx, |s, cx| {
                            if generation == s.reveal_generation {
                                s.revealed = None;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                } else {
                    self.show(
                        self.t("暂时无法读取恢复码。", "Recovery code unavailable."),
                        true,
                    );
                }
            }
            Action::ToggleSecrets(enable) => self.update_local(store.set_sync_secrets(enable), cx),
            Action::Resolve(id, local, generation) => {
                if generation != store.generation() {
                    self.show(
                        self.t(
                            "记录已更新，请重新核对。",
                            "Data changed. Review the conflict again.",
                        ),
                        true,
                    );
                } else {
                    self.update_local(store.resolve(&id, local), cx);
                }
            }
            Action::Approve(d) => self.run(cx, self.t("正在授权…", "Approving…"), async move {
                store.approve(&d).await?;
                Ok(Output::Devices(store.devices().await?))
            }),
            Action::Revoke(d) => self.run(cx, self.t("正在撤销…", "Revoking…"), async move {
                store.revoke(&d.id).await?;
                Ok(Output::Devices(store.devices().await?))
            }),
            Action::ManagedAccess { target, enable } => self.web_request(
                web::Request::Managed {
                    id: target.id,
                    enable,
                },
                cx,
            ),
            Action::Publish(t) => self.web_request(web::Request::Publish(t), cx),
            Action::Withdraw(t) => self.web_request(web::Request::Withdraw(t.id), cx),
        }
    }
}

#[cfg(test)]
mod login_tests {
    use super::{can_approve, can_reveal, sign_in_server};
    use termferry_vault::Status;

    #[test]
    fn managed_devices_never_prompt_for_manual_approval() {
        let mut status = Status {
            logged_in: true,
            approved: true,
            ..Default::default()
        };
        assert!(can_approve(&status) && can_reveal(&status));
        status.managed = true;
        assert!(!can_approve(&status) && can_reveal(&status));
        status.delegated = true;
        assert!(!can_approve(&status) && !can_reveal(&status));
        status.managed = false;
        assert!(!can_approve(&status) && !can_reveal(&status));
    }

    #[test]
    fn signed_out_and_locked_devices_have_no_trust_controls() {
        for (logged_in, approved) in [(false, false), (false, true), (true, false)] {
            let status = Status {
                logged_in,
                approved,
                ..Default::default()
            };
            assert!(!can_approve(&status) && !can_reveal(&status));
        }
    }

    #[test]
    fn new_profile_offers_default_server() {
        for saved in ["", "  "] {
            assert_eq!(sign_in_server(saved), "https://servers.xjfyt.cn");
        }
    }

    #[test]
    fn saved_server_takes_precedence() {
        for saved in ["https://sync.example.org:8443", "http://127.0.0.1:8080"] {
            assert_eq!(sign_in_server(saved), saved);
        }
    }
}
