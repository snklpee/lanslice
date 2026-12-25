//! Persisted GUI preferences and conversion to a share session.

use std::io::Write;
use std::path::{Path, PathBuf};

pub const DEFAULT_FOLDER_NAME: &str = "Lanslice";

use lanslice::session::ShareSettings;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// What the user edits in the Settings card. Text fields stay as strings so
/// half-typed values survive while the share is idle; they are validated when
/// a share is started.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GuiSettings {
    pub folder: String,
    /// Empty means `lanslice (<hostname>)`.
    pub device_name: String,
    pub read_only: bool,
    pub include_hidden: bool,
    /// Empty means unlimited. Accepts values like `500MB` or `4GiB`.
    pub max_upload: String,
    /// Empty or `0` means a random free port.
    pub port: String,
    pub quick_share: bool,
    /// IPv4 CIDRs where inbound Quick Share transfers are auto-accepted.
    pub trusted_networks: Vec<String>,
    /// Whether the first-run onboarding guide has been completed or skipped.
    #[serde(default)]
    pub onboarded: bool,
    /// Built-in theme family (`cream`, `ocean`), `custom` for `theme.json`,
    /// or a path to a custom theme JSON file.
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Light/dark appearance selection: `light`, `dark`, or `auto` (follow the
    /// system appearance).
    #[serde(default = "default_theme_mode")]
    pub theme_mode: String,
    /// Closing the window keeps the app (and Quick Share receive) running in
    /// the menu bar instead of quitting.
    pub run_in_background: bool,
    /// Post system notifications for incoming and received files.
    pub notifications: bool,
    /// Prevent idle system sleep while receiving is on and the Mac is plugged in.
    pub keep_awake: bool,
    /// List the tile in Control Center (macOS 26+).
    pub offer_control_tile: bool,
}

fn default_theme() -> String {
    crate::theme::DEFAULT_THEME.to_string()
}

fn default_theme_mode() -> String {
    crate::theme::DEFAULT_MODE.to_string()
}

impl Default for GuiSettings {
    fn default() -> Self {
        Self {
            folder: default_folder().to_string_lossy().into_owned(),
            device_name: String::new(),
            read_only: false,
            include_hidden: false,
            max_upload: String::new(),
            port: String::new(),
            quick_share: true,
            trusted_networks: Vec::new(),
            onboarded: false,
            theme: default_theme(),
            theme_mode: default_theme_mode(),
            run_in_background: true,
            notifications: true,
            keep_awake: false,
            offer_control_tile: true,
        }
    }
}

impl GuiSettings {
    pub fn load() -> Self {
        Self::load_with_warning().0
    }

    /// Expand a leading `~/` (or bare `~`) against the home directory so
    /// legacy/display-style paths never resolve relative to the process cwd.
    pub fn normalize_folder(&mut self) {
        if let Some(path) = expand_folder_path(&self.folder) {
            let expanded = path.to_string_lossy().into_owned();
            if expanded != self.folder {
                self.folder = expanded;
            }
        }
    }

    /// Canonicalize the theme family and appearance mode, migrating old
    /// `theme: "midnight"` selections to the Cream family in dark mode.
    pub fn normalize_theme(&mut self) {
        let raw = self.theme.trim().to_string();
        let lower = raw.to_ascii_lowercase();
        if raw.is_empty() {
            self.theme = default_theme();
        } else if lower == "midnight" {
            self.theme = default_theme();
            if crate::theme::ThemeMode::from_setting(&self.theme_mode)
                == crate::theme::ThemeMode::Auto
            {
                self.theme_mode = "dark".to_string();
            }
        } else if matches!(lower.as_str(), "cream" | "ocean" | "custom") {
            self.theme = lower;
        } else {
            self.theme = raw;
        }
        self.theme_mode = crate::theme::ThemeMode::from_setting(&self.theme_mode)
            .id()
            .to_string();
    }

    /// Load settings. A value that cannot be used falls back to its own default
    /// without touching the others, and the file as it was is kept as a backup.
    pub fn load_with_warning() -> (Self, Option<String>) {
        match config_path() {
            Some(path) => Self::load_from(&path, !cfg!(test) && !rune::is_headless()),
            None => (Self::default(), None),
        }
    }

    /// `write` allows backing up a damaged file and saving the repaired one.
    fn load_from(path: &Path, write: bool) -> (Self, Option<String>) {
        let parsed = match std::fs::read_to_string(path) {
            Ok(raw) => Self::parse(&raw),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Self::default(), None),
            Err(e) => Err(e.to_string()),
        };
        // A repaired file stays in place, so saving keeps the rest of it.
        let repairable = parsed.is_ok();
        let backed_up = || match write.then(|| back_up(path, repairable)) {
            Some(Ok(backup)) => format!(" The old file was kept as {}.", backup.display()),
            _ => String::new(),
        };
        let (mut settings, rejected) = match parsed {
            Ok(parsed) => parsed,
            Err(e) => {
                let warning = format!(
                    "Saved settings could not be read ({e}); defaults were loaded.{}",
                    backed_up()
                );
                return (Self::default(), Some(warning));
            }
        };
        let warning = (!rejected.is_empty()).then(|| {
            format!(
                "Some saved settings could not be read and were reset: {}.{}",
                rejected.join(", "),
                backed_up()
            )
        });
        let before = (
            settings.folder.clone(),
            settings.theme.clone(),
            settings.theme_mode.clone(),
        );
        settings.normalize_folder();
        settings.normalize_theme();
        let after = (&settings.folder, &settings.theme, &settings.theme_mode);
        let migrated = (&before.0, &before.1, &before.2) != after;
        if write && (migrated || warning.is_some()) {
            let _ = settings.save_to(path);
        }
        (settings, warning)
    }

    /// Read each value on its own. Returns the settings and the names of values
    /// that were rejected. Names this version does not know are ignored here and
    /// kept by [`Self::save`].
    fn parse(raw: &str) -> Result<(Self, Vec<String>), String> {
        let saved: Map<String, Value> = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        let mut good = Map::new();
        let mut rejected = Vec::new();
        for (name, value) in saved {
            let one = Map::from_iter([(name.clone(), value.clone())]);
            if serde_json::from_value::<Self>(Value::Object(one)).is_ok() {
                good.insert(name, value);
            } else {
                rejected.push(name);
            }
        }
        let settings = serde_json::from_value(Value::Object(good)).map_err(|e| e.to_string())?;
        Ok((settings, rejected))
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = config_path() else {
            return Ok(());
        };
        self.save_to(&path)
            .map_err(|e| format!("Settings could not be saved: {e}"))
    }

    fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Start from what is there, so settings added by a newer version survive
        // running an older one.
        let mut all: Map<String, Value> = std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        if let Value::Object(known) = serde_json::to_value(self)? {
            all.extend(known);
        }
        // Write a sibling file, flush it to disk and rename it over the old one,
        // so a crash or a full disk never leaves a truncated settings file.
        let tmp = path.with_extension("json.tmp");
        let written = std::fs::File::create(&tmp).and_then(|mut file| {
            file.write_all(&serde_json::to_vec_pretty(&all)?)?;
            file.sync_all()
        });
        let saved = written.and_then(|()| std::fs::rename(&tmp, path));
        if saved.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        saved
    }

    /// Create the receive/share folder if it does not exist yet and verify it
    /// is still a directory. Called at startup and before (re)starting Quick
    /// Share receiving so the advertised save location always exists.
    pub fn ensure_folder(&self) -> Result<PathBuf, String> {
        let raw = self.folder.trim();
        if raw.is_empty() {
            return Err("Choose a folder to receive files first".to_string());
        }
        let path = expand_folder_path(raw).unwrap_or_else(|| PathBuf::from(raw));
        std::fs::create_dir_all(&path).map_err(|e| {
            format!(
                "Cannot create the received-files folder '{}': {e}",
                path.display()
            )
        })?;
        let md = std::fs::metadata(&path).map_err(|e| {
            format!(
                "Cannot open the received-files folder '{}': {e}",
                path.display()
            )
        })?;
        if !md.is_dir() {
            return Err(format!("Not a folder: {}", path.display()));
        }
        Ok(path)
    }

    /// Add a canonical IPv4 CIDR to the trusted list. Returns `Ok(false)` when
    /// it was already listed.
    pub fn add_trusted_network(&mut self, cidr: &str) -> Result<bool, String> {
        let normalized = lanslice::net::normalize_ipv4_cidr(cidr)?;
        if self
            .trusted_networks
            .iter()
            .any(|n| lanslice::net::normalize_ipv4_cidr(n).as_deref() == Ok(normalized.as_str()))
        {
            return Ok(false);
        }
        self.trusted_networks.push(normalized);
        Ok(true)
    }

    pub fn remove_trusted_network(&mut self, cidr: &str) {
        let target = lanslice::net::normalize_ipv4_cidr(cidr)
            .unwrap_or_else(|_| cidr.trim().to_ascii_lowercase());
        self.trusted_networks.retain(|n| {
            lanslice::net::normalize_ipv4_cidr(n).unwrap_or_else(|_| n.trim().to_ascii_lowercase())
                != target
        });
    }

    /// Validate the text fields and build a share session request.
    pub fn to_share_settings(&self) -> Result<ShareSettings, String> {
        if self.folder.trim().is_empty() {
            return Err("Choose a folder to share first".to_string());
        }
        let port_text = self.port.trim();
        let port: u16 = if port_text.is_empty() {
            0
        } else {
            port_text
                .parse::<u16>()
                .map_err(|_| "Port must be a number from 0 to 65535".to_string())?
        };
        let max_text = self.max_upload.trim();
        let max_upload = if max_text.is_empty() {
            None
        } else {
            Some(lanslice::cli::parse_size(max_text).map_err(|e| format!("Upload limit: {e}"))?)
        };
        let device = self.device_name.trim();
        if device.chars().any(|c| c.is_control()) {
            return Err("Device name cannot contain control characters or newlines".to_string());
        }
        Ok(ShareSettings {
            dir: expand_folder_path(&self.folder)
                .unwrap_or_else(|| PathBuf::from(self.folder.trim())),
            device_name: if device.is_empty() {
                None
            } else {
                Some(device.to_string())
            },
            read_only: self.read_only,
            include_hidden: self.include_hidden,
            max_upload,
            port,
            host: None,
            quick_share: self.quick_share,
            trusted_networks: self.trusted_networks.clone(),
        })
    }
}

/// Directory holding Lanslice's per-user files (`gui-settings.json`, `theme.json`).
pub fn config_dir() -> Option<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        home_dir()?.join("Library").join("Application Support")
    } else if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| home_dir().map(|h| h.join(".config")))?
    };
    Some(base.join("lanslice"))
}

/// Copy or move a damaged settings file aside without replacing an earlier backup.
fn back_up(path: &Path, keep: bool) -> std::io::Result<PathBuf> {
    let mut backup = path.with_extension("json.bak");
    let mut n = 1;
    while backup.symlink_metadata().is_ok() {
        n += 1;
        backup = path.with_extension(format!("json.bak{n}"));
    }
    if keep {
        std::fs::copy(path, &backup)?;
    } else {
        std::fs::rename(path, &backup)?;
    }
    Ok(backup)
}

pub fn config_path() -> Option<PathBuf> {
    Some(config_dir()?.join("gui-settings.json"))
}

pub fn home_dir() -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    } else {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

/// Resolve a user-facing path such as `~/Downloads` to an absolute path.
/// Returns `None` when there is no home directory for a `~` path.
pub fn expand_folder_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed == "~" {
        return home_dir();
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        return home_dir().map(|home| home.join(rest));
    }
    Some(PathBuf::from(trimmed))
}

/// Default receive/share folder: `~/Downloads/Lanslice` (created at startup).
pub fn default_folder() -> PathBuf {
    if let Some(home) = home_dir() {
        return home.join("Downloads").join(DEFAULT_FOLDER_NAME);
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(DEFAULT_FOLDER_NAME)
}

/// Shorten a path for display: replace the home directory prefix with `~`.
pub fn display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(home) = home_dir() {
        let home_str = home.to_string_lossy();
        if let Some(rest) = raw.strip_prefix(home_str.as_ref()) {
            if rest.is_empty() {
                return "~".to_string();
            }
            if rest.starts_with('/') || rest.starts_with('\\') {
                return format!("~{rest}");
            }
        }
    }
    raw.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A settings path in a fresh folder, removed when dropped.
    struct TempSettings(PathBuf);

    impl TempSettings {
        fn new(name: &str, contents: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("lanslice-settings-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("gui-settings.json");
            std::fs::write(&path, contents).unwrap();
            Self(path)
        }

        fn json(&self) -> Value {
            serde_json::from_str(&std::fs::read_to_string(&self.0).unwrap()).unwrap()
        }
    }

    impl Drop for TempSettings {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    /// Every setting changed from its default, as alpha.7 wrote it. Do not edit:
    /// it stands for files already on people's computers.
    const ALPHA_7: &str = r#"{"folder":"/tmp/in","device_name":"Desk","read_only":true,
        "include_hidden":true,"max_upload":"5GB","port":"8123","quick_share":false,
        "trusted_networks":["192.168.1.0/24"],"onboarded":true,"theme":"ocean",
        "theme_mode":"dark","run_in_background":false,"notifications":false,
        "keep_awake":true,"offer_control_tile":false}"#;

    #[test]
    fn settings_from_earlier_versions_load_unchanged() {
        let saved: Map<String, Value> = serde_json::from_str(ALPHA_7).unwrap();
        // Fields each release added; earlier files lack those that follow.
        let releases: [&[&str]; 3] = [
            &[],
            // before alpha.7
            &["offer_control_tile"],
            // before alpha.1
            &[
                "offer_control_tile",
                "run_in_background",
                "notifications",
                "keep_awake",
            ],
        ];
        let defaults = serde_json::to_value(GuiSettings::default()).unwrap();
        for missing in releases {
            let mut old = saved.clone();
            old.retain(|name, _| !missing.contains(&name.as_str()));
            let file = TempSettings::new("old", &Value::Object(old.clone()).to_string());
            let (loaded, warning) = GuiSettings::load_from(&file.0, true);
            assert_eq!(warning, None);
            loaded.save_to(&file.0).unwrap();
            let json = file.json();
            for (name, value) in &old {
                assert_eq!(&json[name], value, "{name}");
            }
            for name in missing {
                assert_eq!(json[name], defaults[name], "{name}");
            }
        }
    }

    #[test]
    fn saving_keeps_settings_of_a_newer_version() {
        let file = TempSettings::new(
            "newer",
            r#"{"device_name":"Desk","from_the_future":{"a":[1]}}"#,
        );
        let (mut s, warning) = GuiSettings::load_from(&file.0, true);
        assert_eq!(warning, None);
        s.device_name = "Sofa".into();
        s.save_to(&file.0).unwrap();
        assert_eq!(file.json()["device_name"], "Sofa");
        assert_eq!(
            file.json()["from_the_future"],
            serde_json::json!({"a": [1]})
        );
    }

    #[test]
    fn one_bad_value_does_not_reset_the_others() {
        let raw = ALPHA_7.replace("\"8123\"", "8123, \"from_the_future\":1");
        let file = TempSettings::new("bad-value", &raw);
        let (s, warning) = GuiSettings::load_from(&file.0, true);
        assert!(warning.unwrap().contains("reset: port."));
        assert_eq!(s.port, "");
        assert_eq!(s.device_name, "Desk");
        assert_eq!(s.trusted_networks, ["192.168.1.0/24"]);
        assert!(s.onboarded && s.read_only && !s.offer_control_tile);
        // The original is kept, and the repaired file loads quietly.
        let backup = file.0.with_extension("json.bak");
        assert_eq!(std::fs::read_to_string(backup).unwrap(), raw);
        assert_eq!(GuiSettings::load_from(&file.0, true).1, None);
        assert_eq!(file.json()["device_name"], "Desk");
        assert_eq!(file.json()["from_the_future"], 1);
    }

    #[test]
    fn damaged_files_are_kept_and_never_replace_an_earlier_backup() {
        // Cut off, not an object, and not text at all.
        let damaged: [&[u8]; 3] = [b"{\"folder\":\"/tm", b"[]", b"\xff\xfe"];
        let file = TempSettings::new("damaged", "");
        for (i, bytes) in damaged.iter().enumerate() {
            std::fs::write(&file.0, bytes).unwrap();
            // Without permission to write, the file stays where it is.
            assert!(GuiSettings::load_from(&file.0, false).1.is_some());
            assert_eq!(std::fs::read(&file.0).unwrap(), *bytes);
            assert!(GuiSettings::load_from(&file.0, true).1.is_some());
            assert!(!file.0.exists());
            let name = ["json.bak", "json.bak2", "json.bak3"][i];
            assert_eq!(std::fs::read(file.0.with_extension(name)).unwrap(), *bytes);
        }
        assert_eq!(GuiSettings::load_from(&file.0, true).1, None);
    }

    #[test]
    fn a_failed_save_leaves_the_old_file() {
        let file = TempSettings::new("failed", ALPHA_7);
        // A folder where the temporary file should go makes the write fail.
        std::fs::create_dir(file.0.with_extension("json.tmp")).unwrap();
        assert!(GuiSettings::default().save_to(&file.0).is_err());
        assert_eq!(std::fs::read_to_string(&file.0).unwrap(), ALPHA_7);
    }

    #[test]
    fn settings_validate_port_limit_and_folder() {
        let mut s = GuiSettings {
            folder: "/tmp".into(),
            ..Default::default()
        };
        let share = s.to_share_settings().unwrap();
        assert_eq!(share.port, 0);
        assert_eq!(share.max_upload, None);
        assert_eq!(share.host, None);

        s.port = "8080".into();
        s.max_upload = "1.5 MB".into();
        let share = s.to_share_settings().unwrap();
        assert_eq!(share.port, 8080);
        assert_eq!(share.max_upload, Some(1_500_000));

        s.port = "not-a-port".into();
        assert!(s.to_share_settings().is_err());
        s.port = "70000".into();
        assert!(s.to_share_settings().is_err());

        s.port.clear();
        s.max_upload = "huge".into();
        assert!(s.to_share_settings().is_err());

        s.max_upload.clear();
        s.folder = "  ".into();
        assert!(s.to_share_settings().is_err());
    }

    #[test]
    fn settings_json_round_trips_and_defaults_missing_fields() {
        let json = r#"{"folder":"/tmp/share","read_only":true,"quick_share":false}"#;
        let s: GuiSettings = serde_json::from_str(json).unwrap();
        assert_eq!(s.folder, "/tmp/share");
        assert!(s.read_only);
        assert!(!s.quick_share);
        assert_eq!(s.port, "");
        assert_eq!(s.max_upload, "");
        assert!(!s.onboarded);
        assert_eq!(s.theme, crate::theme::DEFAULT_THEME);
        assert_eq!(s.theme_mode, crate::theme::DEFAULT_MODE);
        let round: GuiSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(round.folder, s.folder);
        assert_eq!(round.read_only, s.read_only);
        assert!(!round.onboarded);

        // A partial file that omits quick_share keeps the default (on), not
        // bool::default() (off).
        let partial: GuiSettings = serde_json::from_str(r#"{"folder":"/tmp/share"}"#).unwrap();
        assert!(partial.quick_share);
        assert!(!partial.read_only);
        assert_eq!(partial.theme, crate::theme::DEFAULT_THEME);
        assert_eq!(partial.theme_mode, crate::theme::DEFAULT_MODE);

        // Theme family and appearance mode round-trip.
        let custom = GuiSettings {
            theme: "ocean".into(),
            theme_mode: "dark".into(),
            ..Default::default()
        };
        let round: GuiSettings =
            serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert_eq!(round.theme, "ocean");
        assert_eq!(round.theme_mode, "dark");
    }

    #[test]
    fn theme_normalization_migrates_legacy_midnight_and_modes() {
        let mut old: GuiSettings =
            serde_json::from_str(r#"{"folder":"/tmp","theme":"midnight"}"#).unwrap();
        assert_eq!(old.theme_mode, "auto");
        old.normalize_theme();
        assert_eq!(old.theme, "cream");
        assert_eq!(old.theme_mode, "dark");

        let mut ocean: GuiSettings =
            serde_json::from_str(r#"{"folder":"/tmp","theme":"ocean"}"#).unwrap();
        ocean.normalize_theme();
        assert_eq!(ocean.theme, "ocean");
        assert_eq!(ocean.theme_mode, "auto");

        let mut bad: GuiSettings =
            serde_json::from_str(r#"{"folder":"/tmp","theme_mode":"weird"}"#).unwrap();
        bad.normalize_theme();
        assert_eq!(bad.theme, "cream");
        assert_eq!(bad.theme_mode, "auto");

        let mut path = GuiSettings {
            theme: "/tmp/MyTheme.json".into(),
            theme_mode: "dark".into(),
            ..Default::default()
        };
        path.normalize_theme();
        assert_eq!(path.theme, "/tmp/MyTheme.json");
        assert_eq!(path.theme_mode, "dark");
    }

    #[test]
    fn default_folder_is_created_on_demand_and_validated() {
        assert_eq!(
            default_folder().file_name().and_then(|n| n.to_str()),
            Some(DEFAULT_FOLDER_NAME)
        );
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Downloads").join("Lanslice");
        let mut s = GuiSettings {
            folder: folder.to_string_lossy().into_owned(),
            ..Default::default()
        };
        assert!(!folder.exists());
        let ensured = s.ensure_folder().unwrap();
        assert!(ensured.is_dir());
        // A second check is idempotent and preserves existing contents.
        std::fs::write(folder.join("keep.txt"), b"ok").unwrap();
        assert!(s.ensure_folder().is_ok());
        assert!(folder.join("keep.txt").exists());

        let file = dir.path().join("not-a-dir");
        std::fs::write(&file, b"x").unwrap();
        s.folder = file.to_string_lossy().into_owned();
        assert!(s.ensure_folder().is_err());
        s.folder = "   ".into();
        assert!(s.ensure_folder().is_err());
    }

    #[test]
    fn tilde_folder_paths_are_expanded_for_io() {
        let home = home_dir().unwrap();
        assert_eq!(
            expand_folder_path("~/Downloads/Lanslice"),
            Some(home.join("Downloads").join("Lanslice"))
        );
        assert_eq!(expand_folder_path("/tmp/x"), Some(PathBuf::from("/tmp/x")));
        assert_eq!(expand_folder_path("  "), None);
        let mut s = GuiSettings {
            folder: "~/Downloads".into(),
            ..Default::default()
        };
        s.normalize_folder();
        assert_eq!(s.folder, home.join("Downloads").to_string_lossy());
        assert!(s.to_share_settings().unwrap().dir.is_absolute());
    }

    #[test]
    fn trusted_networks_are_canonicalized_and_deduplicated() {
        let mut s = GuiSettings::default();
        assert!(s.trusted_networks.is_empty());
        assert!(s.add_trusted_network("192.168.0.42/24").unwrap());
        assert!(!s.add_trusted_network("192.168.0.0/24").unwrap());
        assert!(s.add_trusted_network("10.0.0.5").unwrap());
        assert!(s.add_trusted_network("bad/99").is_err());
        assert_eq!(s.trusted_networks, vec!["192.168.0.0/24", "10.0.0.5/32"]);
        s.remove_trusted_network("192.168.0.1/24");
        assert_eq!(s.trusted_networks, vec!["10.0.0.5/32"]);
        // Round-trip keeps the list; partial files default to no trusted nets.
        let round: GuiSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(round.trusted_networks, s.trusted_networks);
        let partial: GuiSettings = serde_json::from_str(r#"{"folder":"/tmp/share"}"#).unwrap();
        assert!(partial.trusted_networks.is_empty());
    }

    #[test]
    fn background_preferences_default_on_old_json_and_round_trip() {
        let old: GuiSettings =
            serde_json::from_str(r#"{"folder":"/tmp/share","quick_share":false}"#).unwrap();
        assert!(old.run_in_background);
        assert!(old.notifications);
        assert!(!old.keep_awake);
        assert!(old.offer_control_tile);

        let custom = GuiSettings {
            folder: "/tmp/share".into(),
            run_in_background: false,
            notifications: false,
            keep_awake: true,
            offer_control_tile: false,
            ..Default::default()
        };
        let round: GuiSettings =
            serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert!(!round.run_in_background);
        assert!(!round.notifications);
        assert!(round.keep_awake);
        assert!(!round.offer_control_tile);
        assert_eq!(round.folder, "/tmp/share");
    }

    #[test]
    fn onboarded_flag_round_trips() {
        let mut s = GuiSettings {
            folder: "/tmp/share".into(),
            ..Default::default()
        };
        assert!(!s.onboarded);
        s.onboarded = true;
        let json = serde_json::to_string(&s).unwrap();
        let round: GuiSettings = serde_json::from_str(&json).unwrap();
        assert!(round.onboarded);
        assert_eq!(round.folder, "/tmp/share");
    }
}
