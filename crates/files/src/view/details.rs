use super::*;
use crate::fs::Entry;

pub(super) const ROW_HEIGHT: f32 = 41.;
pub(super) const SIZE_WIDTH: f32 = 84.;
pub(super) const KIND_WIDTH: f32 = 72.;
pub(super) fn date_width(compact: bool) -> f32 {
    if compact { 78. } else { 144. }
}

pub(super) fn size_width(compact: bool) -> f32 {
    if compact { 70. } else { SIZE_WIDTH }
}

pub(super) fn permissions(kind: Kind, bits: Option<u32>, marker: Option<char>) -> String {
    let Some(mode) = bits else {
        return "—".into();
    };
    let mut value = String::with_capacity(11);
    value.push(match kind {
        Kind::Dir => 'd',
        Kind::File => '-',
        Kind::Link => 'l',
        Kind::Other => '?',
    });
    for (shift, special, lower, upper) in [
        (6, 0o4000, 's', 'S'),
        (3, 0o2000, 's', 'S'),
        (0, 0o1000, 't', 'T'),
    ] {
        let group = mode >> shift;
        value.push(if group & 4 != 0 { 'r' } else { '-' });
        value.push(if group & 2 != 0 { 'w' } else { '-' });
        value.push(match (mode & special != 0, group & 1 != 0) {
            (true, true) => lower,
            (true, false) => upper,
            (false, true) => 'x',
            _ => '-',
        });
    }
    value.extend(marker);
    value
}

pub(super) fn kind_name(entry: &Entry, zh: bool) -> String {
    let (cn, en) = match entry.meta.kind {
        Kind::Dir => ("文件夹", "Folder"),
        Kind::Link => ("链接", "Link"),
        Kind::Other => ("其他", "Other"),
        Kind::File => {
            if let Some(ext) = icons::extension(&entry.name) {
                return ext.to_ascii_uppercase();
            }
            ("文件", "File")
        }
    };
    if zh { cn } else { en }.to_owned()
}

pub(super) fn name_cell(name: String, permissions: String) -> Div {
    col()
        .flex_1()
        .child(
            div()
                .text_size(px(12.5))
                .line_height(px(16.))
                .truncate()
                .child(name),
        )
        .child(
            muted()
                .text_size(px(10.5))
                .line_height(px(13.))
                .child(permissions),
        )
}

pub(super) fn detail_cell(width: f32, label: String, color: u32) -> Div {
    muted()
        .text_size(px(11.5))
        .text_color(rgb(color))
        .w(px(width))
        .flex_shrink_0()
        .pl_2()
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn permissions_preserve_type_special_bits_and_unknown_modes() {
        assert_eq!(
            permissions(Kind::Dir, Some(0o40755), Some('@')),
            "drwxr-xr-x@"
        );
        assert_eq!(permissions(Kind::File, Some(0o7641), None), "-rwSr-S--t");
        assert_eq!(
            permissions(Kind::Dir, Some(0o1776), Some('+')),
            "drwxrwxrwT+"
        );
        assert_eq!(permissions(Kind::Link, Some(0o777), None), "lrwxrwxrwx");
        assert_eq!(permissions(Kind::File, None, None), "—");
    }
}
