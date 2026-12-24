//! The new-tab page and command palette intentionally share one result list.
//! A result is a command or a stable target, never an executable shell string.
use super::*;

#[derive(Clone)]
enum Launch {
    Connect(String),
    Direct(String),
    Focus(EntityId),
    Local,
    Dashboard,
    Browser,
    Page(Page),
    View(View),
}

enum Mark {
    System(String),
    Action(I),
}

struct Suggestion {
    section: &'static str,
    title: String,
    detail: String,
    mark: Mark,
    action: Launch,
}

fn address(h: &Host) -> String {
    let mut value = String::new();
    if !h.username.is_empty() {
        value.push_str(&h.username);
        value.push('@');
    }
    if h.host.contains(':') && h.port != 22 {
        value.push_str(&format!("[{}]", h.host));
    } else {
        value.push_str(&h.host);
    }
    if h.port != 22 {
        value.push_str(&format!(":{}", h.port));
    }
    value
}

fn shortcut(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}

fn keycap(text: &'static str) -> Div {
    row()
        .flex_shrink_0()
        .justify_center()
        .h(px(22.))
        .min_w(px(23.))
        .px(px(6.))
        .rounded(px(6.))
        .bg(rgb(0x303748))
        .text_color(rgb(MUTED))
        .text_size(px(12.))
        .child(text)
}

impl Desktop {
    fn launch_suggestions(&self, cx: &Cx, palette: bool) -> Vec<Suggestion> {
        let input = self.launch.read(cx).value();
        let raw = input.trim();
        let commands_only = raw.starts_with('>');
        let query = raw.trim_start_matches('>').trim().to_lowercase();
        let tokens = query.split_whitespace().collect::<Vec<_>>();
        let matches = |text: &str| {
            let text = text.to_lowercase();
            tokens.iter().all(|part| text.contains(part))
        };
        let mut suggestions = Vec::new();
        let mut commands = Vec::new();
        let mut command =
            |name_zh: &'static str, name_en: &'static str, icon, keys: &str, action| {
                let aliases = match &action {
                    Launch::View(View::Settings) => "settings account synchronization 账户 同步",
                    Launch::Page(Page::KnownHosts) => "known hosts 已知主机 指纹",
                    Launch::Browser => "http https web browser 浏览器 网页",
                    Launch::Dashboard => "monitor monitoring 服务器 监控",
                    Launch::Page(Page::Keys) => "identity identities key 密钥",
                    Launch::Page(Page::Host(None)) => "add server 添加 服务器",
                    Launch::Page(Page::Import) => "config ssh_config",
                    _ => "",
                };
                if matches(&format!("{name_zh} {name_en} {keys} {aliases}")) {
                    commands.push(Suggestion {
                        section: self.t("操作", "Actions"),
                        title: self.t(name_zh, name_en).into(),
                        detail: keys.into(),
                        mark: Mark::Action(icon),
                        action,
                    });
                }
            };
        if palette || commands_only || !query.is_empty() {
            command(
                "新建主机",
                "New host",
                I::Plus,
                "",
                Launch::Page(Page::Host(None)),
            );
            command(
                "仪表盘",
                "Dashboard",
                I::LayoutDashboard,
                "",
                Launch::Dashboard,
            );
            command(
                "新建分组",
                "New group",
                I::FolderPlus,
                "",
                Launch::Page(Page::Group(None)),
            );
            command(
                "导入 SSH 配置",
                "Import SSH Config",
                I::FileUp,
                "",
                Launch::Page(Page::Import),
            );
            command(
                "密钥与身份",
                "Keychain",
                I::KeyRound,
                "",
                Launch::Page(Page::Keys),
            );
            command(
                "命令片段",
                "Snippets",
                I::Braces,
                shortcut("⌘ ⇧ S", "Ctrl Shift S"),
                Launch::Page(Page::Snippets),
            );
            command(
                "端口转发",
                "Port forwarding",
                I::ArrowRightLeft,
                shortcut("⌘ P", "Ctrl Shift P"),
                Launch::Page(Page::Forwards),
            );
            command("浏览器", "Browser", I::Globe, "", Launch::Browser);
            command(
                "主机指纹",
                "Host fingerprints",
                I::ShieldCheck,
                "",
                Launch::Page(Page::KnownHosts),
            );
            command("日志", "Logs", I::Clock, "", Launch::Page(Page::Logs));
            command(
                "文件传输",
                "SFTP",
                I::FolderOpen,
                "",
                Launch::View(View::Files),
            );
            command(
                "设置与同步",
                "Preferences & sync",
                I::Settings,
                shortcut("⌘ ,", "Ctrl Shift ,"),
                Launch::View(View::Settings),
            );
        }
        if !palette
            && !commands_only
            && query.is_empty()
            && !self.records.iter().any(|r| matches!(r.data, Data::Host(_)))
        {
            command(
                "新建主机",
                "New host",
                I::Plus,
                "",
                Launch::Page(Page::Host(None)),
            );
            command(
                "导入 SSH 配置",
                "Import SSH Config",
                I::FileUp,
                "",
                Launch::Page(Page::Import),
            );
        }
        command(
            "本地终端",
            "Local terminal",
            I::SquareTerminal,
            shortcut("⌘ L", "Ctrl Shift L"),
            Launch::Local,
        );
        if commands_only {
            return commands;
        }
        if palette && query.is_empty() {
            // Leave room for session jumps above the fold. All actions are
            // still immediately available using “>” or a matching query.
            let first = commands.len().min(3);
            for mut item in commands.drain(..first) {
                item.section = self.t("快速操作", "Quick actions");
                suggestions.push(item);
            }
        }

        let explicit = raw.starts_with("ssh ") || raw.starts_with("ssh://") || raw.contains('@');
        let quick = |host: Host| Suggestion {
            section: self.t("快速连接", "Quick connect"),
            title: address(&host),
            detail: self.t("通过 SSH 连接", "Connect via SSH").into(),
            mark: Mark::System(String::new()),
            action: Launch::Direct(raw.into()),
        };
        if explicit && let Ok(host) = termferry_model::parse_target(raw) {
            suggestions.push(quick(host));
        }

        let groups: HashMap<_, _> = self
            .records
            .iter()
            .filter_map(|r| {
                if let Data::Group(g) = &r.data {
                    Some((r.id.as_str(), g.label.as_str()))
                } else {
                    None
                }
            })
            .collect();
        let mut hosts: Vec<_> = self
            .records
            .iter()
            .filter_map(|r| {
                let Data::Host(h) = &r.data else { return None };
                let group = h
                    .group_id
                    .as_deref()
                    .and_then(|id| groups.get(id))
                    .copied()
                    .unwrap_or_default();
                let addr = address(h);
                if !query.is_empty()
                    && !matches(&format!(
                        "{} {addr} {group} {}",
                        h.display_name(),
                        h.tags.join(" ")
                    ))
                {
                    return None;
                }
                let detail = if group.is_empty() {
                    addr
                } else {
                    format!("{group}   ·   {addr}")
                };
                Some((r.id.as_str(), h, detail))
            })
            .collect();
        hosts.sort_by_cached_key(|(_, h, _)| h.display_name().to_lowercase());
        let host_item = |section: &'static str, id: &str, h: &Host, detail: &str| Suggestion {
            section,
            title: h.display_name().to_owned(),
            detail: detail.to_owned(),
            mark: Mark::System(self.os_for(h)),
            action: Launch::Connect(id.to_owned()),
        };
        let mut recent = std::collections::HashSet::new();
        for id in &self.recent {
            if let Some((_, h, detail)) = hosts.iter().find(|(key, _, _)| *key == id.as_str())
                && recent.insert(id.as_str())
            {
                suggestions.push(host_item(
                    self.t("最近连接", "Recent connections"),
                    id,
                    h,
                    detail,
                ));
                if recent.len() == 5 {
                    break;
                }
            }
        }
        for (index, view) in self.tab_views().into_iter().enumerate() {
            if let View::Connecting(id) = view
                && let Some(p) = self.attempt(id)
            {
                let title = p.host.display_name().to_owned();
                if matches(&format!("{} {}", title, address(&p.host))) {
                    suggestions.push(Suggestion {
                        section: self.t("已打开的标签页", "Open tabs"),
                        title,
                        detail: if p.error.is_some() {
                            self.t("连接失败", "Connection failed")
                        } else if p.waiting_for_input() {
                            self.t("等待确认", "Needs input")
                        } else {
                            self.t("正在连接", "Connecting")
                        }
                        .to_owned(),
                        mark: Mark::System(self.os_for(&p.host)),
                        action: Launch::View(view),
                    });
                }
                continue;
            }
            let View::Terminal(i) = view else { continue };
            let tab = &self.tabs[i];
            let Some(pane) = tab.panes.get(tab.active) else {
                continue;
            };
            let label = tab.label(self.prefs.zh);
            let (mark, info) = match &pane.remote {
                Some((_, host, _)) => (Mark::System(self.os_for(host)), address(host)),
                None => (Mark::Action(I::SquareTerminal), String::new()),
            };
            if !matches(&format!("{label} {info}")) {
                continue;
            }
            let detail = if index < 9 {
                format!("{} {}", shortcut("⌘", "Ctrl Shift"), index + 1)
            } else {
                self.t("切换标签", "Switch tab").to_owned()
            };
            suggestions.push(Suggestion {
                section: self.t("已打开的标签页", "Open tabs"),
                title: label,
                detail,
                mark,
                action: Launch::Focus(pane.term.entity_id()),
            });
        }
        if query.is_empty() || palette {
            suggestions.append(&mut commands);
        }
        for (id, h, detail) in hosts {
            if !recent.contains(id) {
                suggestions.push(host_item(self.t("主机", "Hosts"), id, h, &detail));
            }
        }
        suggestions.append(&mut commands);
        if suggestions.is_empty()
            && !explicit
            && (raw.contains('.') || raw.contains(':'))
            && let Ok(host) = termferry_model::parse_target(raw)
        {
            suggestions.push(quick(host));
        }
        suggestions
    }

    fn launch_run(&mut self, action: &Launch, w: &mut Window, cx: &mut Cx) {
        if self.launch.read(cx).is_composing() {
            return;
        }
        match action {
            Launch::Connect(id) => self.connect_id(id, Placement::New, w, cx),
            Launch::Direct(raw) => {
                if let Ok(host) = termferry_model::parse_target(raw) {
                    self.start_ssh(String::new(), host, Placement::New, w, cx);
                }
            }
            Launch::Focus(id) => {
                if let Some(index) = self
                    .tabs
                    .iter()
                    .position(|tab| tab.panes.iter().any(|p| p.term.entity_id() == *id))
                {
                    self.select(View::Terminal(index), w, cx);
                }
            }
            Launch::Browser => self.show_browser(w, cx),
            Launch::Dashboard => self.show_dashboard(w, cx),
            Launch::Local => self.spawn_local(Placement::New, w, cx),
            Launch::Page(page) => self.open(page.clone(), w, cx),
            Launch::View(view) => self.select(*view, w, cx),
        }
    }

    pub(super) fn launch_step(&mut self, back: bool, cx: &mut Cx) {
        if self.launch.read(cx).is_composing() {
            return;
        }
        let len = self
            .launch_suggestions(cx, matches!(self.overlay, Overlay::Actions))
            .len();
        if len == 0 {
            return;
        }
        self.launch_index = (self.launch_index.min(len - 1) + if back { len - 1 } else { 1 }) % len;
        self.launch_scroll.scroll_to_item(self.launch_index);
        cx.notify();
    }

    pub(super) fn launch_execute(&mut self, w: &mut Window, cx: &mut Cx) {
        let rows = self.launch_suggestions(cx, matches!(self.overlay, Overlay::Actions));
        if let Some(item) = rows.get(self.launch_index.min(rows.len().saturating_sub(1))) {
            self.launch_run(&item.action, w, cx);
        }
    }

    pub(super) fn launcher(&self, w: &Window, cx: &Cx, palette: bool) -> Div {
        let viewport = w.viewport_size();
        let height = f32::from(viewport.height);
        let compact = palette || f32::from(viewport.width) < 630.;
        let search = row()
            .w_full()
            .flex_shrink_0()
            .h(px(if palette { 48. } else { 54. }))
            .px(px(15.))
            .gap(px(6.))
            .rounded(px(17.))
            .bg(rgb(if palette { RAISED } else { SIDE }))
            .border_1()
            .border_color(rgb(if palette { 0x535763 } else { 0x374052 }))
            .child(glyph(I::Search, 18., MUTED))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.launch).appearance(false).cleanable(true)),
            )
            .when(!compact, |r| r.child(keycap("↑")).child(keycap("↓")))
            .child(keycap("↵"));
        let rows = self.launch_suggestions(cx, palette);
        let selected = self.launch_index.min(rows.len().saturating_sub(1));
        let mut list = col()
            .id("launch-results")
            .w_full()
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.launch_scroll);
        if rows.is_empty() {
            list = list.child(
                col()
                    .items_center()
                    .pt_8()
                    .gap_2()
                    .child(glyph(I::Search, 25., MUTED))
                    .child(self.t("没有匹配项", "No results found"))
                    .child(div().text_sm().text_color(rgb(MUTED)).child(self.t(
                        "输入 ssh user@hostname 快速连接",
                        "Type ssh user@hostname to connect",
                    ))),
            );
        }
        let mut start = 0;
        for (i, item) in rows.iter().enumerate() {
            let first = i == 0 || rows[i - 1].section != item.section;
            let last = rows
                .get(i + 1)
                .is_none_or(|next| next.section != item.section);
            if first {
                start = i
            }
            let selected = i == selected;
            let action = item.action.clone();
            let mark = match &item.mark {
                Mark::System(slug) => termferry_icons::badge(slug, 26.),
                Mark::Action(name) => row()
                    .justify_center()
                    .size(px(26.))
                    .flex_shrink_0()
                    .child(glyph(*name, 18., if selected { ACCENT } else { MUTED })),
            };
            let surface = if selected {
                0x32496c
            } else if (i - start).is_multiple_of(2) {
                if palette { 0x303748 } else { SIDE }
            } else if palette {
                RAISED
            } else {
                0x242a39
            };
            let result = row()
                .id(("launch-item", i))
                .w_full()
                .h(px(if palette { 42. } else { 47. }))
                .flex_shrink_0()
                .px(px(15.))
                .gap(px(12.))
                .when(first, |r| r.rounded_t(px(20.)))
                .when(last, |r| r.rounded_b(px(20.)))
                .bg(rgb(surface))
                .cursor_pointer()
                .when(!selected, |r| r.hover(|s| s.bg(rgb(0x374052))))
                .active(|s| s.bg(rgb(0x365780)))
                .child(mark)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(item.title.clone()),
                )
                .child(
                    div()
                        .max_w(px(if compact { 155. } else { 290. }))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(rgb(if selected { TEXT } else { MUTED }))
                        .child(item.detail.clone()),
                )
                .child(glyph(
                    if selected {
                        I::CornerDownLeft
                    } else {
                        I::ChevronRight
                    },
                    15.,
                    if selected { ACCENT } else { MUTED },
                ))
                .on_click(cx.listener(move |this, _, w, cx| this.launch_run(&action, w, cx)));
            // Keep each header inside its first result so ScrollHandle indices
            // always correspond 1:1 with the keyboard selection.
            list = list.child(
                col()
                    .w_full()
                    .flex_shrink_0()
                    .when(first, |r| {
                        r.child(
                            row()
                                .h(px(38.))
                                .px(px(6.))
                                .text_size(px(13.))
                                .text_color(rgb(MUTED))
                                .font_weight(FontWeight::MEDIUM)
                                .child(item.section),
                        )
                    })
                    .child(result),
            );
        }
        col()
            .w_full()
            .items_center()
            .text_color(rgb(TEXT))
            .when(palette, |el| {
                el.h(px((height - 160.).clamp(210., 520.))).flex_shrink_0()
            })
            .when(!palette, |el| {
                el.h_full()
                    .px_4()
                    .pt(px((height * 0.08).clamp(20., 84.)))
                    .pb_5()
            })
            .child(
                col()
                    .w_full()
                    .max_w(px(720.))
                    .h_full()
                    .min_h_0()
                    .child(search)
                    .child(list),
            )
    }
}
