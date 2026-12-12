//! System-wide shortcuts (`tauri-plugin-global-shortcut` in 1.x, which wraps
//! the same `global-hotkey` crate and accelerator syntax: `Ctrl+Alt+V`).
//!
//! Windows delivers presses to the thread that registered them, through its
//! message loop: create [`Hotkeys`] on the UI thread, and receive presses
//! with [`on_pressed`].

use std::collections::HashMap;

use global_hotkey::{hotkey::HotKey, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::PlatformError;

/// A registered shortcut, as presses report it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HotkeyId(pub u32);

/// 1.x's error when another app already owns a shortcut.
pub const UNAVAILABLE: &str = "That global shortcut is unavailable. Choose another combination; your previous keybinds are unchanged.";

/// Parses a 1.x accelerator such as `Ctrl+Alt+Shift+V` or `Alt+F12`.
pub fn parse(binding: &str) -> Result<HotKey, PlatformError> {
    binding
        .parse::<HotKey>()
        .map_err(|_| PlatformError::new("INVALID_KEYBIND", "Unsupported shortcut."))
}

/// The id presses of `binding` report.
pub fn id_of(binding: &str) -> Result<HotkeyId, PlatformError> {
    parse(binding).map(|hotkey| HotkeyId(hotkey.id()))
}

/// The shortcuts this app holds.
pub struct Hotkeys {
    manager: Option<GlobalHotKeyManager>,
    registered: HashMap<String, HotKey>,
}

impl Hotkeys {
    /// Without a working manager every registration fails, as if each
    /// shortcut were taken.
    pub fn new() -> Self {
        Self {
            manager: GlobalHotKeyManager::new().ok(),
            registered: HashMap::new(),
        }
    }

    pub fn is_registered(&self, binding: &str) -> bool {
        self.registered.contains_key(binding)
    }

    /// Registers `binding` system-wide. Registering one already held is a
    /// no-op. Fails with [`UNAVAILABLE`] when another app owns it.
    pub fn register(&mut self, binding: &str) -> Result<HotkeyId, PlatformError> {
        let hotkey = parse(binding)?;
        if self.registered.contains_key(binding) {
            return Ok(HotkeyId(hotkey.id()));
        }
        let manager = self
            .manager
            .as_ref()
            .ok_or_else(|| PlatformError::new("KEYBIND_UNAVAILABLE", UNAVAILABLE))?;
        manager
            .register(hotkey)
            .map_err(|_| PlatformError::new("KEYBIND_UNAVAILABLE", UNAVAILABLE))?;
        self.registered.insert(binding.to_owned(), hotkey);
        Ok(HotkeyId(hotkey.id()))
    }

    pub fn unregister(&mut self, binding: &str) {
        if let (Some(hotkey), Some(manager)) =
            (self.registered.remove(binding), self.manager.as_ref())
        {
            let _ = manager.unregister(hotkey);
        }
    }
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self::new()
    }
}

/// Calls `handler` for each press (not release) of any registered
/// shortcut, on the thread that registered it. Replaces any earlier handler.
pub fn on_pressed(handler: impl Fn(HotkeyId) + Send + Sync + 'static) {
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state() == HotKeyState::Pressed {
            handler(HotkeyId(event.id()));
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use global_hotkey::hotkey::{Code, Modifiers};

    #[cfg(windows)]
    #[test]
    fn taken_shortcut_reports_1x_error() {
        // An unusual combination, held by a first owner.
        let binding = "Ctrl+Alt+Shift+F11";
        let mut first = Hotkeys::new();
        if first.register(binding).is_err() {
            // Something on this machine already owns it; nothing to compare.
            return;
        }
        let mut second = Hotkeys::new();
        let error = second.register(binding).unwrap_err();
        assert_eq!(error.code, "KEYBIND_UNAVAILABLE");
        assert_eq!(error.message, UNAVAILABLE);
        assert!(!second.is_registered(binding));
        first.unregister(binding);
        // Released, it can be taken again.
        assert!(second.register(binding).is_ok());
        second.unregister(binding);
    }

    #[test]
    fn accelerator_parsing_matches_1x() {
        // The defaults and the forms 1.x settings tests accept.
        let table = [
            (
                "Ctrl+Alt+V",
                Modifiers::CONTROL | Modifiers::ALT,
                Code::KeyV,
            ),
            (
                "Ctrl+Alt+Shift+V",
                Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT,
                Code::KeyV,
            ),
            (
                "Ctrl+Alt+R",
                Modifiers::CONTROL | Modifiers::ALT,
                Code::KeyR,
            ),
            (
                "Ctrl+Alt+Shift+1",
                Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT,
                Code::Digit1,
            ),
            ("Alt+F12", Modifiers::ALT, Code::F12),
            ("Ctrl+0", Modifiers::CONTROL, Code::Digit0),
            ("Alt+Shift+F3", Modifiers::ALT | Modifiers::SHIFT, Code::F3),
        ];
        for (binding, mods, code) in table {
            assert_eq!(
                parse(binding).unwrap(),
                HotKey::new(Some(mods), code),
                "{binding}"
            );
            assert_eq!(
                id_of(binding).unwrap().0,
                HotKey::new(Some(mods), code).id()
            );
        }
        for bad in ["", "Ctrl+", "Ctrl+Alt+V+X", "Ctrl+NotAKey"] {
            assert_eq!(parse(bad).unwrap_err().code, "INVALID_KEYBIND", "{bad}");
        }
    }
}
