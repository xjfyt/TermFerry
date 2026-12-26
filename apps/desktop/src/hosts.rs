use super::*;

mod config;

#[derive(Clone, PartialEq)]
pub(super) enum HostMenu {
    New,
    Tags,
    Sort,
    Host(String, Point<Pixels>),
}

#[derive(Clone)]
enum Choice {
    Host,
    Group,
    Import,
    Manual,
    Filter(Option<String>),
    Sort { descending: bool, recent: bool },
    Connect(String, Placement),
    Edit(String),
    CopyAddress(String),
    CopyConfig(String),
    ResetOs(String),
}

struct Options {
    items: Vec<(I, String, Choice, bool)>,
    empty: Option<&'static str>,
    anchor: Anchor,
    position: Point<Pixels>,
    width: f32,
}

#[derive(Clone)]
struct HostDrag(String, String);
impl Render for HostDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .p_2()
            .bg(rgb(RAISED))
            .rounded_md()
            .text_color(rgb(TEXT))
            .child(icon(I::Server))
            .child(self.1.clone())
    }
}

#[derive(Clone)]
struct GroupDrag(String, String);
impl Render for GroupDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .p_2()
            .bg(rgb(RAISED))
            .rounded_md()
            .text_color(rgb(TEXT))
            .child(termferry_icons::group_badge(23.))
            .child(self.1.clone())
    }
}

// Keep stable IDs, never card indices, so resizing or filtering cannot change
// which record is moved. Group membership is a separate, explicit drop.
#[derive(Default)]
pub(super) struct CardOrder {
    manual: bool,
    ranks: HashMap<String, usize>,
}
impl CardOrder {
    pub(super) fn read(value: &str) -> Self {
        let mut lines = value.lines();
        Self {
            manual: lines.next() == Some("manual"),
            ranks: lines
                .enumerate()
                .map(|(i, key)| (key.to_owned(), i))
                .collect(),
        }
    }

    fn rank(&self, id: &str) -> usize {
        self.ranks.get(id).copied().unwrap_or(usize::MAX)
    }

    fn save(&mut self, store: &Store, manual: bool, ids: &[&str]) -> anyhow::Result<()> {
        let value = format!(
            "{}\n{}",
            if manual { "manual" } else { "auto" },
            ids.join("\n")
        );
        store.set_preference("desktop.card_order", &value)?;
        *self = Self::read(&value);
        Ok(())
    }

    fn switch(&mut self, store: &Store, manual: bool) -> anyhow::Result<()> {
        let mut keys: Vec<_> = self.ranks.iter().collect();
        keys.sort_unstable_by_key(|(_, rank)| **rank);
        let ids: Vec<_> = keys.into_iter().map(|(key, _)| key.clone()).collect();
        self.save(
            store,
            manual,
            &ids.iter().map(String::as_str).collect::<Vec<_>>(),
        )
    }
}

fn move_to<T: PartialEq>(items: &mut [T], from: &T, to: &T) -> bool {
    let (Some(a), Some(b)) = (
        items.iter().position(|k| k == from),
        items.iter().position(|k| k == to),
    ) else {
        return false;
    };
    match a.cmp(&b) {
        std::cmp::Ordering::Less => items[a..=b].rotate_left(1),
        std::cmp::Ordering::Greater => items[b..=a].rotate_right(1),
        _ => return false,
    }
    true
}

fn matches(h: &Host, query: &str, group: Option<&str>, tag: Option<&str>) -> bool {
    if let Some(tag) = tag
        && !h.tags.iter().any(|t| t == tag)
    {
        return false;
    }
    if query.is_empty() {
        return h.group_id.as_deref() == group;
    }
    [h.display_name(), &h.host, &h.username, &h.note]
        .into_iter()
        .chain(h.tags.iter().map(String::as_str))
        .any(|s| s.to_lowercase().contains(query))
}

const LIST_HEIGHT: f32 = 49.;
const LIST_GAP: f32 = 5.;

// The group section is one child of the host scroller. Its rows must not
// collapse to the remaining height when the combined directory overflows.
fn section_height(count: usize, columns: u16, list: bool) -> f32 {
    let rows = count.div_ceil(usize::from(columns));
    let (height, gap) = if list {
        (LIST_HEIGHT, LIST_GAP)
    } else {
        (60., 13.)
    };
    rows as f32 * height + rows.saturating_sub(1) as f32 * gap
}

fn first_host_button(label: &'static str) -> Stateful<Div> {
    button_with_hover("first", I::Plus, label, rgb(0x478eff))
        .px_4()
        .h(px(35.))
        .bg(rgb(BLUE))
        .text_color(gpui_kit::rgb(0xffffff))
}

fn sort_hosts(rows: &mut [(&str, &Host)], recent: &[String], recent_sort: bool, descending: bool) {
    if recent_sort {
        let ranks: HashMap<_, _> = recent
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect();
        rows.sort_by_cached_key(|(id, h)| {
            (
                ranks.get(id).copied().unwrap_or(usize::MAX),
                h.display_name().to_lowercase(),
            )
        });
    } else {
        rows.sort_by_cached_key(|(_, h)| h.display_name().to_lowercase());
        if descending {
            rows.reverse()
        }
    }
}

impl Desktop {
    fn visible(&self, cx: &Cx) -> Vec<(&str, &Host)> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let groups: std::collections::HashSet<_> = self
            .records
            .iter()
            .filter(|r| matches!(r.data, Data::Group(_)))
            .map(|r| r.id.as_str())
            .collect();
        let mut rows: Vec<_> = self
            .records
            .iter()
            .filter_map(|r| {
                let Data::Host(h) = &r.data else { return None };
                let orphaned = self.group.is_none()
                    && h.group_id
                        .as_deref()
                        .is_some_and(|key| !groups.contains(key));
                let group = if orphaned {
                    h.group_id.as_deref()
                } else {
                    self.group.as_deref()
                };
                let tag_query = if self.tag.is_some() && query.is_empty() {
                    h.group_id.as_deref()
                } else {
                    group
                };
                matches(h, &query, tag_query, self.tag.as_deref()).then_some((r.id.as_str(), h))
            })
            .collect();
        self.order_hosts(&mut rows);
        rows
    }

    pub(super) fn order_hosts(&self, rows: &mut [(&str, &Host)]) {
        let auto = !self.card_order.manual;
        sort_hosts(
            rows,
            &self.recent,
            auto && self.recent_sort,
            auto && self.descending,
        );
        if !auto {
            rows.sort_by_key(|(key, _)| self.card_order.rank(key));
        }
    }

    fn order_groups(&self, groups: &mut [&Record]) {
        groups.sort_by_cached_key(|r| r.label().to_lowercase());
        if self.card_order.manual {
            groups.sort_by_key(|r| self.card_order.rank(&r.id));
        } else if self.descending && !self.recent_sort {
            groups.reverse()
        }
    }

    fn reorder_cards(&mut self, source: &str, target: &str, cx: &mut Cx) {
        let mut groups = Vec::new();
        let mut hosts = Vec::new();
        for r in &self.records {
            match &r.data {
                Data::Host(h) => hosts.push((r.id.as_str(), h)),
                Data::Group(_) => groups.push(r),
                _ => {}
            }
        }
        self.order_hosts(&mut hosts);
        self.order_groups(&mut groups);
        let mut group_ids: Vec<_> = groups.iter().map(|r| r.id.as_str()).collect();
        let mut host_ids: Vec<_> = hosts.iter().map(|(id, _)| *id).collect();
        if !move_to(&mut host_ids, &source, &target) && !move_to(&mut group_ids, &source, &target) {
            return;
        }
        group_ids.extend(host_ids);
        if let Err(e) = self.card_order.save(&self.store, true, &group_ids) {
            self.overlay = Overlay::Error(e.to_string());
        }
        self.selected = None;
        cx.notify();
    }

    pub(super) fn step_selection(&mut self, back: bool, cx: &mut Cx) {
        let len = self.visible(cx).len();
        self.selected = match (len, self.selected, back) {
            (0, _, _) => None,
            (_, None, true) => Some(len - 1),
            (_, None, false) => Some(0),
            (_, Some(idx), true) => Some((idx + len - 1) % len),
            (_, Some(idx), false) => Some((idx + 1) % len),
        };
        self.scroll_to_selected(cx);
        cx.notify();
    }

    fn scroll_to_selected(&self, cx: &Cx) {
        if let Some(selected) = self.selected {
            let draft = self.panel.as_ref().is_some_and(|p| {
                let panel = p.read(cx);
                panel.editing_host_id().is_none() && panel.host_preview(cx).is_some()
            });
            // The full-width header and optional draft precede the first host.
            self.host_scroll
                .scroll_to_item(1 + usize::from(draft) + selected);
        }
    }

    pub(super) fn launch_selection(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.search.read(cx).is_composing() {
            return;
        }
        let text = self.search.read(cx).value();
        let input = text.trim();
        let rows = self.visible(cx);
        if let Some((id, h)) = self
            .selected
            .and_then(|idx| rows.get(idx))
            .or_else(|| (!input.is_empty() && rows.len() == 1).then(|| &rows[0]))
        {
            self.start_ssh((*id).to_string(), (*h).clone(), Placement::New, w, cx);
        } else if rows.is_empty() || input.starts_with("ssh ") || input.contains('@') {
            match termferry_model::parse_target(input) {
                Ok(host) => self.start_ssh(String::new(), host, Placement::New, w, cx),
                Err(error) => {
                    self.overlay = Overlay::Error(error);
                    cx.notify()
                }
            }
        } else {
            self.overlay = Overlay::Error(
                self.t(
                    "请选择一台主机，或输入 ssh user@hostname。",
                    "Select a host or type ssh user@hostname.",
                )
                .into(),
            );
            cx.notify();
        }
    }

    pub(super) fn go_group(&mut self, id: Option<String>, w: &mut Window, cx: &mut Cx) {
        if self.edit_guard(cx) {
            return;
        }
        if self.group != id {
            let _ = self
                .store
                .set_preference("desktop.last_group", id.as_deref().unwrap_or_default());
        }
        self.host_scroll.set_offset(Default::default());
        self.group = id;
        self.selected = None;
        self.tag = None;
        self.search.update(cx, |s, cx| s.set_value("", w, cx));
        self.select(View::Vault, w, cx);
    }

    fn move_host(&mut self, id: &str, group: Option<String>, cx: &mut Cx) {
        let Some(mut record) = self.records.iter().find(|r| r.id == id).cloned() else {
            return;
        };
        if let Data::Host(h) = &mut record.data {
            h.group_id = group;
            if let Err(err) = self.store.put(&record) {
                self.overlay = Overlay::Error(err.to_string())
            }
            self.reload(cx);
        }
    }

    fn choose(&mut self, action: Choice, w: &mut Window, cx: &mut Cx) {
        self.host_menu = None;
        self.restore_focus(w, cx);
        match action {
            Choice::Host => self.open(Page::Host(None), w, cx),
            Choice::Group => self.open(Page::Group(None), w, cx),
            Choice::Import => self.open(Page::Import, w, cx),
            Choice::CopyAddress(id) => {
                if let Some(Record {
                    data: Data::Host(host),
                    ..
                }) = self.records.iter().find(|r| r.id == id)
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(host.host.clone()));
                }
            }
            Choice::CopyConfig(id) => self.copy_ssh_config(&id, cx),
            Choice::Edit(id) => self.open(Page::Host(Some(id)), w, cx),
            Choice::Connect(id, placement) => self.connect_id(&id, placement, w, cx),
            Choice::ResetOs(key) => {
                if let Err(e) = self.store.reset_os(&key) {
                    self.overlay = Overlay::Error(e.to_string());
                }
            }
            Choice::Filter(tag) => {
                if self.edit_guard(cx) {
                    return;
                }
                if self.group.is_some() {
                    self.go_group(None, w, cx);
                }
                self.selected = None;
                self.host_scroll.set_offset(Default::default());
                self.tag = tag;
            }
            Choice::Manual => {
                if let Err(e) = self.card_order.switch(&self.store, true) {
                    self.overlay = Overlay::Error(e.to_string());
                }
                self.selected = None;
                self.host_scroll.set_offset(Default::default());
            }
            Choice::Sort { descending, recent } => {
                if let Err(e) = self.card_order.switch(&self.store, false) {
                    self.overlay = Overlay::Error(e.to_string());
                }
                self.descending = descending;
                self.recent_sort = recent;
                self.selected = None;
                self.host_scroll.set_offset(Default::default());
                for (key, value) in [
                    ("desktop.descending", descending),
                    ("desktop.recent_sort", recent),
                ] {
                    if let Err(e) = self
                        .store
                        .set_preference(key, if value { "true" } else { "false" })
                    {
                        self.overlay = Overlay::Error(e.to_string());
                        break;
                    }
                }
            }
        }
        cx.notify();
    }

    fn toggle_menu(&self, button: Stateful<Div>, menu: HostMenu, cx: &Cx) -> Stateful<Div> {
        let open = self.host_menu.as_ref() == Some(&menu);
        button
            .h(px(30.))
            .when(open, |el| el.bg(rgb(0x32496c)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, w, cx| {
                    // Outside dismissal runs during capture, so toggle using the
                    // state from the frame in which the button was pressed.
                    this.host_option = None;
                    this.host_options_scroll.set_offset(Default::default());
                    this.host_menu = (!open).then(|| menu.clone());
                    if open {
                        this.restore_focus(w, cx);
                    } else {
                        w.focus(&this.root, cx);
                    }
                    cx.notify();
                }),
            )
    }

    fn host_options(&self, menu: &HostMenu) -> Options {
        let bounds = self.host_scroll.bounds();
        let y = bounds.top() - px(6.);
        let mut items: Vec<(I, String, Choice, bool)> = Vec::new();
        let mut empty = None;
        let (anchor, position, width) = match menu {
            HostMenu::New => {
                items.push((
                    I::Plus,
                    self.t("新建主机", "New host").into(),
                    Choice::Host,
                    false,
                ));
                items.push((
                    I::FolderPlus,
                    self.t("新建组", "New group").into(),
                    Choice::Group,
                    false,
                ));
                items.push((
                    I::FileUp,
                    self.t("导入配置", "Import").into(),
                    Choice::Import,
                    false,
                ));
                (Anchor::TopLeft, point(bounds.left() + px(12.), y), 178.)
            }
            HostMenu::Tags => {
                let tags: std::collections::BTreeSet<_> = self
                    .records
                    .iter()
                    .filter_map(|r| match &r.data {
                        Data::Host(h) => Some(&h.tags),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                items.push((
                    I::Server,
                    self.t("全部标签", "All tags").into(),
                    Choice::Filter(None),
                    self.tag.is_none(),
                ));
                if tags.is_empty() {
                    empty = Some(self.t("编辑主机时可添加标签。", "Add tags by editing a host."));
                }
                for tag in tags {
                    items.push((
                        I::Tags,
                        tag.clone(),
                        Choice::Filter(Some(tag.clone())),
                        self.tag.as_ref() == Some(tag),
                    ));
                }
                (Anchor::TopRight, point(bounds.right() - px(49.), y), 220.)
            }
            HostMenu::Sort => {
                items.push((
                    I::List,
                    self.t("手动排序", "Manual order").into(),
                    Choice::Manual,
                    self.card_order.manual,
                ));
                for (glyph, label, descending, recent) in [
                    (
                        I::ArrowDownAZ,
                        self.t("名称升序", "Name · A to Z"),
                        false,
                        false,
                    ),
                    (
                        I::ArrowUpAZ,
                        self.t("名称降序", "Name · Z to A"),
                        true,
                        false,
                    ),
                    (
                        I::Clock,
                        self.t("最近连接", "Recently connected"),
                        false,
                        true,
                    ),
                ] {
                    items.push((
                        glyph,
                        label.into(),
                        Choice::Sort { descending, recent },
                        !self.card_order.manual
                            && self.recent_sort == recent
                            && (recent || self.descending == descending),
                    ));
                }
                (
                    Anchor::TopRight,
                    point(bounds.right() - px(12.), y),
                    if self.prefs.zh { 170. } else { 211. },
                )
            }
            HostMenu::Host(id, position) => {
                items.push((
                    I::SquareTerminal,
                    self.t("在新标签中连接", "Open in new tab").into(),
                    Choice::Connect(id.clone(), Placement::New),
                    false,
                ));
                items.push((
                    I::FolderOpen,
                    "SFTP".into(),
                    Choice::Connect(id.clone(), Placement::Files(FilePanel::Right)),
                    false,
                ));
                items.push((
                    I::Copy,
                    self.t("复制主机地址", "Copy host address").into(),
                    Choice::CopyAddress(id.clone()),
                    false,
                ));
                items.push((
                    I::Copy,
                    self.t("复制 SSH 配置", "Copy SSH config").into(),
                    Choice::CopyConfig(id.clone()),
                    false,
                ));
                items.push((
                    I::Pencil,
                    self.t("编辑主机", "Edit host").into(),
                    Choice::Edit(id.clone()),
                    false,
                ));
                if let Some(Record {
                    data: Data::Host(h),
                    ..
                }) = self.records.iter().find(|r| &r.id == id)
                    && self.prefs.detect_os
                    && h.os_icon.is_empty()
                    && !self.os_for(h).is_empty()
                {
                    items.push((
                        I::RefreshCw,
                        self.t("下次连接重新识别系统", "Detect OS on next connection")
                            .into(),
                        Choice::ResetOs(termferry_model::os_cache_key(h)),
                        false,
                    ));
                }
                (
                    Anchor::TopLeft,
                    *position,
                    if self.prefs.zh { 211. } else { 259. },
                )
            }
        };
        Options {
            items,
            anchor,
            position,
            width,
            empty,
        }
    }

    pub(super) fn host_menu_key(&mut self, key: &str, w: &mut Window, cx: &mut Cx) {
        let Some(menu) = &self.host_menu else { return };
        let items = self.host_options(menu).items;
        let n = items.len();
        match key {
            "up" | "down" if n > 0 => {
                let index = match (self.host_option, key) {
                    (None, "up") => n - 1,
                    (None, _) => 0,
                    (Some(i), "up") => (i + n - 1) % n,
                    (Some(i), _) => (i + 1) % n,
                };
                self.host_option = Some(index);
                self.host_options_scroll.scroll_to_item(index);
            }
            "enter" => {
                if let Some((_, _, choice, _)) =
                    items.into_iter().nth(self.host_option.unwrap_or_default())
                {
                    self.choose(choice, w, cx)
                }
            }
            "escape" => {
                self.host_menu = None;
                self.restore_focus(w, cx)
            }
            _ => return,
        }
        cx.notify()
    }

    pub(super) fn escape_search(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.selected.take().is_some() {
            cx.notify()
        } else if !self.search.read(cx).value().is_empty() {
            self.search.update(cx, |s, cx| s.set_value("", w, cx));
        } else if self.tag.take().is_some() {
            self.host_scroll.set_offset(Default::default());
            cx.notify()
        } else if self.group.is_some() {
            self.go_group(None, w, cx)
        }
    }

    pub(super) fn edit_selected(&mut self, w: &mut Window, cx: &mut Cx) {
        if let Some((id, _)) = self.selected.and_then(|i| self.visible(cx).get(i).copied()) {
            self.open(Page::Host(Some(id.to_owned())), w, cx)
        }
    }

    fn host_popup(&self, menu: &HostMenu, w: &Window, cx: &Cx) -> impl IntoElement + use<> {
        let Options {
            items,
            anchor,
            position,
            width,
            empty,
        } = self.host_options(menu);
        let mut body = col()
            .id("host-menu")
            .track_scroll(&self.host_options_scroll)
            .occlude()
            .w(px(width))
            .max_h((w.viewport_size().height - px(175.)).clamp(px(136.), px(330.)))
            .overflow_y_scroll()
            .text_size(px(13.))
            .p(px(5.))
            .gap(px(1.))
            .shadow_lg()
            .bg(rgb(SIDE))
            .rounded(px(13.))
            .border_1()
            .border_color(rgb(RAISED))
            .on_mouse_down_out(cx.listener(|this, _, w, cx| {
                this.host_menu = None;
                this.restore_focus(w, cx);
                cx.notify();
            }));
        for (idx, (icon, label, action, selected)) in items.into_iter().enumerate() {
            body = body.child(
                row()
                    .id(("host-choice", idx))
                    .when(self.host_option == Some(idx), |el| el.bg(rgb(0x32496c)))
                    .px(px(9.))
                    .h(px(32.))
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(RAISED)))
                    .active(|s| s.bg(rgb(0x32496c)).relative().top(px(1.)).opacity(0.85))
                    .child(glyph(icon, 15., if selected { ACCENT } else { TEXT }))
                    .child(div().min_w_0().flex_1().truncate().child(label))
                    .when(selected, |e| {
                        e.text_color(rgb(ACCENT))
                            .child(glyph(I::Check, 14., ACCENT))
                    })
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.choose(action.clone(), w, cx)),
                    ),
            );
        }
        if let Some(label) = empty {
            body = body.child(div().p_2().text_color(rgb(MUTED)).child(label));
        }
        deferred(
            anchored()
                .anchor(anchor)
                .position(position)
                .snap_to_window_with_margin(px(8.))
                .child(body),
        )
        .with_priority(2)
    }

    fn tools(&self, cx_window: &Window, cx: &Cx) -> Div {
        let hint = |text: &'static str| {
            move |_: &mut Window, cx: &mut App| -> AnyView {
                cx.new(|_| component::tooltip::Tooltip::new(text)).into()
            }
        };
        let enabled = !self.search.read(cx).value().trim().is_empty() || self.selected.is_some();
        let available = f32::from(cx_window.viewport_size().width)
            - 185.
            - if self.panel.is_some() { 340. } else { 0. };
        let search = row()
            .h(px(36.))
            .pl(px(10.))
            .pr(px(6.))
            .gap(px(3.))
            .bg(rgb(RAISED))
            .rounded(px(11.))
            .child(glyph(
                I::Search,
                16.,
                if self.search.focus_handle(cx).is_focused(cx_window) {
                    TEXT
                } else {
                    MUTED
                },
            ))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(Input::new(&self.search).appearance(false).cleanable(true)),
            )
            .child(
                div()
                    .id("connect")
                    .px_3()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .text_size(px(13.))
                    .rounded(px(8.))
                    .bg(rgb(BLUE))
                    .text_color(gpui_kit::rgb(0xffffff))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(!enabled, |el| el.bg(rgb(0x474b59)).text_color(rgb(MUTED)))
                    .when(enabled, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(rgb(0x379bfa)))
                            .on_click(cx.listener(|this, _, w, cx| this.launch_selection(w, cx)))
                    })
                    .child(self.t("连接", "Connect")),
            );
        let compact = available < 370.;
        let actions = row()
            .h(px(30.))
            .mx(px(4.))
            .gap(px(3.))
            .child(
                button(
                    "host",
                    I::Plus,
                    if compact {
                        ""
                    } else {
                        self.t("新建主机", "New host")
                    },
                )
                .h(px(30.))
                .rounded_r_none()
                .tooltip(hint(self.t("新建主机", "New host")))
                .bg(rgb(RAISED))
                .on_click(cx.listener(|this, _, w, cx| this.open(Page::Host(None), w, cx))),
            )
            .child(
                self.toggle_menu(
                    button("more", I::ChevronDown, "")
                        .rounded_l_none()
                        .px_1()
                        .tooltip(hint(self.t("导入或更多操作", "Import and more")))
                        .bg(rgb(RAISED)),
                    HostMenu::New,
                    cx,
                ),
            )
            .when(available >= 540., |e| {
                e.child(
                    button("new-group", I::FolderPlus, self.t("新建组", "Group"))
                        .h(px(30.))
                        .on_click(
                            cx.listener(|this, _, w, cx| this.open(Page::Group(None), w, cx)),
                        ),
                )
            })
            .when(available >= 245., |e| {
                e.child(
                    button(
                        "terminal",
                        I::SquareTerminal,
                        if available < 420. {
                            ""
                        } else {
                            self.t("本地终端", "Terminal")
                        },
                    )
                    .h(px(30.))
                    .tooltip(hint(self.t("本地终端", "Terminal")))
                    .on_click(cx.listener(Self::local)),
                )
            })
            .child(div().flex_1())
            .when(available >= 210., |e| {
                e.child(
                    button(
                        "layout",
                        if self.list { I::LayoutGrid } else { I::List },
                        "",
                    )
                    .h(px(30.))
                    .tooltip(hint(self.t("切换列表和卡片", "Switch list and grid")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.list = !this.list;
                        let _ = this.store.set_preference(
                            "desktop.list",
                            if this.list { "true" } else { "false" },
                        );
                        if this.selected.is_some() {
                            this.scroll_to_selected(cx);
                        } else {
                            this.host_scroll.set_offset(Default::default());
                        }
                        cx.notify()
                    })),
                )
            })
            .child(
                self.toggle_menu(
                    button("tags", I::Tags, "")
                        .tooltip(hint(self.t("按标签筛选", "Filter by tag")))
                        .when(self.tag.is_some(), |el| el.bg(rgb(0x32496c))),
                    HostMenu::Tags,
                    cx,
                ),
            )
            .child(
                self.toggle_menu(
                    button(
                        "sort",
                        if self.card_order.manual {
                            I::List
                        } else if self.recent_sort {
                            I::Clock
                        } else if self.descending {
                            I::ArrowUpAZ
                        } else {
                            I::ArrowDownAZ
                        },
                        "",
                    )
                    .tooltip(hint(self.t("排序方式", "Sort by"))),
                    HostMenu::Sort,
                    cx,
                ),
            );
        col()
            .bg(rgb(SIDE))
            .text_size(px(14.))
            .px(px(8.))
            .pt(px(8.))
            .pb(px(12.))
            .gap(px(19.))
            .flex_shrink_0()
            .child(search)
            .child(actions)
    }

    pub(super) fn hosts(&self, w: &Window, cx: &Cx) -> Div {
        let available = f32::from(w.viewport_size().width)
            - 185.
            - if self.panel.is_some() { 340. } else { 0. };
        let inset = if available < 500. { 12. } else { 30. };
        let gap = 12.;
        let columns = if self.list {
            1
        } else {
            // Reserve space for a full badge, two lines of text and hover controls.
            const MIN_CARD_WIDTH: f32 = 272.;
            (((available - 2. * inset + gap) / (MIN_CARD_WIDTH + gap)) as u16).clamp(1, 8)
        };
        let grid = || {
            if self.list {
                col().w_full().gap(px(LIST_GAP))
            } else {
                div()
                    .grid()
                    .grid_cols(columns)
                    .gap_x(px(gap))
                    .gap_y(px(13.))
                    .w_full()
            }
        };
        let query = self.search.read(cx).value().trim().to_lowercase();
        let rows = self.visible(cx);
        let mut content = div()
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .gap(px(13.))
            .flex_shrink_0()
            .when(!self.list, |el| el.col_span_full());
        if let Some(current) = self
            .group
            .as_ref()
            .and_then(|id| self.records.iter().find(|r| &r.id == id))
        {
            content = content.child(
                row()
                    .child(
                        button("home", I::Server, self.t("全部主机", "All hosts"))
                            .text_color(rgb(ACCENT))
                            .on_drop(cx.listener(|this, drag: &HostDrag, _, cx| {
                                this.move_host(&drag.0, None, cx)
                            }))
                            .on_click(cx.listener(|this, _, w, cx| this.go_group(None, w, cx))),
                    )
                    .child(icon(I::ChevronRight))
                    .child(current.label().to_string()),
            );
        }
        if let Some(tag) = self.tag.clone() {
            content = content.child(
                row().child(button("clear-filter", I::X, tag).bg(rgb(RAISED)).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.tag = None;
                        this.selected = None;
                        this.host_scroll.set_offset(Default::default());
                        cx.notify()
                    }),
                )),
            );
        }
        let mut groups: Vec<_> = self
            .records
            .iter()
            .filter(|r| {
                matches!(r.data, Data::Group(_))
                    && r.label().to_lowercase().contains(&query)
                    && self.group.is_none()
                    && self.tag.is_none()
            })
            .collect();
        self.order_groups(&mut groups);
        if !groups.is_empty() {
            let mut counts = HashMap::new();
            for record in &self.records {
                if let Data::Host(h) = &record.data
                    && let Some(id) = &h.group_id
                {
                    *counts.entry(id).or_insert(0usize) += 1;
                }
            }
            let mut cards =
                grid()
                    .flex_shrink_0()
                    .h(px(section_height(groups.len(), columns, self.list)));
            for (idx, record) in groups.iter().enumerate() {
                let id = record.id.clone();
                let open = id.clone();
                let edit = id.clone();
                let count = counts.get(&id).copied().unwrap_or_default();
                let target = id.clone();
                cards = cards.child(
                    self.card(("group", idx), false)
                        .on_drag(
                            GroupDrag(id.clone(), record.label().to_owned()),
                            |d, _, _, cx| cx.new(|_| d.clone()),
                        )
                        .on_drop(cx.listener(move |this, d: &GroupDrag, _, cx| {
                            this.reorder_cards(&d.0, &target, cx)
                        }))
                        .drag_over::<GroupDrag>(|s, _, _, _| s.border_color(rgb(BLUE)))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.go_group(Some(open.clone()), w, cx)
                        }))
                        .on_drop(cx.listener(move |this, drag: &HostDrag, _, cx| {
                            this.move_host(&drag.0, Some(id.clone()), cx)
                        }))
                        .drag_over::<HostDrag>(|el, _, _, _| el.bg(rgb(0x365780)))
                        .child(termferry_icons::group_badge(if self.list {
                            30.
                        } else {
                            40.
                        }))
                        .child(self.labels(
                            record.label(),
                            format!("{} {}", count, self.t("台主机", "hosts")),
                        ))
                        .child(
                            button(("edit-group", idx), I::Pencil, "")
                                .invisible()
                                .group_hover("tile", |s| s.visible())
                                .text_color(rgb(MUTED))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.open(Page::Group(Some(edit.clone())), w, cx)
                                })),
                        ),
                );
            }
            content = content
                .child(self.caption(self.t("分组", "Groups"), groups.len()))
                .child(
                    cards.with_animation(("cards", self.list as usize), enter(200), |el, p| {
                        el.opacity(p).relative().top(px(7. * (1. - p)))
                    }),
                );
        }
        let panel = self.panel.as_ref().map(|panel| panel.read(cx));
        let edit_id = panel.and_then(|p| p.editing_host_id());
        let preview = panel.and_then(|p| p.host_preview(cx));
        let creating = preview.is_some() && edit_id.is_none();
        let mut cards = grid()
            .id("cards")
            .bg(rgb(BG))
            .rounded_tl(px(16.))
            .content_start()
            .px(px(inset))
            .pt(px(25.))
            .pb(px(30.))
            .flex_1()
            .min_h_0()
            .track_scroll(&self.host_scroll)
            .overflow_y_scroll();
        if !rows.is_empty() || creating {
            content = content
                .child(self.caption(self.t("主机", "Hosts"), rows.len() + usize::from(creating)));
            cards = cards.child(content);
            if creating && let Some(host) = &preview {
                let label = if host.display_name().is_empty() {
                    self.t("输入 IP 或主机名…", "Enter IP or hostname…")
                } else {
                    host.display_name()
                };
                cards = cards.child(
                    self.card(("draft", 0), true)
                        .child(termferry_icons::badge(
                            &self.os_for(host),
                            if self.list { 30. } else { 40. },
                        ))
                        .child(self.labels(label, self.detail(host))),
                );
            }
            for (idx, (id, h)) in rows.iter().enumerate() {
                let editing = edit_id == Some(*id);
                let h = if editing {
                    preview.as_ref().unwrap_or(h)
                } else {
                    *h
                };
                let name = h.display_name().to_owned();
                let id = (*id).to_string();
                let edit = id.clone();
                let menu = id.clone();
                let target = id.clone();
                cards = cards.child(
                    self.card(("host-card", idx), editing || self.selected == Some(idx))
                        .tooltip(chrome::tip(if h.display_name() == h.host {
                            self.t(
                                "双击连接 · 右键更多操作",
                                "Double-click to connect · Right-click for more",
                            )
                            .to_owned()
                        } else {
                            h.host.clone()
                        }))
                        .on_drop(cx.listener(move |this, d: &HostDrag, _, cx| {
                            this.reorder_cards(&d.0, &target, cx)
                        }))
                        .drag_over::<HostDrag>(|s, _, _, _| s.border_color(rgb(BLUE)))
                        .on_drag(HostDrag(id.clone(), name.clone()), |drag, _, _, cx| {
                            cx.new(|_| drag.clone())
                        })
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, w, cx| {
                                this.selected = Some(idx);
                                this.host_option = None;
                                this.host_options_scroll.set_offset(Default::default());
                                this.host_menu = Some(HostMenu::Host(menu.clone(), event.position));
                                w.focus(&this.root, cx);
                                cx.notify();
                            }),
                        )
                        .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                            this.selected = Some(idx);
                            if e.click_count() >= 2 {
                                this.connect_id(&id, Placement::New, w, cx)
                            } else if this.panel.is_none() {
                                w.focus(&this.search.focus_handle(cx), cx);
                            }
                            cx.notify();
                        }))
                        .child(termferry_icons::badge(
                            &self.os_for(h),
                            if self.list { 30. } else { 40. },
                        ))
                        .child(self.labels(&name, self.detail(h)))
                        .child(
                            button(("edit-host", idx), I::Pencil, "")
                                .invisible()
                                .group_hover("tile", |s| s.visible())
                                .text_color(rgb(MUTED))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.open(Page::Host(Some(edit.clone())), w, cx)
                                })),
                        ),
                );
            }
        } else {
            if groups.is_empty() {
                let empty = query.is_empty() && self.tag.is_none();
                content = content.child(
                    col()
                        .items_center()
                        .justify_center()
                        .h(px(
                            (f32::from(w.viewport_size().height) - 256.).clamp(296., 680.)
                        ))
                        .gap(px(10.))
                        .when(available >= 300., |el| el.child(motion::welcome(empty)))
                        .child(
                            div()
                                .text_size(px(19.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(if empty {
                                    self.t("添加第一台主机", "Add your first host")
                                } else {
                                    self.t("未找到主机", "No results found")
                                }),
                        )
                        .child(div().text_color(rgb(MUTED)).child(if empty {
                            self.t(
                                "新建 SSH 连接，或导入已有的 SSH 配置。",
                                "Save an SSH connection or import an existing configuration.",
                            )
                        } else {
                            self.t(
                                "调整搜索条件，或直接输入 SSH 地址。",
                                "Adjust your search or enter an SSH address.",
                            )
                        }))
                        .when(empty && self.panel.is_none(), |el| {
                            el.child(
                                row()
                                    .mt_2()
                                    .child(
                                        first_host_button(self.t("新建主机", "New host")).on_click(
                                            cx.listener(|this, _, w, cx| {
                                                this.open(Page::Host(None), w, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        button("import", I::FileUp, self.t("导入配置", "Import"))
                                            .px_4()
                                            .h(px(35.))
                                            .border_1()
                                            .border_color(rgb(0x333c50))
                                            .bg(rgb(RAISED))
                                            .on_click(cx.listener(|this, _, w, cx| {
                                                this.open(Page::Import, w, cx)
                                            })),
                                    ),
                            )
                        }),
                );
            }
            cards = cards.child(content);
        }
        col()
            .flex_1()
            .h_full()
            .bg(rgb(SIDE))
            .child(self.tools(w, cx))
            .child(
                cards.with_animation(("hosts", self.list as usize), enter(200), |el, p| {
                    el.opacity(p)
                }),
            )
            .when_some(
                self.host_menu
                    .as_ref()
                    .filter(|_| matches!(self.overlay, Overlay::None)),
                |el, menu| el.child(self.host_popup(menu, w, cx)),
            )
    }

    fn detail(&self, h: &Host) -> String {
        let mut detail = String::from("ssh");
        if !h.username.is_empty() {
            detail.push_str(&format!(", {}", h.username))
        }
        if h.port != 22 {
            detail.push_str(&format!(" · {}", h.port))
        }
        if self.list {
            if h.display_name() != h.host {
                detail.push_str(&format!("   ·   {}", h.host))
            }
            if !h.tags.is_empty() {
                detail.push_str(&format!("   ·   {}", h.tags.join("  ")))
            }
        }
        detail
    }
    fn card(&self, id: (&'static str, usize), selected: bool) -> Stateful<Div> {
        row()
            .id(id)
            .group("tile")
            .gap(px(10.))
            .px(px(10.))
            .flex_shrink_0()
            .h(px(if self.list { LIST_HEIGHT } else { 60. }))
            .min_w_0()
            .w_full()
            .rounded(px(15.))
            .bg(rgb(SIDE))
            .border_2()
            .border_color(if selected { rgb(BLUE) } else { rgb(SIDE) })
            .cursor_pointer()
            .hover(move |s| {
                s.bg(rgb(0x32384d))
                    .border_color(rgb(if selected { BLUE } else { 0x32384d }))
            })
            .active(|s| s.bg(rgb(RAISED)).relative().top(px(1.)).opacity(0.85))
    }
    fn labels(&self, name: &str, detail: String) -> Div {
        col()
            .flex_1()
            .gap(px(1.))
            .child(div().truncate().text_size(px(14.)).child(name.to_string()))
            .child(
                div()
                    .truncate()
                    .text_color(rgb(MUTED))
                    .text_size(px(11.))
                    .child(detail),
            )
    }
    fn caption(&self, label: &str, count: usize) -> Div {
        row()
            .text_color(rgb(TEXT))
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(label.to_owned())
            .when(self.list, |e| {
                e.child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(count.to_string()),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn reorder_uses_target_position_and_stable_ids() {
        let mut items = ["a", "b", "c", "d"];
        assert!(move_to(&mut items, &"a", &"c"));
        assert_eq!(items, ["b", "c", "a", "d"]);
        assert!(move_to(&mut items, &"d", &"b"));
        assert_eq!(items, ["d", "b", "c", "a"]);
        assert!(!move_to(&mut items, &"x", &"d"));
        let order = CardOrder::read("manual\nd\nb\nc\na");
        assert!(order.manual);
        assert!(order.rank("d") < order.rank("b") && order.rank("a") < order.rank("new"));
        assert!(!CardOrder::read("auto\nd").manual);
    }

    #[::core::prelude::v1::test]
    fn group_section_reserves_all_rows_in_short_windows() {
        assert_eq!(section_height(0, 1, true), 0.);
        assert_eq!(section_height(7, 1, true), 373.);
        assert_eq!(section_height(7, 3, false), 206.);
        assert_eq!(section_height(7, 4, false), 133.);
    }

    #[::core::prelude::v1::test]
    fn empty_vault_create_action_builds_without_duplicate_hover() {
        let first = first_host_button("新建主机");
        assert_eq!(Element::id(&first), Some("first".into()));
    }

    #[::core::prelude::v1::test]
    fn recent_sort_uses_saved_ids_then_alphabetical_fallback() {
        let alpha = Host {
            label: "alpha".into(),
            ..Default::default()
        };
        let bravo = Host {
            label: "Bravo".into(),
            ..Default::default()
        };
        let charlie = Host {
            label: "Charlie".into(),
            ..Default::default()
        };
        let mut rows = [("b", &bravo), ("a", &alpha), ("c", &charlie)];
        let recent = ["gone".into(), "c".into()];
        sort_hosts(&mut rows, &recent, true, true);
        assert_eq!(rows.map(|(id, _)| id), ["c", "a", "b"]);
        sort_hosts(&mut rows, &recent, false, false);
        assert_eq!(rows.map(|(id, _)| id), ["a", "b", "c"]);
        sort_hosts(&mut rows, &recent, false, true);
        assert_eq!(rows.map(|(id, _)| id), ["c", "b", "a"]);
    }
    #[::core::prelude::v1::test]
    fn global_search_finds_nested_hosts_without_leaking_other_groups() {
        let h = Host {
            label: "开发 Foo".into(),
            group_id: Some("dev".into()),
            tags: vec!["prod".into()],
            ..Default::default()
        };
        assert!(!matches(&h, "", None, None));
        assert!(matches(&h, "开发", None, None));
        assert!(matches(&h, "foo", None, Some("prod")));
        assert!(!matches(&h, "foo", None, Some("local")));
    }
}
