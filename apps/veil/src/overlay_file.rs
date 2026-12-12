//! `%APPDATA%\veil\overlay.json`, shared with 1.x. Reading and writing live
//! in `veil_platform::overlay_settings`, the file's only writer: it replaces
//! single keys and keeps everything else exactly as it was.

use std::path::Path;

use serde_json::{Map, Value};

/// The file's top-level object; empty when the file does not exist.
pub fn read(dir: &Path) -> Result<Map<String, Value>, String> {
    veil_platform::overlay_settings::read_map(dir).map_err(|e| e.message)
}

/// Sets one top-level key. A damaged file is never replaced.
pub fn set(dir: &Path, key: &str, value: Value) -> Result<(), String> {
    veil_platform::overlay_settings::set(dir, key, value).map_err(|e| e.message)
}
