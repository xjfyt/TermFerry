use super::*;

impl Panel {
    pub(super) fn key_picker(&self, d: &Draft, cx: &Context<Self>) -> Stateful<Div> {
        let by_path = d.auth == AuthKind::KeyFile;
        let target = if by_path {
            FileUse::KeyPath
        } else {
            FileUse::Identity
        };
        let mut surface = column()
            .id("drop-key-files")
            .rounded(px(12.))
            .min_w_0()
            .border_1()
            .border_color(rgb(SURFACE))
            .bg(rgb(BASE))
            .p_3()
            .drag_over::<ExternalPaths>(|style, _, _, _| {
                style.border_color(rgb(SKY)).bg(rgb(0x32496c))
            })
            .on_drop(cx.listener(move |panel, paths: &ExternalPaths, w, cx| {
                panel.load_files(target, Some(paths.paths().to_vec()), w, cx);
            }));

        if by_path {
            surface = surface
                .child(d.field("key-path", self.t("本地私钥路径", "Local private key path")))
                .child(hint(self.t(
                    "拖入单个文件，仅引用路径。",
                    "Drop one file to link its path.",
                )));
        } else {
            let has_private = !d.private_key().is_empty();
            surface = surface
                .child(row()
                    .child(glyph(I::KeyRound, 16., if has_private {SUCCESS} else {SKY}))
                    .child(heading(if has_private {
                        self.t("私钥已载入","Private key loaded")
                    } else {
                        self.t("导入密钥对","Import a key pair")
                    })))
                .child(hint(self.t(
                    "拖入私钥或同时拖入 .pub 公钥，私钥内容始终隐藏。",
                    "Drop a private key with or without its .pub file. Private contents stay hidden.",
                )));
        }
        let mut actions = row().flex_wrap().gap_1().child(
            self.button(
                "choose-key",
                self.t("选择文件", "Choose files"),
                Action::SelectFile(target),
                cx,
            )
            .icon(I::FileUp)
            .compact(),
        );
        if !by_path {
            actions = actions.child(
                self.button(
                    "paste-key",
                    self.t("粘贴密钥", "Paste key"),
                    Action::PasteKey,
                    cx,
                )
                .ghost()
                .compact(),
            );
        }
        surface = surface.child(actions);
        if d.file_task.is_some() {
            surface = surface.child(hint(self.t("读取中…", "Reading…")));
        }
        if !by_path {
            surface = surface.child(self.public_preview(d, cx));
        }
        surface
    }

    fn public_preview(&self, d: &Draft, cx: &Context<Self>) -> Div {
        let pair = &d.keys;
        let mut block = column()
            .gap_1()
            .pt_2()
            .border_t_1()
            .border_color(rgb(SURFACE));
        let mut header = row()
            .child(heading(self.t("公钥", "Public key")))
            .child(div().flex_1());
        if pair.supplied.is_some() || pair.stored.is_some() {
            header = header.child(
                self.button(
                    "auto-public",
                    self.t("自动提取", "Derive"),
                    Action::DerivePublic,
                    cx,
                )
                .compact()
                .ghost(),
            );
        }
        if let Some(public) = pair.verified() {
            header = header.child(
                self.button(
                    "copy-public",
                    self.t("复制", "Copy"),
                    Action::Copy(public.openssh.clone()),
                    cx,
                )
                .icon(I::Copy)
                .ghost()
                .compact(),
            );
        }
        block = block.child(header);
        if pair.check.is_some() {
            return block.child(hint(self.t("正在校验密钥…", "Checking keys…")));
        }
        if let Some(public) = pair.verified() {
            let expanded = pair.expanded;
            let line = div().text_xs().text_color(rgb(SKY)).min_w_0().w_full();
            let text = if expanded {
                // Explicit wrapping keeps long RSA lines within narrow drawers.
                let text =
                    public
                        .openssh
                        .chars()
                        .enumerate()
                        .fold(String::new(), |mut s, (i, c)| {
                            if i != 0 && i % 32 == 0 {
                                s.push('\n');
                            }
                            s.push(c);
                            s
                        });
                line.child(text)
            } else {
                line.truncate().child(public.openssh.clone())
            };
            return block
                .child(
                    div()
                        .id("public-line")
                        .cursor_pointer()
                        .min_w_0()
                        .child(text)
                        .on_click(cx.listener(|p, _, _, cx| {
                            if let Some(d) = p.draft.as_mut() {
                                d.keys.expanded = !d.keys.expanded;
                            }
                            cx.notify();
                        })),
                )
                .child(hint(public.fingerprint.clone()).truncate());
        }
        if !d.private_key().is_empty() {
            return block.child(hint(pair.issue(self)).text_color(rgb(DANGER)));
        }
        block.child(hint(if pair.supplied.is_some() {
            self.t(
                "公钥已载入，请添加对应私钥。",
                "Public key loaded. Add its private key.",
            )
        } else {
            self.t(
                "未提供公钥时自动从私钥提取。",
                "Derived automatically if omitted.",
            )
        }))
    }
}
