//! `%APPDATA%\veil\overlay.json`, shared with 1.x (`overlay/settings.rs`).
//!
//! The file keeps the 1.x schema. Veil 2 only ever replaces the keys it
//! owns and keeps every other key exactly as it was, so a newer or older
//! Veil reading the same file never loses anything. `keybinds` belongs to
//! the app's keybind settings and is never written from here. Every
//! function takes the settings folder, so tests never touch the real one.

use std::{io::Write, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::PlatformError;

pub const FILE: &str = "overlay.json";

/// 1.x's warning when the saved file is unusable and defaults are in use.
pub const DEFAULTS_RESTORED: &str =
    "Saved overlay settings could not be read. Defaults were restored.";
const UNREADABLE: &str = "Saved overlay settings could not be read. Nothing was changed.";
const UNSAVED: &str = "Could not save overlay settings.";

/// What closing the main window does (`lifecycle::CloseBehavior`).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CloseBehavior {
    #[default]
    Tray,
    Quit,
}

/// How the 1.x overlay offered formatting. Veil 2's overlay has no
/// formatting toolbar; the value is kept so 1.x still reads it back.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Formatting {
    Bubble,
    #[default]
    Toolbar,
    None,
}

/// The overlay's device-local settings. Geometry is in physical pixels, as
/// 1.x stored it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct OverlaySettings {
    pub version: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub opacity: f64,
    pub text_opacity: f64,
    pub opacity_linked: bool,
    pub always_on_top: bool,
    pub click_through: bool,
    pub capture_exclusion: bool,
    pub font_size: u32,
    pub formatting: Formatting,
    pub visible: bool,
    pub close_behavior: CloseBehavior,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self {
            version: 1,
            x: 80,
            y: 80,
            width: 520,
            height: 320,
            opacity: 0.85,
            text_opacity: 1.0,
            opacity_linked: false,
            always_on_top: true,
            click_through: false,
            capture_exclusion: true,
            font_size: 20,
            formatting: Formatting::Toolbar,
            visible: false,
            close_behavior: CloseBehavior::Tray,
        }
    }
}

/// The smallest overlay, in logical pixels (1.x `min_inner_size`).
pub const MIN_SIZE: (u32, u32) = (280, 180);

impl OverlaySettings {
    /// 1.x's ranges, unchanged.
    pub fn validate(&self) -> Result<(), PlatformError> {
        if self.version != 1
            || !self.opacity.is_finite()
            || !(0.0..=1.0).contains(&self.opacity)
            || !self.text_opacity.is_finite()
            || !(0.0..=1.0).contains(&self.text_opacity)
            || !(280..=4096).contains(&self.width)
            || !(180..=4096).contains(&self.height)
            || !(12..=48).contains(&self.font_size)
        {
            return Err(PlatformError::new(
                "INVALID_SETTINGS",
                "Overlay settings are outside the supported range.",
            ));
        }
        Ok(())
    }

    pub fn bounds(&self) -> Bounds {
        Bounds {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }

    pub fn set_bounds(&mut self, bounds: Bounds) {
        self.x = bounds.x;
        self.y = bounds.y;
        self.width = bounds.width;
        self.height = bounds.height;
    }

    /// Moves the saved bounds fully onto a monitor (`Settings::fit`).
    pub fn fit(&mut self, monitors: &[Bounds]) {
        let bounds = visible_bounds(self.bounds(), monitors);
        self.set_bounds(bounds);
    }
}

/// A rectangle in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl From<(i32, i32, u32, u32)> for Bounds {
    fn from((x, y, width, height): (i32, i32, u32, u32)) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

impl From<crate::Rect> for Bounds {
    fn from(r: crate::Rect) -> Self {
        Self {
            x: r.left,
            y: r.top,
            width: (r.right - r.left).max(0) as u32,
            height: (r.bottom - r.top).max(0) as u32,
        }
    }
}

impl From<Bounds> for crate::Rect {
    fn from(b: Bounds) -> Self {
        Self {
            left: b.x,
            top: b.y,
            right: b.x.saturating_add(b.width as i32),
            bottom: b.y.saturating_add(b.height as i32),
        }
    }
}

/// `saved`, moved and shrunk to lie entirely on the monitor work area it
/// overlaps (or the first one when it overlaps none, e.g. after that
/// monitor was unplugged). A port of 1.x `Settings::fit`.
pub fn visible_bounds(saved: Bounds, monitors: &[Bounds]) -> Bounds {
    let overlaps = |m: &&Bounds| {
        saved.x as i64 + saved.width as i64 > m.x as i64
            && (saved.x as i64) < m.x as i64 + m.width as i64
            && saved.y as i64 + saved.height as i64 > m.y as i64
            && (saved.y as i64) < m.y as i64 + m.height as i64
    };
    let Some(m) = monitors.iter().find(overlaps).or_else(|| monitors.first()) else {
        return saved;
    };
    let width = saved.width.min(m.width.max(MIN_SIZE.0));
    let height = saved.height.min(m.height.max(MIN_SIZE.1));
    let x = (saved.x as i64).clamp(
        m.x as i64,
        m.x as i64 + m.width.saturating_sub(width) as i64,
    ) as i32;
    let y = (saved.y as i64).clamp(
        m.y as i64,
        m.y as i64 + m.height.saturating_sub(height) as i64,
    ) as i32;
    Bounds {
        x,
        y,
        width,
        height,
    }
}

/// The file's top-level object; empty when there is no file yet.
pub fn read_map(dir: &Path) -> Result<Map<String, Value>, PlatformError> {
    match std::fs::read(dir.join(FILE)) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(Value::Object(map)) => Ok(map),
            _ => Err(PlatformError::storage(UNREADABLE)),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(_) => Err(PlatformError::storage(UNREADABLE)),
    }
}

/// Replaces some top-level keys and keeps the rest. A file that is not a
/// JSON object is never replaced.
pub fn merge(dir: &Path, values: Map<String, Value>) -> Result<(), PlatformError> {
    let mut map = read_map(dir)?;
    map.extend(values);
    let bytes = serde_json::to_vec_pretty(&Value::Object(map))
        .map_err(|_| PlatformError::storage(UNSAVED))?;
    std::fs::create_dir_all(dir).map_err(|_| PlatformError::storage(UNSAVED))?;
    atomic_write(&dir.join(FILE), &bytes).map_err(|_| PlatformError::storage(UNSAVED))
}

/// Sets one top-level key, keeping every other key.
pub fn set(dir: &Path, key: &str, value: Value) -> Result<(), PlatformError> {
    merge(dir, Map::from_iter([(key.to_owned(), value)]))
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

/// The saved settings. No file gives the defaults; an unreadable file or
/// values outside 1.x's ranges are an error, and the caller uses the
/// defaults with [`DEFAULTS_RESTORED`], as 1.x did.
pub fn load(dir: &Path) -> Result<OverlaySettings, PlatformError> {
    let map = read_map(dir)?;
    let settings: OverlaySettings = serde_json::from_value(Value::Object(map))
        .map_err(|_| PlatformError::storage(UNREADABLE))?;
    settings.validate()?;
    Ok(settings)
}

/// Writes every overlay field, keeping `keybinds` and any key this
/// version does not know. Invalid settings are refused.
pub fn save(dir: &Path, settings: &OverlaySettings) -> Result<(), PlatformError> {
    settings.validate()?;
    let Value::Object(values) =
        serde_json::to_value(settings).map_err(|_| PlatformError::storage(UNSAVED))?
    else {
        return Err(PlatformError::storage(UNSAVED));
    };
    merge(dir, values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(dir: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(dir.join(FILE)).unwrap()).unwrap()
    }

    #[test]
    fn capture_preference_defaults_on_and_preserves_saved_choices() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(
            folder.path().join(FILE),
            r#"{"version": 1, "opacity": 0.65, "fontSize": 24}"#,
        )
        .unwrap();
        let mut settings = load(folder.path()).unwrap();
        assert!(OverlaySettings::default().capture_exclusion);
        assert!(settings.capture_exclusion);
        assert_eq!(settings.text_opacity, 1.0);
        assert!(!settings.opacity_linked);
        assert_eq!(settings.formatting, Formatting::Toolbar);
        assert_eq!(settings.close_behavior, CloseBehavior::Tray);
        settings.capture_exclusion = false;
        save(folder.path(), &settings).unwrap();
        assert!(!load(folder.path()).unwrap().capture_exclusion);
        settings.capture_exclusion = true;
        settings.close_behavior = CloseBehavior::Quit;
        settings.opacity_linked = true;
        settings.formatting = Formatting::Bubble;
        save(folder.path(), &settings).unwrap();
        let back = load(folder.path()).unwrap();
        assert!(back.capture_exclusion && back.opacity_linked);
        assert_eq!(back.formatting, Formatting::Bubble);
        assert_eq!(back.close_behavior, CloseBehavior::Quit);
        assert_eq!(back.opacity, 0.65);
        assert_eq!(back.font_size, 24);
        assert_eq!(
            serde_json::to_value(Formatting::None).unwrap(),
            serde_json::json!("none")
        );
    }

    #[test]
    fn settings_replace_atomically_and_reject_corruption() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(load(folder.path()).unwrap(), OverlaySettings::default());
        let mut value = OverlaySettings {
            x: -1200,
            opacity: 0.0,
            text_opacity: 0.42,
            click_through: true,
            ..OverlaySettings::default()
        };
        save(folder.path(), &value).unwrap();
        assert_eq!(load(folder.path()).unwrap(), value);
        value.font_size = 32;
        save(folder.path(), &value).unwrap();
        assert_eq!(load(folder.path()).unwrap(), value);
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        std::fs::write(folder.path().join(FILE), b"{broken").unwrap();
        assert!(load(folder.path()).is_err());
        // A damaged file is never replaced.
        assert!(save(folder.path(), &value).is_err());
        assert_eq!(std::fs::read(folder.path().join(FILE)).unwrap(), b"{broken");
        value.opacity = f64::NAN;
        assert!(value.validate().is_err());
        value.opacity = -0.1;
        assert!(value.validate().is_err());
        value.opacity = 1.0;
        for opacity in [0.0, 1.0] {
            value.text_opacity = opacity;
            value.validate().unwrap();
        }
        for opacity in [f64::NAN, -0.1, 1.1] {
            value.text_opacity = opacity;
            assert!(value.validate().is_err());
        }
    }

    #[test]
    fn out_of_range_values_are_an_error_like_1x() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(FILE), r#"{"version":1,"fontSize":99}"#).unwrap();
        assert_eq!(load(folder.path()).unwrap_err().code, "INVALID_SETTINGS");
        std::fs::write(folder.path().join(FILE), r#"{"version":1,"opacity":"x"}"#).unwrap();
        assert!(load(folder.path()).is_err());
    }

    #[test]
    fn saving_keeps_keybinds_and_unknown_keys() {
        let folder = tempfile::tempdir().unwrap();
        let original = serde_json::json!({
            "version": 1,
            "x": 12, "y": 34, "width": 600, "height": 400,
            "opacity": 0.7,
            "keybinds": {"newDocument": "Ctrl+N", "recoverControls": "Ctrl+Alt+R"},
            "futureField": {"a": [1, 2]}
        });
        std::fs::write(folder.path().join(FILE), original.to_string()).unwrap();
        let mut settings = load(folder.path()).unwrap();
        assert_eq!(
            settings.bounds(),
            Bounds {
                x: 12,
                y: 34,
                width: 600,
                height: 400
            }
        );
        settings.visible = true;
        save(folder.path(), &settings).unwrap();
        let written = saved(folder.path());
        assert_eq!(written["keybinds"], original["keybinds"]);
        assert_eq!(written["futureField"], original["futureField"]);
        assert_eq!(written["visible"], true);
        assert_eq!(written["opacity"], 0.7);
        // Every 1.x field is present, so 1.x reads it back unchanged.
        for key in [
            "version",
            "x",
            "y",
            "width",
            "height",
            "opacity",
            "textOpacity",
            "opacityLinked",
            "alwaysOnTop",
            "clickThrough",
            "captureExclusion",
            "fontSize",
            "formatting",
            "visible",
            "closeBehavior",
        ] {
            assert!(written.get(key).is_some(), "{key}");
        }
    }

    #[test]
    fn set_keeps_every_other_field() {
        let folder = tempfile::tempdir().unwrap();
        let original = r#"{"visible":true,"opacity":0.8,"futureField":{"a":[1,2]},"keybinds":{"newDocument":"Ctrl+N"},"closeBehavior":"tray"}"#;
        std::fs::write(folder.path().join(FILE), original).unwrap();
        set(folder.path(), "closeBehavior", Value::from("quit")).unwrap();
        let mut expected: Value = serde_json::from_str(original).unwrap();
        expected["closeBehavior"] = Value::from("quit");
        assert_eq!(saved(folder.path()), expected);
        let empty = tempfile::tempdir().unwrap();
        set(empty.path(), "closeBehavior", Value::from("quit")).unwrap();
        assert_eq!(read_map(empty.path()).unwrap()["closeBehavior"], "quit");
    }

    #[test]
    fn offscreen_overlay_is_moved_onto_a_monitor() {
        // The monitor the overlay was on is gone.
        let only = [Bounds::from((0, 0, 1920, 1040))];
        let moved = visible_bounds(Bounds::from((2400, 300, 520, 320)), &only);
        assert_eq!(moved, Bounds::from((1400, 300, 520, 320)));
        // Bigger than the remaining monitor after a DPI or resolution change.
        let shrunk = visible_bounds(Bounds::from((-2000, 9000, 3000, 2000)), &only);
        assert_eq!(shrunk, Bounds::from((0, 0, 1920, 1040)));
        // Straddling an edge is pulled fully inside.
        let edge = visible_bounds(Bounds::from((1700, 900, 520, 320)), &only);
        assert_eq!(edge, Bounds::from((1400, 720, 520, 320)));
        // No monitors known: unchanged.
        let kept = Bounds::from((5, 5, 300, 200));
        assert_eq!(visible_bounds(kept, &[]), kept);
    }

    #[test]
    fn bounds_recover_after_monitor_removal_and_support_negative_coordinates() {
        // Moved from 1.x.
        let mut value = OverlaySettings {
            x: -2000,
            y: 9000,
            width: 3000,
            ..OverlaySettings::default()
        };
        value.fit(&[Bounds::from((0, 0, 1920, 1080))]);
        assert_eq!((value.x, value.y, value.width), (0, 760, 1920));
        value.x = -900;
        value.y = 100;
        value.width = 520;
        value.fit(&[
            Bounds::from((-1280, 0, 1280, 1024)),
            Bounds::from((0, 0, 1920, 1080)),
        ]);
        assert_eq!((value.x, value.y), (-900, 100));
    }
}
