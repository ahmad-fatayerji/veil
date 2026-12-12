//! Veil 2.0 control panel.

pub mod app;
pub mod assets;
pub mod dialogs;
pub mod discord;
pub mod document;
pub mod field_caret;
pub mod files;
pub mod hosting;
pub mod keybinds;
pub mod lifecycle;
pub mod motion;
pub mod overlay;
pub mod overlay_file;
pub mod prefs;
pub mod runtime;
pub mod screens;
pub mod settings;
pub mod sharing;
pub mod shell;
pub mod shortcuts;
pub use veil_theme as theme;
pub mod ui;
pub mod updates;
pub mod workspace;

pub use runtime::runtime;
