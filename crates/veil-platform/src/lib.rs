//! Windows integration for the Veil GPUI client: overlay window styles and
//! capture exclusion, overlay settings, global shortcuts, the tray and Start
//! with Windows. Ported from the 1.x Tauri app (`apps/desktop/src-tauri`).
//!
//! Every native call is behind a safe API; on other platforms the same API
//! reports features as unsupported.

mod error;
pub mod hotkeys;
pub mod instance;
pub mod overlay_settings;
pub mod startup;
pub mod tray;
mod window;

pub use error::PlatformError;
pub use overlay_settings::{CloseBehavior, OverlaySettings};
pub use window::{
    capture_support, capture_support_for, gesture_bounds, work_areas, CaptureSupport, Edge,
    NativeWindow, Rect,
};
