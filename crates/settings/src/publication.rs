use super::*;

impl Settings {
    pub(super) fn web_request(&mut self, request: web::Request, cx: &mut Context<Self>) {
        self.targets = None;
        let store = self.store.clone();
        self.run(
            cx,
            self.t("正在更新授权列表…", "Updating browser access…"),
            async move { Ok(Output::Targets(web::call(&store, request).await?)) },
        );
    }

    pub(super) fn publication(&self, cx: &Context<Self>) -> Div {
        let mut page=section().child(card()
            .child(row().justify_between().child(title("Web SSH"))
                .child(button(cx,"web-refresh",self.t("刷新","Refresh"),RAISED,
                    |s,_,cx|s.web_request(web::Request::List,cx))))
            .child(caption(self.t(
                "仅可发布直连主机。服务端必须先配置对应的网关路由和专用身份。修改用户名、地址或指纹后请撤销旧授权再发布。",
                "Only direct hosts are eligible. Set up the gateway route and a dedicated identity before publishing. Revoke old grants if the user, address or fingerprint changes.")))
            .child(field(self.t("网关身份名称","Gateway identity alias"),&self.alias)));
        let Some(published) = &self.targets else {
            return page;
        };
        let Ok(records) = self.store.list() else {
            return page.child(caption(
                self.t("无法读取主机列表。", "Host list unavailable."),
            ));
        };
        let local = web::candidates(&records);
        if !published.is_empty() {
            page = page.child(title(self.t("已授权的主机", "Published hosts")));
        }
        for target in published {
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
        page = page.child(title(self.t("本机主机", "Local hosts")));
        if local.is_empty() {
            return page.child(caption(self.t(
                "请先在连接管理中添加主机并确认 SSH 指纹。",
                "Add a host in Connections and verify its SSH fingerprint first.",
            )));
        }
        for target in local {
            let mut block = card()
                .child(title(target.label.clone()).truncate())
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
