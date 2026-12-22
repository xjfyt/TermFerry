//! Local, monochrome OS silhouettes. No application asset source is required.
use gpui_kit::{Div, ParentElement, Styled, div, px, rgb, svg};

macro_rules! mark {
    ($color:literal, $name:literal) => {
        (
            $color,
            include_bytes!(concat!("../assets/", $name, ".svg")).as_slice(),
        )
    };
}

fn artwork(slug: &str) -> (u32, &'static [u8]) {
    // Keep aliases for /etc/os-release IDs distinct from host display names.
    match slug.trim().to_ascii_lowercase().as_str() {
        "ubuntu" => mark!(0xe95420, "ubuntu"),
        "debian" => mark!(0xc00048, "debian"),
        "centos" | "centos-stream" => mark!(0x8b368e, "centos"),
        "fedora" => mark!(0x3268ab, "fedora"),
        "rocky" | "rockylinux" => mark!(0x008b6a, "rocky"),
        "alma" | "almalinux" => mark!(0x126784, "alma"),
        "rhel" | "redhat" | "redhatenterpriseserver" => mark!(0xc71822, "rhel"),
        "alpine" | "alpinelinux" => mark!(0x0d597f, "alpine"),
        "arch" | "archlinux" => mark!(0x137eb9, "arch"),
        "suse" | "opensuse" | "opensuse-leap" | "opensuse-tumbleweed" | "sles" | "sled" => {
            mark!(0x378530, "suse")
        }
        "linux" | "gnu/linux" => mark!(0x344458, "linux"),
        "macos" | "darwin" | "mac" | "osx" => mark!(0x5e6980, "macos"),
        "windows" | "windows_nt" | "win32" | "win64" => mark!(0x0078d4, "windows"),
        "freebsd" => mark!(0xb82d25, "freebsd"),
        "openbsd" => mark!(0xc28204, "openbsd"),
        "android" => mark!(0x008360, "android"),
        "raspbian" | "raspberrypi" | "raspberrypi-os" => mark!(0xb72d55, "raspbian"),
        _ => mark!(0x087ed6, "server"),
    }
}

/// A single-colour silhouette for terminal tabs.
pub fn symbol(slug: &str, size: f32, color: gpui_kit::Rgba) -> impl gpui_kit::IntoElement {
    let (_, bytes) = artwork(slug);
    svg()
        .data(bytes)
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

/// Render the operating-system badge at a given logical size, e.g. 20 or 40 px.
/// An unknown or empty slug never implies Linux or a successful OS probe.
pub fn badge(slug: &str, size: f32) -> Div {
    let (background, bytes) = artwork(slug);
    div()
        .flex()
        .flex_shrink_0()
        .size(px(size))
        .rounded(px(size * 0.24))
        .bg(rgb(background))
        .items_center()
        .justify_center()
        .child(
            svg()
                .data(bytes)
                .size(px((size * 0.8).round()))
                .flex_shrink_0()
                .text_color(rgb(0xffffff)),
        )
}

pub mod palette;
