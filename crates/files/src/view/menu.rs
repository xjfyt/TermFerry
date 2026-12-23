use super::*;
use component::menu::{PopupMenu, PopupMenuItem};

pub(super) struct Menu {
    position: Point<Pixels>,
    side: Panel,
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

// The arrow follows the screen position, while the verb follows the endpoints.
fn transfer_action(from: Panel, source: Side, target: Side) -> (I, &'static str, &'static str) {
    let arrow = match from {
        Panel::Left => I::ArrowRight,
        Panel::Right => I::ArrowLeft,
    };
    let (zh, en) = match (source, target) {
        (Side::Local, Side::Remote) => ("上传", "Upload"),
        (Side::Remote, Side::Local) => ("下载", "Download"),
        _ if from == Panel::Left => ("复制到右栏", "Copy to right"),
        _ => ("复制到左栏", "Copy to left"),
    };
    (arrow, zh, en)
}

impl Files {
    pub(super) fn open_menu(
        &mut self,
        side: Panel,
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
        let local = pane.kind() == Side::Local;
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
        let target_serial = self.pane(side.other()).serial;
        let option = |icon: I, label: &'static str, command| {
            PopupMenuItem::new(label)
                .icon(component::Icon::default().path(icon.path()))
                .on_click(cx.listener(move |this, _, w, cx| {
                    let pane = this.pane(side);
                    // A listing may have completed or changed while the popup was visible.
                    if pane.serial != serial
                        || pane.picker.stage != Stage::Files
                        || pane.loading
                        || (matches!(command, Send)
                            && this.pane(side.other()).serial != target_serial)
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
                        .disabled(!self.can_operate()),
                );
            }
            let dest = self.pane(side.other());
            let (arrow, zh, en) = transfer_action(side, self.pane(side).kind(), dest.kind());
            items.push(
                option(arrow, self.tr(zh, en), Send)
                    .disabled(!dest.ready() || self.working || self.export.is_some()),
            );
            items.push(option(I::Copy, self.tr("复制路径", "Copy path"), Copy));
            items.push(PopupMenuItem::separator());
            items.push(
                option(I::Trash, self.tr("删除…", "Delete…"), Delete)
                    .danger()
                    .disabled(!self.can_operate()),
            );
            items
        } else {
            let empty = self.pane(side).listing.path.is_empty();
            vec![
                option(I::House, self.tr("主目录", "Home directory"), Home),
                option(I::Pencil, self.tr("编辑路径", "Edit path"), Edit),
                option(I::Copy, self.tr("复制目录路径", "Copy folder path"), Copy).disabled(empty),
                PopupMenuItem::separator(),
                option(I::FolderPlus, self.tr("新建文件夹", "New folder"), Folder)
                    .disabled(empty || !self.can_operate()),
                option(I::Eye, self.tr("显示隐藏项", "Show hidden files"), Hidden)
                    .checked(self.show_hidden),
                PopupMenuItem::separator(),
                option(
                    I::ArrowRightLeft,
                    self.tr("切换主机", "Switch host"),
                    Switch,
                )
                .disabled(!self.can_switch_host(side)),
            ]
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
        side: Panel,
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
                let path = if pane.kind() == Side::Remote {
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
                    Some(e) => pane.kind().join(dir, &e.name).ok(),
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
            Switch => self.select_host(side, w, cx),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn transfer_action_follows_swapped_and_matching_endpoints() {
        use Panel::{Left, Right};
        use Side::{Local, Remote};
        for (from, source, target, label) in [
            (Right, Local, Remote, "上传"),
            (Left, Remote, Local, "下载"),
            (Left, Remote, Remote, "复制到右栏"),
            (Right, Remote, Remote, "复制到左栏"),
            (Right, Local, Local, "复制到左栏"),
        ] {
            let (arrow, zh, _) = transfer_action(from, source, target);
            assert_eq!(zh, label);
            assert!(
                arrow
                    == if from == Left {
                        I::ArrowRight
                    } else {
                        I::ArrowLeft
                    }
            );
        }
    }
}
