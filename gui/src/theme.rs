//! App theme families, appearance modes, and a user-editable `theme.json`.
//!
//! Built-in families are `cream` (warm: Cream in light, Midnight in dark) and
//! `ocean` (cool: Ocean in light, Ocean Dark in dark). The appearance mode
//! (`light`, `dark`, or `auto` to follow the system) picks which palette is
//! active. The `custom` theme selection loads `theme.json` next to
//! `gui-settings.json`; a `.json` path in the `theme` setting loads that file
//! directly. A custom file inherits a family through `base` and can override
//! colours independently in its `light` and `dark` sections.

use std::path::{Path, PathBuf};

use rune::Color;
use serde::Deserialize;
use serde_json::Value;

use crate::settings::{config_dir, display_path, expand_folder_path};

pub const DEFAULT_THEME: &str = "cream";
pub const CUSTOM_THEME: &str = "custom";
pub const BUILTIN_IDS: [&str; 2] = ["cream", "ocean"];
pub const DEFAULT_MODE: &str = "auto";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
    Auto,
}

impl ThemeMode {
    pub fn from_setting(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::Auto,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Auto => "auto",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::Auto => "Automatic",
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Light => "Always use the light appearance",
            Self::Dark => "Always use the dark appearance",
            Self::Auto => "Follow the system appearance",
        }
    }

    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Self::Light => false,
            Self::Dark => true,
            Self::Auto => system_dark,
        }
    }
}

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
    /// Whether this is a dark palette (drives scrim strength and settings previews).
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

pub fn builtin_label(id: &str) -> Option<&'static str> {
    match id.trim().to_ascii_lowercase().as_str() {
        "cream" => Some("Cream"),
        "ocean" => Some("Ocean"),
        _ => None,
    }
}

pub fn builtin_summary(id: &str) -> Option<&'static str> {
    match id.trim().to_ascii_lowercase().as_str() {
        "cream" => Some("Warm"),
        "ocean" => Some("Cool"),
        _ => None,
    }
}

pub fn builtin_variant_name(id: &str, dark: bool) -> Option<&'static str> {
    match id.trim().to_ascii_lowercase().as_str() {
        "cream" => Some(if dark { "Midnight" } else { "Cream" }),
        "ocean" => Some(if dark { "Ocean Dark" } else { "Ocean" }),
        _ => None,
    }
}

pub fn builtin_variant(id: &str, dark: bool) -> Option<Palette> {
    match id.trim().to_ascii_lowercase().as_str() {
        "cream" => Some(if dark { midnight() } else { cream() }),
        "ocean" => Some(if dark { ocean_dark() } else { ocean() }),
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

fn ocean_dark() -> Palette {
    Palette {
        bg: Color::srgb(0x0C161C),
        card: Color::srgb(0x12212A),
        card_border: Color::srgb(0x243A46),
        ink: Color::srgb(0x071116),
        text: Color::srgb(0xE6F1F5),
        muted: Color::srgb(0x9DB2BD),
        accent: Color::srgb(0x31B8C4),
        accent_hover: Color::srgb(0x4CCBD5),
        accent_dark: Color::srgb(0x86DDE4),
        accent_soft: Color::srgb(0x123A42),
        green: Color::srgb(0x4CC08F),
        green_dark: Color::srgb(0x8FE6C1),
        green_soft: Color::srgb(0x1B3A30),
        red: Color::srgb(0xFF8071),
        red_soft: Color::srgb(0x47231F),
        amber: Color::srgb(0xF0C06B),
        amber_soft: Color::srgb(0x3E311B),
        blue: Color::srgb(0x8FB5E8),
        blue_soft: Color::srgb(0x1E324C),
        code_bg: Color::srgb(0x192B34),
        row_bg: Color::srgb(0x182831),
        hover: Color::srgb(0x20343F),
        press: Color::srgb(0x273E4A),
        track: Color::srgb(0x263B46),
        shadow: Color::srgb(0x000000).alpha(0.35),
        dark: true,
    }
}

#[derive(Debug, Clone)]
pub struct ThemeResolution {
    pub light: Palette,
    pub dark: Palette,
    pub name: String,
    pub error: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawThemeFile {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    light: Option<ModeSection>,
    /// New files use an object (`{"colors": {...}}`); older files used a bool.
    #[serde(default)]
    dark: Option<Value>,
    /// Legacy single-palette files put overrides directly here.
    #[serde(default)]
    colors: Option<ColorOverrides>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ModeSection {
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

fn theme_name(raw: Option<&str>) -> String {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Custom")
        .to_string()
}

/// Load and validate a custom theme file. Returns `(name, light palette, dark
/// palette)`. New files inherit `base` (`cream` or `ocean`) and override colours
/// in optional `light` / `dark` sections; legacy single-palette files with a
/// top-level `colors` map still load.
pub fn load_theme_file(path: &Path) -> Result<(String, Palette, Palette), String> {
    let raw = std::fs::read_to_string(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("No custom theme file found at {}", display_path(path))
        } else {
            format!("Cannot read custom theme file {}: {e}", display_path(path))
        }
    })?;
    let file: RawThemeFile = serde_json::from_str(&raw)
        .map_err(|e| format!("Invalid theme file {}: {e}", display_path(path)))?;
    let base_raw = file
        .base
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_THEME);
    let base = base_raw.to_ascii_lowercase();
    let name = theme_name(file.name.as_deref());

    let mut dark_section: Option<ModeSection> = None;
    let mut legacy_dark_flag = false;
    match file.dark {
        Some(Value::Object(map)) => {
            let section: ModeSection = serde_json::from_value(Value::Object(map))
                .map_err(|e| format!("Invalid theme file {}: dark: {e}", display_path(path)))?;
            dark_section = Some(section);
        }
        Some(Value::Bool(flag)) => legacy_dark_flag = flag,
        Some(Value::Null) | None => {}
        Some(_) => {
            return Err(format!(
                "Invalid theme file {}: dark must be an object with optional colors",
                display_path(path)
            ));
        }
    }

    // Older single-palette files: { name, base, dark?: bool, colors: {...} }.
    if let Some(colors) = file.colors {
        if file.light.is_some() || dark_section.is_some() {
            return Err(format!(
                "Invalid theme file {}: put colors inside the light and dark sections instead of combining them with a top-level colors map",
                display_path(path)
            ));
        }
        let (family, target_dark) = match base.as_str() {
            "cream" => ("cream", false),
            "ocean" => ("ocean", false),
            "midnight" => ("cream", true),
            _ => {
                return Err(format!(
                    "Invalid theme file {}: unknown base {base_raw:?} (expected cream, ocean, or midnight for older files)",
                    display_path(path)
                ));
            }
        };
        let _ = legacy_dark_flag;
        let mut light = builtin_variant(family, false).expect("built-in light palette");
        let mut dark = builtin_variant(family, true).expect("built-in dark palette");
        if target_dark {
            apply_overrides(&mut dark, &colors)
                .map_err(|e| format!("Invalid theme file {}: {e}", display_path(path)))?;
        } else {
            apply_overrides(&mut light, &colors)
                .map_err(|e| format!("Invalid theme file {}: {e}", display_path(path)))?;
        }
        return Ok((name, light, dark));
    }

    if legacy_dark_flag && (file.light.is_some() || dark_section.is_some()) {
        return Err(format!(
            "Invalid theme file {}: use a dark object for overrides, not a boolean",
            display_path(path)
        ));
    }
    let family = match base.as_str() {
        "cream" => "cream",
        "ocean" => "ocean",
        "midnight" => "cream",
        _ => {
            return Err(format!(
                "Invalid theme file {}: unknown base {base_raw:?} (expected cream or ocean)",
                display_path(path)
            ));
        }
    };
    let mut light = builtin_variant(family, false).expect("built-in light palette");
    let mut dark = builtin_variant(family, true).expect("built-in dark palette");
    if let Some(section) = file.light {
        apply_overrides(&mut light, &section.colors)
            .map_err(|e| format!("Invalid theme file {}: light: {e}", display_path(path)))?;
    }
    if let Some(section) = dark_section {
        apply_overrides(&mut dark, &section.colors)
            .map_err(|e| format!("Invalid theme file {}: dark: {e}", display_path(path)))?;
    }
    Ok((name, light, dark))
}

/// Path of the default custom theme file next to `gui-settings.json`.
pub fn custom_theme_path() -> Option<PathBuf> {
    Some(config_dir()?.join("theme.json"))
}

fn custom_resolution(path: &Path) -> ThemeResolution {
    match load_theme_file(path) {
        Ok((name, light, dark)) => ThemeResolution {
            light,
            dark,
            name,
            error: None,
        },
        Err(e) => {
            let mut fallback = fallback_resolution(format!("{e}. Using Cream."));
            fallback.error = Some(format!("{e}. Using Cream."));
            fallback
        }
    }
}

fn builtin_resolution(family: &str) -> ThemeResolution {
    ThemeResolution {
        light: builtin_variant(family, false).expect("built-in light palette"),
        dark: builtin_variant(family, true).expect("built-in dark palette"),
        name: builtin_label(family).unwrap_or("Cream").to_string(),
        error: None,
    }
}

fn fallback_resolution(error: String) -> ThemeResolution {
    ThemeResolution {
        light: builtin_variant(DEFAULT_THEME, false).expect("built-in light palette"),
        dark: builtin_variant(DEFAULT_THEME, true).expect("built-in dark palette"),
        name: "Cream".to_string(),
        error: Some(error),
    }
}

/// Resolve the `theme` setting: a built-in family (`cream`, `ocean`), `custom`
/// for `theme.json`, or a path to a JSON theme file. Invalid selections fall
/// back to the Cream family with a readable error instead of failing to start.
pub fn resolve(selection: &str) -> ThemeResolution {
    let selected = selection.trim();
    let key = if selected.is_empty() {
        DEFAULT_THEME
    } else {
        selected
    };
    let lower = key.to_ascii_lowercase();
    if lower == "cream" || lower == "midnight" {
        return builtin_resolution("cream");
    }
    if lower == "ocean" {
        return builtin_resolution("ocean");
    }
    if lower == CUSTOM_THEME {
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
        "Unknown theme {key:?}. Built-in themes are cream and ocean; use \"custom\" for theme.json or a path to a JSON file. Using Cream."
    ))
}

/// Starter `theme.json` written by the Settings button and mirrored in
/// `gui/theme.example.json`.
pub const EXAMPLE_THEME_JSON: &str = r##"{
  "name": "My theme",
  "base": "cream",
  "light": {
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
  },
  "dark": {
    "colors": {
      "bg": "#15110E",
      "card": "#201A16",
      "card_border": "#3A2F27",
      "ink": "#1A120D",
      "text": "#F6EDE1",
      "muted": "#B5A595",
      "accent": "#FF6B3D",
      "accent_hover": "#FF835F",
      "accent_dark": "#FFB08E",
      "accent_soft": "#482A1E",
      "green": "#4CC08F",
      "green_dark": "#8FE6C1",
      "green_soft": "#1E3A2B",
      "red": "#FF8071",
      "red_soft": "#4A231E",
      "amber": "#F2C06B",
      "amber_soft": "#40311A",
      "blue": "#8FB5E8",
      "blue_soft": "#213147",
      "code_bg": "#2A221C",
      "row_bg": "#29221C",
      "hover": "#332A23",
      "press": "#3C3028",
      "track": "#3B2F26",
      "shadow": "#00000059"
    }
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
    fn builtin_families_and_modes_resolve() {
        assert_eq!(ThemeMode::from_setting("light"), ThemeMode::Light);
        assert_eq!(ThemeMode::from_setting("dark"), ThemeMode::Dark);
        assert_eq!(ThemeMode::from_setting("auto"), ThemeMode::Auto);
        assert_eq!(ThemeMode::from_setting("bogus"), ThemeMode::Auto);
        assert_eq!(ThemeMode::Auto.id(), "auto");
        assert_eq!(ThemeMode::Auto.label(), "Automatic");
        assert!(!ThemeMode::Light.is_dark(true));
        assert!(ThemeMode::Dark.is_dark(false));
        assert!(ThemeMode::Auto.is_dark(true));

        let cream_light = builtin_variant("cream", false).unwrap();
        let cream_dark = builtin_variant("cream", true).unwrap();
        let ocean_light = builtin_variant("ocean", false).unwrap();
        let ocean_dark = builtin_variant("ocean", true).unwrap();
        assert!(!cream_light.dark);
        assert!(cream_dark.dark);
        assert!(!ocean_light.dark);
        assert!(ocean_dark.dark);
        assert_eq!(builtin_variant_name("cream", false), Some("Cream"));
        assert_eq!(builtin_variant_name("cream", true), Some("Midnight"));
        assert_eq!(builtin_variant_name("ocean", false), Some("Ocean"));
        assert_eq!(builtin_variant_name("ocean", true), Some("Ocean Dark"));
        assert_ne!(ocean_light.bg, ocean_dark.bg);

        let res = resolve("ocean");
        assert_eq!(res.name, "Ocean");
        assert_eq!(res.light, ocean_light);
        assert_eq!(res.dark, ocean_dark);
        assert!(res.error.is_none());

        let empty = resolve("");
        assert_eq!(empty.name, "Cream");
        assert_eq!(empty.light, cream_light);
        assert_eq!(empty.dark, cream_dark);
        assert!(empty.error.is_none());
        let unknown = resolve("neon");
        assert_eq!(unknown.name, "Cream");
        assert!(unknown.error.as_deref().unwrap_or("").contains("neon"));
    }

    #[test]
    fn custom_theme_inherits_base_and_overrides_variants() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("theme.json");
        std::fs::write(
            &path,
            r##"{
              "name": "Forest",
              "base": "ocean",
              "light": { "colors": { "bg": "#E0F0E0", "accent": "#2A8A5A" } },
              "dark": { "colors": { "bg": "#07130D", "shadow": "#00000080" } }
            }"##,
        )
        .unwrap();
        let (name, light, dark) = load_theme_file(&path).unwrap();
        assert_eq!(name, "Forest");
        let ocean_light = builtin_variant("ocean", false).unwrap();
        let ocean_dark = builtin_variant("ocean", true).unwrap();
        assert_eq!(light.bg, Color::srgb(0xE0F0E0));
        assert_eq!(light.accent, Color::srgb(0x2A8A5A));
        assert_eq!(
            light.card, ocean_light.card,
            "unmentioned light keys inherit base"
        );
        assert_eq!(dark.bg, Color::srgb(0x07130D));
        assert_eq!(
            dark.accent, ocean_dark.accent,
            "unmentioned dark keys inherit base"
        );
        assert!(!light.dark);
        assert!(dark.dark);
        assert!((dark.shadow.a - 0x80 as f32 / 255.0).abs() < 0.001);

        let res = resolve(&path.to_string_lossy());
        assert_eq!(res.name, "Forest");
        assert_eq!(res.light.bg, Color::srgb(0xE0F0E0));
        assert_eq!(res.dark.bg, Color::srgb(0x07130D));
        assert!(res.error.is_none());
    }

    #[test]
    fn legacy_single_palette_theme_still_loads() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("legacy.json");
        std::fs::write(
            &path,
            r##"{
              "name": "Old",
              "base": "midnight",
              "dark": true,
              "colors": { "bg": "#010203", "accent": "#445566" }
            }"##,
        )
        .unwrap();
        let (name, light, dark) = load_theme_file(&path).unwrap();
        assert_eq!(name, "Old");
        let cream = builtin_variant("cream", false).unwrap();
        assert_eq!(
            light, cream,
            "legacy midnight override leaves the light variant at base"
        );
        assert_eq!(dark.bg, Color::srgb(0x010203));
        assert_eq!(dark.accent, Color::srgb(0x445566));
        assert!(dark.dark);

        let old_cream = dir.path().join("old-cream.json");
        std::fs::write(
            &old_cream,
            r##"{"name":"Old Cream","base":"cream","dark":false,"colors":{"bg":"#FEFEFE"}}"##,
        )
        .unwrap();
        let (_, light, dark) = load_theme_file(&old_cream).unwrap();
        assert_eq!(light.bg, Color::srgb(0xFEFEFE));
        assert_eq!(
            dark,
            builtin_variant("cream", false)
                .map(|_| builtin_variant("cream", true).unwrap())
                .unwrap()
        );
    }

    #[test]
    fn custom_theme_errors_are_readable() {
        let dir = tempdir().unwrap();
        let missing = dir.path().join("missing.json");
        assert!(load_theme_file(&missing)
            .unwrap_err()
            .contains("No custom theme file found"));

        let bad_color = dir.path().join("bad-color.json");
        std::fs::write(&bad_color, r##"{"light":{"colors":{"bg":"blue"}}}"##).unwrap();
        let err = load_theme_file(&bad_color).unwrap_err();
        assert!(err.contains("light") && err.contains("colors.bg"), "{err}");

        let bad_key = dir.path().join("bad-key.json");
        std::fs::write(&bad_key, r##"{"dark":{"colors":{"backgroud":"#ffffff"}}}"##).unwrap();
        let err = load_theme_file(&bad_key).unwrap_err();
        assert!(err.contains("backgroud"), "{err}");

        let bad_base = dir.path().join("bad-base.json");
        std::fs::write(&bad_base, r##"{"base":"neon"}"##).unwrap();
        let err = load_theme_file(&bad_base).unwrap_err();
        assert!(err.contains("unknown base"), "{err}");

        let mixed = dir.path().join("mixed.json");
        std::fs::write(
            &mixed,
            r##"{"colors":{"bg":"#ffffff"},"light":{"colors":{"bg":"#000000"}}}"##,
        )
        .unwrap();
        let err = load_theme_file(&mixed).unwrap_err();
        assert!(err.contains("instead of combining"), "{err}");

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
        let parsed: RawThemeFile = serde_json::from_str(EXAMPLE_THEME_JSON).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("My theme"));
        assert_eq!(parsed.base.as_deref(), Some("cream"));
        assert!(parsed.light.is_some());

        let dir = tempdir().unwrap();
        let path = dir.path().join("nested").join("theme.json");
        write_custom_template(&path).unwrap();
        let (name, light, dark) = load_theme_file(&path).unwrap();
        assert_eq!(name, "My theme");
        let cream = builtin_variant("cream", false).unwrap();
        let midnight = builtin_variant("cream", true).unwrap();
        for (got, want) in [(&light, &cream), (&dark, &midnight)] {
            assert_eq!(got.bg, want.bg);
            assert_eq!(got.card, want.card);
            assert_eq!(got.accent, want.accent);
            assert_eq!(got.text, want.text);
            assert_eq!(got.dark, want.dark);
        }
        assert!(!light.dark);
        assert!(dark.dark);
    }
}
