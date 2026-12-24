use super::*;

fn matches_identity(i: &Identity, query: &str, keys_only: bool) -> bool {
    (!keys_only || matches!(i.kind, AuthKind::Key | AuthKind::KeyFile))
        && (i.kind != AuthKind::Password || !i.password.is_empty())
        && (query.is_empty()
            || i.label.to_lowercase().contains(query)
            || i.username.to_lowercase().contains(query))
}

impl Desktop {
    pub(super) fn credential_list(&self, id: usize, q: &Prompt, search: &Field, cx: &Cx) -> Div {
        let serial = q.serial;
        let query = search.read(cx).value().trim().to_lowercase();
        let mut rows = col()
            .id(("login-credentials", serial))
            .gap_2()
            .max_h(px(210.))
            .overflow_y_scroll();
        let mut choices: Vec<_> = self
            .records
            .iter()
            .filter_map(|record| match &record.data {
                Data::Identity(i) if matches_identity(i, &query, q.keys_only) => {
                    Some((&record.id, i))
                }
                _ => None,
            })
            .collect();
        choices.sort_by_cached_key(|(_, i)| i.label.to_lowercase());
        if choices.is_empty() {
            rows = rows.child(
                div()
                    .text_color(rgb(MUTED))
                    .text_size(px(13.))
                    .child(self.t("没有匹配的身份", "No matching identities")),
            );
        }
        for (key, i) in choices {
            let selected = q.selected.as_ref() == Some(key);
            let key = key.clone();
            let (icon, kind) = match i.kind {
                AuthKind::Password => (I::CircleUserRound, self.t("密码", "Password")),
                AuthKind::KeyFile => (I::KeyRound, self.t("密钥文件", "Key file")),
                AuthKind::Key => (
                    I::KeyRound,
                    match i.public_key.split_whitespace().next() {
                        Some("ssh-rsa") => "RSA",
                        Some("ssh-ed25519") => "Ed25519",
                        Some(value) if value.starts_with("ecdsa-") => "ECDSA",
                        _ => self.t("私钥", "Private key"),
                    },
                ),
                AuthKind::Interactive => (I::Keyboard, self.t("键盘交互", "Keyboard interactive")),
            };
            let summary = if i.username.is_empty() {
                kind.to_owned()
            } else {
                format!("{}  ·  {kind}", i.username)
            };
            rows = rows.child(
                row()
                    .id(format!("identity-{serial}-{key}"))
                    .role(Role::Button)
                    .aria_label(i.label.clone())
                    .aria_selected(selected)
                    .gap(px(10.))
                    .px_3()
                    .h(px(64.))
                    .flex_shrink_0()
                    .rounded(px(14.))
                    .cursor_pointer()
                    .bg(rgb(SIDE))
                    .border_2()
                    .border_color(if selected { rgb(BLUE) } else { rgba(0) })
                    .hover(|s| s.bg(rgb(RAISED)))
                    .child(
                        row()
                            .size(px(40.))
                            .rounded(px(12.))
                            .bg(rgb(0x064977))
                            .justify_center()
                            .child(termferry_icons::glyph(icon, gpui_kit::rgb(0xffffff), 21.)),
                    )
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(div().truncate().child(i.label.clone()))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(summary),
                            ),
                    )
                    .children(selected.then(|| glyph(I::Check, 17., ACCENT)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Some(q) = this.question_mut(id, serial) {
                            q.selected = (!selected).then(|| key.clone());
                            w.focus(&q.inputs[0].focus_handle(cx), cx);
                            cx.notify();
                        }
                    })),
            );
        }
        let label = if q.keys_only {
            self.t("全部身份", "All identities")
        } else {
            self.t("仅密钥", "Keys only")
        };
        col()
            .gap_3()
            .child(
                row()
                    .child(
                        div().min_w_0().flex_1().child(
                            Input::new(search)
                                .aria_label(self.t("搜索身份或密钥", "Search identities or keys"))
                                .prefix(glyph(I::Search, 16., MUTED))
                                .rounded(px(9.)),
                        ),
                    )
                    .child(
                        button(("key-filter", serial), I::KeyRound, label)
                            .text_size(px(12.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(q) = this.question_mut(id, serial) {
                                    q.keys_only = !q.keys_only;
                                    q.selected = None;
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(rows)
    }

    pub(super) fn add_connection_key(&mut self, w: &mut Window, cx: &mut Cx) {
        self.open(Page::Keys, w, cx);
        if let Some(panel) = &self.panel {
            panel.update(cx, |panel, cx| panel.new_key(w, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn chooser_searches_only_public_labels_and_users() {
        let mut i = Identity {
            label: "Build".into(),
            username: "Alice".into(),
            kind: AuthKind::KeyFile,
            key_path: "hidden-path".into(),
            ..Default::default()
        };
        assert!(matches_identity(&i, "build", true));
        assert!(matches_identity(&i, "ali", true));
        assert!(!matches_identity(&i, "hidden", false));
        i.kind = AuthKind::Password;
        assert!(!matches_identity(&i, "", false));
        i.password = "private-value".into();
        assert!(matches_identity(&i, "", false));
        assert!(!matches_identity(&i, "private", false));
        assert!(!matches_identity(&i, "", true));
    }
}
