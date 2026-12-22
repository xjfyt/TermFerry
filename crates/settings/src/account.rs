use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

fn code_box(value: &str) -> Div {
    div()
        .rounded_md()
        .p_3()
        .bg(rgb(0x151821))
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
        if self.store.is_ephemeral() {
            return card()
                .child(title(self.t("临时模式", "Temporary mode")))
                .child(caption(self.t(
                    "请允许 TermFerry 访问系统密钥库并重新启动，再登录使用云同步。",
                    "Enable system keychain access and restart TermFerry before signing in.",
                )));
        }
        if !status.logged_in {
            return card()
                .child(title(self.t("连接自建服务", "Connect to your server")))
                .child(caption(self.t(
                    "填写 TermFerry 服务地址。身份验证会在系统浏览器中完成。",
                    "Use the TermFerry service address. Sign-in opens in your system browser.",
                )))
                .child(field(self.t("服务器地址", "Server URL"), &self.server))
                .child(field(self.t("设备名称", "Device name"), &self.name))
                .child(row().child(button(
                    cx,
                    "sign-in",
                    self.t("使用 Casdoor 登录", "Sign in with Casdoor"),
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
        }

        let mut detail = column().child(
            card()
                .child(
                    row()
                        .justify_between()
                        .child(title(status.name.clone()))
                        .child(button(
                            cx,
                            "logout",
                            self.t("退出登录", "Sign out"),
                            RAISED,
                            |s, _, _| s.to_confirm = Some(Action::Logout),
                        )),
                )
                .child(caption(status.server.clone())),
        );
        if !status.approved {
            return detail
                .child(card()
                    .child(title(self.t("等待设备授权","Waiting for approval")))
                    .child(caption(self.t("在可信设备的「设备」页核对以下配对码并批准，然后点刷新。",
                        "In Devices on a trusted computer, verify this code and approve. Then refresh.")))
                    .child(code_box(&status.pairing_code))
                    .child(row().child(button(cx,"check-trust",self.t("刷新","Refresh"),PRIMARY,|s,_,cx|s.sync(cx)))))
                .child(card()
                    .child(title(self.t("使用恢复码","Use recovery code")))
                    .child(Input::new(&self.recovery).content_type(InputContentType::Password))
                    .child(row().child(button(cx,"recover",self.t("恢复访问","Restore access"),RAISED,|s,w,cx|{
                        let code=Zeroizing::new(s.recovery.read(cx).value().trim().to_owned());
                        s.recovery.update(cx,|r,cx|r.set_value("",w,cx));
                        let store=s.store.clone();
                        s.run(cx,s.t("正在恢复…","Recovering…"),
                            async move {store.recover(&code).await?; Ok(Output::Updated)});
                    }))));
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
                    .child(title(self.t("加密同步", "Encrypted sync")))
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
            .child(
                row()
                    .justify_between()
                    .child(self.t("上传身份凭据", "Upload credentials"))
                    .child(button(
                        cx,
                        "secrets",
                        if secrets {
                            self.t("已开启", "On")
                        } else {
                            self.t("已关闭", "Off")
                        },
                        if secrets { PRIMARY } else { RAISED },
                        move |s, _, _| s.to_confirm = Some(Action::ToggleSecrets(!secrets)),
                    )),
            );
        if status.error.is_some() {
            sync = sync.child(
                caption(self.t(
                    "同步遇到问题，请核对网络和登录状态后重试。",
                    "Sync failed. Check your network and sign-in, then retry.",
                ))
                .text_color(rgb(DANGER)),
            );
        }
        detail = detail.child(sync);
        if status.conflicts > 0 {
            detail = detail.child(self.conflicts(cx));
        }
        detail.child(card().child(title(self.t("恢复码","Recovery code")))
            .child(caption(self.t("请离线保管。若所有可信设备和恢复码都丢失，重新登录也无法解密数据。",
                "Keep an offline copy. Sign-in alone cannot decrypt your data if all trusted devices and the recovery code are lost.")))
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
        let mut details = column()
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
            .child(caption(self.t(
                "批准新设备前，请在两台设备上逐字核对配对码。",
                "Compare the pairing codes on both devices before approving.",
            )));
        for d in &self.devices {
            let is_self = d.id == status.device_id;
            let trusted = d.approved && !d.revoked;
            let (state, color) = if d.revoked {
                (self.t("已撤销", "Revoked"), DANGER)
            } else if is_self {
                (self.t("当前设备", "This device"), SUCCESS)
            } else if trusted {
                (self.t("已信任", "Trusted"), SUCCESS)
            } else {
                (self.t("待批准", "Pending"), MUTED)
            };
            let mut item = card()
                .child(
                    row()
                        .justify_between()
                        .child(title(d.name.clone()))
                        .child(caption(state).text_color(rgb(color))),
                )
                .child(code_box(&d.pairing_code));
            if !d.revoked && !is_self {
                let mut actions = row();
                if !trusted {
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
                view=view.child(title(d.name.clone())).child(code_box(&d.pairing_code));
                self.t("停止此设备后续同步。已下载的凭据仍可使用，如有需要请在服务器轮换密钥。",
                    "Stop further sync. Downloaded credentials remain usable. Rotate keys on affected servers if needed.")
            }
            Action::Reveal=>self.t("恢复码可以解锁加密数据。请停止共享屏幕，并在私密环境下查看。",
                "The recovery code can unlock encrypted data. Stop screen sharing before revealing it."),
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
            Action::Revoke(_) | Action::Logout | Action::Withdraw(_)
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
            Action::Publish(t) => self.web_request(web::Request::Publish(t), cx),
            Action::Withdraw(t) => self.web_request(web::Request::Withdraw(t.id), cx),
        }
    }
}
