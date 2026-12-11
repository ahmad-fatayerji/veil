//! Windows integration for the Veil GPUI client: overlay window styles and
//! capture exclusion, overlay settings, global shortcuts, the tray and Start
//! with Windows. Ported from the 1.x Tauri app (`apps/desktop/src-tauri`).
//!
//! Every native call is behind a safe API; on other platforms the same API
//! reports features as unsupported.

mod error;
mod window;

pub use error::PlatformError;
pub use window::{
    capture_support, capture_support_for, gesture_bounds, work_areas, CaptureSupport, Edge,
    NativeWindow, Rect,
};
