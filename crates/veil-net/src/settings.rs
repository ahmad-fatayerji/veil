//! `networking.json`, shared with the 1.x desktop app (same file, same schema).
use crate::{Credentials, NetError, OFFICIAL_SERVER};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

const FILE: &str = "networking.json";

/// Saved networking preferences. Only `server` is read from disk; the other
/// fields are derived at load time and written for 1.x compatibility.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq, Eq)]
pub struct NetworkSettings {
    pub server: String,
    #[serde(default, skip_deserializing)]
    pub development: bool,
    #[serde(default, skip_deserializing)]
    pub legacy: bool,
    /// Suggested server while nothing is saved.
    #[serde(default, skip_deserializing)]
    pub official: String,
    /// Whether a host credential is saved for `server` (never the credential itself).
    #[serde(default, skip_deserializing)]
    pub credential: bool,
}

/// `%APPDATA%\veil` on Windows (Tauri's `app_config_dir` for identifier `veil`).
pub fn settings_dir() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(directory) = std::env::var_os("VEIL_TEST_SETTINGS_DIR") {
        return PathBuf::from(directory);
    }
    dirs::config_dir().unwrap_or_default().join("veil")
}

/// Loads the saved settings with derived fields filled in. A missing or
/// unreadable file yields the defaults (no saved server).
pub fn load_settings() -> NetworkSettings {
    let mut settings = load_settings_from(&settings_dir()).unwrap_or_default();
    settings.development = cfg!(debug_assertions);
    settings.legacy =
        cfg!(debug_assertions) && std::env::var("VEIL_TEST_LEGACY").as_deref() == Ok("1");
    settings.official = OFFICIAL_SERVER.into();
    settings.credential = Credentials::has(&settings.server);
    settings
}

/// Reads `networking.json` from `directory` without deriving any fields.
pub fn load_settings_from(directory: &Path) -> Result<NetworkSettings, NetError> {
    match std::fs::read(directory.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| "Invalid network settings.".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(NetworkSettings::default()),
        Err(_) => Err("Cannot read network settings.".into()),
    }
}

pub fn save_settings(settings: &NetworkSettings) -> io::Result<()> {
    save_settings_to(&settings_dir(), settings)
}

/// Writes through a temporary file in the same directory, then renames it.
pub(crate) fn save_settings_to(directory: &Path, settings: &NetworkSettings) -> io::Result<()> {
    std::fs::create_dir_all(directory)?;
    let temporary = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(&temporary, settings)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(directory.join(FILE))
        .map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            load_settings_from(dir.path()).unwrap(),
            NetworkSettings::default()
        );
    }

    #[test]
    fn round_trips_atomically_without_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("veil");
        let settings = NetworkSettings {
            server: "https://example.com".into(),
            ..NetworkSettings::default()
        };
        save_settings_to(&nested, &settings).unwrap();
        assert_eq!(
            load_settings_from(&nested).unwrap().server,
            "https://example.com"
        );
        let names: Vec<_> = std::fs::read_dir(&nested)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["networking.json"]);
    }

    #[test]
    fn reads_desktop_1x_file_and_ignores_derived_fields() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("networking.json"),
            r#"{"server":"https://veil.example","development":true,"legacy":true,"official":"https://evil.example","credential":true}"#,
        )
        .unwrap();
        let loaded = load_settings_from(dir.path()).unwrap();
        assert_eq!(loaded.server, "https://veil.example");
        assert!(!loaded.development && !loaded.legacy && !loaded.credential);
        assert_eq!(loaded.official, "");
    }

    #[test]
    fn writes_the_desktop_schema() {
        let dir = tempfile::tempdir().unwrap();
        let settings = NetworkSettings {
            server: "https://example.com".into(),
            development: false,
            legacy: false,
            official: OFFICIAL_SERVER.into(),
            credential: true,
        };
        save_settings_to(dir.path(), &settings).unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join("networking.json")).unwrap())
                .unwrap();
        assert_eq!(
            value,
            serde_json::json!({"server":"https://example.com","development":false,"legacy":false,"official":OFFICIAL_SERVER,"credential":true})
        );
    }

    #[test]
    fn invalid_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("networking.json"), b"{").unwrap();
        assert_eq!(
            load_settings_from(dir.path()).unwrap_err().to_string(),
            "Invalid network settings."
        );
    }

    #[test]
    fn settings_live_in_the_veil_config_directory() {
        assert!(
            settings_dir().ends_with("veil")
                || std::env::var_os("VEIL_TEST_SETTINGS_DIR").is_some()
        );
    }
}
