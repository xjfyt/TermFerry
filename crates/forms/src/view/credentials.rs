use super::*;

fn is_key(kind: AuthKind) -> bool {
    matches!(kind, AuthKind::Key | AuthKind::KeyFile)
}

// Only expose the same metadata as the keychain. In particular, neither paths
// nor secret values should produce search results.
fn matches_credential(i: &Identity, keys_only: bool, query: &str) -> bool {
    (!keys_only || is_key(i.kind))
        && (query.is_empty()
            || i.label.to_lowercase().contains(query)
            || i.username.to_lowercase().contains(query))
}

impl Panel {
    pub(super) fn credential_controls(&self, d: &Draft, all: &[Record], cx: &Context<Self>) -> Div {
        let mut controls = column();
        if let Some(id) = &d.identity {
            let selected = all.iter().find_map(|r| match &r.data {
                Data::Identity(i) if &r.id == id => Some(i),
                _ => None,
            });
            let name = selected.map_or_else(
                || {
                    self.t("当前设备不可用", "Unavailable on this device")
                        .to_owned()
                },
                |i| format!("{}  ·  {}", i.label, self.auth_name(i.kind)),
            );
            controls = controls.child(
                row()
                    .min_w_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(SKY))
                            .child(name),
                    )
                    .child(
                        self.button(
                            "unlink",
                            self.t("解除关联", "Unlink"),
                            Action::Choose(Pick::Identity, None),
                            cx,
                        )
                        .compact()
                        .ghost(),
                    ),
            );
        }
        controls.child(
            row()
                .child(
                    self.button(
                        "identity",
                        self.t("选择身份", "Identity"),
                        Action::Pick(Pick::Identity),
                        cx,
                    )
                    .icon(I::UserRound)
                    .flex_1(),
                )
                .child(
                    self.button(
                        "key",
                        self.t("选择密钥", "Key"),
                        Action::Pick(Pick::Key),
                        cx,
                    )
                    .icon(I::KeyRound)
                    .flex_1(),
                ),
        )
    }

    // Use the whole drawer as the list viewport. A second scrollable area
    // inside the editor can send wheel events to the outer form on Windows.
    pub(super) fn credential_picker(&self, d: &Draft, which: Pick, cx: &Context<Self>) -> Div {
        let keys_only = which == Pick::Key;
        let title = if keys_only {
            self.t("选择密钥", "Select key")
        } else {
            self.t("选择身份", "Select identity")
        };
        let mut header = column()
            .flex_shrink_0()
            .bg(rgb(SIDE))
            .p_3()
            .child(
                row()
                    .child(
                        self.button(
                            "credentials-back",
                            self.t("返回", "Back"),
                            Action::Pick(which),
                            cx,
                        )
                        .icon(I::ChevronLeft)
                        .ghost(),
                    )
                    .child(heading(title)),
            )
            .child(
                Input::new(&self.search)
                    .aria_label(self.t("搜索名称或用户名", "Search name or username"))
                    .cleanable(true)
                    .prefix(glyph(I::Search, 15., MUTED)),
            );
        if keys_only {
            header = header
                .child(
                    self.button(
                        "local-key",
                        self.t("选择本机私钥文件", "Choose local private key"),
                        Action::SelectFile(FileUse::KeyPath),
                        cx,
                    )
                    .icon(I::FileUp),
                )
                .child(hint(self.t(
                    "仅引用本机路径，不同步此密钥。",
                    "Links a local path. The key stays on this device.",
                )));
        }
        let root = column().size_full().min_h_0().gap_0().child(header);
        let mut records = match self.records() {
            Ok(records) => records,
            Err(message) => return root.child(hint(message).text_color(rgb(DANGER)).p_4()),
        };
        let query = self.search.read(cx).value().trim().to_lowercase();
        records.retain(
            |r| matches!(&r.data, Data::Identity(i) if matches_credential(i, keys_only, &query)),
        );
        if records.is_empty() {
            return root.child(hint(self.t("没有匹配的凭据", "No matching credentials")).p_4());
        }
        records.sort_by_cached_key(|r| r.label().to_lowercase());
        let mut list = column()
            .id(if keys_only {
                "key-list"
            } else {
                "identity-list"
            })
            .flex_1()
            .min_h_0()
            .p_3()
            .gap_1()
            .track_scroll(&d.credential_scroll)
            .overflow_y_scroll();
        for r in records {
            let Data::Identity(i) = r.data else { continue };
            let active = d.identity.as_ref() == Some(&r.id);
            let detail = if i.username.is_empty() {
                self.auth_name(i.kind).to_owned()
            } else {
                format!("{}  ·  {}", self.auth_name(i.kind), i.username)
            };
            list = list.child(
                row()
                    .id(format!("credential-{}", r.id))
                    .flex_shrink_0()
                    .h(px(56.))
                    .px_3()
                    .rounded(px(9.))
                    .cursor_pointer()
                    .bg(rgb(if active { 0x32496c } else { SIDE }))
                    .hover(|s| s.bg(rgb(SURFACE)))
                    .active(|s| s.bg(rgb(0x32496c)))
                    .child(glyph(
                        if is_key(i.kind) {
                            I::KeyRound
                        } else {
                            I::UserRound
                        },
                        16.,
                        SKY,
                    ))
                    .child(
                        column()
                            .gap_0()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(i.label))
                            .child(hint(detail).truncate()),
                    )
                    .children(active.then_some(IconName::Check))
                    .on_click(cx.listener(move |p, _, w, cx| {
                        p.run(Action::Choose(which, Some(r.id.clone())), w, cx)
                    })),
            );
        }
        root.child(list.vertical_scrollbar(&d.credential_scroll))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn key_picker_filters_embedded_and_path_keys_by_public_metadata() {
        for kind in [
            AuthKind::Key,
            AuthKind::KeyFile,
            AuthKind::Password,
            AuthKind::Interactive,
        ] {
            let identity = Identity {
                kind,
                label: "工具 Build".into(),
                username: "Example".into(),
                key_path: "hidden".into(),
                password: "hidden".into(),
                private_key: "hidden".into(),
                ..Default::default()
            };
            let key = matches!(kind, AuthKind::Key | AuthKind::KeyFile);
            assert_eq!(matches_credential(&identity, true, ""), key);
            assert_eq!(matches_credential(&identity, true, "build"), key);
            assert!(matches_credential(&identity, false, "工具"));
            assert!(matches_credential(&identity, false, "example"));
            assert!(!matches_credential(&identity, false, "hidden"));
        }
    }
}
