//! Read-only terminal companion. Only a user click can open the full browser
//! or copy text. A terminal report is data for SFTP, never a shell command.
use super::*;
use tokio::sync::watch;
use tokio_util::task::AbortOnDropHandle;

pub struct OpenInSftp(pub String);
impl EventEmitter<OpenInSftp> for Directory {}

pub(crate) fn valid_path(path: &str) -> bool {
    path.starts_with('/') && !path.chars().any(char::is_control)
}

// Resolve relative input against the path when editing started, even if
// another OSC report arrives before Enter.
fn typed_path(base: &str, value: &str) -> Option<String> {
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    Some(if value == "~" {
        ".".into()
    } else if let Some(child) = value.strip_prefix("~/") {
        format!("./{child}")
    } else if value.starts_with('/') {
        value.to_owned()
    } else {
        format!("{}/{}", base.trim_end_matches('/'), value)
    })
}

fn reported_path(path: &str) -> Option<String> {
    if path == "~" || path.starts_with("~/") {
        typed_path("/", path)
    } else {
        valid_path(path).then(|| path.to_owned())
    }
}

struct Route {
    cwd: Option<String>,
    follow: bool,
    target: String,
    serial: usize,
}

impl Route {
    fn new(cwd: Option<String>) -> Self {
        let cwd = cwd.as_deref().and_then(reported_path);
        let target = cwd.clone().unwrap_or_else(|| ".".into());
        Self {
            cwd,
            follow: true,
            target,
            serial: 0,
        }
    }

    fn report(&mut self, path: &str) -> bool {
        let Some(path) = reported_path(path) else {
            return false;
        };
        if self.cwd.as_ref() == Some(&path) {
            return false;
        }
        self.cwd = Some(path);
        self.follow
    }

    fn toggle(&mut self) -> bool {
        self.follow = !self.follow;
        self.follow && self.cwd.is_some()
    }

    fn request(&mut self, path: String) -> (usize, String) {
        self.serial += 1;
        self.target.clone_from(&path);
        (self.serial, path)
    }
}

enum Content {
    Loading,
    Ready(Listing, Vec<usize>),
    Failed,
}

// One worker per sidebar, bound to exactly one authenticated transport. A
// burst of cwd reports only queues the latest path behind the in-flight read.
async fn browse(
    session: Session,
    mut requests: watch::Receiver<(usize, String)>,
    results: mpsc::Sender<(usize, Content)>,
) {
    let mut channel = None;
    while requests.changed().await.is_ok() {
        let (serial, path) = requests.borrow_and_update().clone();
        let read = async {
            let sftp = match channel.as_mut() {
                Some(sftp) => sftp,
                None => channel.insert(session.sftp().await?),
            };
            fs::list(Some(sftp), path).await
        };
        let content = match tokio::time::timeout(Duration::from_secs(30), read).await {
            Ok(Ok(listing)) if valid_path(&listing.path) => {
                // Compute the visible index once off the UI thread. Terminal
                // output can invalidate the parent view dozens of times a second.
                let visible = listing
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| !entry.hidden)
                    .map(|(i, _)| i)
                    .collect();
                Content::Ready(listing, visible)
            }
            _ => {
                // A timed-out request may have left a directory handle open.
                channel = None;
                Content::Failed
            }
        };
        if results.send((serial, content)).await.is_err() {
            break;
        }
    }
}

pub struct Directory {
    zh: bool,
    wide: bool,
    route: Route,
    content: Content,
    requests: watch::Sender<(usize, String)>,
    _worker: AbortOnDropHandle<()>,
    field: Entity<InputState>,
    terminal_focus: FocusHandle,
    editing: Option<String>,
    help: bool,
    hidden: bool,
    copied: Option<Task<()>>,
}

impl Directory {
    pub fn new(
        session: Session,
        zh: bool,
        initial_cwd: Option<String>,
        terminal_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&field, window, |this, field, event: &InputEvent, w, cx| {
            let field = field.read(cx);
            if let Some(base) = &this.editing
                && matches!(event, InputEvent::PressEnter { .. })
                && !field.is_composing()
                && let Some(path) = typed_path(base, &field.value())
            {
                this.navigate(path, cx);
                w.focus(&this.terminal_focus, cx);
            }
        })
        .detach();
        let mut route = Route::new(initial_cwd);
        let (requests, rx) = watch::channel((0, String::new()));
        let (tx, mut results) = mpsc::channel(1);
        let worker = AbortOnDropHandle::new(tokio::spawn(browse(session, rx, tx)));
        requests.send_replace(route.request(route.target.clone()));
        cx.spawn(async move |this, cx| {
            while let Some((serial, content)) = results.recv().await {
                if this
                    .update(cx, |this, cx| {
                        if this.route.serial == serial {
                            this.content = content;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            zh,
            wide: false,
            route,
            field,
            terminal_focus,
            requests,
            content: Content::Loading,
            _worker: worker,
            editing: None,
            help: false,
            hidden: false,
            copied: None,
        }
    }

    pub fn wide(&self) -> bool {
        self.wide
    }
    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        self.wide = wide;
        cx.notify();
    }

    pub fn report_cwd(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.route.report(path) {
            self.load(self.route.cwd.clone().unwrap(), cx);
        }
    }

    fn tr(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.zh { zh } else { en }
    }

    fn path(&self) -> &str {
        match &self.content {
            Content::Ready(listing, _) => &listing.path,
            _ => &self.route.target,
        }
    }

    fn load(&mut self, path: String, cx: &mut Context<Self>) {
        self.content = Content::Loading;
        self.requests.send_replace(self.route.request(path));
        cx.notify();
    }

    fn navigate(&mut self, path: String, cx: &mut Context<Self>) {
        self.editing = None;
        self.route.follow = false;
        self.load(path, cx);
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let follow = self.route.follow;
        let up = tool("up", I::ArrowUp, self.tr("上一级", "Parent folder"), true);
        let up = if valid_path(self.path()) && self.path() != "/" {
            up.on_click(cx.listener(|this, _, _, cx| {
                this.navigate(Side::Remote.parent(this.path().trim_end_matches('/')), cx)
            }))
        } else {
            button_base("up", I::ArrowUp, "", MUTED).opacity(0.5)
        };
        row()
            .flex_shrink_0()
            .gap_0()
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.tr("远端文件", "Remote files")),
            )
            .child(
                row()
                    .id("follow")
                    .role(Role::Button)
                    .aria_label(if follow {
                        self.tr("暂停跟随终端", "Pause following")
                    } else {
                        self.tr("跟随终端", "Follow terminal")
                    })
                    .px_2()
                    .h(px(32.))
                    .gap(px(6.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(RAISED)))
                    .text_size(px(12.))
                    .text_color(rgb(if follow { TEXT } else { MUTED }))
                    .child(self.tr("跟随终端", "Follow"))
                    .child(
                        row()
                            .w(px(26.))
                            .h(px(16.))
                            .p(px(2.))
                            .rounded_full()
                            .bg(rgb(if follow { PRIMARY } else { RAISED }))
                            .when(follow, |el| el.justify_end())
                            .child(div().size(px(12.)).rounded_full().bg(rgb(0xfdfdff))),
                    )
                    .tooltip(hint(
                        self.tr("跟随终端工作目录", "Follow terminal working directory"),
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.route.toggle()
                            && let Some(path) = this.route.cwd.clone()
                        {
                            this.load(path, cx);
                        }
                        cx.notify();
                    })),
            )
            .child(up)
            .child(
                tool("refresh", I::RefreshCw, self.tr("刷新", "Refresh"), true)
                    .on_click(cx.listener(|this, _, _, cx| this.load(this.path().into(), cx))),
            )
    }

    fn address(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.editing.is_some() {
            return div()
                .id("edit")
                .flex_shrink_0()
                .child(Input::new(&self.field).rounded(px(8.)))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.editing = None;
                    cx.notify();
                }))
                .capture_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                    if e.keystroke.key == "escape" && !this.field.read(cx).is_composing() {
                        this.editing = None;
                        w.focus(&this.terminal_focus, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .into_any_element();
        }
        let path = self.path();
        row()
            .id("address")
            .role(Role::Button)
            .aria_label(format!("{} · {path}", self.tr("编辑路径", "Edit path")))
            .flex_shrink_0()
            .px_2()
            .h(px(32.))
            .rounded(px(9.))
            .cursor_pointer()
            .bg(rgb(BG))
            .hover(|s| s.bg(rgb(RAISED)))
            .child(icons::folder(17.))
            .child(
                div()
                    .truncate()
                    .flex_1()
                    .child(if path == "." { "~" } else { path }.to_owned()),
            )
            .child(tinted(I::Pencil, MUTED, 13.))
            .tooltip(hint(format!(
                "{} · {path}",
                self.tr("编辑路径", "Edit path")
            )))
            .on_click(cx.listener(|this, _, w, cx| {
                let path = this.path().to_owned();
                this.editing = Some(path.clone());
                this.field.update(cx, |field, cx| {
                    field.set_value(path, w, cx);
                    field.focus(w, cx);
                    field.select_all(w, cx);
                });
                cx.notify();
            }))
            .into_any_element()
    }

    fn entry(&self, i: usize, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Content::Ready(listing, visible) = &self.content else {
            return div().into_any_element();
        };
        let Some(index) = (if self.hidden {
            Some(i)
        } else {
            visible.get(i).copied()
        }) else {
            return div().into_any_element();
        };
        let Some(entry) = listing.entries.get(index) else {
            return div().into_any_element();
        };
        let Ok(path) = Side::Remote.join(&listing.path, &entry.name) else {
            return div().into_any_element();
        };
        let serial = self.route.serial;
        let folder = entry.meta.kind == Kind::Dir;
        let (action, label) = if folder {
            (I::ChevronRight, self.tr("打开目录", "Open folder"))
        } else {
            (I::Copy, self.tr("复制路径", "Copy path"))
        };
        let meta = entry.meta;
        let mode = permissions(meta.kind, meta.mode, entry.marker);
        let timestamp = modified(meta.modified);
        let kind = kind_name(entry, self.zh);
        let amount = if meta.kind == Kind::File {
            size(meta.size)
        } else {
            "—".into()
        };
        let detail = if self.wide {
            mode.clone()
        } else {
            format!("{mode}   ·   {timestamp}")
        };
        row()
            .id(("file", index))
            .w_full()
            .h(px(ROW_HEIGHT))
            .px_2()
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(RAISED)))
            .active(|s| s.bg(rgb(SELECTED)))
            .tooltip(hint(format!(
                "{label} · {path} · {mode} · {timestamp} · {kind}"
            )))
            .child(icons::entry(&entry.name, meta.kind, w, cx))
            .child(name_cell(entry.name.clone(), detail))
            .when(self.wide, |r| {
                r.child(detail_cell(date_width(false), timestamp, MUTED))
            })
            .child(detail_cell(
                if self.wide { SIZE_WIDTH } else { 72. },
                amount,
                MUTED,
            ))
            .when(self.wide, |r| r.child(detail_cell(KIND_WIDTH, kind, MUTED)))
            .child(tinted(action, MUTED, 13.))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.route.serial != serial {
                    return;
                }
                if folder {
                    this.navigate(path.clone(), cx);
                } else {
                    this.copy(path.clone(), cx);
                }
            }))
            .into_any_element()
    }

    fn browser(&self, cx: &mut Context<Self>) -> AnyElement {
        let (icon, label) = match &self.content {
            Content::Loading => (I::LoaderCircle, self.tr("读取中…", "Loading…")),
            Content::Failed => (
                I::TriangleAlert,
                self.tr("无法通过 SFTP 读取目录", "Cannot list folder over SFTP"),
            ),
            Content::Ready(listing, visible) => {
                let count = if self.hidden {
                    listing.entries.len()
                } else {
                    visible.len()
                };
                if count > 0 {
                    return uniform_list(
                        ("sidebar-entries", self.route.serial),
                        count,
                        cx.processor(move |this, range: Range<usize>, w, cx| {
                            range.map(|i| this.entry(i, w, cx)).collect()
                        }),
                    )
                    .size_full()
                    .into_any_element();
                }
                (
                    I::FolderOpen,
                    if listing.skipped != 0 {
                        self.tr("含无法显示的文件名", "Some names are unsupported")
                    } else if listing.entries.is_empty() {
                        self.tr("空目录", "Empty folder")
                    } else {
                        self.tr("仅含隐藏项", "Only hidden items")
                    },
                )
            }
        };
        col()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .child(tinted(icon, MUTED, 21.))
            .child(muted().child(label))
            .when(matches!(self.content, Content::Failed), |el| {
                el.child(
                    row()
                        .child(
                            btn("retry", I::RefreshCw, self.tr("重试", "Retry")).on_click(
                                cx.listener(|this, _, _, cx| this.load(this.path().into(), cx)),
                            ),
                        )
                        .child(
                            btn("home", I::House, self.tr("主目录", "Home")).on_click(
                                cx.listener(|this, _, _, cx| this.navigate(".".into(), cx)),
                            ),
                        ),
                )
            })
            .into_any_element()
    }

    fn help_panel(&self, cx: &mut Context<Self>) -> Div {
        col().flex_shrink_0().bg(rgb(BG)).rounded(px(10.)).p_3().gap_2()
            .text_size(px(12.)).text_color(rgb(MUTED))
            .child(self.tr(
                "自动识别常见的 user@host:路径 提示符。自定义提示符可用 OSC 7。选择当前 Shell，复制并检查命令后在远端运行。仅对当前 Shell 生效，手动浏览会暂停跟随。",
                "Custom prompt? Enable OSC 7 for precise tracking. Copy the command for your shell, review it and run it remotely. It lasts for this shell only. Browsing pauses follow.",
            ))
            .child(row()
                .child(btn("bash", I::Copy, "Bash")
                    .on_click(cx.listener(|this, _, _, cx| this.copy(hook(false), cx))))
                .child(btn("zsh", I::Copy, "Zsh")
                    .on_click(cx.listener(|this, _, _, cx| this.copy(hook(true), cx)))))
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let status = if self.copied.is_some() {
            self.tr("已复制", "Copied").to_owned()
        } else if self.route.follow && self.route.cwd.is_none() {
            self.tr("等待终端报告目录", "Waiting for OSC 7").to_owned()
        } else if !self.route.follow {
            self.tr("跟随已暂停", "Follow paused").to_owned()
        } else if let Content::Ready(listing, visible) = &self.content {
            let count = if self.hidden {
                listing.entries.len()
            } else {
                visible.len()
            };
            if self.zh {
                format!("{count} 项")
            } else {
                format!("{count} items")
            }
        } else {
            String::new()
        };
        let hidden = if self.hidden {
            self.tr("不显示隐藏项", "Hide hidden files")
        } else {
            self.tr("显示隐藏项", "Show hidden files")
        };
        row()
            .flex_shrink_0()
            .gap_0()
            .child(
                muted()
                    .flex_1()
                    .when(self.copied.is_some(), |el| el.text_color(rgb(OK)))
                    .child(status),
            )
            .child(
                tool("hidden", I::Eye, hidden, true)
                    .when(self.hidden, |el| el.bg(rgb(SELECTED)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.hidden = !this.hidden;
                        cx.notify();
                    })),
            )
            .child(
                tool(
                    "help",
                    I::Info,
                    self.tr("如何同步", "How to follow"),
                    self.route.cwd.is_some(),
                )
                .when(self.help, |el| el.bg(rgb(SELECTED)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.help = !this.help;
                    cx.notify();
                })),
            )
            .when(matches!(self.content, Content::Ready(..)), |el| {
                el.child(
                    btn("sftp", I::ExternalLink, "SFTP")
                        .tooltip(hint(
                            self.tr("在 SFTP 中打开此目录", "Open this folder in SFTP"),
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Content::Ready(listing, _) = &this.content {
                                cx.emit(OpenInSftp(listing.path.clone()));
                            }
                        })),
                )
            })
    }
}

impl Render for Directory {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        col()
            .size_full()
            .overflow_hidden()
            .p_2()
            .gap_2()
            .bg(rgb(PANEL))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .when(self.wide, |d| {
                d.child(
                    row()
                        .child(div().w(px(300.)).child(self.header(cx)))
                        .child(div().min_w_0().flex_1().child(self.address(cx))),
                )
            })
            .when(!self.wide, |d| {
                d.child(self.header(cx)).child(self.address(cx))
            })
            .child(col().flex_1().overflow_hidden().child(self.browser(cx)))
            .when(self.help, |el| {
                el.child(enter("follow-help", self.help_panel(cx)))
            })
            .child(self.footer(cx))
    }
}

// Only the two fixed snippets below can reach the clipboard through Help.
// Encode UTF-8 bytes before emitting a single OSC, so a name cannot inject
// terminal escapes. Preserve the last command's exit status for the prompt.
fn hook(zsh: bool) -> String {
    let common = r#"__termferry_cwd() { local rc=$? LC_ALL=C rest="$PWD" c='' hex='' uri=''; while [[ -n $rest ]]; do c=${rest%"${rest#?}"}; rest=${rest#?}; case $c in [a-zA-Z0-9/._~-]) uri+="$c";; *) printf -v hex '%02X' "'$c"; uri+="%${hex: -2}";; esac; done; printf '\033]7;file://%s\007' "$uri"; "#;
    let install = if zsh {
        "}; autoload -Uz add-zsh-hook && add-zsh-hook precmd __termferry_cwd"
    } else {
        r#"return "$rc"; }; [[ ${PROMPT_COMMAND[0]-} == *__termferry_cwd* ]] || PROMPT_COMMAND[0]="${PROMPT_COMMAND[0]-}"$'\n__termferry_cwd'"#
    };
    format!("{common}{install}")
}

#[cfg(test)]
mod tests {
    use super::{Route, hook, watch};

    #[test]
    fn only_use_absolute_terminal_paths_and_fall_back_to_home() {
        for invalid in ["", "file:///tmp", "../tmp", "/tmp\x1b", "/a\n", "/a\0"] {
            let mut route = Route::new(Some(invalid.into()));
            assert!(route.follow);
            assert_eq!(route.target, ".");
            assert!(!route.report(invalid));
            assert!(route.cwd.is_none());
        }
        assert_eq!(Route::new(Some("/文 档/100%".into())).target, "/文 档/100%");
    }

    #[test]
    fn typed_paths_use_remote_separators_and_keep_spaces() {
        assert_eq!(Route::new(Some("~/work".into())).target, "./work");
        let mut route = Route::new(Some("/home".into()));
        assert!(route.report("~"));
        assert_eq!(route.cwd.as_deref(), Some("."));
        use super::typed_path;
        assert_eq!(typed_path("/", "first").as_deref(), Some("/first"));
        assert_eq!(
            typed_path("/home/me", "../your files ").as_deref(),
            Some("/home/me/../your files ")
        );
        assert_eq!(typed_path("/tmp", "~/docs").as_deref(), Some("./docs"));
        assert_eq!(typed_path("/tmp", "/srv").as_deref(), Some("/srv"));
        assert_eq!(typed_path("/", "a\nb"), None);
    }

    #[test]
    fn pause_remembers_latest_directory_without_navigating() {
        let mut route = Route::new(None);
        assert!(route.report("/a"));
        assert!(!route.report("/a"));
        assert!(!route.toggle());
        assert!(!route.report("/b"));
        assert!(!route.report("/c"));
        assert!(route.toggle());
        assert_eq!(route.cwd.as_deref(), Some("/c"));
    }

    #[test]
    fn latest_request_wins_even_after_returning_to_same_directory() {
        let mut route = Route::new(None);
        let (tx, mut rx) = watch::channel(route.request(".".into()));
        let first = route.request("/a".into());
        tx.send_replace(first.clone());
        tx.send_replace(route.request("/b".into()));
        tx.send_replace(route.request("/a".into()));
        let latest = rx.borrow_and_update().clone();
        assert_eq!(first.1, latest.1);
        assert_ne!(first.0, route.serial);
        assert_eq!(latest.0, route.serial);
    }

    #[cfg(unix)]
    #[test]
    fn shell_reports_encode_utf8_and_preserve_prompt_hooks() {
        use std::process::Command;
        for (exe, args, init, emit) in [
            (
                "bash",
                &["--noprofile", "--norc"][..],
                r#"PROMPT_COMMAND="printf kept""#,
                r#"eval "$PROMPT_COMMAND""#,
            ),
            (
                "zsh",
                &["-f"][..],
                "function previous() { printf kept; }; precmd_functions=(previous)",
                r#"for f in $precmd_functions;do "$f"; done"#,
            ),
        ] {
            let script = format!("{init}\n{}\nPWD='/中文 40%'\n{emit}", hook(exe == "zsh"));
            let result = Command::new(exe)
                .args(args)
                .args(["-c", &script])
                .env_clear()
                .output();
            if result
                .as_ref()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                continue;
            }
            let out = result.unwrap();
            assert!(out.status.success());
            assert_eq!(
                out.stdout, b"kept\x1b]7;file:///%E4%B8%AD%E6%96%87%2040%25\x07",
                "{exe}"
            );
        }
    }

    #[test]
    fn snippets_do_not_submit_or_interpolate_remote_data() {
        for zsh in [false, true] {
            let script = hook(zsh);
            assert!(!script.chars().any(char::is_control));
            assert!(script.contains(r"\033]7;file://%s\007"));
            assert_eq!(script.contains("add-zsh-hook"), zsh);
            assert_eq!(script.contains("PROMPT_COMMAND"), !zsh);
        }
    }
}
