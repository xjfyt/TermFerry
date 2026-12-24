use super::*;

#[derive(Clone, Copy)]
enum Item {
    Hosts,
    Files,
    Settings,
    Local,
    Palette,
    Quit,
}
const ITEMS: [Item; 6] = [
    Item::Hosts,
    Item::Files,
    Item::Settings,
    Item::Local,
    Item::Palette,
    Item::Quit,
];

impl Desktop {
    pub(super) fn show_app_menu(&mut self, w: &mut Window, cx: &mut Cx) {
        self.host_menu = None;
        self.tab_menu = None;
        self.overlay = Overlay::Menu(0);
        w.focus(&self.root, cx);
        cx.notify();
    }

    fn activate_item(&mut self, item: Item, w: &mut Window, cx: &mut Cx) {
        self.cancel(w, cx);
        match item {
            Item::Hosts => self.select(View::Vault, w, cx),
            Item::Files => self.select(View::Files, w, cx),
            Item::Settings => self.show_settings(w, cx),
            Item::Local => self.spawn_local(Placement::New, w, cx),
            Item::Palette => self.actions(w, cx),
            Item::Quit => {
                if self.ask_quit(w, cx) {
                    w.remove_window()
                }
            }
        }
    }

    pub(super) fn app_menu_key(&mut self, index: usize, key: &str, w: &mut Window, cx: &mut Cx) {
        let n = ITEMS.len();
        self.overlay = Overlay::Menu(match key {
            "up" => (index + n - 1) % n,
            "down" => (index + 1) % n,
            "enter" | "space" => return self.activate_item(ITEMS[index], w, cx),
            "escape" => return self.cancel(w, cx),
            _ => return,
        });
        cx.notify();
    }

    pub(super) fn app_menu(&self, index: usize, w: &Window, cx: &Cx) -> impl IntoElement {
        let mac = cfg!(target_os = "macos");
        let mut panel = col()
            .id("main-menu")
            .w(px(270.))
            .p(px(6.))
            .gap(px(2.))
            .rounded(px(14.))
            .border_1()
            .border_color(rgb(RAISED))
            .bg(rgb(SIDE))
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, w, cx| this.cancel(w, cx)));
        for (i, item) in ITEMS.into_iter().enumerate() {
            let (icon, name, cmd, ctrl) = match item {
                Item::Hosts => (I::Vault, self.t("连接管理", "Connections"), "⌘ J", "Ctrl+1"),
                Item::Files => (I::FolderOpen, "SFTP", "", "Ctrl+2"),
                Item::Settings => (I::Settings, self.t("设置", "Settings"), "⌘ ,", "Ctrl+,"),
                Item::Local => (
                    I::SquareTerminal,
                    self.t("新建本地终端", "New local terminal"),
                    "⌘ L",
                    "Ctrl+Shift+L",
                ),
                Item::Palette => (
                    I::Command,
                    self.t("命令面板", "Command palette"),
                    "⌘ K",
                    "Ctrl+Shift+K",
                ),
                Item::Quit => (I::LogOut, self.t("退出", "Quit"), "⌘ Q", "Ctrl+Shift+Q"),
            };
            if matches!(item, Item::Local | Item::Quit) {
                panel = panel.child(div().h(px(1.)).mx_2().my_1().bg(rgb(RAISED)));
            }
            panel = panel.child(
                row()
                    .id(("menu-entry", i))
                    .role(Role::Button)
                    .aria_label(name)
                    .cursor_pointer()
                    .h(px(32.))
                    .px(px(12.))
                    .rounded(px(9.))
                    .text_size(px(13.))
                    .when(i == index, |s| s.bg(rgb(RAISED)))
                    .hover(|s| s.bg(rgb(RAISED)))
                    .active(|s| s.bg(rgb(0x435071)))
                    .child(glyph(icon, 16., if i == index { TEXT } else { MUTED }))
                    .child(name)
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(if mac { cmd } else { ctrl }),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| this.activate_item(item, w, cx))),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .pt(px(46.))
            .pl(px(if mac && !w.is_fullscreen() { 83. } else { 10. }))
            .child(panel.with_animation("open-main-menu", enter(130), |el, t| {
                el.relative().top(px(-5. * (1. - t))).opacity(t)
            }))
    }
}
