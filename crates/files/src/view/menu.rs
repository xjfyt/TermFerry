use super::*;
use component::menu::{PopupMenu, PopupMenuItem};

pub(super) struct Menu {
    position: Point<Pixels>,
    side: Side,
    serial: usize,
    entity: Entity<PopupMenu>,
    _dismiss: Subscription,
}

#[derive(Clone, Copy)]
enum Command {
    Home,
    Edit,
    Copy,
    Hidden,
    Folder,
    Switch,
    Browse,
    Send,
    Open,
    Delete,
}

impl Files {
    pub(super) fn open_menu(
        &mut self,
        side: Side,
        index: Option<usize>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use Command::*;
        let pane = self.pane(side);
        if pane.loading {
            return;
        }
        let serial = pane.serial;
        let local = side == Side::Local;
        let kind = index
            .and_then(|i| pane.listing.entries.get(i))
            .map(|e| e.meta.kind);
        if index.is_some() {
            if !matches!(kind, Some(Kind::Dir | Kind::File)) {
                return;
            }
            self.prompt = None;
            self.pane_mut(side).selected = index;
        }
        let option = |icon: I, label: &'static str, command| {
            PopupMenuItem::new(label)
                .icon(component::Icon::default().path(icon.path()))
                .on_click(cx.listener(move |this, _, w, cx| {
                    let pane = this.pane(side);
                    // A listing may have completed or changed while the popup was visible.
                    if pane.serial != serial
                        || pane.loading
                        || (index.is_some() && pane.selected != index)
                    {
                        return;
                    }
                    this.run_command(side, index, command, w, cx);
                }))
        };
        let items = if let Some(kind) = kind {
            let mut items = Vec::new();
            if kind == Kind::Dir {
                items.push(option(
                    I::FolderOpen,
                    self.tr("打开目录", "Open folder"),
                    Browse,
                ));
            } else if local {
                items.push(
                    option(I::ExternalLink, self.tr("打开方式…", "Open with…"), Open)
                        .disabled(self.busy() || self.retry.is_some()),
                );
            }
            let dest = self.pane(side.other());
            items.push(
                if local {
                    option(I::ArrowRight, self.tr("上传", "Upload"), Send)
                } else {
                    option(I::ArrowLeft, self.tr("下载", "Download"), Send)
                }
                .disabled(
                    self.session.is_none()
                        || dest.listing.path.is_empty()
                        || dest.loading
                        || self.working,
                ),
            );
            items.push(option(I::Copy, self.tr("复制路径", "Copy path"), Copy));
            items.push(PopupMenuItem::separator());
            items.push(
                option(I::Trash, self.tr("删除…", "Delete…"), Delete)
                    .danger()
                    .disabled(self.busy() || self.retry.is_some()),
            );
            items
        } else {
            let empty = self.pane(side).listing.path.is_empty();
            let mut items = vec![
                option(I::House, self.tr("主目录", "Home directory"), Home),
                option(I::Pencil, self.tr("编辑路径", "Edit path"), Edit),
                option(I::Copy, self.tr("复制目录路径", "Copy folder path"), Copy).disabled(empty),
                PopupMenuItem::separator(),
                option(I::FolderPlus, self.tr("新建文件夹", "New folder"), Folder).disabled(empty),
                option(I::Eye, self.tr("显示隐藏项", "Show hidden files"), Hidden)
                    .checked(self.show_hidden),
            ];
            if !local {
                items.push(PopupMenuItem::separator());
                items.push(
                    option(
                        I::ArrowRightLeft,
                        self.tr("切换主机", "Switch host"),
                        Switch,
                    )
                    .disabled(self.busy()),
                );
            }
            items
        };
        let previous = window.focused(cx);
        let entity = PopupMenu::build(window, cx, |mut menu, _, _| {
            if let Some(handle) = previous {
                menu = menu.action_context(handle);
            }
            for item in items {
                menu = menu.item(item);
            }
            menu.min_w(px(190.))
        });
        let dismiss = cx.subscribe(&entity, |this, entity, _: &DismissEvent, cx| {
            if this.view.menu.as_ref().is_some_and(|m| m.entity == entity) {
                this.view.menu = None;
                cx.notify();
            }
        });
        entity.focus_handle(cx).focus(window, cx);
        self.view.menu = Some(Menu {
            side,
            serial,
            position,
            entity,
            _dismiss: dismiss,
        });
        cx.notify();
    }

    fn run_command(
        &mut self,
        side: Side,
        index: Option<usize>,
        command: Command,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use Command::*;
        let pane = self.pane(side);
        let dir = &pane.listing.path;
        let entry = index.and_then(|i| pane.listing.entries.get(i));
        match command {
            Home => {
                let path = if side == Side::Remote {
                    Some(".".to_owned())
                } else {
                    std::env::home_dir().and_then(|p| p.into_os_string().into_string().ok())
                };
                if let Some(path) = path {
                    self.load(side, path, false, w, cx);
                }
            }
            Edit => self.edit_path(side, w, cx),
            Copy => {
                let path = match entry {
                    Some(e) => side.join(dir, &e.name).ok(),
                    None => Some(dir.clone()),
                };
                if let Some(path) = path {
                    cx.write_to_clipboard(ClipboardItem::new_string(path));
                }
            }
            Hidden => self.toggle_hidden(cx),
            Folder => {
                self.prompt = None;
                self.mkdir = Some(side);
                self.new_name.update(cx, |field, cx| {
                    field.set_value("", w, cx);
                    field.focus(w, cx)
                });
            }
            Switch => {
                self.view.search[side as usize] = false;
                self.disconnect(w, cx);
            }
            Browse => {
                if let Some(i) = index {
                    self.activate(side, i, w, cx)
                }
            }
            Send => {
                if let Some(e) = entry {
                    self.enqueue(side, dir.clone(), e.name.clone(), w, cx)
                }
            }
            Open | Delete => self.ask(side, matches!(command, Delete), w, cx),
        }
        cx.notify();
    }

    pub(super) fn render_menu(&self) -> Option<AnyElement> {
        let menu = self.view.menu.as_ref()?;
        if self.pane(menu.side).serial != menu.serial {
            return None;
        }
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(px(8.))
                    .child(menu.entity.clone()),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}
