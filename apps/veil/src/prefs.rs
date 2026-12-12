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
    /// The text caret glides as you type. Missing in older files: on.
    #[serde(default = "smooth_caret_default")]
    pub smooth_caret: bool,
}

fn smooth_caret_default() -> bool {
    true
}

impl Default for AppPrefs {
    fn default() -> Self {
        Self {
            version: 1,
            display_name: None,
            theme: ThemeChoice::System,
            accent: None,
            smooth_caret: true,
        }
    }
}

/// A valid accent choice: `veil`, `windows` or `#rrggbb` (lowercased).
pub fn normalize_accent(value: &str) -> Option<String> {
    match value {
        "veil" | "windows" => Some(value.to_owned()),
        _ => {
            let digits = value.strip_prefix('#')?;
            (digits.len() == 6 && digits.bytes().all(|c| c.is_ascii_hexdigit()))
                .then(|| value.to_ascii_lowercase())
        }
    }
}

/// Missing or unreadable prefs give defaults; a damaged file is kept as
/// `app-damaged-<stamp>.json` for manual recovery.
pub fn load_prefs_from(dir: &Path) -> AppPrefs {
    let path = dir.join(FILE);
    let Ok(bytes) = std::fs::read(&path) else {
        return AppPrefs::default();
    };
    match serde_json::from_slice::<AppPrefs>(&bytes) {
        Ok(mut prefs) if prefs.version == 1 => {
            // An accent the app cannot use follows Windows instead.
            prefs.accent = prefs.accent.as_deref().and_then(normalize_accent);
            prefs
        }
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
    fn smooth_caret_defaults_on_for_older_files() {
        let prefs: AppPrefs = serde_json::from_str(r#"{"version":1,"theme":"dark"}"#).unwrap();
        assert!(prefs.smooth_caret);
        let json = serde_json::to_value(AppPrefs::default()).unwrap();
        assert_eq!(json["smoothCaret"], true);
    }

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

    #[test]
    fn unusable_stored_accent_follows_windows() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(FILE),
            r#"{"version":1,"theme":"dark","accent":"url(evil)"}"#,
        )
        .unwrap();
        assert_eq!(load_prefs_from(dir.path()).accent, None);
        std::fs::write(
            dir.path().join(FILE),
            r##"{"version":1,"theme":"dark","accent":"#0F62D6"}"##,
        )
        .unwrap();
        assert_eq!(
            load_prefs_from(dir.path()).accent.as_deref(),
            Some("#0f62d6")
        );
        assert_eq!(normalize_accent("veil").as_deref(), Some("veil"));
        assert_eq!(normalize_accent("#0f62d"), None);
    }
}
