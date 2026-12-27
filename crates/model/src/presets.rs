//! Shared names and colours for the editor, live terminal and theme samples.
use super::Host;

pub const OS_ICONS: &[(&str, &str)] = &[
    ("ubuntu", "Ubuntu"),
    ("debian", "Debian"),
    ("centos", "CentOS"),
    ("fedora", "Fedora"),
    ("rocky", "Rocky Linux"),
    ("alma", "AlmaLinux"),
    ("rhel", "Red Hat"),
    ("alpine", "Alpine"),
    ("arch", "Arch Linux"),
    ("suse", "openSUSE"),
    ("alinux", "Alibaba Cloud Linux"),
    ("anolis", "Anolis OS"),
    ("tencentos", "TencentOS Server"),
    ("opencloudos", "OpenCloudOS"),
    ("hce", "Huawei Cloud EulerOS"),
    ("euleros", "EulerOS"),
    ("openeuler", "openEuler"),
    ("linux", "Linux"),
    ("macos", "macOS"),
    ("windows", "Windows"),
    ("freebsd", "FreeBSD"),
    ("openbsd", "OpenBSD"),
    ("android", "Android"),
    ("raspbian", "Raspberry Pi OS"),
];

pub fn os_cache_key(host: &Host) -> String {
    format!(
        "os:{}:{}:{}",
        host.jump_id.as_deref().unwrap_or_default(),
        host.port,
        host.host.trim().to_ascii_lowercase()
    )
}

macro_rules! themes {
    ($($name:literal, $label:literal, $bg:literal, $fg:literal, $cursor:literal;)*) => {
        pub const TERMINAL_THEMES:&[(&str,&str)]=&[$(($name,$label)),*];
        pub fn terminal_palette(name:&str)->(u32,u32,u32){
            match name { $($name=>($bg,$fg,$cursor),)* _ => (0x000000,0x00ff00,0x23ff18) }
        }
    }
}
themes! {
    "dark","TermFerry Dark",0x151b29,0xe1e6f0,0x91caff;
    "light","TermFerry Light",0xf8fafc,0x273142,0x2161c0;
    "homebrew","Homebrew",0x000000,0x00ff00,0x23ff18;
    "pro","Pro",0x000000,0xf2f2f2,0xcacaca;
    "forest","Forest",0x112622,0xbde6c8,0x7be2b4;
    "paper","Paper",0xfff9e8,0x3e3931,0xcf6925;
    "hacker-blue","Hacker Blue",0x020715,0x02bbff,0x83e6ff;
    "hacker-green","Hacker Green",0x031000,0x26ed24,0xa2ff86;
    "hacker-red","Hacker Red",0x200101,0xeb3d39,0xff817b;
    "ocean","Ocean",0x234faa,0xf7f7f7,0x68edb1;
    "tokyo-night","Tokyo Night",0x1a1b26,0xc0caf5,0xbb9af7;
    "tokyo-day","Tokyo Day",0xe1e2e7,0x3760bf,0x9854f1;
    "solarized-dark","Solarized Dark",0x002b36,0x93a1a1,0x2aa198;
    "solarized-light","Solarized Light",0xfdf6e3,0x586e75,0x268bd2;
    "dracula","Dracula",0x282a36,0xf8f8f2,0xff79c6;
    "monokai","Monokai",0x272822,0xf8f8f2,0xf8b64c;
    "nord-dark","Nord Dark",0x2e3440,0xd8dee9,0x88c0d0;
    "nord-light","Nord Light",0xeceff4,0x2e3440,0x5e81ac;
    "gruvbox-dark","Gruvbox Dark",0x282828,0xebdbb2,0xfabd2f;
    "gruvbox-light","Gruvbox Light",0xfbf1c7,0x3c3836,0x9d0006;
    "mocha","Catppuccin Mocha",0x1e1e2e,0xcdd6f4,0xf5e0dc;
    "latte","Catppuccin Latte",0xeff1f5,0x4c4f69,0xdc8a78;
    "wave","Kanagawa Wave",0x1f1f28,0xdcd7ba,0xc8c093;
    "rose-pine","Rosé Pine",0x191724,0xe0def4,0xebbcba;
    "pine-moon","Rosé Pine Moon",0x232136,0xe0def4,0xc4a7e7;
    "pine-dawn","Rosé Pine Dawn",0xfaf4ed,0x575279,0x907aa9;
    "frappe","Catppuccin Frappé",0x303446,0xc6d0f5,0xf2d5cf;
    "macchiato","Catppuccin Macchiato",0x24273a,0xcad3f5,0xf4dbd6;
    "one-dark","One Dark",0x282c34,0xabb2bf,0x61afef;
    "one-light","One Light",0xfafafa,0x383a42,0x4078f2;
    "everforest","Everforest",0x2d353b,0xd3c6aa,0xa7c080;
    "everforest-light","Everforest Light",0xfdf6e3,0x5c6a72,0x8da101;
    "dusk","Dusk",0x251e34,0xeadcff,0xfa9db2;
    "harbor","Harbor",0x11283b,0xc8e8ff,0x7ef2e9;
    "amber","Amber CRT",0x160e01,0xffc050,0xffdda3;
    "graphite","Graphite",0x212121,0xe6e6e6,0xbcbcbc;
    "ink","Ink",0xf2f3f4,0x273038,0x0a6ca6;
    "orchid","Orchid",0xf7effc,0x433554,0x8a44a9;
    "alpine","Alpine",0xe9f3ef,0x214738,0x137363;
    "twilight","Twilight",0x141414,0xf7f7f7,0xcf6a4c;
}
#[derive(Clone, Copy, serde::Serialize, Default)]
pub struct TerminalColors {
    pub background: u32,
    pub foreground: u32,
    pub cursor: u32,
    pub ansi: [u32; 16],
}

pub const TERMINAL_SELECTION_BACKGROUND: u32 = 0x355e97;
pub const TERMINAL_SELECTION_FOREGROUND: u32 = 0xffffff;

static DARK: TerminalColors = TerminalColors {
    background: 0x161a29,
    foreground: 0xdfe6f5,
    cursor: 0x8fcaff,
    ansi: [
        0x242839, 0xf47d95, 0x94dba5, 0xffce80, 0x75afff, 0xc9a0f5, 0x75d5dd, 0xcdd4e2, 0x69748c,
        0xff99ab, 0xbaf3bf, 0xffdf98, 0x98caff, 0xe3b4ff, 0x98f3e6, 0xffffff,
    ],
};
static FOREST: TerminalColors = TerminalColors {
    background: 0x101f20,
    foreground: 0xd4eee1,
    cursor: 0x86e8bd,
    ansi: [
        0x253b3c, 0xf88280, 0x7dd595, 0xe7cc89, 0x7cbad9, 0xd7a3e8, 0x68cdc3, 0xc7dcd7, 0x648381,
        0xffa39b, 0xa9ecb3, 0xffe4aa, 0x9cd8f7, 0xecc1f6, 0x87efda, 0xf8fff9,
    ],
};
static PAPER: TerminalColors = TerminalColors {
    background: 0xfaf7ef,
    foreground: 0x292e3b,
    cursor: 0x2264a1,
    ansi: [
        0x232a30, 0x9e324a, 0x286a48, 0x8c5e0f, 0x2859a8, 0x733e8a, 0x006765, 0xc8c6c0, 0x656a74,
        0xbe3549, 0x12794f, 0xb06012, 0x146bc3, 0x97499a, 0x007a80, 0xffffff,
    ],
};

pub fn terminal_colors(name: &str) -> TerminalColors {
    let (background, foreground, cursor) = terminal_palette(name);
    let ansi = match name {
        "forest" => FOREST.ansi,
        "paper" | "light" | "tokyo-day" | "solarized-light" | "nord-light" | "gruvbox-light"
        | "latte" => PAPER.ansi,
        "homebrew" | "Homebrew" => [
            0x000000, 0xbb0000, 0x00bb00, 0xbbbb00, 0x0000bb, 0xbb00bb, 0x00bbbb, 0xbbbbbb,
            0x555555, 0xff5555, 0x55ff55, 0xffff55, 0x5555ff, 0xff55ff, 0x55ffff, 0xffffff,
        ],
        _ => DARK.ansi,
    };
    TerminalColors {
        background,
        foreground,
        cursor,
        ansi,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TerminalAppearance {
    pub theme: String,
    pub font: String,
    pub font_size: u16,
    pub bright_bold: bool,
}
impl From<&super::Preferences> for TerminalAppearance {
    fn from(prefs: &super::Preferences) -> Self {
        Self {
            theme: prefs.theme.clone(),
            font: prefs.font.clone(),
            font_size: prefs.font_size.clamp(9, 36),
            bright_bold: prefs.bright_bold,
        }
    }
}
impl Default for TerminalAppearance {
    fn default() -> Self {
        Self::from(&super::Preferences::default())
    }
}
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct WebAppearance {
    pub terminal: Option<TerminalAppearance>,
    pub icons: std::collections::BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn theme_ids_are_unique_and_previews_are_legible() {
        let mut ids = std::collections::HashSet::new();
        for &(id, label) in TERMINAL_THEMES {
            assert!(ids.insert(id) && !label.is_empty());
            let (bg, fg, cursor) = terminal_palette(id);
            assert_ne!(bg, fg);
            assert_ne!(bg, cursor);
        }
    }
    #[test]
    fn upgraded_profiles_preserve_explicit_settings() {
        let p: crate::Preferences =
            serde_json::from_str(r#"{"font_size":16,"theme":"forest","reconnect":false}"#).unwrap();
        assert_eq!(
            (p.font_size, p.theme.as_str(), p.reconnect),
            (16, "forest", false)
        );
        assert_eq!(p.scrollback, 40000);
        assert!(p.keyword_highlight && p.detect_os);
        let h: Host = serde_json::from_str(r#"{"host":"test.example"}"#).unwrap();
        assert!(h.os_icon.is_empty() && h.jump_id.is_none());
        assert_ne!(os_cache_key(&h), os_cache_key(&Host { port: 2222, ..h }));
    }
}
