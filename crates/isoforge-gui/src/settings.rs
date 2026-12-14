//! User preferences, stored as JSON in `$XDG_CONFIG_HOME/isoforge/settings.json`.

use std::fs;
use std::path::PathBuf;

use gtk::glib;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Read the drive back after writing and compare hashes.
    pub verify: bool,
    /// Power the drive down when finished.
    pub eject: bool,
    /// Offer internal (non-USB) drives in the drive chooser.
    pub show_internal: bool,
    /// Refuse to write an image that has no published SHA-256 to check against.
    pub require_checksum: bool,
    /// Use the dark theme.
    pub dark_theme: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            verify: true,
            eject: true,
            show_internal: false,
            require_checksum: false,
            dark_theme: true,
        }
    }
}

pub fn path() -> PathBuf {
    glib::user_config_dir()
        .join("isoforge")
        .join("settings.json")
}

impl Settings {
    /// Missing or unreadable settings fall back to the defaults.
    pub fn load() -> Self {
        fs::read_to_string(path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = path();
        if let Some(dir) = p.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        fs::write(p, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_json() {
        let s = Settings {
            verify: false,
            eject: true,
            show_internal: true,
            require_checksum: true,
            dark_theme: false,
        };
        let text = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn missing_fields_take_defaults() {
        let back: Settings = serde_json::from_str(r#"{"verify": false}"#).unwrap();
        assert!(!back.verify);
        assert_eq!(back.eject, Settings::default().eject);
        assert_eq!(back.dark_theme, Settings::default().dark_theme);
    }

    #[test]
    fn defaults_match_the_safe_choices() {
        let d = Settings::default();
        assert!(d.verify, "verification is on by default");
        assert!(!d.show_internal, "internal drives are hidden by default");
        assert!(!d.require_checksum);
    }
}
