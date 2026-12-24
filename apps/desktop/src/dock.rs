//! One slot for terminal actions, one for SFTP and one for the resource
//! monitor. The three can be open at once without sharing input or a channel.
use super::*;
use crate::chrome::{control, mark};
use Edge::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}
impl Edge {
    pub(super) fn wide(self) -> bool {
        matches!(self, Top | Bottom)
    }
    fn nearest(x: f32, y: f32) -> Option<Self> {
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
            return None;
        }
        [(Left, x), (Right, 1. - x), (Top, y), (Bottom, 1. - y)]
            .into_iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|(_, d)| *d <= 0.36)
            .map(|(e, _)| e)
    }
}

impl Tool {
    fn slot(self) -> usize {
        match self {
            Self::Directory => 0,
            Self::Monitor => 1,
            _ => 2,
        }
    }
}

pub(super) struct Dock {
    sides: [Edge; 3],
    sizes: [f32; 4],
    pub(super) preview: Option<Edge>,
}
const DEFAULT: [f32; 4] = [320., 345., 306., 306.];
impl Default for Dock {
    fn default() -> Self {
        Self {
            sides: [Right, Bottom, Left],
            sizes: DEFAULT,
            preview: None,
        }
    }
}
fn drop_position(w: &Window) -> (Point<Pixels>, Size<Pixels>) {
    let mut p = w.mouse_position();
    let mut size = w.viewport_size();
    p.y -= px(chrome::HEADER_HEIGHT);
    size.height -= px(chrome::HEADER_HEIGHT);
    (p, size)
}
impl Dock {
    fn resize(&mut self, edge: Edge, delta: Point<Pixels>, size: Size<Pixels>) {
        let (d, max, min) = match edge {
            Left => (delta.x, size.width, 290.),
            Right => (size.width - delta.x, size.width, 290.),
            Top => (delta.y, size.height, 190.),
            Bottom => (size.height - delta.y, size.height, 190.),
        };
        self.sizes[edge as usize] = f32::from(d).clamp(min, (f32::from(max) * 0.65).max(min));
    }
    pub(super) fn edge(&self, tool: Tool) -> Edge {
        self.sides[tool.slot()]
    }
    pub(super) fn place(&mut self, tool: Tool, edge: Edge) {
        if let Some(other) = self.sides.iter().position(|e| *e == edge) {
            self.sides.swap(tool.slot(), other);
        } else {
            self.sides[tool.slot()] = edge;
        }
        self.preview = None;
    }
}

#[derive(Clone)]
struct MoveTool(Tool, &'static str);
impl Render for MoveTool {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .bg(rgb(RAISED))
            .text_color(rgb(TEXT))
            .px_3()
            .py_2()
            .rounded_lg()
            .child(self.1)
    }
}
#[derive(Clone, Copy)]
struct SizeTool(Edge);
impl Render for SizeTool {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Desktop {
    fn place_tool(&mut self, tool: Tool, edge: Edge, w: &mut Window, cx: &mut Cx) {
        self.dock.place(tool, edge);
        self.adjust_panels(w, cx);
        cx.notify();
    }

    fn dock_pane(&self, i: usize, tool: Tool, cx: &Cx) -> Div {
        let t = self.tone(i);
        let edge = self.dock.edge(tool);
        let label = match tool {
            Tool::Directory => "SFTP",
            Tool::Monitor => self.t("资源监控", "Resources"),
            _ => self.t("会话工具", "Session tools"),
        };
        let title = if matches!(tool, Tool::Directory | Tool::Monitor) {
            let tab = &self.tabs[i];
            format!("{} · {}", label, tab.panes[tab.active].name(self.prefs.zh))
        } else {
            label.to_owned()
        };
        let mut header = row()
            .gap_0()
            .px_1()
            .h(px(33.))
            .flex_shrink_0()
            .bg(t.surface)
            .child(
                row()
                    .id(("dock-grip", tool.slot()))
                    .gap_1()
                    .px_1()
                    .min_w_0()
                    .h_full()
                    .flex_1()
                    .cursor(CursorStyle::OpenHand)
                    .tooltip(chrome::tip(
                        self.t("拖到上、下、左或右侧停靠", "Drag to any edge to dock"),
                    ))
                    .child(mark(I::Ellipsis, t.muted, 17.))
                    .child(
                        div()
                            .text_color(t.fg)
                            .truncate()
                            .text_size(px(12.))
                            .child(title),
                    )
                    .on_drag(MoveTool(tool, label), |d, _, _, cx| cx.new(|_| d.clone())),
            );
        for (side, icon, title) in [
            (Left, I::ArrowLeft, self.t("停靠左侧", "Dock left")),
            (Top, I::ArrowUp, self.t("停靠上方", "Dock top")),
            (Bottom, I::ArrowDown, self.t("停靠下方", "Dock bottom")),
            (Right, I::ArrowRight, self.t("停靠右侧", "Dock right")),
        ] {
            header = header.child(
                control(
                    ("dock-side", tool.slot() * 4 + side as usize),
                    icon,
                    title,
                    t,
                    edge == side,
                )
                .size(px(24.))
                .on_click(cx.listener(move |this, _, w, cx| this.place_tool(tool, side, w, cx))),
            );
        }
        header = header.child(
            control(
                ("dock-close", tool.slot()),
                I::X,
                self.t("关闭", "Close"),
                t,
                false,
            )
            .size(px(25.))
            .ml_1()
            .on_click(cx.listener(move |this, _, w, cx| this.toggle_tool(tool, w, cx))),
        );
        col().size_full().overflow_hidden().child(header).child(
            col()
                .flex_1()
                .overflow_hidden()
                .child(self.tool_panel(i, tool, cx)),
        )
    }

    fn append_edge(&self, mut layout: Div, i: usize, edge: Edge, cx: &Cx) -> Div {
        // Keep remote channels and list state while the picker uses the
        // available space. The owner check still closes them on host change.
        if self.pane_preview.is_some() {
            return layout;
        }
        let Some(tool) = self
            .tool
            .into_iter()
            .chain(self.session_panels.iter().map(|p| p.tool))
            .find(|&t| self.dock.edge(t) == edge)
        else {
            return layout;
        };
        let dual = self
            .tool
            .into_iter()
            .chain(self.session_panels.iter().map(|p| p.tool))
            .any(|t| {
                let e = self.dock.edge(t);
                e != edge && e.wide() == edge.wide()
            });
        let limit = relative(if dual { 0.335 } else { 0.65 });
        let extent = px(self.dock.sizes[edge as usize]);
        let area = col()
            .flex_shrink_0()
            .when(edge.wide(), |d| d.h(extent).max_h(limit).w_full())
            .when(!edge.wide(), |d| d.w(extent).max_w(limit).h_full())
            .child(self.dock_pane(i, tool, cx));
        let t = self.tone(i);
        let divider = div()
            .id(("size-tool", edge as usize))
            .flex_shrink_0()
            .bg(t.hover)
            .hover(move |d| d.bg(t.selected))
            .when(edge.wide(), |d| {
                d.w_full().h(px(5.)).cursor(CursorStyle::ResizeUpDown)
            })
            .when(!edge.wide(), |d| {
                d.h_full().w(px(5.)).cursor(CursorStyle::ResizeLeftRight)
            })
            .on_drag(SizeTool(edge), |d, _, _, cx| cx.new(|_| *d))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if e.click_count() == 2 {
                    this.dock.sizes[edge as usize] = DEFAULT[edge as usize];
                    cx.notify();
                }
            }));
        layout = if matches!(edge, Top | Left) {
            layout.child(area).child(divider)
        } else {
            layout.child(divider).child(area)
        };
        layout
    }

    pub(super) fn docked_workspace(&self, i: usize, layout: Div, cx: &Cx) -> Div {
        let t = self.tone(i);
        let middle = self
            .append_edge(div().flex().flex_1().min_h_0().min_w_0(), i, Left, cx)
            .child(layout);
        let middle = self.append_edge(middle, i, Right, cx);
        let outer = self
            .append_edge(col().size_full().bg(t.bg), i, Top, cx)
            .child(middle);
        let mut outer = self
            .append_edge(outer, i, Bottom, cx)
            .relative()
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<SizeTool>, _, cx| {
                let edge = e.drag(cx).0;
                let delta = e.event.position - e.bounds.origin;
                let size = e.bounds.size;
                this.dock.resize(edge, delta, size);
                cx.notify();
            }))
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<MoveTool>, _, cx| {
                let delta = e.event.position - e.bounds.origin;
                let next = Edge::nearest(
                    delta.x / e.bounds.size.width,
                    delta.y / e.bounds.size.height,
                );
                if next != this.dock.preview {
                    this.dock.preview = next;
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, d: &MoveTool, w, cx| {
                let (p, s) = drop_position(w);
                this.dock.preview = None;
                if let Some(edge) = Edge::nearest(p.x / s.width, p.y / s.height) {
                    this.place_tool(d.0, edge, w, cx);
                }
                cx.notify();
            }))
            .on_drop(cx.listener(|this, d: &SizeTool, w, cx| {
                let (p, s) = drop_position(w);
                this.dock.resize(d.0, p, s);
                cx.notify();
            }));
        if let Some(edge) = self.dock.preview.filter(|_| cx.has_active_drag()) {
            outer = outer.child(
                div()
                    .absolute()
                    .bg(t.selected.opacity(0.45))
                    .border_2()
                    .border_color(t.fg)
                    .rounded_lg()
                    .when(edge.wide(), |d| d.left_0().w_full().h(relative(0.33)))
                    .when(!edge.wide(), |d| d.top_0().h_full().w(relative(0.33)))
                    .when(edge == Left, |d| d.left_0())
                    .when(edge == Right, |d| d.right_0())
                    .when(edge == Top, |d| d.top_0())
                    .when(edge == Bottom, |d| d.bottom_0()),
            );
        }
        outer
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn drop_swaps_occupied_edges_and_center_cancels() {
        let mut dock = Dock::default();
        assert_eq!(Edge::nearest(0.5, 0.5), None);
        assert_eq!(Edge::nearest(0.45, 0.9), Some(Bottom));
        dock.place(Tool::Directory, Bottom);
        assert_eq!(dock.edge(Tool::Monitor), Right);
        dock.place(Tool::Find, Top);
        assert_eq!(dock.edge(Tool::Snippets), Top);
        assert_eq!(dock.edge(Tool::Directory), Bottom);
    }
}
