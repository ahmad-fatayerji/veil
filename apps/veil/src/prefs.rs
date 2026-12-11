//! `%APPDATA%\veil\app.json`: display name, theme and accent. 1.x kept these
//! in WebView localStorage; they are not migrated.

use std::{
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

const FILE: &str = "app.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPrefs {
    pub version: u32,
    pub display_name: Option<String>,
    pub theme: ThemeChoice,
    /// `"veil"`, `"windows"` or `"#rrggbb"`; `None` follows Windows, as 1.x.
    pub accent: Option<String>,
}

impl Default for AppPrefs {
    fn default() -> Self {
        Self {
            version: 1,
            display_name: None,
            theme: ThemeChoice::System,
            accent: None,
        }
    }
}

/// `%APPDATA%\veil`, or `VEIL_CONFIG_DIR` when set (development and tests).
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("VEIL_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("veil")
}

pub fn load_prefs() -> AppPrefs {
    load_prefs_from(&config_dir())
}

pub fn save_prefs(prefs: &AppPrefs) -> io::Result<()> {
    save_prefs_to(&config_dir(), prefs)
}

/// Missing or unreadable prefs give defaults; a damaged file is kept as
/// `app-damaged-<stamp>.json` for manual recovery.
pub fn load_prefs_from(dir: &Path) -> AppPrefs {
    let path = dir.join(FILE);
    let Ok(bytes) = std::fs::read(&path) else {
        return AppPrefs::default();
    };
    match serde_json::from_slice::<AppPrefs>(&bytes) {
        Ok(prefs) if prefs.version == 1 => prefs,
        _ => {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let _ = std::fs::rename(&path, dir.join(format!("app-damaged-{stamp}.json")));
            AppPrefs::default()
        }
    }
}

pub fn save_prefs_to(dir: &Path, prefs: &AppPrefs) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let bytes = serde_json::to_vec_pretty(prefs)?;
    atomic_write(&dir.join(FILE), &bytes)
}

/// Writes beside `path`, then replaces it, so a crash never leaves half a
/// file.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
    std::fs::write(&temp, bytes)?;
    std::fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_round_trip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            load_prefs_from(dir.path()),
            AppPrefs::default(),
            "missing file"
        );

        let prefs = AppPrefs {
            display_name: Some("Ada".into()),
            theme: ThemeChoice::Dark,
            accent: Some("#e81123".into()),
            ..AppPrefs::default()
        };
        save_prefs_to(dir.path(), &prefs).unwrap();
        assert_eq!(load_prefs_from(dir.path()), prefs);
        let raw = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert!(
            raw.contains("\"displayName\": \"Ada\"") && raw.contains("\"theme\": \"dark\""),
            "{raw}"
        );
    }

    #[test]
    fn damaged_prefs_are_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), "{ not json").unwrap();
        assert_eq!(load_prefs_from(dir.path()), AppPrefs::default());
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        let stamp = names[0]
            .strip_prefix("app-damaged-")
            .and_then(|n| n.strip_suffix(".json"))
            .unwrap();
        assert!(!stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit()));
    }

    #[test]
    fn unknown_theme_value_is_damage_not_a_crash() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), r#"{"version":1,"theme":"neon"}"#).unwrap();
        assert_eq!(load_prefs_from(dir.path()), AppPrefs::default());
    }
}
