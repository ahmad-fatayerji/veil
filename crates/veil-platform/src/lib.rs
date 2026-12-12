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

/// Whether Windows' "Animation effects" setting is on
/// (`SPI_GETCLIENTAREAANIMATION`). Defaults to on when it cannot be read and
/// on other platforms.
pub fn animations_enabled() -> bool {
    #[cfg(windows)]
    {
        use windows::{
            core::BOOL,
            Win32::UI::WindowsAndMessaging::{
                SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION,
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
            },
        };
        let mut enabled = BOOL(1);
        // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to the pointer.
        let read = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(std::ptr::from_mut(&mut enabled).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        read.is_err() || enabled.as_bool()
    }
    #[cfg(not(windows))]
    {
        true
    }
}
pub use overlay_settings::{CloseBehavior, OverlaySettings};
pub use window::{
    capture_support, capture_support_for, gesture_bounds, work_areas, CaptureSupport, Edge,
    NativeWindow, Rect,
};
