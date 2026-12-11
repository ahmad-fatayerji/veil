//! `%APPDATA%\veil\overlay.json`, shared with 1.x. Veil 2 changes single keys
//! and keeps everything else exactly as 1.x wrote it.

use std::path::Path;

use serde_json::{Map, Value};

const FILE: &str = "overlay.json";

/// The file's top-level object; empty when the file does not exist.
pub fn read(dir: &Path) -> Result<Map<String, Value>, String> {
    match std::fs::read(dir.join(FILE)) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(Value::Object(map)) => Ok(map),
            _ => Err("Saved overlay settings could not be read. Nothing was changed.".into()),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(_) => Err("Saved overlay settings could not be read. Nothing was changed.".into()),
    }
}

/// Sets one top-level key. A damaged file is never replaced.
pub fn set(dir: &Path, key: &str, value: Value) -> Result<(), String> {
    let mut map = read(dir)?;
    map.insert(key.to_owned(), value);
    let bytes = serde_json::to_vec(&Value::Object(map)).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|_| "Could not save overlay settings.".to_owned())?;
    crate::prefs::atomic_write(&dir.join(FILE), &bytes)
        .map_err(|_| "Could not save overlay settings.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_keeps_every_other_field() {
        let dir = tempfile::tempdir().unwrap();
        let original = r#"{"visible":true,"opacity":0.8,"futureField":{"a":[1,2]},"keybinds":{"newDocument":"Ctrl+N","toggleOverlay":"Ctrl+Alt+Shift+V"},"closeBehavior":"tray"}"#;
        std::fs::write(dir.path().join(FILE), original).unwrap();
        set(dir.path(), "closeBehavior", Value::from("quit")).unwrap();
        let mut expected: Value = serde_json::from_str(original).unwrap();
        expected["closeBehavior"] = Value::from("quit");
        let saved: Value =
            serde_json::from_slice(&std::fs::read(dir.path().join(FILE)).unwrap()).unwrap();
        assert_eq!(saved, expected);
    }

    #[test]
    fn damaged_file_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), "{ damaged").unwrap();
        assert!(set(dir.path(), "closeBehavior", Value::from("quit")).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join(FILE)).unwrap(),
            "{ damaged"
        );
        let empty = tempfile::tempdir().unwrap();
        set(empty.path(), "closeBehavior", Value::from("quit")).unwrap();
        assert_eq!(read(empty.path()).unwrap()["closeBehavior"], "quit");
    }
}
