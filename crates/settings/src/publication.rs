use super::*;

impl Settings {
    pub(super) fn web_request(&mut self, request: web::Request, cx: &mut Context<Self>) {
        self.targets = None;
        let store = self.store.clone();
        self.run(
            cx,
            self.t("正在更新网页访问状态…", "Updating browser access…"),
            async move { Ok(Output::Targets(web::call(&store, request).await?)) },
        );
    }

    fn web_filter_field(&self) -> Div {
        field(
            self.t(
                "搜索名称、分组、用户名或地址",
                "Search names, groups, users or addresses",
            ),
            &self.web_filter,
        )
    }

    fn managed_hosts(&self, intro: Div, cx: &Context<Self>) -> Div {
        let mut page = section().child(intro
            .child(caption(self.t(
                "已同步的主机默认可从网页连接，包括使用跳板的主机。首次在网页连接时，请核对 SSH 主机指纹。",
                "Synced hosts, including those reached through a jump host, allow Web SSH by default. Verify the SSH host fingerprint on first use."
            )))
            .child(caption(self.t(
                "登录此账户的用户和自建服务可使用已同步的记录。服务端使用已上传的凭据建立连接，不会将密码或私钥发送到浏览器。",
                "This account and your server can use synced records. The server uses uploaded credentials for SSH without sending passwords or private keys to the browser."
            ))));
        let Some(web::Listing::Managed(hosts)) = &self.targets else {
            return page;
        };
        let enabled = hosts.iter().filter(|row| row.enabled).count();
        let disabled = hosts.len() - enabled;
        page = page.child(
            card()
                .child(
                    row()
                        .justify_between()
                        .child(title(self.t("主机访问", "Host access")))
                        .child(caption(if self.zh {
                            format!("{enabled} 台已开启  ·  {disabled} 台已关闭")
                        } else {
                            format!("{enabled} enabled  ·  {disabled} disabled")
                        })),
                )
                .child(self.web_filter_field()),
        );
        let query = self.web_filter.read(cx).value();
        let mut found = false;
        for entry in hosts.iter().filter(|entry| entry.target.includes(&query)) {
            found = true;
            let target = &entry.target;
            let enable = !entry.enabled;
            let unavailable = entry.enabled && target.available == Some(false);
            let (state, color) = if enable {
                (self.t("已关闭", "Disabled"), MUTED)
            } else if unavailable {
                (self.t("已开启 · 未就绪", "Enabled · Not ready"), 0xf8bd7a)
            } else {
                (self.t("已开启", "Enabled"), SUCCESS)
            };
            let action = if enable {
                self.t("恢复访问", "Restore access")
            } else {
                self.t("关闭访问", "Disable access")
            };
            let mut block = card()
                .child(
                    row()
                        .child(title(target.label.clone()).flex_1().min_w_0().truncate())
                        .child(caption(state).text_color(rgb(color)))
                        .child(button(
                            cx,
                            format!("managed-{}", target.id),
                            action,
                            if enable { PRIMARY } else { RAISED },
                            {
                                let target = target.clone();
                                move |s, _, _| {
                                    s.to_confirm = Some(Action::ManagedAccess {
                                        target: target.clone(),
                                        enable,
                                    })
                                }
                            },
                        )),
                )
                .child(caption(target.address()));
            if unavailable {
                block = block.child(caption(self.t(
                    "请检查用户名、已同步的凭据、主机指纹和跳板连接。",
                    "Check the username, synced credentials, host fingerprint and jump route.",
                )));
            }
            if !target.group.is_empty() || entry.via_jump {
                let mut info = row();
                if !target.group.is_empty() {
                    info = info.child(caption(target.group.clone()).truncate());
                }
                if entry.via_jump {
                    info = info.child(
                        caption(self.t("经跳板连接", "Via jump host"))
                            .text_color(rgb(ACCENT_TEXT))
                            .flex_shrink_0(),
                    );
                }
                block = block.child(info);
            }
            page = page.child(block);
        }
        if !found {
            page = page.child(caption(if hosts.is_empty() {
                self.t(
                    "尚无可显示的主机。请等待同步完成后刷新。",
                    "No hosts to show yet. Refresh when sync finishes.",
                )
            } else {
                self.t("没有匹配的主机", "No matching hosts")
            }));
        }
        page
    }

    pub(super) fn publication(&self, managed: bool, cx: &Context<Self>) -> Div {
        let intro = card().child(
            row()
                .justify_between()
                .child(title("Web SSH"))
                .child(button(
                    cx,
                    "web-refresh",
                    self.t("刷新", "Refresh"),
                    RAISED,
                    |s, _, cx| s.web_request(web::Request::List, cx),
                )),
        );
        if managed {
            return self.managed_hosts(intro, cx);
        }
        let mut page=section().child(intro
            .child(caption(self.t(
                "仅可发布直连主机。服务端必须先配置对应的网关路由和专用身份。修改用户名、地址或指纹后请撤销旧授权再发布。",
                "Only direct hosts are eligible. Set up the gateway route and a dedicated identity before publishing. Revoke old grants if the user, address or fingerprint changes.")))
            .child(field(self.t("网关身份名称","Gateway identity alias"),&self.alias)));
        let Some(web::Listing::Manual(published)) = &self.targets else {
            return page;
        };
        let Ok(records) = self.store.list() else {
            return page.child(caption(
                self.t("无法读取主机列表。", "Host list unavailable."),
            ));
        };
        let local = web::candidates(&records);
        let query = self.web_filter.read(cx).value();
        let grants = published
            .iter()
            .filter(|h| h.includes(&query))
            .collect::<Vec<_>>();
        let matches = local.iter().filter(|h| h.includes(&query)).count();
        page = page.child(
            card()
                .child(
                    row()
                        .justify_between()
                        .child(title(self.t("主机授权", "Host access")))
                        .child(caption(if self.zh {
                            format!(
                                "{} 台直连主机  ·  {} 台已授权",
                                local.len(),
                                published.len()
                            )
                        } else {
                            format!(
                                "{} direct hosts  ·  {} published",
                                local.len(),
                                published.len()
                            )
                        })),
                )
                .child(self.web_filter_field()),
        );
        if !query.trim().is_empty() && grants.is_empty() && matches == 0 {
            return page.child(caption(self.t("没有匹配的主机", "No matching hosts")));
        }
        if !grants.is_empty() {
            page = page.child(title(format!(
                "{}   {}",
                self.t("已授权的主机", "Published hosts"),
                grants.len()
            )));
        }
        for target in grants {
            let mut block = card()
                .child(
                    row()
                        .justify_between()
                        .child(title(target.label.clone()).flex_1().truncate())
                        .child(button(
                            cx,
                            format!("withdraw-{}", target.id),
                            self.t("撤销", "Revoke"),
                            ALERT,
                            {
                                let old = target.clone();
                                move |s, _, _| s.to_confirm = Some(Action::Withdraw(old.clone()))
                            },
                        )),
                )
                .child(caption(format!(
                    "{}   ·   {}",
                    target.address(),
                    target.identity
                )));
            if !local.iter().any(|h| h.matches(target)) {
                block = block.child(
                    caption(self.t(
                        "此授权与本机记录不一致，建议立即撤销。",
                        "Local details no longer match. Revoke this grant.",
                    ))
                    .text_color(rgb(DANGER)),
                );
            }
            page = page.child(block);
        }
        if matches == 0 && !query.trim().is_empty() {
            return page;
        }
        page = page.child(title(format!(
            "{}   {}",
            self.t("本机直连主机", "Direct hosts"),
            matches
        )));
        if local.is_empty() {
            return page.child(caption(self.t(
                "请先在连接管理中添加主机并确认 SSH 指纹。",
                "Add a host in Connections and verify its SSH fingerprint first.",
            )));
        }
        for target in local.into_iter().filter(|h| h.includes(&query)) {
            let mut block = card()
                .child(
                    row()
                        .child(title(target.label.clone()).flex_1().min_w_0().truncate())
                        .child(caption(target.group.clone()).truncate()),
                )
                .child(caption(target.address()));
            if target.eligible() {
                let exists = published.iter().any(|h| h.id == target.id);
                let label = if exists {
                    self.t("重新授权", "Republish")
                } else {
                    self.t("授权 Web SSH", "Enable Web SSH")
                };
                block=block.child(row().child(button(cx,format!("publish-{}",target.id),label,
                    if exists{RAISED}else{PRIMARY},
                    move |s,_,cx|{
                        let mut intent=target.clone();
                        intent.identity=s.alias.read(cx).value().trim().to_owned();
                        if web::valid_alias(&intent.identity) {
                            s.to_confirm=Some(Action::Publish(intent));
                        } else {
                            s.show(s.t("请输入网关身份名称，仅限英文、数字、下划线和短横线。",
                                "Use letters, digits, underscores or hyphens for the gateway identity."),true);
                        }
                    })));
            } else {
                block = block.child(caption(self.t(
                    "请补全用户名并通过桌面 SSH 连接确认指纹。",
                    "Set a username and verify the fingerprint with a desktop SSH connection.",
                )));
            }
            page = page.child(block);
        }
        page
    }
}
