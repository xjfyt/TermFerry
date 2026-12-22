#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use gpui_kit::{
    assets::IconName as I,
    component::{
        self, Theme, ThemeMode,
        input::{Input, InputEvent, InputState},
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{collections::HashMap, time::Duration};
use termferry_files::Files;
use termferry_forms::{Page, Panel};
use termferry_model::{Host, Record, RecordData as Data};
use termferry_settings::Settings;
use termferry_ssh as ssh;
use termferry_terminal::Terminal;
use termferry_vault::Store;
use tokio::task::JoinHandle;

mod chrome;
mod closing;
mod connect;
mod dashboard;
mod hosts;
mod launcher;
mod tools;
use chrome::{Closed, Menu};
use tools::Tool;
mod monitor;
mod motion;
mod session_panel;
mod shell;
use motion::{enter, glyph};
mod workspace;
use connect::Pending;
use workspace::{Placement, Workspace};

const BG: u32 = 0x1c2031;
const SIDE: u32 = 0x282c3e;
const RAISED: u32 = 0x3c4256;
const MUTED: u32 = 0x999eb1;
const TEXT: u32 = 0xffffff;
const BLUE: u32 = 0x2196f3;
const ACCENT: u32 = 0x84b7ff;
const MINT: u32 = 0x83ddc1;
const AMBER: u32 = 0xf8bd7a;

type Cx<'a> = Context<'a, Desktop>;
type Field = Entity<InputState>;

fn row() -> Div {
    div().flex().items_center().gap_2()
}
fn col() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}
fn icon(name: I) -> impl IntoElement {
    glyph(name, 16., TEXT)
}
fn button(id: impl Into<ElementId>, name: I, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    row()
        .id(id)
        .flex_shrink_0()
        .h(px(31.))
        .rounded(px(10.))
        .px(px(9.))
        .cursor_pointer()
        .hover(|s| s.bg(rgba(0xffffff12)))
        .active(|s| s.bg(rgba(0xffffff21)).relative().top(px(1.)).opacity(0.85))
        .child(icon(name))
        .when(!label.is_empty(), |el| el.child(label))
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    Vault,
    Launcher,
    Files,
    Settings,
    Terminal(usize),
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Hosts,
    Dashboard,
    Keys,
    Forwards,
    Snippets,
    Known,
    Logs,
    Import,
}

enum Overlay {
    None,
    Actions,

    Error(String),
}

struct Desktop {
    store: Store,
    sync: JoinHandle<()>,
    revision: u64,
    credentials_epoch: u64,
    records: Vec<Record>,
    prefs: termferry_settings::Preferences,
    view: View,
    side: Side,
    dashboard: dashboard::Dashboard,
    files: Entity<Files>,
    settings: Option<(AnyWindowHandle, WeakEntity<Settings>)>,
    opening_settings: bool,
    panel: Option<Entity<Panel>>,
    overlay: Overlay,
    closing: Option<closing::Dialog>,
    search: Field,
    host_menu: Option<hosts::HostMenu>,
    host_option: Option<usize>,
    host_options_scroll: ScrollHandle,
    host_scroll: ScrollHandle,
    recent: Vec<String>,
    recent_sort: bool,
    launch: Field,
    launch_index: usize,
    launch_scroll: ScrollHandle,
    return_view: View,
    tab_scroll: ScrollHandle,
    tab_menu: Option<Menu>,
    renaming: Option<usize>,
    rename: Field,
    closed: Vec<Closed>,
    tool: Option<Tool>,
    session_panel: Option<session_panel::SessionPanel>,
    snippet_filter: Field,
    pane_preview: Option<bool>,
    zoomed: bool,
    session_title: String,
    press: Option<(Point<Pixels>, usize)>,
    selected: Option<usize>,
    group: Option<String>,
    tag: Option<String>,
    list: bool,
    descending: bool,
    tabs: Vec<Workspace>,
    last_tab: usize,
    find: Field,

    no_match: bool,
    pending: Option<Pending>,
    pool: ssh::SessionPool,
    tunnels: HashMap<String, ssh::Tunnel>,
    root: FocusHandle,
    sync_label: (String, u32),
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.sync.abort();
    }
}

fn tr(zh: bool, chinese: &'static str, english: &'static str) -> &'static str {
    if zh { chinese } else { english }
}

impl Desktop {
    fn t(&self, chinese: &'static str, english: &'static str) -> &'static str {
        tr(self.prefs.zh, chinese, english)
    }

    fn new(store: Store, window: &mut Window, cx: &mut Cx) -> Self {
        let prefs = termferry_settings::prefs(&store);
        apply_appearance(&prefs.app_theme, window.appearance(), cx);
        let weak = cx.weak_entity();
        window
            .observe_window_appearance(move |w, cx| {
                if let Some(desktop) = weak.upgrade()
                    && desktop.read(cx).prefs.app_theme == "system"
                {
                    apply_appearance("system", w.appearance(), cx);
                }
            })
            .detach();
        component::set_locale(if prefs.zh { "zh-CN" } else { "en" });
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(
                prefs.zh,
                "搜索主机或输入 ssh user@hostname…",
                "Find a host or ssh user@hostname…",
            ))
        });
        let launch = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(
                prefs.zh,
                "搜索主机或标签页",
                "Search hosts or tabs",
            ))
        });
        let snippet_filter = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(prefs.zh, "搜索片段", "Search snippets"))
        });
        let rename = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(
            &rename,
            window,
            |this, _, ev: &InputEvent, w, cx| match ev {
                InputEvent::PressEnter { .. } if !this.rename.read(cx).is_composing() => {
                    this.finish_rename(true, w, cx)
                }
                InputEvent::Blur => this.finish_rename(false, w, cx),
                _ => {}
            },
        )
        .detach();
        cx.subscribe_in(
            &launch,
            window,
            |this, _, ev: &InputEvent, w, cx| match ev {
                InputEvent::Change => {
                    this.launch_index = 0;
                    this.launch_scroll.set_offset(Default::default());
                    cx.notify()
                }
                InputEvent::PressEnter { .. }
                    if !this.launch.read(cx).is_composing() && this.pending.is_none() =>
                {
                    this.launch_execute(w, cx)
                }
                _ => {}
            },
        )
        .detach();
        cx.subscribe(&snippet_filter, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify()
            }
        })
        .detach();
        let find = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(
                prefs.zh,
                "查找终端内容…",
                "Find in terminal…",
            ))
        });
        cx.subscribe_in(
            &search,
            window,
            |this, _, ev: &InputEvent, w, cx| match ev {
                InputEvent::Change => {
                    this.selected = None;
                    this.host_scroll.set_offset(Default::default());
                    cx.notify()
                }
                InputEvent::PressEnter { .. } => this.launch_selection(w, cx),
                _ => {}
            },
        )
        .detach();
        cx.subscribe_in(&find, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::PressEnter { shift, .. } => this.find_next(*shift, cx),
            InputEvent::Change => {
                this.no_match = false;
                cx.notify()
            }
            _ => {}
        })
        .detach();
        let files = cx.new(|cx| Files::new(store.clone(), prefs.zh, window, cx));
        files.update(cx, |files, cx| files.apply_preferences(&prefs, cx));
        cx.subscribe_in(
            &files,
            window,
            |this, _, ev: &termferry_files::Event, w, cx| {
                let termferry_files::Event::Connect(id) = ev;
                this.connect_id(id, Placement::Files, w, cx);
            },
        )
        .detach();
        let me = cx.weak_entity();
        window.on_window_should_close(cx, move |w, cx| {
            me.update(cx, |this, cx| this.ask_quit(w, cx))
                .unwrap_or(true)
        });
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(225))
                    .await;
                if !matches!(
                    cx.update(|w, cx| this.update(cx, |this, cx| this.tick(w, cx))),
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
        })
        .detach();
        let sync = store.start_background();
        let root = cx.focus_handle();
        window.focus(&search.focus_handle(cx), cx);
        let group = store
            .preference("desktop.last_group")
            .ok()
            .flatten()
            .filter(|id| !id.is_empty());
        let list = store.preference("desktop.list").ok().flatten().as_deref() == Some("true");
        let descending = store
            .preference("desktop.descending")
            .ok()
            .flatten()
            .as_deref()
            == Some("true");
        let recent_sort = store
            .preference("desktop.recent_sort")
            .ok()
            .flatten()
            .as_deref()
            == Some("true");
        let recent = if prefs.logs {
            store
                .preference("desktop.recent")
                .ok()
                .flatten()
                .unwrap_or_default()
                .split_whitespace()
                .take(24)
                .map(String::from)
                .collect()
        } else {
            Vec::new()
        };
        let mut this = Self {
            dashboard: dashboard::Dashboard::new(prefs.zh, window, cx),
            store,
            sync,
            prefs,
            search,
            find,
            files,
            root,
            revision: 0,
            credentials_epoch: 0,
            records: vec![],
            view: View::Vault,
            side: Side::Hosts,
            settings: None,
            opening_settings: false,
            panel: None,
            overlay: Overlay::None,
            closing: None,
            selected: None,
            group,
            tag: None,
            list,
            descending,
            tabs: vec![],
            last_tab: 0,
            recent,
            recent_sort,
            host_scroll: ScrollHandle::new(),
            host_menu: None,
            host_option: None,
            host_options_scroll: ScrollHandle::new(),
            launch,
            launch_index: 0,
            launch_scroll: ScrollHandle::new(),
            return_view: View::Vault,
            tab_scroll: ScrollHandle::new(),
            tab_menu: None,
            renaming: None,
            rename,
            closed: vec![],
            tool: None,
            session_panel: None,
            snippet_filter,
            pane_preview: None,
            zoomed: false,
            session_title: String::new(),
            press: None,
            no_match: false,
            pending: None,
            pool: ssh::SessionPool::default(),
            tunnels: HashMap::new(),
            sync_label: (String::new(), MUTED),
        };
        this.reload(cx);
        this.tick(window, cx);
        this
    }

    fn tick(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.store.generation() != self.revision {
            self.reload(cx);
        }
        let previous = self.tunnels.len();
        self.tunnels.retain(|_, t| !t.is_finished());
        if previous != self.tunnels.len() {
            self.update_forwards(cx);
        }
        if self.closing.is_some() {
            self.update_close(w, cx);
            return;
        }
        self.check_exits(w, cx);
        self.sync_panel(w, cx);
        let s = self.store.status();
        let status = if s.error.is_some() {
            (self.t("同步异常", "Sync error").into(), AMBER)
        } else if !s.logged_in {
            (String::new(), MUTED)
        } else if !s.approved {
            (self.t("等待授权", "Pending approval").into(), AMBER)
        } else if s.conflicts > 0 {
            (
                format!("{} · {}", self.t("待处理", "Conflicts"), s.conflicts),
                AMBER,
            )
        } else if s.pending > 0 || s.last_sync == 0 {
            (self.t("等待同步", "Pending sync").into(), ACCENT)
        } else {
            (self.t("已同步", "Synced").into(), MINT)
        };
        if status != self.sync_label {
            self.sync_label = status;
            cx.notify()
        }
    }

    fn reload(&mut self, cx: &mut Cx) {
        self.revision = self.store.generation();
        match self.store.list() {
            Ok(records) => {
                let sensitive =
                    |r: &&Record| matches!(r.data, Data::Identity(_) | Data::KnownHost(_));
                if !self
                    .records
                    .iter()
                    .filter(sensitive)
                    .eq(records.iter().filter(sensitive))
                {
                    self.credentials_epoch += 1;
                }
                self.tunnels.retain(|id, _| {
                    let original = self.records.iter().find(|r| r.id == *id);
                    original.is_some_and(|r| records.contains(r))
                });
                self.update_forwards(cx);
                self.dashboard.reconcile(&records);
                self.records = records;
                self.selected = None;
                if self
                    .group
                    .as_ref()
                    .is_some_and(|id| !self.records.iter().any(|r| &r.id == id))
                {
                    self.group = None;
                }
                self.files.update(cx, |files, cx| files.refresh_hosts(cx));
            }
            Err(e) => self.overlay = Overlay::Error(e.to_string()),
        }
        cx.notify();
    }

    fn configure_terminal(&self, term: &Entity<Terminal>, cx: &mut Cx) {
        term.update(cx, |t, cx| {
            t.set_corner_radius(11., cx);
            t.apply_preferences(&self.prefs, cx)
        });
    }
    fn os_for(&self, h: &Host) -> String {
        if !h.os_icon.is_empty() {
            return h.os_icon.clone();
        }
        self.store
            .preference(&termferry_model::os_cache_key(h))
            .ok()
            .flatten()
            .unwrap_or_default()
    }
    fn preferences(&mut self, w: &mut Window, cx: &mut Cx) {
        let previous = std::mem::replace(&mut self.prefs, termferry_settings::prefs(&self.store));
        if previous.app_theme != self.prefs.app_theme {
            apply_appearance(&self.prefs.app_theme, w.appearance(), cx);
        }
        let zh = self.prefs.zh;
        if previous.zh != zh {
            self.dashboard.set_language(zh, w, cx);
            if matches!(self.tool, Some(Tool::Directory | Tool::Monitor)) {
                self.hide_tool(w, cx);
            }
        }
        component::set_locale(if zh { "zh-CN" } else { "en" });
        self.search.update(cx, |field, cx| {
            field.set_placeholder(
                tr(
                    zh,
                    "搜索主机或输入 ssh user@hostname…",
                    "Find a host or ssh user@hostname…",
                ),
                w,
                cx,
            )
        });
        self.launch.update(cx, |s, cx| {
            s.set_placeholder(tr(zh, "搜索主机或标签页", "Search hosts or tabs"), w, cx)
        });
        self.snippet_filter.update(cx, |s, cx| {
            s.set_placeholder(tr(zh, "搜索片段", "Search snippets"), w, cx)
        });
        if previous.logs && !self.prefs.logs {
            self.recent.clear();
            let _ = self.store.set_preference("desktop.recent", "");
        }
        self.find.update(cx, |field, cx| {
            field.set_placeholder(tr(zh, "查找终端内容…", "Find in terminal…"), w, cx)
        });
        if let Some(panel) = &self.panel {
            panel.update(cx, |p, cx| p.set_language(zh, cx));
        }
        if previous.zh != zh
            || previous.show_hidden != self.prefs.show_hidden
            || previous.confirm_delete != self.prefs.confirm_delete
            || previous.associations != self.prefs.associations
        {
            self.files
                .update(cx, |files, cx| files.apply_preferences(&self.prefs, cx));
        }
        for workspace in &self.tabs {
            for pane in &workspace.panes {
                self.configure_terminal(&pane.term, cx);
                if let Some((_, host, _)) = &pane.remote {
                    self.configure_host_terminal(&pane.term, host, cx);
                }
                if let Some(theme) = &pane.override_theme {
                    pane.term.update(cx, |t, cx| t.set_theme(theme, cx));
                }
            }
        }
        self.reload(cx);
        w.refresh();
    }
}

struct Entry {
    desktop: Option<Entity<Desktop>>,
    error: Option<String>,
}

impl Entry {
    fn open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
        let task = tokio::task::spawn_blocking(Store::open);
        cx.spawn_in(w, async move |me, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|v| v);
            let _ = cx.update(|w, cx| {
                me.update(cx, move |this, cx| {
                    match result {
                        Ok(store) => this.desktop = Some(cx.new(|cx| Desktop::new(store, w, cx))),
                        Err(e) => this.error = Some(e.to_string()),
                    }
                    cx.notify();
                })
            });
        })
        .detach()
    }
}
impl Render for Entry {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(desktop) = &self.desktop {
            return desktop.clone().into_any_element();
        }
        col()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .child(row().text_xl().child(icon(I::Vault)).child("TermFerry"))
            .when_some(self.error.clone(), |e, error| {
                e.child(
                    col()
                        .max_w(px(550.))
                        .gap_3()
                        .bg(rgb(SIDE))
                        .rounded(px(18.))
                        .p_5()
                        .child("无法打开本地加密数据 · Cannot open local data")
                        .child(div().text_sm().text_color(rgb(MUTED)).child(error))
                        .child("请检查系统密钥库和数据目录权限后重试。")
                        .child("Check keychain and data directory access, then retry.")
                        .child(
                            row().child(
                                button("retry", I::RefreshCw, "重试 · Retry")
                                    .bg(rgb(BLUE))
                                    .text_color(gpui_kit::rgb(0xffffff))
                                    .on_click(cx.listener(|this, _, w, cx| this.open(w, cx))),
                            ),
                        ),
                )
            })
            .into_any_element()
    }
}

fn apply_appearance(mode: &str, appearance: WindowAppearance, cx: &mut App) {
    let light = mode == "light"
        || mode == "system"
            && matches!(
                appearance,
                WindowAppearance::Light | WindowAppearance::VibrantLight
            );
    termferry_icons::palette::set_light(light);
    Theme::change(
        if light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        None,
        cx,
    );
    let theme = Theme::global_mut(cx);
    theme.radius = px(10.);
    theme.background = rgb(BG).into();
    theme.foreground = rgb(TEXT).into();
    theme.muted = rgb(RAISED).into();
    theme.muted_foreground = rgb(MUTED).into();
    theme.primary = rgb(BLUE).into();
    theme.primary_hover = rgb(0x438aff).into();
    theme.primary_active = rgb(0x2169d9).into();
    theme.primary_foreground = gpui_kit::rgb(0xffffff).into();
    theme.secondary = rgb(RAISED).into();
    theme.secondary_foreground = rgb(TEXT).into();
    theme.secondary_hover = rgb(0x303748).into();
    theme.border = rgb(0x303747).into();
    theme.input = rgb(0x363e50).into();
    theme.ring = rgb(BLUE).into();
    theme.caret = rgb(ACCENT).into();
    theme.popover = rgb(SIDE).into();
    theme.popover_foreground = rgb(TEXT).into();
    cx.refresh_windows();
}

fn main() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let _guard = runtime.enter();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            // Suppress GPUI Base's window traversal only while the close sheet
            // owns focus. Both directions cycle the two choices in close_key.
            cx.bind_keys([
                KeyBinding::new("tab", NoAction {}, Some("TermFerryClose")),
                KeyBinding::new("shift-tab", NoAction {}, Some("TermFerryClose")),
            ]);
            if let Err(err) = cx.text_system().add_fonts(vec![
                std::borrow::Cow::Borrowed(
                    &include_bytes!("../../../assets/SourceCodePro-Regular.ttf")[..],
                ),
                std::borrow::Cow::Borrowed(
                    &include_bytes!("../../../assets/SourceCodePro-Bold.ttf")[..],
                ),
            ]) {
                eprintln!("Source Code Pro unavailable: {err}");
            }
            apply_appearance("dark", WindowAppearance::Dark, cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("TermFerry".into()),
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: cfg!(target_os = "macos")
                        .then_some(point(px(11.), px(18.))),
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1280.), px(800.)),
                    cx,
                ))),
                window_min_size: Some(size(px(890.), px(580.))),
                app_id: Some("TermFerry".into()),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |w, cx| {
                cx.activate(true);
                cx.new(|cx| {
                    cx.on_release(|_, cx| cx.quit()).detach();
                    let mut entry = Entry {
                        desktop: None,
                        error: None,
                    };
                    entry.open(w, cx);
                    entry
                })
            })
            .detach_and_log_err(cx);
        });
    Ok(())
}

use termferry_icons::palette::ui_rgb as rgb;
