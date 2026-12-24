//! Shared native UI surfaces. Terminal ANSI and preview colors bypass this palette.
use std::cell::Cell;
thread_local! {
    static LIGHT: Cell<bool> = const { Cell::new(false) };
}
pub fn set_light(light: bool) {
    LIGHT.set(light);
}
pub fn ui_rgb(value: u32) -> gpui_kit::Rgba {
    gpui_kit::rgb(if LIGHT.get() {
        match value {
            0x131727 | 0x1c2031 | 0x151821 => 0xf2f4f8,
            0x282c3e | 0x1c202c | 0x242a39 | 0x212633 => 0xffffff,
            0x3c404f => 0xe5e9f1,
            0x474b59 | 0x32384d | 0x30394d | 0x303748 | 0x292f3e => 0xdce2ec,
            0x3c4256 | 0x374052 | 0x303747 | 0x363e50 | 0x444859 | 0x2c3343 => 0xe4e9f2,
            0x535763 | 0x32496c | 0x365780 => 0xc5dcfa,
            0xffffff | 0xe8edf7 | 0xc9d4e9 => 0x192039,
            0x999eb1 | 0x99a6bf | 0x969bb0 => 0x58617a,
            0x84b7ff | 0x89b7ff | 0x6ba5ff => 0x135cad,
            0x83ddc1 | 0x8de2c2 | 0x80e1c6 => 0x047358,
            0xf8bd7a => 0x985206,
            0xff616b | 0xff9ca6 | 0xff9caa => 0xb02842,
            _ => value,
        }
    } else {
        value
    })
}
