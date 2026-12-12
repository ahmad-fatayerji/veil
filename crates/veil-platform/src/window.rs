//! Native overlay window styles and capture exclusion
//! (`overlay/platform/{mod.rs,windows.rs}` in 1.x).

use crate::PlatformError;

/// Whether Windows can exclude a window from capture (`capture_capability`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureSupport {
    Supported,
    Unsupported,
    Unknown,
}

impl CaptureSupport {
    /// The 1.x capability string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Supported => "supported",
            Self::Unsupported => "unsupported",
            Self::Unknown => "unknown",
        }
    }
}

/// `WDA_EXCLUDEFROMCAPTURE` needs Windows 10 version 2004 (build 19041) and
/// desktop composition. Older builds would silently fall back to
/// `WDA_MONITOR`'s black capture, so they are reported as unsupported.
pub fn capture_support_for(major: u32, build: u32, composition: Option<bool>) -> CaptureSupport {
    if (major, build) < (10, 19041) {
        return CaptureSupport::Unsupported;
    }
    match composition {
        Some(true) => CaptureSupport::Supported,
        Some(false) => CaptureSupport::Unsupported,
        None => CaptureSupport::Unknown,
    }
}

/// This machine's capture-exclusion support.
pub fn capture_support() -> CaptureSupport {
    imp::capture_support()
}

/// A resize edge or corner for [`NativeWindow::run_gesture`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    North,
    South,
    East,
    West,
    NorthEast,
    NorthWest,
    SouthEast,
    SouthWest,
}

/// Physical-pixel rectangle: left, top, right, bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// `gesture_bounds`: moving shifts the rectangle; resizing moves the
/// dragged edges and keeps the opposite ones, never below `minimum`.
pub fn gesture_bounds(
    mut bounds: Rect,
    edge: Option<Edge>,
    dx: i32,
    dy: i32,
    minimum: (i32, i32),
) -> Rect {
    use Edge::*;
    let Some(edge) = edge else {
        bounds.left += dx;
        bounds.right += dx;
        bounds.top += dy;
        bounds.bottom += dy;
        return bounds;
    };
    if matches!(edge, West | NorthWest | SouthWest) {
        bounds.left = (bounds.left + dx).min(bounds.right - minimum.0);
    }
    if matches!(edge, East | NorthEast | SouthEast) {
        bounds.right = (bounds.right + dx).max(bounds.left + minimum.0);
    }
    if matches!(edge, North | NorthWest | NorthEast) {
        bounds.top = (bounds.top + dy).min(bounds.bottom - minimum.1);
    }
    if matches!(edge, South | SouthWest | SouthEast) {
        bounds.bottom = (bounds.bottom + dy).max(bounds.top + minimum.1);
    }
    bounds
}

/// A top-level window this app owns, by handle. Win32 window calls used
/// here are valid from any thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeWindow(isize);

impl NativeWindow {
    /// The native window behind a GPUI window.
    pub fn from_gpui(window: &gpui::Window) -> Option<Self> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(Self(handle.hwnd.get())),
            _ => None,
        }
    }

    pub fn raw(self) -> isize {
        self.0
    }

    /// `SetWindowDisplayAffinity`: excluded from capture, or not. Turning it
    /// on fails on unsupported builds instead of degrading to a black
    /// capture. Resolves to whether Windows confirmed the setting.
    pub fn set_capture_excluded(&self, on: bool) -> Result<bool, PlatformError> {
        imp::set_capture_excluded(self.0, on)
    }

    /// Reads back `GetWindowDisplayAffinity`.
    pub fn capture_excluded(&self) -> bool {
        imp::capture_excluded(self.0)
    }

    /// Mouse input passes through (`WS_EX_TRANSPARENT | WS_EX_LAYERED`).
    pub fn set_click_through(&self, on: bool) -> Result<(), PlatformError> {
        imp::set_click_through(self.0, on)
    }

    pub fn set_topmost(&self, on: bool) -> Result<(), PlatformError> {
        imp::set_topmost(self.0, on)
    }

    /// Kept out of Alt+Tab and the taskbar, as the 1.x overlay was.
    pub fn set_tool_window(&self, on: bool) -> Result<(), PlatformError> {
        imp::set_tool_window(self.0, on)
    }

    /// A plain popup frame: no caption or sizing border, so the client
    /// area is the whole window (resizing goes through [`Self::run_gesture`]).
    pub fn set_frameless(&self) -> Result<(), PlatformError> {
        imp::set_frameless(self.0)
    }

    /// Shows the window without activating it, or hides it. The window and
    /// its state stay alive while hidden.
    pub fn set_visible(&self, on: bool) -> Result<(), PlatformError> {
        imp::set_visible(self.0, on)
    }

    /// Keep a protected overlay composed while removing it from view and input.
    pub fn set_overlay_cloaked(&self, on: bool) -> Result<(), PlatformError> {
        imp::set_overlay_cloaked(self.0, on)
    }

    pub fn is_visible(&self) -> bool {
        imp::is_visible(self.0)
    }

    /// Brings a shown window to the front with keyboard focus.
    pub fn focus(&self) {
        imp::focus(self.0)
    }

    /// The window's DPI scale (1.0 at 96 DPI).
    pub fn scale(&self) -> f32 {
        imp::scale(self.0)
    }

    /// The window rectangle in physical pixels.
    pub fn bounds(&self) -> Result<Rect, PlatformError> {
        imp::bounds(self.0)
    }

    pub fn set_bounds(&self, bounds: Rect) -> Result<(), PlatformError> {
        imp::set_bounds(self.0, bounds)
    }

    /// Moves (no `edge`) or resizes the window with the mouse until the
    /// button is released, Escape cancels (restoring the start) or the
    /// window loses focus. Blocks: run it off the UI thread.
    ///
    /// This avoids the Windows modal move/size loop: its drag rectangle and
    /// snap previews are separate windows that do not inherit capture
    /// exclusion.
    pub fn run_gesture(
        &self,
        edge: Option<Edge>,
        minimum: (i32, i32),
    ) -> Result<(), PlatformError> {
        imp::run_gesture(self.0, edge, minimum)
    }
}

/// The work areas of all monitors, in physical pixels: x, y, width, height.
pub fn work_areas() -> Vec<(i32, i32, u32, u32)> {
    imp::work_areas()
}

#[cfg(windows)]
mod imp {
    use super::{CaptureSupport, Edge, Rect};
    use crate::PlatformError;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::{
            Foundation::{
                GetLastError, SetLastError, COLORREF, HWND, LPARAM, POINT, RECT, WIN32_ERROR,
            },
            Graphics::{
                Dwm::DwmIsCompositionEnabled,
                Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
            },
            System::SystemInformation::OSVERSIONINFOW,
            UI::{
                Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON},
                WindowsAndMessaging::{
                    GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowDisplayAffinity,
                    GetWindowLongPtrW, GetWindowRect, IsWindowVisible, SetLayeredWindowAttributes,
                    SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE,
                    HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA, SM_SWAPBUTTON, SWP_ASYNCWINDOWPOS,
                    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
                    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WS_EX_APPWINDOW, WS_EX_LAYERED,
                    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
                },
            },
        },
    };

    fn hwnd(raw: isize) -> HWND {
        HWND(raw as *mut std::ffi::c_void)
    }

    pub fn capture_support() -> CaptureSupport {
        let mut version = OSVERSIONINFOW {
            dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        // RtlGetVersion reports the actual build without manifest-dependent
        // version emulation.
        if unsafe { RtlGetVersion(&mut version) }.ok().is_err() {
            return CaptureSupport::Unknown;
        }
        let composition = unsafe { DwmIsCompositionEnabled() }
            .ok()
            .map(|on| on.as_bool());
        super::capture_support_for(version.dwMajorVersion, version.dwBuildNumber, composition)
    }

    pub fn set_capture_excluded(raw: isize, on: bool) -> Result<bool, PlatformError> {
        // Do not silently downgrade to WDA_MONITOR (black capture).
        if on && capture_support() != CaptureSupport::Supported {
            return Err(PlatformError::unsupported(
                "Capture exclusion requires Windows 10 version 2004 or later.",
            ));
        }
        let affinity = if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        unsafe { SetWindowDisplayAffinity(hwnd(raw), affinity) }.map_err(PlatformError::native)?;
        let mut actual = 0;
        unsafe { GetWindowDisplayAffinity(hwnd(raw), &mut actual) }
            .map_err(PlatformError::native)?;
        if actual != affinity.0 {
            return Err(PlatformError::new(
                "CAPTURE_MISMATCH",
                "Windows did not confirm the requested capture setting. Reapply it and test your capture mode.",
            ));
        }
        Ok(true)
    }

    pub fn capture_excluded(raw: isize) -> bool {
        let mut actual = 0;
        unsafe { GetWindowDisplayAffinity(hwnd(raw), &mut actual) }.is_ok()
            && actual == WDA_EXCLUDEFROMCAPTURE.0
    }

    fn extended_style(raw: isize) -> isize {
        unsafe { GetWindowLongPtrW(hwnd(raw), GWL_EXSTYLE) }
    }

    fn set_extended_style(raw: isize, style: isize) -> Result<(), PlatformError> {
        unsafe {
            SetLastError(WIN32_ERROR(0));
            let previous = SetWindowLongPtrW(hwnd(raw), GWL_EXSTYLE, style);
            if previous == 0 && GetLastError().0 != 0 {
                return Err(PlatformError::native(windows::core::Error::from_thread()));
            }
            // Extended-style changes apply after a frame change.
            SetWindowPos(
                hwnd(raw),
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
            .map_err(PlatformError::native)?;
        }
        Ok(())
    }

    pub fn set_click_through(raw: isize, on: bool) -> Result<(), PlatformError> {
        let style = extended_style(raw);
        let flags = (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) as isize;
        if on {
            set_extended_style(raw, style | flags)?;
            // A layered window shows nothing until it has attributes; keep it
            // fully opaque (GPUI paints the overlay's own transparency).
            unsafe { SetLayeredWindowAttributes(hwnd(raw), COLORREF(0), 255, LWA_ALPHA) }
                .map_err(PlatformError::native)?;
        } else {
            set_extended_style(raw, style & !flags)?;
        }
        Ok(())
    }

    pub fn set_topmost(raw: isize, on: bool) -> Result<(), PlatformError> {
        unsafe {
            SetWindowPos(
                hwnd(raw),
                Some(if on { HWND_TOPMOST } else { HWND_NOTOPMOST }),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        }
        .map_err(PlatformError::native)
    }

    pub fn set_tool_window(raw: isize, on: bool) -> Result<(), PlatformError> {
        let style = extended_style(raw);
        let next = if on {
            (style | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize)
        } else {
            (style & !(WS_EX_TOOLWINDOW.0 as isize)) | WS_EX_APPWINDOW.0 as isize
        };
        set_extended_style(raw, next)
    }

    pub fn bounds(raw: isize) -> Result<Rect, PlatformError> {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(hwnd(raw), &mut rect) }.map_err(PlatformError::native)?;
        Ok(Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
    }

    pub fn set_bounds(raw: isize, b: Rect) -> Result<(), PlatformError> {
        unsafe {
            SetWindowPos(
                hwnd(raw),
                None,
                b.left,
                b.top,
                b.right - b.left,
                b.bottom - b.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
        .map_err(PlatformError::native)
    }

    pub fn set_frameless(raw: isize) -> Result<(), PlatformError> {
        use windows::Win32::UI::WindowsAndMessaging::{
            GWL_STYLE, WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_MAXIMIZEBOX, WS_POPUP, WS_SYSMENU,
            WS_THICKFRAME,
        };
        unsafe {
            let style = GetWindowLongPtrW(hwnd(raw), GWL_STYLE);
            let remove = (WS_CAPTION.0
                | WS_BORDER.0
                | WS_DLGFRAME.0
                | WS_THICKFRAME.0
                | WS_SYSMENU.0
                | WS_MAXIMIZEBOX.0) as isize;
            SetLastError(WIN32_ERROR(0));
            let previous = SetWindowLongPtrW(
                hwnd(raw),
                GWL_STYLE,
                (style & !remove) | WS_POPUP.0 as isize,
            );
            if previous == 0 && GetLastError().0 != 0 {
                return Err(PlatformError::native(windows::core::Error::from_thread()));
            }
            SetWindowPos(
                hwnd(raw),
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
            .map_err(PlatformError::native)
        }
    }

    pub fn set_overlay_cloaked(raw: isize, on: bool) -> Result<(), PlatformError> {
        use windows::Win32::{
            Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK},
            UI::Input::KeyboardAndMouse::EnableWindow,
        };
        let value = i32::from(on);
        unsafe {
            DwmSetWindowAttribute(
                hwnd(raw),
                DWMWA_CLOAK,
                (&raw const value).cast(),
                std::mem::size_of_val(&value) as u32,
            )
            .map_err(PlatformError::native)?;
            // Cloaking alone leaves WS_VISIBLE set and can retain keyboard focus.
            let _ = EnableWindow(hwnd(raw), !on);
        }
        Ok(())
    }

    pub fn set_visible(raw: isize, on: bool) -> Result<(), PlatformError> {
        use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE};
        unsafe {
            let _ = ShowWindow(hwnd(raw), if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
        if is_visible(raw) == on {
            Ok(())
        } else {
            Err(PlatformError::native(
                "Windows did not change the window's visibility.",
            ))
        }
    }

    pub fn is_visible(raw: isize) -> bool {
        unsafe { IsWindowVisible(hwnd(raw)) }.as_bool()
    }

    pub fn focus(raw: isize) {
        use windows::Win32::UI::WindowsAndMessaging::{
            IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
        };
        unsafe {
            let handle = hwnd(raw);
            let _ = ShowWindow(
                handle,
                if IsIconic(handle).as_bool() {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            let _ = SetForegroundWindow(handle);
        }
    }

    pub fn scale(raw: isize) -> f32 {
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd(raw)) };
        if dpi == 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }

    static GESTURE_ACTIVE: AtomicBool = AtomicBool::new(false);

    struct GestureGuard;
    impl Drop for GestureGuard {
        fn drop(&mut self) {
            GESTURE_ACTIVE.store(false, Ordering::Release);
        }
    }

    pub fn run_gesture(
        raw: isize,
        edge: Option<Edge>,
        minimum: (i32, i32),
    ) -> Result<(), PlatformError> {
        if GESTURE_ACTIVE.swap(true, Ordering::AcqRel) {
            return Err(PlatformError::new(
                "GESTURE_ACTIVE",
                "An overlay gesture is already active.",
            ));
        }
        let _guard = GestureGuard;
        let handle = hwnd(raw);
        unsafe {
            let button = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
                VK_RBUTTON
            } else {
                VK_LBUTTON
            };
            let mut origin = POINT::default();
            GetCursorPos(&mut origin).map_err(PlatformError::native)?;
            let initial = bounds(raw)?;
            let mut previous = (origin.x, origin.y);
            // Pointer delivery can precede foreground activation. Allow that
            // first activation, then stop as soon as focus is lost.
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
            let mut activated = false;
            while GetAsyncKeyState(button.0 as i32) < 0 && IsWindowVisible(handle).as_bool() {
                if GetForegroundWindow() == handle {
                    activated = true;
                } else if activated || std::time::Instant::now() >= deadline {
                    break;
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(8));
                    continue;
                }
                let cancelled = GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0;
                let mut cursor = POINT::default();
                GetCursorPos(&mut cursor).map_err(PlatformError::native)?;
                if cancelled || (cursor.x, cursor.y) != previous {
                    let b = if cancelled {
                        initial
                    } else {
                        super::gesture_bounds(
                            initial,
                            edge,
                            cursor.x - origin.x,
                            cursor.y - origin.y,
                            minimum,
                        )
                    };
                    // Posted, so the UI thread's message handling cannot block
                    // this polling.
                    SetWindowPos(
                        handle,
                        None,
                        b.left,
                        b.top,
                        b.right - b.left,
                        b.bottom - b.top,
                        SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOZORDER,
                    )
                    .map_err(PlatformError::native)?;
                    previous = (cursor.x, cursor.y);
                }
                if cancelled {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
        }
        Ok(())
    }

    pub fn work_areas() -> Vec<(i32, i32, u32, u32)> {
        unsafe extern "system" fn each(
            monitor: HMONITOR,
            _: HDC,
            _: *mut RECT,
            data: LPARAM,
        ) -> windows::core::BOOL {
            let areas = unsafe { &mut *(data.0 as *mut Vec<(i32, i32, u32, u32)>) };
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
                let r = info.rcWork;
                areas.push((
                    r.left,
                    r.top,
                    (r.right - r.left).max(0) as u32,
                    (r.bottom - r.top).max(0) as u32,
                ));
            }
            true.into()
        }
        let mut areas: Vec<(i32, i32, u32, u32)> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(each),
                LPARAM(&mut areas as *mut _ as isize),
            );
        }
        areas
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{CaptureSupport, Edge, Rect};
    use crate::PlatformError;

    fn unsupported<T>() -> Result<T, PlatformError> {
        Err(PlatformError::unsupported(
            "This feature is not available on this platform.",
        ))
    }

    pub fn capture_support() -> CaptureSupport {
        CaptureSupport::Unsupported
    }
    pub fn set_capture_excluded(_: isize, _: bool) -> Result<bool, PlatformError> {
        unsupported()
    }
    pub fn capture_excluded(_: isize) -> bool {
        false
    }
    pub fn set_click_through(_: isize, _: bool) -> Result<(), PlatformError> {
        unsupported()
    }
    pub fn set_topmost(_: isize, _: bool) -> Result<(), PlatformError> {
        unsupported()
    }
    pub fn set_tool_window(_: isize, _: bool) -> Result<(), PlatformError> {
        unsupported()
    }
    pub fn bounds(_: isize) -> Result<Rect, PlatformError> {
        unsupported()
    }
    pub fn set_overlay_cloaked(_: isize, _: bool) -> Result<(), PlatformError> {
        unsupported()
    }

    pub fn set_visible(_: isize, _: bool) -> Result<(), PlatformError> {
        unsupported()
    }
    pub fn set_frameless(_: isize) -> Result<(), PlatformError> {
        unsupported()
    }
    pub fn is_visible(_: isize) -> bool {
        false
    }
    pub fn focus(_: isize) {}
    pub fn scale(_: isize) -> f32 {
        1.0
    }
    pub fn set_bounds(_: isize, _: Rect) -> Result<(), PlatformError> {
        unsupported()
    }
    pub fn run_gesture(_: isize, _: Option<Edge>, _: (i32, i32)) -> Result<(), PlatformError> {
        unsupported()
    }
    pub fn work_areas() -> Vec<(i32, i32, u32, u32)> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_support_reports_unsupported_on_old_build() {
        // Moved from `capture_exclusion_rejects_old_monitor_only_behavior`.
        assert_eq!(
            capture_support_for(6, 9600, Some(true)),
            CaptureSupport::Unsupported
        );
        assert_eq!(
            capture_support_for(10, 18363, Some(true)),
            CaptureSupport::Unsupported
        );
        assert_eq!(
            capture_support_for(10, 19041, Some(true)),
            CaptureSupport::Supported
        );
        assert_eq!(
            capture_support_for(10, 26100, Some(true)),
            CaptureSupport::Supported
        );
        assert_eq!(
            capture_support_for(11, 100, Some(true)),
            CaptureSupport::Supported
        );
        // Without composition there is nothing to exclude from.
        assert_eq!(
            capture_support_for(10, 26100, Some(false)),
            CaptureSupport::Unsupported
        );
        assert_eq!(
            capture_support_for(10, 26100, None),
            CaptureSupport::Unknown
        );
        assert_eq!(CaptureSupport::Unsupported.as_str(), "unsupported");
    }

    #[test]
    fn gestures_preserve_opposite_edges_and_scaled_minimum_size() {
        use Edge::*;
        let initial = Rect {
            left: -600,
            top: -200,
            right: 200,
            bottom: 400,
        };
        let moved = gesture_bounds(initial, None, 30, -50, (420, 270));
        assert_eq!(
            (moved.left, moved.top, moved.right, moved.bottom),
            (-570, -250, 230, 350)
        );
        for edge in [
            North, South, East, West, NorthEast, NorthWest, SouthEast, SouthWest,
        ] {
            let west = matches!(edge, West | NorthWest | SouthWest);
            let north = matches!(edge, North | NorthWest | NorthEast);
            let east = matches!(edge, East | NorthEast | SouthEast);
            let south = matches!(edge, South | SouthWest | SouthEast);
            let resized = gesture_bounds(
                initial,
                Some(edge),
                if west { 1000 } else { -1000 },
                if north { 1000 } else { -1000 },
                (420, 270),
            );
            assert_eq!(
                resized.right - resized.left,
                if west || east { 420 } else { 800 }
            );
            assert_eq!(
                resized.bottom - resized.top,
                if north || south { 270 } else { 600 }
            );
            if west {
                assert_eq!(resized.right, initial.right);
            }
            if east {
                assert_eq!(resized.left, initial.left);
            }
            if north {
                assert_eq!(resized.bottom, initial.bottom);
            }
            if south {
                assert_eq!(resized.top, initial.top);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn this_machine_reports_a_known_capability() {
        // Windows 11 in CI and on dev machines: supported.
        assert_ne!(capture_support(), CaptureSupport::Unknown);
    }
}
