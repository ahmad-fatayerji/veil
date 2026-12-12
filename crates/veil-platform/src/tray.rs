//! The tray icon and theme-matched app icons (1.x `lifecycle.rs` and
//! `app_icon.rs`).
//!
//! Windows asks for different icon sizes per surface and DPI, so each theme
//! ships as a multi-size ICO with a frame drawn for every common size, and
//! the exact frame Windows asks for is handed over instead of letting it
//! rescale one large image. Create the [`Tray`] on the UI thread: its menu
//! and clicks arrive through that thread's message loop.

use std::sync::Arc;

use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};

use crate::{NativeWindow, PlatformError};

const DARK: &[u8] = include_bytes!("../icons/dark.ico");
const LIGHT: &[u8] = include_bytes!("../icons/light.ico");
// The window ICOs simplify to a solid V at 16-20 px for menus and title
// bars; the tray keeps the ribbon fold at those sizes to match the taskbar.
const TRAY_DARK: &[u8] = include_bytes!("../icons/tray-dark.ico");
const TRAY_LIGHT: &[u8] = include_bytes!("../icons/tray-light.ico");

/// Which icon set matches the app's resolved appearance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconTheme {
    Light,
    #[default]
    Dark,
}

impl IconTheme {
    fn ico(self) -> &'static [u8] {
        match self {
            Self::Light => LIGHT,
            Self::Dark => DARK,
        }
    }

    fn tray_ico(self) -> &'static [u8] {
        match self {
            Self::Light => TRAY_LIGHT,
            Self::Dark => TRAY_DARK,
        }
    }
}

/// The PNG frame of an ICO closest to `size`: the smallest frame at least
/// that large, or the largest frame when none is.
pub fn frame(ico: &'static [u8], size: u32) -> Option<&'static [u8]> {
    let count = u16::from_le_bytes(ico.get(4..6)?.try_into().ok()?) as usize;
    let mut best: Option<(u32, &'static [u8])> = None;
    for index in 0..count {
        let entry = ico.get(6 + index * 16..6 + (index + 1) * 16)?;
        let width = if entry[0] == 0 { 256 } else { entry[0] as u32 };
        let len = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
        let offset = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
        let data = ico.get(offset..offset.checked_add(len)?)?;
        let better = match best {
            None => true,
            Some((current, _)) if current >= size => width >= size && width < current,
            Some((current, _)) => width > current,
        };
        if better {
            best = Some((width, data));
        }
    }
    best.map(|(_, data)| data)
}

/// What the tray asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    /// Physical bounds of the Windows tray icon, or the click if unavailable.
    Menu(crate::Rect),
    NewDocument,
    OpenDocument,
    Join,
    Settings,
    /// "Open Veil", or a left click on the icon.
    ShowMain,
    /// "Show overlay" / "Hide overlay".
    ToggleOverlay,
    /// "Restore controls": click-through off, overlay and Veil shown.
    RestoreControls,
    /// "Quit Veil": goes through the unsaved-changes flow.
    Quit,
}

const SHOW: &str = "show";
const OVERLAY: &str = "overlay";
const RESTORE: &str = "restore";
const QUIT: &str = "quit";

/// The overlay item's label (`refresh_overlay_label`).
pub fn overlay_label(visible: bool) -> &'static str {
    if visible {
        "Hide overlay"
    } else {
        "Show overlay"
    }
}

/// The tray icon and its menu.
pub struct Tray {
    icon: TrayIcon,
    overlay: MenuItem,
}

impl Tray {
    pub fn new(theme: IconTheme, overlay_visible: bool) -> Result<Self, PlatformError> {
        let show = MenuItem::with_id(SHOW, "Open Veil", true, None);
        let overlay = MenuItem::with_id(OVERLAY, overlay_label(overlay_visible), true, None);
        let restore = MenuItem::with_id(RESTORE, "Restore controls", true, None);
        let quit = MenuItem::with_id(QUIT, "Quit Veil", true, None);
        let separator = PredefinedMenuItem::separator();
        let menu = Menu::with_items(&[&show, &overlay, &restore, &separator, &quit])
            .map_err(PlatformError::native)?;
        let mut builder = TrayIconBuilder::new()
            .with_id("veil")
            .with_tooltip("Veil")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(!cfg!(windows));
        builder = builder.with_icon(
            tray_icon(theme)
                .ok_or_else(|| PlatformError::native("Could not load the tray icon."))?,
        );
        let icon = builder.build().map_err(PlatformError::native)?;
        Ok(Self { icon, overlay })
    }

    pub fn show_fallback(&self) {
        self.icon.show_menu();
    }

    pub fn set_overlay_visible(&self, visible: bool) {
        self.overlay.set_text(overlay_label(visible));
    }

    pub fn set_theme(&self, theme: IconTheme) {
        if let Some(icon) = tray_icon(theme) {
            let _ = self.icon.set_icon(Some(icon));
        }
    }
}

/// Calls `handler` for each tray command, on the UI thread. Replaces any
/// earlier handler.
pub fn on_command(handler: impl Fn(TrayCommand) + Send + Sync + 'static) {
    let handler = Arc::new(handler);
    let menu = handler.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        let command = match event.id.0.as_str() {
            SHOW => TrayCommand::ShowMain,
            OVERLAY => TrayCommand::ToggleOverlay,
            RESTORE => TrayCommand::RestoreControls,
            QUIT => TrayCommand::Quit,
            _ => return,
        };
        menu(command);
    })));
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button,
            position,
            rect,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            match button {
                MouseButton::Left => handler(TrayCommand::ShowMain),
                MouseButton::Right if cfg!(windows) => {
                    let (x, y) = (position.x as i32, position.y as i32);
                    let left = rect.position.x as i32;
                    let top = rect.position.y as i32;
                    let right = left + rect.size.width as i32;
                    let bottom = top + rect.size.height as i32;
                    // Explorer can report an empty or stale rectangle for an overflow icon.
                    let anchor = if (left..right).contains(&x) && (top..bottom).contains(&y) {
                        crate::Rect {
                            left,
                            top,
                            right,
                            bottom,
                        }
                    } else {
                        crate::Rect {
                            left: x,
                            top: y,
                            right: x,
                            bottom: y,
                        }
                    };
                    handler(TrayCommand::Menu(anchor));
                }
                _ => {}
            }
        }
    }));
}

/// The theme's tray icon, at the size this DPI wants.
#[cfg(windows)]
fn tray_icon(theme: IconTheme) -> Option<Icon> {
    let size = imp::small_icon_size();
    // TrayIcon owns and destroys its HICON. Never give it a cached window handle.
    imp::create_icon(frame(theme.tray_ico(), size)?, size).map(Icon::from_handle)
}

#[cfg(not(windows))]
fn tray_icon(_: IconTheme) -> Option<Icon> {
    None
}

/// Sets a window's taskbar and title icons to the theme's set, at the
/// window's DPI. Call again after the window changes DPI.
pub fn set_window_icon(window: NativeWindow, theme: IconTheme) {
    imp::set_window_icon(window.raw(), theme.ico());
}

#[cfg(windows)]
mod imp {
    use std::sync::Mutex;

    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{
            HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi},
            WindowsAndMessaging::{
                CreateIconFromResourceEx, SendMessageW, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR,
                SM_CXICON, SM_CXSMICON, WM_SETICON,
            },
        },
    };

    pub fn small_icon_size() -> u32 {
        unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()).max(16) as u32 }
    }

    /// An HICON for a PNG frame. Created icons are cached for the life of the
    /// process: only a handful of (frame, size) pairs exist, and windows may
    /// still reference old ones.
    pub fn icon_handle(png: &'static [u8], size: u32) -> Option<isize> {
        static ICONS: Mutex<Vec<(usize, u32, isize)>> = Mutex::new(Vec::new());
        let key = png.as_ptr() as usize;
        let mut cache = ICONS.lock().ok()?;
        if let Some(&(_, _, handle)) = cache.iter().find(|(k, s, _)| *k == key && *s == size) {
            return Some(handle);
        }
        let handle = create_icon(png, size)?;
        cache.push((key, size, handle));
        Some(handle)
    }

    pub fn create_icon(png: &[u8], size: u32) -> Option<isize> {
        let handle = unsafe {
            CreateIconFromResourceEx(
                png,
                true,
                0x0003_0000,
                size as i32,
                size as i32,
                LR_DEFAULTCOLOR,
            )
        }
        .ok()?
        .0 as isize;
        Some(handle)
    }

    pub fn set_window_icon(raw: isize, ico: &'static [u8]) {
        let hwnd = HWND(raw as *mut std::ffi::c_void);
        unsafe {
            let dpi = GetDpiForWindow(hwnd);
            for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
                let size = GetSystemMetricsForDpi(metric, dpi).max(16) as u32;
                let Some(png) = super::frame(ico, size) else {
                    continue;
                };
                if let Some(icon) = icon_handle(png, size) {
                    SendMessageW(
                        hwnd,
                        WM_SETICON,
                        Some(WPARAM(kind as usize)),
                        Some(LPARAM(icon)),
                    );
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn set_window_icon(_: isize, _: &'static [u8]) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn width(png: &[u8]) -> u32 {
        // PNG IHDR width, big-endian at bytes 16..20.
        u32::from_be_bytes(png[16..20].try_into().unwrap())
    }

    #[test]
    fn frames_pick_the_closest_size_at_least_as_large() {
        for ico in [DARK, LIGHT, TRAY_DARK, TRAY_LIGHT] {
            let small = frame(ico, 16).expect("a frame");
            assert!(small.starts_with(b"\x89PNG"));
            assert!(width(small) >= 16);
            let huge = frame(ico, 4096).unwrap();
            // None is that large: the largest frame.
            let largest = (0..u16::from_le_bytes([ico[4], ico[5]]) as usize)
                .map(|i| {
                    let w = ico[6 + i * 16];
                    if w == 0 {
                        256
                    } else {
                        w as u32
                    }
                })
                .max()
                .unwrap();
            assert_eq!(width(huge), largest);
            // Monotonic: asking for more never gives a smaller frame.
            assert!(width(frame(ico, 24).unwrap()) <= width(frame(ico, 48).unwrap()));
        }
    }

    #[test]
    fn overlay_label_matches_1x() {
        assert_eq!(overlay_label(true), "Hide overlay");
        assert_eq!(overlay_label(false), "Show overlay");
    }
}
