use super::*;
use termferry_model::{TERMINAL_THEMES, terminal_palette};

fn line(label: &'static str, control: impl IntoElement) -> Div {
    row()
        .w_full()
        .justify_between()
        .min_h(px(24.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .gap(px(16.))
        .child(div().flex_1().min_w_0().line_height(px(20.)).child(label))
        .child(control)
}

pub(super) fn switch(
    cx: &Context<Settings>,
    id: &'static str,
    label: &'static str,
    value: bool,
    change: impl Fn(&mut Settings, &mut Context<Settings>) + 'static,
) -> Stateful<Div> {
    let track = row()
        .id(format!("switch-{id}"))
        .w(px(34.))
        .h(px(14.))
        .rounded_full()
        .flex_shrink_0()
        .group_hover(id, |el| el.bg(rgb(if value { 0x42a7fa } else { 0x67728c })))
        .group_active(id, |el| el.bg(rgb(if value { 0x1468c8 } else { 0x424962 })))
        .with_spring("switch-position", selection(value), |track, t| {
            track.bg(tint(RAISED, 0x2e5e92, t)).child(
                div()
                    .relative()
                    .left(px(14. * t))
                    .rounded_full()
                    .size(px(20.))
                    .flex_shrink_0()
                    .shadow_sm()
                    .bg(tint(MUTED, PRIMARY, t)),
            )
        });
    line(label, track)
        .id(id)
        .group(id)
        .role(gpui_kit::Role::Button)
        .aria_label(format!("{} · {}", label, if value { "✓" } else { "–" }))
        .cursor_pointer()
        .on_click(cx.listener(move |s, _, _, cx| {
            change(s, cx);
            cx.notify()
        }))
}

fn toggle(
    cx: &Context<Settings>,
    id: &'static str,
    label: &'static str,
    value: bool,
    field: fn(&mut Preferences) -> &mut bool,
) -> Stateful<Div> {
    switch(cx, id, label, value, move |s, cx| {
        s.change(cx, |p| *field(p) = !value);
    })
}

#[derive(Clone, Copy)]
enum Edit {
    Font,
    Term,
    Shell,
    Keepalive,
    Scrollback,
}

impl Edit {
    fn value(self, p: &Preferences) -> String {
        match self {
            Self::Font => p.font.clone(),
            Self::Shell => p.shell.clone(),
            Self::Term => p.term.clone(),
            Self::Keepalive => p.keepalive.to_string(),
            Self::Scrollback => p.scrollback.to_string(),
        }
    }

    fn apply(self, p: &mut Preferences, text: &str) -> Option<()> {
        match self {
            Self::Font => {
                p.font = if text.is_empty() {
                    default_font().to_owned()
                } else {
                    text.to_owned()
                }
            }
            Self::Shell => p.shell = text.to_owned(),
            Self::Term
                if !text.is_empty()
                    && text.len() <= 64
                    && text
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_+-.".contains(&c)) =>
            {
                p.term = text.to_owned()
            }
            Self::Term => return None,
            Self::Keepalive => p.keepalive = text.parse::<u64>().ok().filter(|n| *n <= 86400)?,
            Self::Scrollback => {
                p.scrollback = text.parse::<usize>().ok().filter(|n| *n <= 1_000_000)?
            }
        }
        Some(())
    }
}

impl Settings {
    fn change(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Preferences)) -> bool {
        let mut p = self.pref.clone();
        edit(&mut p);
        if p == self.pref {
            return true;
        }
        let result = self
            .store
            .put(&Record::new(RecordData::Preferences(p.clone())));
        if result.is_err() {
            self.update_local(result, cx);
            cx.notify();
            return false;
        }
        self.pref = p;
        self.zh = self.pref.zh;
        self.message = None;
        cx.emit(Event::Changed);
        cx.notify();
        true
    }

    pub(super) fn watch_inputs(&self, w: &mut Window, cx: &mut Context<Self>) {
        for (input, kind) in [
            (&self.font, Edit::Font),
            (&self.shell, Edit::Shell),
            (&self.term, Edit::Term),
            (&self.keepalive, Edit::Keepalive),
            (&self.scrollback, Edit::Scrollback),
        ] {
            cx.subscribe_in(input, w, move |s, field, ev: &InputEvent, w, cx| {
                if !matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. })
                    || field.read(cx).is_composing()
                {
                    return;
                }
                let text = field.read(cx).value();
                let mut next = s.pref.clone();
                if kind.apply(&mut next, text.trim()).is_some() {
                    s.change(cx, |p| *p = next);
                } else {
                    s.show(
                        s.t(
                            "格式或范围不正确，已保留原值。",
                            "Invalid value. The previous setting was kept.",
                        ),
                        true,
                    );
                    cx.notify();
                }
                let normalized = kind.value(&s.pref);
                if normalized.as_str() != &*text {
                    field.update(cx, |state, cx| state.set_value(normalized, w, cx));
                }
            })
            .detach();
        }
        for input in [&self.search, &self.theme_filter, &self.web_filter] {
            cx.subscribe(input, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
        }
    }

    pub(super) fn terminal(&self, cx: &Context<Self>) -> Div {
        let p = &self.pref;
        let behavior = card()
            .child(title(self.t("终端设置", "Terminal settings")))
            .child(toggle(
                cx,
                "reconnect",
                self.t("自动重连", "Automatically reconnect"),
                p.reconnect,
                |p| &mut p.reconnect,
            ))
            .child(toggle(
                cx,
                "confirm-close",
                self.t(
                    "断开会话或退出应用前确认",
                    "Confirm before closing sessions or quitting",
                ),
                p.confirm_close,
                |p| &mut p.confirm_close,
            ))
            .child(toggle(
                cx,
                "copy-select",
                self.t(
                    "选中复制和右键粘贴",
                    "Copy on select and right-click to paste",
                ),
                p.copy_on_select,
                |p| &mut p.copy_on_select,
            ))
            .child(toggle(
                cx,
                "bell",
                self.t("铃声", "Terminal bell"),
                p.bell,
                |p| &mut p.bell,
            ))
            .when(cfg!(target_os = "macos"), |el| {
                el.child(toggle(
                    cx,
                    "meta",
                    self.t("将 Option 用作 Meta 键", "Use Option as Meta"),
                    p.option_as_meta,
                    |p| &mut p.option_as_meta,
                ))
            })
            .child(toggle(
                cx,
                "bright",
                self.t("粗体文字使用亮色", "Use bright colors for bold text"),
                p.bright_bold,
                |p| &mut p.bright_bold,
            ))
            .child(toggle(
                cx,
                "detect",
                self.t("检测操作系统", "Detect operating system"),
                p.detect_os,
                |p| &mut p.detect_os,
            ))
            .child(line(
                self.t("终端类型", "Terminal type"),
                div().w(px(194.)).child(Input::new(&self.term)),
            ));
        let typeface = card().child(Input::new(&self.font)).child(line(
            self.t("字号", "Text size"),
            row()
                .child(button(cx, "decrease", "−", RAISED, |s, _, cx| {
                    s.change(cx, |p| p.font_size = (p.font_size - 1).max(9));
                }))
                .child(
                    div()
                        .w(px(36.))
                        .text_center()
                        .child(p.font_size.to_string()),
                )
                .child(button(cx, "increase", "+", RAISED, |s, _, cx| {
                    s.change(cx, |p| p.font_size = (p.font_size + 1).min(36));
                })),
        ));
        let q = self.theme_filter.read(cx).value().trim().to_lowercase();
        let visible: Vec<_> = TERMINAL_THEMES
            .iter()
            .copied()
            .filter(|(key, label)| key.contains(&q) || label.to_lowercase().contains(&q))
            .collect();
        let mut themes = card()
            .child(
                row()
                    .justify_between()
                    .child(title(self.t("终端主题", "Terminal themes")))
                    .child(caption(format!(
                        "{} / {}",
                        visible.len(),
                        TERMINAL_THEMES.len()
                    ))),
            )
            .child(field(
                self.t("搜索主题", "Search themes"),
                &self.theme_filter,
            ));
        if visible.is_empty() {
            themes = themes.child(caption(self.t("没有匹配的主题", "No matching themes")));
        }
        for pair in visible.chunks(2) {
            let mut grid = row().gap(px(14.));
            for &(name, label) in pair {
                let (bg, fg, cursor) = terminal_palette(name);
                let selected = p.theme == name;
                let preview = column()
                    .gap_0()
                    .p(px(10.))
                    .rounded(px(9.))
                    .bg(gpui_kit::rgb(bg))
                    .font_family(p.font.clone())
                    .text_size(px(f32::from(p.font_size).min(18.)))
                    .text_color(gpui_kit::rgb(fg))
                    .child(div().truncate().child("$ echo $SHELL"))
                    .child(div().truncate().child("/bin/zsh"))
                    .child(
                        row()
                            .gap_1()
                            .child("$")
                            .child(div().w(px(9.)).h(px(16.)).bg(gpui_kit::rgb(cursor))),
                    );
                grid = grid.child(
                    column()
                        .id(format!("theme-{name}"))
                        .flex_1()
                        .gap_2()
                        .rounded(px(10.))
                        .p(px(10.))
                        .cursor_pointer()
                        .hover(move |el| el.bg(rgb(if selected { BG } else { HOVER })))
                        .active(|el| el.bg(rgb(PRESSED)))
                        .child(preview)
                        .child(
                            row()
                                .justify_center()
                                .when(selected, |r| r.child("✓"))
                                .child(div().truncate().child(label)),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.change(cx, |p| p.theme = name.to_owned());
                        }))
                        .with_spring(
                            format!("theme-selection-{name}"),
                            selection(selected),
                            |el, t| {
                                el.bg(tint(CARD, BG, t))
                                    .text_color(tint(TEXT, ACCENT_TEXT, t))
                            },
                        ),
                );
            }
            if pair.len() == 1 {
                grid = grid.child(div().flex_1().px(px(10.)));
            }
            themes = themes.child(grid);
        }
        let advanced = card()
            .child(title(self.t("连接", "Connection")))
            .child(field(
                self.t(
                    "本地终端路径（留空使用系统默认值）",
                    "Local shell path (blank for system default)",
                ),
                &self.shell,
            ))
            .child(line(
                self.t(
                    "保活间隔（秒，0 表示关闭）",
                    "Keepalive interval in seconds (0 disables)",
                ),
                div().w(px(112.)).child(Input::new(&self.keepalive)),
            ))
            .child(line(
                self.t(
                    "滚动缓冲区行数（0–1000000）",
                    "Scrollback lines (0–1000000)",
                ),
                div().w(px(112.)).child(Input::new(&self.scrollback)),
            ));
        section()
            .child(behavior)
            .child(typeface.child(self.preview()))
            .child(themes)
            .child(self.highlight_options(cx))
            .child(advanced)
    }

    fn highlight_options(&self, cx: &Context<Self>) -> Div {
        let p = &self.pref;
        let mut panel = card().child(toggle(
            cx,
            "keywords",
            self.t("关键词高亮", "Keyword highlighting"),
            p.keyword_highlight,
            |p| &mut p.keyword_highlight,
        ));
        if !p.keyword_highlight {
            return panel;
        }
        let mut colors = row().justify_between();
        for (i, &color) in p.highlight_colors.iter().enumerate() {
            colors = colors.child(
                column()
                    .gap_1()
                    .id(("highlight", i))
                    .cursor_pointer()
                    .flex_1()
                    .p(px(4.))
                    .rounded(px(CONTROL_RADIUS))
                    .bg(rgb(if self.highlight == Some(i) { BG } else { CARD }))
                    .hover(|el| el.bg(rgb(HOVER)))
                    .active(|el| el.bg(rgb(PRESSED)))
                    .child(
                        div()
                            .w_full()
                            .h(px(24.))
                            .rounded(px(5.))
                            .bg(gpui_kit::rgb(color)),
                    )
                    .child(
                        caption(["ERROR", "WARN", "OK", "INFO", "DEBUG", "IP / MAC"][i])
                            .text_center()
                            .text_size(px(11.)),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.highlight = if s.highlight == Some(i) {
                            None
                        } else {
                            Some(i)
                        };
                        cx.notify();
                    })),
            );
        }
        panel = panel.child(colors);
        if let Some(i) = self.highlight {
            let mut choices = row().flex_wrap();
            for color in [
                0xff6262, 0xff9373, 0xffc65c, 0xf9ed88, 0x88ea91, 0x49d796, 0x50dedf, 0x70c3ff,
                0x939cff, 0xd39cff, 0xff8fc1, 0xedf2ff,
            ] {
                choices = choices.child(
                    div()
                        .id(("color", color as usize))
                        .size(px(26.))
                        .bg(gpui_kit::rgb(color))
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|el| el.border_2().border_color(rgb(TEXT)))
                        .active(|el| el.border_2().border_color(rgb(PRIMARY)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.change(cx, |p| p.highlight_colors[i] = color);
                            s.highlight = None;
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(choices.child(button(
                cx,
                "color-default",
                self.t("恢复默认", "Reset"),
                RAISED,
                |s, _, cx| {
                    s.change(cx, |p| {
                        p.highlight_colors = Preferences::default().highlight_colors
                    });
                    s.highlight = None;
                },
            )));
        }
        panel
    }
}

fn choice(
    cx: &Context<Settings>,
    id: &'static str,
    label: &'static str,
    active: bool,
    action: impl Fn(&mut Settings, &mut Context<Settings>) + 'static,
) -> impl IntoElement {
    button(
        cx,
        id,
        label,
        if active { RAISED } else { BG },
        move |s, _, cx| action(s, cx),
    )
    .with_spring(format!("choice-{id}"), selection(active), |el, t| {
        el.bg(tint(BG, RAISED, t)).text_color(tint(MUTED, TEXT, t))
    })
}
fn segmented() -> Div {
    row()
        .flex_shrink_0()
        .gap(px(2.))
        .p(px(3.))
        .bg(rgb(BG))
        .rounded(px(10.))
}

impl Settings {
    fn preview(&self) -> Div {
        let p = &self.pref;
        let (bg, fg, cursor) = terminal_palette(&p.theme);
        let size = f32::from(p.font_size);
        column()
            .gap(px(2.))
            .rounded(px(10.))
            .p(px(15.))
            .overflow_hidden()
            .bg(gpui_kit::rgb(bg))
            .text_color(gpui_kit::rgb(fg))
            .font_family(p.font.clone())
            .text_size(px(size))
            .line_height(px(size * 1.35))
            .child(div().truncate().child("$ uname -sm"))
            .child(div().truncate().child("Linux x86_64"))
            .child(
                row().gap(px(size * 0.6)).child("$").child(
                    div()
                        .w(px(size * 0.55))
                        .h(px(size))
                        .bg(gpui_kit::rgb(cursor)),
                ),
            )
    }

    pub(super) fn appearance(&self, cx: &Context<Self>) -> Div {
        let mut themes = segmented();
        for (mode, label) in [
            ("dark", self.t("深色", "Dark")),
            ("light", self.t("浅色", "Light")),
            ("system", self.t("跟随系统", "System")),
        ] {
            themes = themes.child(choice(
                cx,
                mode,
                label,
                self.pref.app_theme == mode,
                move |s, cx| {
                    s.change(cx, |p| p.app_theme = mode.into());
                },
            ));
        }
        let language = segmented()
            .child(choice(cx, "zh", "简体中文", self.zh, |s, cx| {
                s.change(cx, |p| p.zh = true);
            }))
            .child(choice(cx, "en", "English", !self.zh, |s, cx| {
                s.change(cx, |p| p.zh = false);
            }));
        let theme = TERMINAL_THEMES
            .iter()
            .find(|(id, _)| *id == self.pref.theme)
            .map(|(_, label)| *label)
            .unwrap_or("Homebrew");
        let options = card()
            .child(title(self.t("外观与语言", "Appearance & language")))
            .child(line(self.t("应用主题", "Application theme"), themes))
            .child(line(self.t("语言", "Language"), language))
            .child(caption(self.t(
                "偏好设置只保存在当前设备。",
                "Preferences are saved on this device only.",
            )));
        let sample = card()
            .child(
                row()
                    .justify_between()
                    .child(title(self.t("终端预览", "Terminal preview")))
                    .child(button(
                        cx,
                        "edit-terminal",
                        self.t("调整终端", "Edit terminal"),
                        RAISED,
                        |s, w, cx| s.switch(Tab::Terminal, w, cx),
                    )),
            )
            .child(self.preview())
            .child(caption(format!(
                "{}  ·  {}  ·  {} px",
                theme, self.pref.font, self.pref.font_size
            )));
        let reset=card().child(title(self.t("恢复默认值","Reset defaults")))
            .child(caption(self.t("重置应用主题、终端配色、字体和高亮颜色，保留当前语言。","Reset app theme, terminal colors, font and highlights. Your language stays the same.")))
            .child(line(
                self.t("深色 · Homebrew","Dark · Homebrew"),
                button(
                    cx,
                    "reset-colors",
                    self.t("恢复默认外观", "Restore appearance"),
                    RAISED,
                    |s, w, cx| {
                        let default = Preferences::default();
                        if s.change(cx, |p| {
                            p.app_theme = default.app_theme;
                            p.theme = default.theme;
                            p.font = default.font;
                            p.font_size = default.font_size;
                            p.highlight_colors = default.highlight_colors;
                        }) {
                            s.font
                                .update(cx, |f, cx| f.set_value(s.pref.font.clone(), w, cx));
                        }
                    },
                ),
            ));
        section().child(options).child(sample).child(reset)
    }

    pub(super) fn sftp(&self, cx: &Context<Self>) -> Div {
        let options = card()
            .child(title("SFTP"))
            .child(toggle(
                cx,
                "hidden",
                self.t("默认显示隐藏文件", "Show hidden files by default"),
                self.pref.show_hidden,
                |p| &mut p.show_hidden,
            ))
            .child(toggle(
                cx,
                "delete",
                self.t("删除前确认", "Confirm before deleting"),
                self.pref.confirm_delete,
                |p| &mut p.confirm_delete,
            ));
        let mut links = card()
            .child(title(self.t("文件关联", "File associations")))
            .child(caption(self.t(
                "打开本地文件时，根据扩展名预填应用路径。",
                "Prefill the application path when opening local files by extension.",
            )));
        for (key, path) in &self.pref.associations {
            let key = key.clone();
            let app = path.clone();
            let suffix = key.clone();
            links = links.child(
                row()
                    .child(div().w(px(78.)).truncate().child(format!(".{key}")))
                    .child(div().flex_1().truncate().child(path.clone()))
                    .child(button(
                        cx,
                        format!("edit-{key}"),
                        self.t("编辑", "Edit"),
                        RAISED,
                        move |s, w, cx| {
                            s.suffix
                                .update(cx, |e, cx| e.set_value(suffix.clone(), w, cx));
                            s.app.update(cx, |e, cx| {
                                e.set_value(app.clone(), w, cx);
                                e.focus(w, cx);
                            });
                        },
                    ))
                    .child(button(
                        cx,
                        format!("unlink-{key}"),
                        self.t("移除", "Remove"),
                        RAISED,
                        move |s, _, cx| {
                            s.change(cx, |p| {
                                p.associations.remove(&key);
                            });
                        },
                    )),
            );
        }
        links = links.child(
            row()
                .items_end()
                .child(
                    div()
                        .w(px(112.))
                        .child(field(self.t("扩展名", "Extension"), &self.suffix)),
                )
                .child(div().flex_1().min_w_0().child(field(
                    self.t("应用绝对路径", "Absolute app path"),
                    &self.app,
                )))
                .child(button(
                    cx,
                    "associate",
                    self.t("保存", "Save"),
                    PRIMARY,
                    Self::associate,
                )),
        );
        section().child(options).child(links).child(
            card()
                .child(title(self.t("文件操作", "File actions")))
                .child(line(
                    self.t("打开目录", "Open directory"),
                    caption(self.t("双击目录", "Double-click a directory")),
                ))
                .child(line(
                    self.t("传输文件", "Transfer files"),
                    caption(self.t(
                        "双击文件或拖到另一栏",
                        "Double-click or drag to the other pane",
                    )),
                ))
                .child(line(
                    self.t("筛选当前栏", "Filter current pane"),
                    caption(if cfg!(target_os = "macos") {
                        "⌘ F"
                    } else {
                        "Ctrl + Shift + F"
                    }),
                ))
                .child(line(
                    self.t("刷新当前栏", "Refresh current pane"),
                    caption(if cfg!(target_os = "macos") {
                        "⌘ R"
                    } else {
                        "Ctrl + Shift + R"
                    }),
                )),
        )
    }

    fn associate(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let ext = self
            .suffix
            .read(cx)
            .value()
            .trim()
            .trim_start_matches('.')
            .to_lowercase();
        let app = self.app.read(cx).value().trim().to_owned();
        let path = std::path::Path::new(&app);
        let valid = path.is_absolute()
            && (path.is_file()
                || (cfg!(target_os = "macos") && app.ends_with(".app") && path.is_dir()));
        if ext.is_empty()
            || !ext
                .chars()
                .all(|c| c.is_alphanumeric() || "-_+".contains(c))
            || !valid
        {
            self.show(
                self.t(
                    "请输入单个扩展名和本机应用的绝对路径。",
                    "Enter a single extension and an absolute path to an installed application.",
                ),
                true,
            );
            return;
        }
        if self.change(cx, |p| {
            p.associations.insert(ext, app);
        }) {
            self.suffix.update(cx, |e, cx| e.set_value("", w, cx));
            self.app.update(cx, |e, cx| e.set_value("", w, cx));
            self.message = None;
        }
    }

    pub(super) fn logs(&self, cx: &Context<Self>) -> Div {
        let mut panel = card()
            .child(title(self.t("日志", "Logs")))
            .child(toggle(
                cx,
                "log",
                self.t("记录连接事件", "Log connection events"),
                self.pref.logs,
                |p| &mut p.logs,
            ))
            .child(caption(self.t(
                "日志只保存在本机。关闭记录会保留已有日志。",
                "Events stay on this device. Turning logging off keeps existing entries.",
            )));
        let Ok(records) = self.store.list() else {
            return panel.child(
                caption(self.t("读取日志失败", "Could not read events")).text_color(rgb(DANGER)),
            );
        };
        let mut events: Vec<_> = records
            .iter()
            .filter_map(|r| {
                if let RecordData::Log(log) = &r.data {
                    Some(log)
                } else {
                    None
                }
            })
            .collect();
        events.sort_by_key(|l| std::cmp::Reverse(l.at));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let recent = events.iter().filter(|l| l.at >= now - 86400).count();
        panel = panel
            .child(line(
                self.t("本机日志条数", "Local entries"),
                caption(events.len().to_string()),
            ))
            .child(line(
                self.t("过去 24 小时", "Last 24 hours"),
                caption(recent.to_string()),
            ));
        let mut latest = card().child(title(self.t("最近的连接事件", "Recent connections")));
        if events.is_empty() {
            latest = latest.child(caption(self.t(
                "暂无记录。开启记录后，连接事件将在此显示。",
                "Enable logging to see connection events here.",
            )));
        }
        for l in events.iter().take(5) {
            let minutes = (now.saturating_sub(l.at) / 60).max(0);
            let age = match minutes {
                0 => self.t("刚刚", "Just now").to_owned(),
                1..60 => format!("{} {}", minutes, self.t("分钟前", "min ago")),
                60..1440 => format!("{} {}", minutes / 60, self.t("小时前", "h ago")),
                _ => format!("{} {}", minutes / 1440, self.t("天前", "d ago")),
            };
            latest = latest.child(
                row()
                    .child(
                        column()
                            .flex_1()
                            .gap_0()
                            .child(div().truncate().child(l.label.clone()))
                            .child(caption(l.message.clone()).truncate()),
                    )
                    .child(caption(age)),
            );
        }
        section().child(panel).child(latest)
    }

    pub(super) fn shortcuts(&self, cx: &Context<Self>) -> Div {
        let mac = self.shortcut_mac;
        let prefix = if mac { "Cmd" } else { "Ctrl + Shift" };
        let alt = if mac { "Option" } else { "Alt" };
        let mut panel = card()
            .child(line(
                self.t("快捷键", "Shortcuts"),
                segmented()
                    .child(choice(cx, "mac", "macOS", mac, |s, _| {
                        s.shortcut_mac = true
                    }))
                    .child(choice(cx, "pc", "Windows / Linux", !mac, |s, _| {
                        s.shortcut_mac = false
                    })),
            ))
            .child(field(
                self.t("搜索操作或按键", "Search actions or keys"),
                &self.search,
            ));
        let normalize = |text: &str| text.to_lowercase().replace(char::is_whitespace, "");
        let query = normalize(&self.search.read(cx).value());
        let mut found = false;
        for (zh, en, key) in [
            ("命令面板", "Command palette", "K"),
            ("连接管理", "Connections", "J"),
            ("新标签页", "New tab", "T"),
            (
                "连接管理（非终端）",
                "Connections outside terminal",
                "Ctrl+1",
            ),
            ("SFTP（非终端）", "SFTP outside terminal", "Ctrl+2"),
            ("设置（非终端）", "Settings outside terminal", "Ctrl+,"),
            (
                "重新打开最近关闭的会话",
                "Reopen last closed session",
                "Shift + T",
            ),
            ("本地终端", "Local terminal", "L"),
            ("端口转发", "Port forwarding", "P"),
            ("设置", "Settings", ","),
            ("命令片段", "Snippets", "Shift + S"),
            ("SSH 远端文件", "SSH remote files", "Shift + E"),
            ("SSH 资源监控", "SSH resources", "Shift + M"),
            ("切换标签页", "Switch tab", "1–9"),
            ("上一标签页", "Previous tab", "Shift + ["),
            ("下一标签页", "Next tab", "Shift + ]"),
            ("左右分屏", "Split left and right", "D"),
            ("上下分屏", "Split up and down", "Alt + D"),
            ("独显当前分屏", "Zoom active pane", "Shift + Enter"),
            ("上一窗格", "Previous pane", "Alt + ←"),
            ("下一窗格", "Next pane", "Alt + →"),
            (
                "页面搜索、SFTP 筛选或终端查找",
                "Search page, SFTP or terminal",
                "F",
            ),
            ("刷新当前 SFTP 栏", "Refresh current SFTP pane", "R"),
            ("复制", "Copy", "C"),
            ("粘贴", "Paste", "V"),
            ("全选", "Select all", "A"),
            ("清屏", "Clear terminal", "Shift + K"),
            ("关闭标签页", "Close tab", "W"),
            ("退出", "Quit", "Q"),
        ] {
            if mac && key.starts_with("Ctrl+") {
                continue;
            }
            if !mac && matches!(key, "Shift + K" | "Shift + T") {
                continue;
            }
            let key = if mac {
                key
            } else {
                key.trim_start_matches("Shift + ")
            }
            .replace("Alt", alt);
            let chord = if key.starts_with("Ctrl+") {
                key.replace("+", " + ")
            } else {
                format!("{prefix} + {key}")
            };
            if !normalize(&format!("{zh} {en} {chord}")).contains(&query) {
                continue;
            }
            found = true;
            panel = panel.child(line(
                self.t(zh, en),
                row()
                    .gap(px(4.))
                    .flex_shrink_0()
                    .children(chord.split(" + ").map(|key| {
                        div()
                            .bg(rgb(RAISED))
                            .border_b_2()
                            .border_color(rgb(BG))
                            .min_w(px(28.))
                            .text_center()
                            .whitespace_nowrap()
                            .rounded(px(7.))
                            .px_2()
                            .py_1()
                            .text_size(px(12.))
                            .child(key.to_owned())
                    })),
            ));
        }
        if !found {
            panel = panel.child(caption(self.t("没有匹配的快捷键", "No matching shortcuts")));
        }
        panel
    }
}
