//! Device labels are user-editable. Keep a stable identifier visible in
//! both the roster and the confirmation, especially for duplicate names.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Group {
    Current,
    Pending,
    Trusted,
    Revoked,
}

fn group(current: bool, approved: bool, revoked: bool) -> Group {
    if revoked {
        Group::Revoked
    } else if current {
        Group::Current
    } else if approved {
        Group::Trusted
    } else {
        Group::Pending
    }
}

fn platform_name(platform: &str) -> &str {
    match platform {
        "macos" | "darwin" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        _ => platform,
    }
}

fn activity(seconds: Option<i64>) -> String {
    seconds
        .filter(|t| *t > 0)
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d  %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

fn identity(name: &str, platform: &str, arch: &str, version: &str) -> (String, String) {
    let os = platform_name(platform);
    let default_name =
        name.is_empty() || name.eq_ignore_ascii_case(platform) || name.eq_ignore_ascii_case(os);
    let label = if default_name && !os.is_empty() {
        os
    } else {
        name
    };
    let mut details = Vec::new();
    if !default_name && !os.is_empty() {
        details.push(os.to_owned());
    }
    if !arch.is_empty() {
        details.push(
            match arch {
                "aarch64" => "ARM64",
                "x86_64" => "x64",
                _ => arch,
            }
            .to_owned(),
        );
    }
    if !version.is_empty() {
        details.push(format!("v{}", version.trim_start_matches('v')));
    }
    (label.to_owned(), details.join("  ·  "))
}

fn short_id(device: &Device) -> String {
    device.id.chars().take(8).collect()
}

impl Settings {
    pub(super) fn device_summary(&self, d: &Device) -> Div {
        let (name, details) = identity(&d.name, &d.platform, &d.arch, &d.version);
        let badge = if matches!(
            d.platform.as_str(),
            "macos" | "darwin" | "windows" | "linux"
        ) {
            termferry_icons::badge(&d.platform, 40.)
        } else {
            row()
                .size(px(40.))
                .justify_center()
                .rounded(px(11.))
                .flex_shrink_0()
                .bg(rgb(RAISED))
                .child(termferry_icons::glyph(I::MonitorSmartphone, rgb(TEXT), 20.))
        };
        row().flex_1().gap_3().child(badge).child(
            column()
                .flex_1()
                .gap_1()
                .child(
                    row().child(title(name).truncate().min_w_0()).child(
                        caption(format!("#{}", short_id(d)))
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .font_family(default_font()),
                    ),
                )
                .when(!details.is_empty(), |c| {
                    c.child(caption(details).truncate().text_size(px(12.)))
                }),
        )
    }

    fn device_row(&self, d: &Device, state: Group, approve: bool, cx: &Context<Self>) -> Div {
        let mut line = row().gap_4().child(self.device_summary(d)).child(
            column()
                .gap_1()
                .flex_shrink_0()
                .text_right()
                .child(caption(self.t("最近活跃", "Last active")).text_size(px(11.)))
                .child(
                    div()
                        .text_color(rgb(TEXT))
                        .text_size(px(12.))
                        .child(activity(d.last_active)),
                ),
        );
        if matches!(state, Group::Trusted | Group::Pending) {
            let device = d.clone();
            line = line.child(
                row()
                    .id(format!("revoke-{}", d.id))
                    .role(gpui_kit::Role::Button)
                    .aria_label(format!(
                        "{} {} #{}",
                        self.t("撤销", "Revoke"),
                        d.name,
                        short_id(d)
                    ))
                    .flex_shrink_0()
                    .px_3()
                    .h(px(30.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .bg(tint(CARD, DANGER, 0.08))
                    .text_color(rgb(DANGER))
                    .text_size(px(12.))
                    .hover(|s| s.bg(tint(CARD, DANGER, 0.17)))
                    .active(|s| s.bg(tint(CARD, DANGER, 0.25)))
                    .child(self.t("撤销", "Revoke"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.to_confirm = Some(Action::Revoke(device.clone()));
                        cx.notify();
                    })),
            );
        }
        column()
            .gap_3()
            .px_4()
            .py(px(15.))
            .flex_shrink_0()
            .child(line)
            .when(approve && state != Group::Revoked, |el| {
                let mut pairing = row()
                    .gap_2()
                    .child(caption(self.t("配对码", "Pairing code")))
                    .child(code_box(&d.pairing_code).py_1().px_2());
                if state == Group::Pending {
                    let device = d.clone();
                    pairing = pairing.child(div().flex_1()).child(button(
                        cx,
                        format!("approve-{}", d.id),
                        self.t("批准", "Approve"),
                        PRIMARY,
                        move |s, _, _| s.to_confirm = Some(Action::Approve(device.clone())),
                    ));
                }
                el.child(pairing)
            })
    }

    pub(crate) fn devices(&self, status: &Status, cx: &Context<Self>) -> Div {
        let approve = can_approve(status);
        let mut page = section().gap(px(22.)).child(
            row()
                .justify_between()
                .child(title(self.t("登录设备", "Devices")).text_size(px(20.)))
                .child(
                    row()
                        .id("refresh-list")
                        .role(gpui_kit::Role::Button)
                        .aria_label(self.t("刷新设备", "Refresh devices"))
                        .h(px(32.))
                        .px_3()
                        .gap_2()
                        .rounded(px(9.))
                        .bg(rgb(RAISED))
                        .text_size(px(13.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(0x474b59)))
                        .active(|s| s.bg(rgb(PRESSED)))
                        .child(termferry_icons::glyph(I::RefreshCw, rgb(TEXT), 15.))
                        .child(self.t("刷新", "Refresh"))
                        .on_click(cx.listener(|s, _, _, cx| s.fetch_devices(cx))),
                ),
        );
        if self.devices.is_empty() {
            return page.child(
                card()
                    .items_center()
                    .py_8()
                    .child(termferry_icons::glyph(
                        I::MonitorSmartphone,
                        rgb(MUTED),
                        28.,
                    ))
                    .child(caption(self.t(
                        "暂无设备信息，请刷新列表。",
                        "No devices to show. Refresh the list.",
                    ))),
            );
        }
        for state in [
            Group::Current,
            Group::Pending,
            Group::Trusted,
            Group::Revoked,
        ] {
            let rows: Vec<_> = self
                .devices
                .iter()
                .filter(|d| group(d.id == status.device_id, d.approved, d.revoked) == state)
                .collect();
            if rows.is_empty() {
                continue;
            }
            let (label, color) = match state {
                Group::Current => (self.t("当前设备", "This device"), ACCENT_TEXT),
                Group::Pending if approve => (self.t("待批准", "Pending approval"), 0xf8bd7a),
                Group::Pending => (self.t("未就绪", "Not ready"), 0xf8bd7a),
                Group::Trusted => (self.t("已信任", "Trusted"), SUCCESS),
                Group::Revoked => (self.t("已撤销", "Revoked"), MUTED),
            };
            let heading = row()
                .gap_2()
                .child(div().size(px(7.)).rounded_full().bg(rgb(color)))
                .child(title(label).text_size(px(13.)))
                .when(state != Group::Current, |el| {
                    el.child(caption(rows.len().to_string()).text_size(px(12.)))
                });
            let mut list =
                card()
                    .p_0()
                    .gap_0()
                    .rounded(px(13.))
                    .when(state == Group::Current, |c| {
                        c.bg(tint(CARD, ACCENT_TEXT, 0.045))
                            .border_1()
                            .border_color(tint(CARD, ACCENT_TEXT, 0.32))
                    });
            for (i, d) in rows.into_iter().enumerate() {
                if i > 0 {
                    list = list.child(div().mx_4().h(px(1.)).bg(rgb(RAISED)));
                }
                list = list.child(self.device_row(d, state, approve, cx));
            }
            page = page.child(column().gap(px(10.)).child(heading).child(list));
        }
        page.child(row().items_start()
            .child(termferry_icons::glyph(I::Info,rgb(MUTED),16.))
            .child(caption(if approve {
                self.t("批准前请在两台设备上核对完整配对码。","Compare the full pairing codes on both devices before approving.")
            }else{
                self.t("新设备授权请在网页版「登录设备」管理。请撤销不再使用或无法识别的设备。",
                    "Manage approvals in Devices on the web. Revoke access for unused or unfamiliar devices.")
            }).text_size(px(12.)).flex_1()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revoked_takes_precedence_and_current_is_separate() {
        assert_eq!(group(true, true, true), Group::Revoked);
        assert_eq!(group(true, true, false), Group::Current);
        assert_eq!(group(false, true, false), Group::Trusted);
        assert_eq!(group(false, false, false), Group::Pending);
    }
    #[test]
    fn preserve_custom_names_and_omit_missing_metadata() {
        assert_eq!(
            identity("macos", "macos", "aarch64", "1.0"),
            ("macOS".into(), "ARM64  ·  v1.0".into())
        );
        assert_eq!(
            identity("Studio", "windows", "x86_64", ""),
            ("Studio".into(), "Windows  ·  x64".into())
        );
        assert_eq!(identity("Desk", "", "", ""), ("Desk".into(), String::new()));
        assert_eq!(activity(None), "—");
        assert_eq!(activity(Some(i64::MAX)), "—");
    }
}
