//! Short, one-shot transitions. Retain stable GPUI element IDs, especially
//! when the sync status updates. Terminal content never participates.
use super::*;

pub(super) fn enter(ms: u64) -> Animation {
    Animation::new(Duration::from_millis(ms)).with_easing(|p| 1.0 - (1.0 - p).powi(3))
}

pub(super) fn glyph(name: I, size: f32, color: u32) -> impl IntoElement {
    svg()
        .path(name.path())
        .size(px(size))
        .flex_shrink_0()
        .text_color(rgb(color))
}

/// Terminal with a file and a host on either side. The dots suggest the
/// connection path without suggesting that any session is already active.
pub(super) fn welcome(empty: bool) -> Div {
    let mut scene = div().relative().w(px(264.)).h(px(120.)).flex_shrink_0();
    for i in 0usize..2 {
        let start = if i == 0 { 56. } else { 190. };
        for n in 0..4 {
            scene = scene.child(
                div()
                    .absolute()
                    .left(px(start + n as f32 * 6.))
                    .top(px(64.))
                    .rounded_full()
                    .size(px(3.))
                    .bg(rgb(0x42516c)),
            );
        }
        let (left, icon, tint, bg) = if i == 0 {
            (6., I::FolderOpen, 0xabb8ff, 0x262e49)
        } else {
            (216., I::Server, 0x77d9d5, 0x1c363d)
        };
        scene = scene.child(
            row()
                .absolute()
                .left(px(left))
                .size(px(42.))
                .rounded(px(13.))
                .justify_center()
                .bg(rgb(bg))
                .border_1()
                .border_color(rgba(0xffffff10))
                .child(glyph(icon, 21., tint))
                .with_animation(("welcome-side", i), enter(420), |el, p| {
                    el.top(px(44. + (1. - p) * 15.)).opacity(p)
                }),
        );
    }
    let mut chrome = row()
        .h(px(23.))
        .px_2()
        .gap(px(4.))
        .rounded_t(px(13.))
        .bg(rgb(0x334463));
    for color in [0x7692ba, 0x6081ac, 0x536e96] {
        chrome = chrome.child(div().rounded_full().bg(rgb(color)).size(px(5.)));
    }
    let shell = col()
        .absolute()
        .left(px(81.))
        .w(px(102.))
        .h(px(80.))
        .bg(rgb(0x202c41))
        .rounded(px(14.))
        .border_1()
        .border_color(rgb(0x405777))
        .shadow_lg()
        .overflow_hidden()
        .child(chrome)
        .child(row().flex_1().justify_center().child(glyph(
            if empty { I::Terminal } else { I::Search },
            32.,
            0x83baff,
        )))
        .with_animation("welcome-shell", enter(325), |el, p| {
            el.top(px(22. + (1. - p) * 14.)).opacity(p)
        });
    scene.child(shell)
}

impl Desktop {
    // Keep presses off text fields, terminal grids and file drags. This
    // decoration never occludes a hit target or changes layout.
    pub(super) fn pressed(&mut self, e: &MouseDownEvent, _: &mut Window, cx: &mut Cx) {
        let pos = e.position;
        if self.closing.is_some()
            || self.pending.is_some()
            || !matches!(self.overlay, Overlay::None)
            || !(pos.y < px(51.) || self.view == View::Vault && pos.x < px(185.))
        {
            return;
        }
        let seq = self.press.map_or(0, |(_, n)| n.wrapping_add(1));
        self.press = Some((pos, seq));
        cx.notify();
    }
}
pub(super) fn pulse((pos, id): (Point<Pixels>, usize)) -> impl IntoElement {
    div()
        .absolute()
        .rounded_full()
        .bg(rgba(0xc1dfff32))
        .with_animation(("press", id), enter(260), move |el, p| {
            let radius = px(4. + p * 16.);
            el.size(radius * 2.)
                .left(pos.x - radius)
                .top(pos.y - radius)
                .opacity(1. - p)
        })
}
