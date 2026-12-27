//! Keep the bundled offline WebView palettes in sync with the desktop renderer.
use std::{fs, path::Path};

use serde_json::{Value, json};
use termferry_model::{
    Preferences, TERMINAL_SELECTION_BACKGROUND, TERMINAL_SELECTION_FOREGROUND, TERMINAL_THEMES,
    terminal_colors,
};

fn palettes() -> Value {
    let prefs = Preferences::default();
    let hex = |rgb: u32| format!("#{rgb:06x}");
    // Most presets share their 16 ANSI colors.
    let mut tables = Vec::new();
    let mut themes = json!({});
    for &(id, label) in TERMINAL_THEMES {
        let colors = terminal_colors(id);
        let ansi = tables
            .iter()
            .position(|t| t == &colors.ansi)
            .unwrap_or_else(|| {
                tables.push(colors.ansi);
                tables.len() - 1
            });
        themes[id] = json!({
            "label": label,
            "background": hex(colors.background),
            "foreground": hex(colors.foreground),
            "cursor": hex(colors.cursor),
            "ansi": ansi,
        });
    }
    json!({
        "defaultTheme": prefs.theme,
        "brightBold": prefs.bright_bold,
        "selectionBackground": hex(TERMINAL_SELECTION_BACKGROUND),
        "selectionForeground": hex(TERMINAL_SELECTION_FOREGROUND),
        "ansi": tables.into_iter().map(|table| table.map(hex)).collect::<Vec<_>>(),
        "themes": themes,
    })
}

#[test]
fn mobile_palettes_match_desktop() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/src/terminal-palettes.json");
    let expected = palettes();
    if std::env::var("UPDATE_TERMINAL_PALETTES").as_deref() == Ok("1") {
        fs::write(
            &file,
            serde_json::to_string_pretty(&expected).unwrap() + "\n",
        )
        .unwrap();
    }
    let bundled: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(
        bundled, expected,
        "Refresh with UPDATE_TERMINAL_PALETTES=1 cargo test -p termferry-mobile --test terminal_palettes"
    );
}
