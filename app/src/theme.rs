//! Themes, fonts and text sizes Settings offers. Baton's own dark neutral look is the default.

use rune::{Color, color::hex};
use rune_kit::{Kit, PaletteSeed};

/// (key, name, dark seed, light seed) for themes made from three colours: background, text, accent.
const SEEDED: &[(&str, &str, [&str; 3], [&str; 3])] = &[
    ("nord", "Nord", ["#2E3440", "#ECEFF4", "#88C0D0"], ["#ECEFF4", "#2E3440", "#5E81AC"]),
    ("catppuccin", "Catppuccin", ["#1E1E2E", "#CDD6F4", "#CBA6F7"], ["#EFF1F5", "#4C4F69", "#8839EF"]),
    ("gruvbox", "Gruvbox", ["#282828", "#EBDBB2", "#FE8019"], ["#FBF1C7", "#3C3836", "#AF3A03"]),
    ("solarized", "Solarized", ["#002B36", "#93A1A1", "#268BD2"], ["#FDF6E3", "#586E75", "#268BD2"]),
];

/// Every theme: (key, name).
pub fn themes() -> Vec<(&'static str, &'static str)> {
    let mut out = vec![("baton", "Baton"), ("opencode", "OpenCode")];
    out.extend(SEEDED.iter().map(|t| (t.0, t.1)));
    out
}

fn c(h: &str) -> Color {
    hex(h).unwrap_or(Color::BLACK)
}

pub fn kit(theme: &str, dark: bool, scale: f32) -> Kit {
    let k = match theme {
        "opencode" => rune_theme_opencode::kit(dark).clone(),
        t => match SEEDED.iter().find(|s| s.0 == t) {
            Some((.., d, l)) => {
                let [bg, fg, accent] = if dark { d } else { l };
                Kit::from_palette(PaletteSeed { bg: c(bg), fg: c(fg), accent: c(accent) })
            }
            None => Kit::neutral(dark),
        },
    };
    if (scale - 1.0).abs() > 0.001 { k.with_text_scale(scale) } else { k }
}

/// Font pairs: (key, name, sans, mono).
pub const FONTS: &[(&str, &str, &str, &str)] = &[
    ("inter-sf", "Inter + SF Mono", "Inter", "ui-monospace"),
    ("inter-plex", "Inter + IBM Plex Mono", "Inter", "IBM Plex Mono"),
    ("system", "System", "system-ui", "ui-monospace"),
];

pub fn families(key: &str) -> (&'static str, &'static str) {
    FONTS.iter().find(|f| f.0 == key).map_or(("Inter", "ui-monospace"), |f| (f.2, f.3))
}

pub const SIZES: &[(&str, f32)] = &[("Small", 0.92), ("Default", 1.0), ("Large", 1.1)];
