//! App palettes: built-in themes plus a user-editable `theme.json`.
//!
//! Built-ins are `cream` (the warm light default), `midnight` (warm dark), and
//! `ocean` (cool light). The `custom` selection loads `theme.json` next to
//! `gui-settings.json`; a `.json` path in the `theme` setting loads that file
//! directly. A custom file can inherit any built-in through `base` and
//! override only the palette keys it wants.

use std::path::{Path, PathBuf};

use rune::Color;
use serde::Deserialize;

use crate::settings::{config_dir, display_path, expand_folder_path};

pub const DEFAULT_THEME: &str = "cream";
pub const CUSTOM_THEME: &str = "custom";
pub const BUILTIN_IDS: [&str; 3] = ["cream", "midnight", "ocean"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub bg: Color,
    pub card: Color,
    pub card_border: Color,
    /// Dark ink used for text on the accent colour and for fixed dark marks.
    pub ink: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_dark: Color,
    pub accent_soft: Color,
    pub green: Color,
    pub green_dark: Color,
    pub green_soft: Color,
    pub red: Color,
    pub red_soft: Color,
    pub amber: Color,
    pub amber_soft: Color,
    pub blue: Color,
    pub blue_soft: Color,
    pub code_bg: Color,
    pub row_bg: Color,
    pub hover: Color,
    pub press: Color,
    pub track: Color,
    pub shadow: Color,
    /// Whether this is a dark palette (drives native chrome and scrim strength).
    pub dark: bool,
}

impl Palette {
    pub fn accent_press(&self) -> Color {
        self.accent.mix(self.ink, 0.12)
    }

    pub fn danger_hover(&self) -> Color {
        self.red_soft.mix(self.red, 0.10)
    }

    pub fn danger_press(&self) -> Color {
        self.red_soft.mix(self.red, 0.20)
    }

    pub fn toggle_off(&self) -> Color {
        self.muted.alpha(0.35)
    }

    pub fn scrim(&self) -> Color {
        self.ink.alpha(if self.dark { 0.62 } else { 0.42 })
    }

    pub fn modal_shadow(&self) -> Color {
        self.ink.alpha(if self.dark { 0.55 } else { 0.24 })
    }
}

pub fn builtin_palette(id: &str) -> Option<Palette> {
    match id.trim().to_ascii_lowercase().as_str() {
        "cream" => Some(cream()),
        "midnight" => Some(midnight()),
        "ocean" => Some(ocean()),
        _ => None,
    }
}

pub fn builtin_label(id: &str) -> Option<&'static str> {
    match id.trim().to_ascii_lowercase().as_str() {
        "cream" => Some("Cream"),
        "midnight" => Some("Midnight"),
        "ocean" => Some("Ocean"),
        _ => None,
    }
}

pub fn builtin_summary(id: &str) -> Option<&'static str> {
    match id.trim().to_ascii_lowercase().as_str() {
        "cream" => Some("Warm light"),
        "midnight" => Some("Warm dark"),
        "ocean" => Some("Cool light"),
        _ => None,
    }
}

fn cream() -> Palette {
    Palette {
        bg: Color::srgb(0xF2E9DA),
        card: Color::srgb(0xFBF6EC),
        card_border: Color::srgb(0xE0D3BE),
        ink: Color::srgb(0x1D1712),
        text: Color::srgb(0x201913),
        muted: Color::srgb(0x706356),
        accent: Color::srgb(0xFF5A2B),
        accent_hover: Color::srgb(0xFF744F),
        accent_dark: Color::srgb(0xC9411A),
        accent_soft: Color::srgb(0xFFE4D6),
        green: Color::srgb(0x2F7D5B),
        green_dark: Color::srgb(0x245F46),
        green_soft: Color::srgb(0xE1EFE6),
        red: Color::srgb(0xB93A2B),
        red_soft: Color::srgb(0xF9E2DC),
        amber: Color::srgb(0x8A5A12),
        amber_soft: Color::srgb(0xF8EBCF),
        blue: Color::srgb(0x3E5F8A),
        blue_soft: Color::srgb(0xE1EAF4),
        code_bg: Color::srgb(0xEEE4D3),
        row_bg: Color::srgb(0xF5EEE2),
        hover: Color::srgb(0xF1E8D9),
        press: Color::srgb(0xEADFCC),
        track: Color::srgb(0xE9DECC),
        shadow: Color::srgb(0x1D1712).alpha(0.08),
        dark: false,
    }
}

fn midnight() -> Palette {
    Palette {
        bg: Color::srgb(0x15110E),
        card: Color::srgb(0x201A16),
        card_border: Color::srgb(0x3A2F27),
        ink: Color::srgb(0x1A120D),
        text: Color::srgb(0xF6EDE1),
        muted: Color::srgb(0xB5A595),
        accent: Color::srgb(0xFF6B3D),
        accent_hover: Color::srgb(0xFF835F),
        accent_dark: Color::srgb(0xFFB08E),
        accent_soft: Color::srgb(0x482A1E),
        green: Color::srgb(0x4CC08F),
        green_dark: Color::srgb(0x8FE6C1),
        green_soft: Color::srgb(0x1E3A2B),
        red: Color::srgb(0xFF8071),
        red_soft: Color::srgb(0x4A231E),
        amber: Color::srgb(0xF2C06B),
        amber_soft: Color::srgb(0x40311A),
        blue: Color::srgb(0x8FB5E8),
        blue_soft: Color::srgb(0x213147),
        code_bg: Color::srgb(0x2A221C),
        row_bg: Color::srgb(0x29221C),
        hover: Color::srgb(0x332A23),
        press: Color::srgb(0x3C3028),
        track: Color::srgb(0x3B2F26),
        shadow: Color::srgb(0x000000).alpha(0.35),
        dark: true,
    }
}

fn ocean() -> Palette {
    Palette {
        bg: Color::srgb(0xE9F1F4),
        card: Color::srgb(0xF7FBFC),
        card_border: Color::srgb(0xC9DAE0),
        ink: Color::srgb(0x0F2026),
        text: Color::srgb(0x10252B),
        muted: Color::srgb(0x536B75),
        accent: Color::srgb(0x0E7C86),
        accent_hover: Color::srgb(0x1A95A0),
        accent_dark: Color::srgb(0x0A5E66),
        accent_soft: Color::srgb(0xD5EEF1),
        green: Color::srgb(0x2E7D5B),
        green_dark: Color::srgb(0x245F46),
        green_soft: Color::srgb(0xDDF0E6),
        red: Color::srgb(0xB23A2A),
        red_soft: Color::srgb(0xF8E2DC),
        amber: Color::srgb(0x8A5A12),
        amber_soft: Color::srgb(0xF6EBCF),
        blue: Color::srgb(0x2B5F8F),
        blue_soft: Color::srgb(0xDDEAF5),
        code_bg: Color::srgb(0xDEE9ED),
        row_bg: Color::srgb(0xEDF5F7),
        hover: Color::srgb(0xE4EFF2),
        press: Color::srgb(0xD9E7EB),
        track: Color::srgb(0xD5E3E8),
        shadow: Color::srgb(0x0F2026).alpha(0.08),
        dark: false,
    }
}

#[derive(Debug, Clone)]
pub struct ThemeResolution {
    pub palette: Palette,
    pub name: String,
    pub error: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ThemeFile {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    dark: Option<bool>,
    #[serde(default)]
    colors: ColorOverrides,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ColorOverrides {
    #[serde(default)]
    bg: Option<String>,
    #[serde(default)]
    card: Option<String>,
    #[serde(default)]
    card_border: Option<String>,
    #[serde(default)]
    ink: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    muted: Option<String>,
    #[serde(default)]
    accent: Option<String>,
    #[serde(default)]
    accent_hover: Option<String>,
    #[serde(default)]
    accent_dark: Option<String>,
    #[serde(default)]
    accent_soft: Option<String>,
    #[serde(default)]
    green: Option<String>,
    #[serde(default)]
    green_dark: Option<String>,
    #[serde(default)]
    green_soft: Option<String>,
    #[serde(default)]
    red: Option<String>,
    #[serde(default)]
    red_soft: Option<String>,
    #[serde(default)]
    amber: Option<String>,
    #[serde(default)]
    amber_soft: Option<String>,
    #[serde(default)]
    blue: Option<String>,
    #[serde(default)]
    blue_soft: Option<String>,
    #[serde(default)]
    code_bg: Option<String>,
    #[serde(default)]
    row_bg: Option<String>,
    #[serde(default)]
    hover: Option<String>,
    #[serde(default)]
    press: Option<String>,
    #[serde(default)]
    track: Option<String>,
    #[serde(default)]
    shadow: Option<String>,
}

fn parse_color(raw: &str) -> Result<Color, String> {
    let trimmed = raw.trim();
    rune::hex(trimmed)
        .ok_or_else(|| format!("invalid color {raw:?}; expected #rgb, #rrggbb, or #rrggbbaa"))
}

fn apply_overrides(palette: &mut Palette, colors: &ColorOverrides) -> Result<(), String> {
    macro_rules! set_colors {
        ($($field:ident),+ $(,)?) => {
            $(
                if let Some(value) = colors.$field.as_deref() {
                    palette.$field = parse_color(value)
                        .map_err(|e| format!("colors.{}: {e}", stringify!($field)))?;
                }
            )+
        };
    }
    set_colors!(
        bg,
        card,
        card_border,
        ink,
        text,
        muted,
        accent,
        accent_hover,
        accent_dark,
        accent_soft,
        green,
        green_dark,
        green_soft,
        red,
        red_soft,
        amber,
        amber_soft,
        blue,
        blue_soft,
        code_bg,
        row_bg,
        hover,
        press,
        track,
        shadow
    );
    Ok(())
}

/// Load and validate a custom theme file. Any omitted colour inherits from
/// `base` (default `cream`); `dark` defaults to the base palette's appearance.
pub fn load_theme_file(path: &Path) -> Result<(String, Palette), String> {
    let raw = std::fs::read_to_string(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("No custom theme file found at {}", display_path(path))
        } else {
            format!("Cannot read custom theme file {}: {e}", display_path(path))
        }
    })?;
    let file: ThemeFile = serde_json::from_str(&raw)
        .map_err(|e| format!("Invalid theme file {}: {e}", display_path(path)))?;
    let base_id = file
        .base
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_THEME);
    let Some(mut palette) = builtin_palette(base_id) else {
        return Err(format!(
            "Invalid theme file {}: unknown base {base_id:?} (expected cream, midnight, or ocean)",
            display_path(path)
        ));
    };
    apply_overrides(&mut palette, &file.colors)
        .map_err(|e| format!("Invalid theme file {}: {e}", display_path(path)))?;
    if let Some(dark) = file.dark {
        palette.dark = dark;
    }
    let name = file
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Custom")
        .to_string();
    Ok((name, palette))
}

/// Path of the default custom theme file next to `gui-settings.json`.
pub fn custom_theme_path() -> Option<PathBuf> {
    Some(config_dir()?.join("theme.json"))
}

fn custom_resolution(path: &Path) -> ThemeResolution {
    match load_theme_file(path) {
        Ok((name, palette)) => ThemeResolution {
            palette,
            name,
            error: None,
        },
        Err(e) => {
            let palette = builtin_palette(DEFAULT_THEME).unwrap_or_else(cream);
            ThemeResolution {
                palette,
                name: "Cream".to_string(),
                error: Some(format!("{e}. Using Cream.")),
            }
        }
    }
}

fn builtin_resolution(id: &str) -> ThemeResolution {
    let key = id.trim().to_ascii_lowercase();
    let palette = builtin_palette(&key).unwrap_or_else(cream);
    let name = builtin_label(&key).unwrap_or("Cream").to_string();
    ThemeResolution {
        palette,
        name,
        error: None,
    }
}

fn fallback_resolution(error: String) -> ThemeResolution {
    let palette = builtin_palette(DEFAULT_THEME).unwrap_or_else(cream);
    ThemeResolution {
        palette,
        name: "Cream".to_string(),
        error: Some(error),
    }
}

/// Resolve the `theme` setting: a built-in name, `custom` for `theme.json`, or
/// a path to a JSON theme file. Invalid selections fall back to Cream with a
/// readable error instead of failing to start.
pub fn resolve(selection: &str) -> ThemeResolution {
    let selected = selection.trim();
    let key = if selected.is_empty() {
        DEFAULT_THEME
    } else {
        selected
    };
    if builtin_palette(key).is_some() {
        return builtin_resolution(key);
    }
    if key.eq_ignore_ascii_case(CUSTOM_THEME) {
        let Some(path) = custom_theme_path() else {
            return fallback_resolution(
                "No config folder is available for theme.json. Using Cream.".to_string(),
            );
        };
        return custom_resolution(&path);
    }
    let looks_like_path =
        key.ends_with(".json") || key.contains('/') || key.contains('\\') || key.starts_with('~');
    if looks_like_path {
        let path = expand_folder_path(key).unwrap_or_else(|| PathBuf::from(key));
        return custom_resolution(&path);
    }
    fallback_resolution(format!(
        "Unknown theme {key:?}. Built-in themes are cream, midnight, and ocean; use \"custom\" for theme.json or a path to a JSON file. Using Cream."
    ))
}

/// Starter `theme.json` written by the Settings button and mirrored in
/// `gui/theme.example.json`.
pub const EXAMPLE_THEME_JSON: &str = r##"{
  "name": "My theme",
  "base": "cream",
  "dark": false,
  "colors": {
    "bg": "#F2E9DA",
    "card": "#FBF6EC",
    "card_border": "#E0D3BE",
    "ink": "#1D1712",
    "text": "#201913",
    "muted": "#706356",
    "accent": "#FF5A2B",
    "accent_hover": "#FF744F",
    "accent_dark": "#C9411A",
    "accent_soft": "#FFE4D6",
    "green": "#2F7D5B",
    "green_dark": "#245F46",
    "green_soft": "#E1EFE6",
    "red": "#B93A2B",
    "red_soft": "#F9E2DC",
    "amber": "#8A5A12",
    "amber_soft": "#F8EBCF",
    "blue": "#3E5F8A",
    "blue_soft": "#E1EAF4",
    "code_bg": "#EEE4D3",
    "row_bg": "#F5EEE2",
    "hover": "#F1E8D9",
    "press": "#EADFCC",
    "track": "#E9DECC",
    "shadow": "#1D171214"
  }
}
"##;

/// Create the default `theme.json` starter file, creating its directory if needed.
pub fn write_custom_template(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create theme folder {}: {e}", display_path(parent)))?;
    }
    std::fs::write(path, EXAMPLE_THEME_JSON)
        .map_err(|e| format!("Cannot write {}: {e}", display_path(path)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn builtin_themes_resolve_and_are_distinct() {
        let cream = builtin_palette("cream").unwrap();
        let midnight = builtin_palette("Midnight").unwrap();
        let ocean = builtin_palette("OCEAN").unwrap();
        assert!(!cream.dark);
        assert!(midnight.dark);
        assert!(!ocean.dark);
        assert_ne!(cream.bg, midnight.bg);
        assert_ne!(cream.accent, ocean.accent);
        assert_eq!(builtin_label("cream"), Some("Cream"));
        assert_eq!(builtin_summary("midnight"), Some("Warm dark"));

        let res = resolve("midnight");
        assert_eq!(res.name, "Midnight");
        assert!(res.palette.dark);
        assert!(res.error.is_none());
        assert_eq!(res.palette.bg, midnight.bg);

        // Missing/unknown selections fall back to Cream with a message.
        let empty = resolve("");
        assert_eq!(empty.name, "Cream");
        assert_eq!(empty.palette, cream);
        assert!(empty.error.is_none());
        let unknown = resolve("neon");
        assert_eq!(unknown.name, "Cream");
        assert!(unknown.error.as_deref().unwrap_or("").contains("neon"));
    }

    #[test]
    fn custom_theme_inherits_base_and_overrides_colors() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("theme.json");
        std::fs::write(
            &path,
            r##"{
              "name": "Forest",
              "base": "midnight",
              "colors": {
                "bg": "#0D1A12",
                "accent": "#5BCF8F",
                "shadow": "#00000080"
              }
            }"##,
        )
        .unwrap();
        let (name, palette) = load_theme_file(&path).unwrap();
        assert_eq!(name, "Forest");
        let midnight = builtin_palette("midnight").unwrap();
        assert!(palette.dark, "inherits dark from base");
        assert_eq!(palette.bg, Color::srgb(0x0D1A12));
        assert_eq!(palette.accent, Color::srgb(0x5BCF8F));
        assert_eq!(palette.card, midnight.card, "unmentioned keys inherit base");
        assert!((palette.shadow.a - 0x80 as f32 / 255.0).abs() < 0.001);

        // A custom file selected through the setting path resolves directly.
        let res = resolve(&path.to_string_lossy());
        assert_eq!(res.name, "Forest");
        assert_eq!(res.palette.bg, Color::srgb(0x0D1A12));
        assert!(res.palette.dark);
        assert!(res.error.is_none());
    }

    #[test]
    fn custom_theme_errors_are_readable() {
        let dir = tempdir().unwrap();
        let missing = dir.path().join("missing.json");
        assert!(load_theme_file(&missing)
            .unwrap_err()
            .contains("No custom theme file found"));

        let bad_color = dir.path().join("bad-color.json");
        std::fs::write(&bad_color, r##"{"colors":{"bg":"blue"}}"##).unwrap();
        let err = load_theme_file(&bad_color).unwrap_err();
        assert!(err.contains("colors.bg"), "{err}");

        let bad_key = dir.path().join("bad-key.json");
        std::fs::write(&bad_key, r##"{"colors":{"backgroud":"#ffffff"}}"##).unwrap();
        let err = load_theme_file(&bad_key).unwrap_err();
        assert!(err.contains("backgroud"), "{err}");

        let bad_base = dir.path().join("bad-base.json");
        std::fs::write(&bad_base, r##"{"base":"neon"}"##).unwrap();
        let err = load_theme_file(&bad_base).unwrap_err();
        assert!(err.contains("unknown base"), "{err}");

        let fallback = resolve(&bad_color.to_string_lossy());
        assert_eq!(fallback.name, "Cream");
        assert!(fallback
            .error
            .as_deref()
            .unwrap_or("")
            .contains("colors.bg"));
    }

    #[test]
    fn example_template_round_trips_and_can_be_written() {
        assert_eq!(
            include_str!("../theme.example.json"),
            EXAMPLE_THEME_JSON,
            "gui/theme.example.json must mirror EXAMPLE_THEME_JSON"
        );
        let parsed: ThemeFile = serde_json::from_str(EXAMPLE_THEME_JSON).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("My theme"));
        assert_eq!(parsed.base.as_deref(), Some("cream"));
        assert_eq!(parsed.colors.accent.as_deref(), Some("#FF5A2B"));

        let dir = tempdir().unwrap();
        let path = dir.path().join("nested").join("theme.json");
        write_custom_template(&path).unwrap();
        let (name, palette) = load_theme_file(&path).unwrap();
        assert_eq!(name, "My theme");
        let cream = builtin_palette("cream").unwrap();
        assert_eq!(palette.bg, cream.bg);
        assert_eq!(palette.accent, cream.accent);
        assert_eq!(palette.dark, cream.dark);
    }
}
