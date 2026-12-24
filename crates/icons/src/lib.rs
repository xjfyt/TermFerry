//! Embedded desktop symbols, host-group badges and operating-system badges.
use gpui_kit::{Div, ParentElement, Styled, div, linear_color_stop, linear_gradient, px, rgb, svg};

struct Artwork {
    mask: &'static [u8],
    ramp: [u32; 2],
    scale: f32,
    ink: u32,
    accents: &'static [(u32, &'static [u8])],
}

macro_rules! mark {
    ($name:literal, $light:literal, $dark:literal, $scale:literal) => {
        Artwork {
            mask: include_bytes!(concat!("../assets/", $name, ".svg")),
            ramp: [$light, $dark],
            scale: $scale,
            ink: 0xffffff,
            accents: &[],
        }
    };
}

fn artwork(slug: &str) -> Artwork {
    // Keep aliases for /etc/os-release IDs distinct from host display names.
    match slug.trim().to_ascii_lowercase().as_str() {
        "ubuntu" => mark!("ubuntu", 0xff7335, 0xd43e10, 0.84),
        "debian" => mark!("debian", 0xe51c62, 0xa30037, 0.84),
        "centos" | "centos-stream" => mark!("centos", 0x9b4dba, 0x572477, 0.86),
        "fedora" => mark!("fedora", 0x418dd2, 0x214d9d, 0.82),
        "rocky" | "rockylinux" => mark!("rocky", 0x0fbc91, 0x00785f, 0.80),
        "alma" | "almalinux" => mark!("alma", 0x248fa3, 0x09446b, 0.80),
        "rhel" | "redhat" | "redhatenterpriseserver" => mark!("rhel", 0xef413c, 0xaf081d, 0.82),
        "alpine" | "alpinelinux" => mark!("alpine", 0x218bbb, 0x084d72, 0.84),
        "arch" | "archlinux" => mark!("arch", 0x22a9e6, 0x066da6, 0.84),
        "suse" | "opensuse" | "opensuse-leap" | "opensuse-tumbleweed" | "sles" | "sled" => {
            mark!("suse", 0x60b841, 0x23702d, 0.84)
        }
        "alinux" | "aliyunlinux" => mark!("alinux", 0xff922e, 0xe64e00, 0.84),
        "anolis" => mark!("anolis", 0x00b6a3, 0x00577c, 0.84),
        "tencentos" | "tlinux" => mark!("tencentos", 0x16baff, 0x104be0, 0.86),
        "opencloudos" => mark!("opencloudos", 0x587df8, 0x3334aa, 0.86),
        "hce" => mark!("hce", 0xf34e58, 0xa50a35, 0.86),
        "euleros" => mark!("euleros", 0xdb3c59, 0x83205e, 0.80),
        "openeuler" => mark!("openeuler", 0x3895ff, 0x2938ba, 0.82),
        "linux" | "gnu/linux" => Artwork {
            ink: 0x182334,
            accents: &[
                (0xffffff, include_bytes!("../assets/linux-bib.svg")),
                (0xffb12e, include_bytes!("../assets/linux-gold.svg")),
            ],
            ..mark!("linux", 0xd9e8fa, 0x87a5cb, 0.86)
        },
        "macos" | "darwin" | "mac" | "osx" => Artwork {
            ink: 0x222d41,
            ..mark!("macos", 0xf1f5ff, 0xb1bfd7, 0.76)
        },
        "windows" | "windows_nt" | "win32" | "win64" => mark!("windows", 0x1aaff5, 0x0851cf, 0.75),
        "freebsd" => mark!("freebsd", 0xee483c, 0x9b191a, 0.80),
        "openbsd" => mark!("openbsd", 0xe9a428, 0xb66a00, 0.85),
        "android" => mark!("android", 0x10bd7f, 0x007457, 0.83),
        "raspbian" | "raspberrypi" | "raspberrypi-os" => {
            mark!("raspbian", 0xd63e71, 0x97163d, 0.80)
        }
        _ => mark!("server", 0x309eff, 0x185ccd, 0.80),
    }
}

/// Keep toolbar, menu and tab variants on the same artwork. Let the caller
/// supply the ink so that cutouts work on light and terminal-themed surfaces.
pub fn glyph(
    name: gpui_kit::assets::IconName,
    color: gpui_kit::Rgba,
    size: f32,
) -> impl gpui_kit::IntoElement {
    use gpui_kit::assets::IconName as I;
    let mask = match name {
        I::KeyRound => svg().data(include_bytes!("../assets/credential-key.svg")),
        I::Vault => svg().data(include_bytes!("../assets/connections.svg")),
        I::FolderOpen => svg().data(include_bytes!("../assets/folder.svg")),
        I::FolderPlus => svg().data(include_bytes!("../assets/folder-plus.svg")),
        _ => svg().path(name.path()),
    };
    mask.size(px(size)).flex_shrink_0().text_color(color)
}

pub fn credential_badge(key: bool, size: f32) -> Div {
    let mask: &'static [u8] = if key {
        include_bytes!("../assets/credential-key.svg")
    } else {
        include_bytes!("../assets/credential-id.svg")
    };
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(px(size))
        .rounded(px(size * 0.3))
        .bg(rgb(0x064a7a))
        .child(
            svg()
                .data(mask)
                .size(px(size * 0.52))
                .text_color(rgb(0xffffff)),
        )
}

/// Group and host badges share the same footprint in both grid and list views.
pub fn group_badge(size: f32) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(px(size))
        .rounded(px(size * 0.3))
        .bg(rgb(0x064a7a))
        .child(
            svg()
                .data(include_bytes!("../assets/group.svg"))
                .size(px(size * 0.5))
                .text_color(rgb(0xffffff)),
        )
}

/// A single-colour silhouette for terminal tabs.
pub fn symbol(slug: &str, size: f32, color: gpui_kit::Rgba) -> impl gpui_kit::IntoElement {
    svg()
        .data(artwork(slug).mask)
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

/// Render the operating-system badge at a given logical size, e.g. 20 or 40 px.
/// An unknown or empty slug never implies Linux or a successful OS probe.
pub fn badge(slug: &str, size: f32) -> Div {
    let art = artwork(slug);
    // Snap the inset, not the glyph size. The two edges stay aligned even
    // on odd-sized controls, and all SVG layers share the same pixel bounds.
    let inset = ((1. - art.scale) * size * 0.5).round();
    let layer = |ink, mask: &'static [u8]| {
        svg()
            .data(mask)
            .absolute()
            .top(px(inset))
            .left(px(inset))
            .size(px(size - 2. * inset))
            .text_color(rgb(ink))
    };
    div()
        .relative()
        .flex_shrink_0()
        .size(px(size))
        .rounded(px(size * 0.26))
        .bg(linear_gradient(
            155.,
            linear_color_stop(rgb(art.ramp[0]), 0.),
            linear_color_stop(rgb(art.ramp[1]), 1.),
        ))
        .child(layer(art.ink, art.mask))
        .children(art.accents.iter().map(|&(ink, mask)| layer(ink, mask)))
}

pub mod palette;
