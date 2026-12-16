//! Persisted GUI preferences and conversion to a share session.

use std::path::{Path, PathBuf};

use lanslice::session::ShareSettings;
use serde::{Deserialize, Serialize};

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
    /// Whether the first-run onboarding guide has been completed or skipped.
    #[serde(default)]
    pub onboarded: bool,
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
            onboarded: false,
        }
    }
}

impl GuiSettings {
    pub fn load() -> Self {
        Self::load_with_warning().0
    }

    /// Load settings, preserving an unreadable file instead of silently
    /// overwriting it on the next save.
    pub fn load_with_warning() -> (Self, Option<String>) {
        let Some(path) = config_path() else {
            return (Self::default(), None);
        };
        let raw = match std::fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(_) => return (Self::default(), None),
        };
        match serde_json::from_str::<GuiSettings>(&raw) {
            Ok(settings) => (settings, None),
            Err(e) => {
                let backup = path.with_extension("json.bak");
                let kept = std::fs::rename(&path, &backup).is_ok();
                let warning = if kept {
                    format!(
                        "Saved settings could not be read ({e}). The old file was kept as {} and defaults were loaded.",
                        backup.display()
                    )
                } else {
                    format!("Saved settings could not be read ({e}); defaults were loaded.")
                };
                (Self::default(), Some(warning))
            }
        }
    }

    pub fn save(&self) {
        let Some(path) = config_path() else { return };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let Ok(json) = serde_json::to_string_pretty(self) else {
            return;
        };
        // Write to a sibling temp file and rename so a crash mid-write never
        // leaves a truncated settings file behind.
        let tmp = path.with_extension("json.tmp");
        let saved = std::fs::write(&tmp, json).and_then(|()| std::fs::rename(&tmp, &path));
        if saved.is_err() {
            let _ = std::fs::remove_file(&tmp);
            let _ = std::fs::write(
                &path,
                serde_json::to_string_pretty(self).unwrap_or_default(),
            );
        }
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
            dir: PathBuf::from(&self.folder),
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
        })
    }
}

pub fn config_path() -> Option<PathBuf> {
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
    Some(base.join("lanslice").join("gui-settings.json"))
}

pub fn home_dir() -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    } else {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

pub fn default_folder() -> PathBuf {
    if let Some(home) = home_dir() {
        let downloads = home.join("Downloads");
        if downloads.is_dir() {
            return downloads;
        }
        if home.is_dir() {
            return home;
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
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
        let round: GuiSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(round.folder, s.folder);
        assert_eq!(round.read_only, s.read_only);
        assert!(!round.onboarded);

        // A partial file that omits quick_share keeps the default (on), not
        // bool::default() (off).
        let partial: GuiSettings = serde_json::from_str(r#"{"folder":"/tmp/share"}"#).unwrap();
        assert!(partial.quick_share);
        assert!(!partial.read_only);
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
