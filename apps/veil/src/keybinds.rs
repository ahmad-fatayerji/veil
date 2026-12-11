//! App keybinds (`keybinds.ts`). They are matched in a capture-phase
//! key-down listener at the workspace root, never through GPUI action
//! bindings: Ctrl+Alt (AltGr) keystrokes skip bindings in text inputs.
//! Letters follow the active layout through `shortcut_letter`; the number
//! row is physical.

use gpui::Keystroke;
use serde::{Deserialize, Serialize};
use veil_editor::shortcut_key::shortcut_letter;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeybindAction {
    NewDocument,
    JoinDocument,
    CopyInvite,
    OpenDocument,
    SaveDocument,
    SaveDocumentAs,
    CloseDocument,
    RecoverControls,
    ToggleOverlay,
}

impl KeybindAction {
    /// Settings order (`keybindActions`).
    pub const ALL: [KeybindAction; 9] = [
        Self::NewDocument,
        Self::JoinDocument,
        Self::CopyInvite,
        Self::OpenDocument,
        Self::SaveDocument,
        Self::SaveDocumentAs,
        Self::CloseDocument,
        Self::RecoverControls,
        Self::ToggleOverlay,
    ];

    /// `keybindActions` labels.
    pub fn label(self) -> &'static str {
        match self {
            Self::NewDocument => "New document",
            Self::JoinDocument => "Join with a link",
            Self::CopyInvite => "Copy invite link",
            Self::OpenDocument => "Open document",
            Self::SaveDocument => "Save document",
            Self::SaveDocumentAs => "Save document as",
            Self::CloseDocument => "Close document",
            Self::RecoverControls => "Restore controls",
            Self::ToggleOverlay => "Show / hide overlay",
        }
    }

    /// `keybindActions` descriptions.
    pub fn description(self) -> &'static str {
        match self {
            Self::NewDocument => "Create a document in a new tab.",
            Self::JoinDocument => "Open the join form in a new tab.",
            Self::CopyInvite => "While hosting a shared document.",
            Self::OpenDocument => "Open a Markdown file in a tab.",
            Self::SaveDocument => "Save the selected document.",
            Self::SaveDocumentAs => "Choose a file location.",
            Self::CloseDocument => "Open the close or leave confirmation.",
            Self::RecoverControls => "Global: turn off click-through and open Veil.",
            Self::ToggleOverlay => "Global: works while another app is focused.",
        }
    }
}

/// `INVALID_KEYBIND` in 1.x.
pub const INVALID: &str = "Use Ctrl or Alt with a letter, number, or F1-F12 key.";
/// `KEYBIND_CONFLICT` in 1.x.
pub const CONFLICT: &str = "Each action must have a different shortcut.";

/// The `overlay.json` `keybinds` object.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Keybinds {
    pub new_document: String,
    pub open_document: String,
    pub save_document: String,
    pub save_document_as: String,
    pub join_document: String,
    pub copy_invite: String,
    pub close_document: String,
    pub recover_controls: String,
    pub toggle_overlay: String,
}

impl Default for Keybinds {
    fn default() -> Self {
        Self {
            new_document: "Ctrl+N".into(),
            open_document: "Ctrl+O".into(),
            save_document: "Ctrl+S".into(),
            save_document_as: "Ctrl+Shift+S".into(),
            join_document: "Ctrl+J".into(),
            copy_invite: "Ctrl+Shift+C".into(),
            close_document: "Ctrl+W".into(),
            recover_controls: "Ctrl+Alt+V".into(),
            toggle_overlay: "Ctrl+Alt+Shift+V".into(),
        }
    }
}

impl Keybinds {
    pub fn get(&self, action: KeybindAction) -> &str {
        match action {
            KeybindAction::NewDocument => &self.new_document,
            KeybindAction::JoinDocument => &self.join_document,
            KeybindAction::CopyInvite => &self.copy_invite,
            KeybindAction::OpenDocument => &self.open_document,
            KeybindAction::SaveDocument => &self.save_document,
            KeybindAction::SaveDocumentAs => &self.save_document_as,
            KeybindAction::CloseDocument => &self.close_document,
            KeybindAction::RecoverControls => &self.recover_controls,
            KeybindAction::ToggleOverlay => &self.toggle_overlay,
        }
    }

    pub fn set(&mut self, action: KeybindAction, shortcut: String) {
        let slot = match action {
            KeybindAction::NewDocument => &mut self.new_document,
            KeybindAction::JoinDocument => &mut self.join_document,
            KeybindAction::CopyInvite => &mut self.copy_invite,
            KeybindAction::OpenDocument => &mut self.open_document,
            KeybindAction::SaveDocument => &mut self.save_document,
            KeybindAction::SaveDocumentAs => &mut self.save_document_as,
            KeybindAction::CloseDocument => &mut self.close_document,
            KeybindAction::RecoverControls => &mut self.recover_controls,
            KeybindAction::ToggleOverlay => &mut self.toggle_overlay,
        };
        *slot = shortcut;
    }

    /// The other action already using `shortcut` for `action`'s rebind.
    pub fn conflict(&self, action: KeybindAction, shortcut: &str) -> Option<KeybindAction> {
        KeybindAction::ALL
            .into_iter()
            .find(|other| *other != action && self.get(*other) == shortcut)
    }

    /// `Keybinds::validate` in 1.x: canonical `Ctrl+Alt+Shift+Key` order,
    /// Ctrl or Alt, a letter, digit or F1–F12, and no duplicates.
    pub fn validate(&self) -> Result<(), &'static str> {
        let mut used = std::collections::HashSet::new();
        for action in KeybindAction::ALL {
            let binding = self.get(action);
            let parts: Vec<_> = binding.split('+').collect();
            let key = *parts.last().unwrap_or(&"");
            let modifiers = &parts[..parts.len().saturating_sub(1)];
            let canonical: Vec<_> = ["Ctrl", "Alt", "Shift"]
                .into_iter()
                .filter(|modifier| modifiers.contains(modifier))
                .collect();
            let valid_key = (key.len() == 1
                && key
                    .bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
                || (1..=12).any(|n| key == format!("F{n}"));
            if !valid_key
                || modifiers != canonical.as_slice()
                || !(modifiers.contains(&"Ctrl") || modifiers.contains(&"Alt"))
            {
                return Err(INVALID);
            }
            if !used.insert(binding) {
                return Err(CONFLICT);
            }
        }
        Ok(())
    }

    /// The `keybinds` in `overlay.json`, as 1.x reads them: missing fields
    /// take defaults, older files get free shortcuts for actions added
    /// later. Unusable bindings fall back to the defaults.
    pub fn load(dir: &std::path::Path) -> Self {
        let saved = crate::overlay_file::read(dir)
            .ok()
            .and_then(|mut map| map.remove("keybinds"));
        let Some(saved) = saved else {
            return Self::default();
        };
        let Ok(mut bindings) = serde_json::from_value::<Self>(saved.clone()) else {
            return Self::default();
        };
        migrate_file_bindings(&mut bindings, &saved);
        match bindings.validate() {
            Ok(()) => bindings,
            Err(_) => Self::default(),
        }
    }

    /// Writes the `keybinds` key of `overlay.json`, keeping every other field.
    pub fn save(&self, dir: &std::path::Path) -> Result<(), String> {
        self.validate()?;
        let value = serde_json::to_value(self).map_err(|e| e.to_string())?;
        crate::overlay_file::set(dir, "keybinds", value)
    }

    /// The action bound to `keystroke`, if any.
    pub fn action_for(&self, keystroke: &Keystroke) -> Option<KeybindAction> {
        let shortcut = shortcut_from_keystroke(keystroke)?;
        KeybindAction::ALL
            .into_iter()
            .find(|action| self.get(*action) == shortcut)
    }
}

impl gpui::Global for Keybinds {}

/// `migrate_file_bindings` in 1.x: older preferences could already assign
/// Ctrl+O/S/Shift+S to another action. Keep those choices, assigning a free
/// shortcut only to newly introduced actions.
fn migrate_file_bindings(bindings: &mut Keybinds, saved: &serde_json::Value) {
    let mut used: std::collections::HashSet<String> = [
        &bindings.new_document,
        &bindings.join_document,
        &bindings.copy_invite,
        &bindings.close_document,
        &bindings.recover_controls,
        &bindings.toggle_overlay,
    ]
    .into_iter()
    .cloned()
    .collect();
    for (name, value) in [
        ("openDocument", &bindings.open_document),
        ("saveDocument", &bindings.save_document),
        ("saveDocumentAs", &bindings.save_document_as),
    ] {
        if saved.get(name).is_some() {
            used.insert(value.clone());
        }
    }
    for (name, value) in [
        ("openDocument", &mut bindings.open_document),
        ("saveDocument", &mut bindings.save_document),
        ("saveDocumentAs", &mut bindings.save_document_as),
    ] {
        if saved.get(name).is_none() {
            if used.contains(value) {
                if let Some(free) = (1..=12)
                    .map(|n| format!("Alt+Shift+F{n}"))
                    .find(|candidate| !used.contains(candidate))
                {
                    *value = free;
                }
            }
            used.insert(value.clone());
        }
    }
}

/// `shortcutFromEvent`: `Ctrl+Alt+Shift+K` for a keystroke with Ctrl or
/// Alt, a letter (layout-aware), a number-row digit (physical) or F1–F12.
pub fn shortcut_from_keystroke(keystroke: &Keystroke) -> Option<String> {
    let m = &keystroke.modifiers;
    if m.platform || m.function || !(m.control || m.alt) {
        return None;
    }
    let mut chars = keystroke.key.chars();
    let (first, rest) = (chars.next(), chars.next());
    let key = match (first, rest) {
        (Some(digit), None) if digit.is_ascii_digit() => digit.to_string(),
        (Some(f), Some(_))
            if f == 'f'
                && keystroke.key[1..]
                    .parse::<u8>()
                    .is_ok_and(|n| (1..=12).contains(&n)) =>
        {
            keystroke.key.to_ascii_uppercase()
        }
        _ => shortcut_letter(
            keystroke.key_char.as_deref(),
            first.filter(|_| rest.is_none()),
            m.control,
            m.alt,
        )?
        .to_string(),
    };
    let mut out = String::new();
    for (on, name) in [(m.control, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+")] {
        if on {
            out.push_str(name);
        }
    }
    out.push_str(&key);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(source: &'static str, key_char: Option<&str>) -> Keystroke {
        let mut k = Keystroke::parse(source).unwrap();
        k.key_char = key_char.map(Into::into);
        k
    }

    #[test]
    fn formats_shortcuts_like_1x() {
        assert_eq!(
            shortcut_from_keystroke(&key("ctrl-n", None)).as_deref(),
            Some("Ctrl+N")
        );
        assert_eq!(
            shortcut_from_keystroke(&key("ctrl-alt-shift-v", None)).as_deref(),
            Some("Ctrl+Alt+Shift+V")
        );
        assert_eq!(
            shortcut_from_keystroke(&key("ctrl-f5", None)).as_deref(),
            Some("Ctrl+F5")
        );
        assert_eq!(
            shortcut_from_keystroke(&key("ctrl-2", None)).as_deref(),
            Some("Ctrl+2")
        );
        assert_eq!(
            shortcut_from_keystroke(&key("n", Some("n"))),
            None,
            "needs Ctrl or Alt"
        );
        assert_eq!(shortcut_from_keystroke(&key("ctrl-tab", None)), None);
        assert_eq!(shortcut_from_keystroke(&key("ctrl-f13", None)), None);
    }

    #[test]
    fn letters_follow_the_layout() {
        // AZERTY: the key Windows reports as VK_Z types "z"; the W key types "w".
        assert_eq!(
            shortcut_from_keystroke(&key("ctrl-z", Some("z"))).as_deref(),
            Some("Ctrl+Z")
        );
        // Russian: Ctrl+Ц (VK_W) is Ctrl+W.
        assert_eq!(
            shortcut_from_keystroke(&key("ctrl-w", Some("ц"))).as_deref(),
            Some("Ctrl+W")
        );
        // AltGr text is not a shortcut (Polish Ctrl+Alt+C types "ć").
        assert_eq!(shortcut_from_keystroke(&key("ctrl-alt-c", Some("ć"))), None);
    }

    #[test]
    fn older_files_keep_their_choices_and_new_actions_get_free_keys() {
        // 1.x migration case: an older file gave Ctrl+S and Ctrl+O away.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("overlay.json"),
            br#"{"version":1,"keybinds":{"newDocument":"Ctrl+S","joinDocument":"Ctrl+O"}}"#,
        )
        .unwrap();
        let bindings = Keybinds::load(dir.path());
        assert_eq!(bindings.new_document, "Ctrl+S");
        assert_eq!(bindings.join_document, "Ctrl+O");
        assert_ne!(bindings.save_document, "Ctrl+S");
        assert_ne!(bindings.open_document, "Ctrl+O");
        assert_eq!(bindings.validate(), Ok(()));
    }

    #[test]
    fn validation_matches_1x() {
        let mut bindings = Keybinds::default();
        assert_eq!(bindings.validate(), Ok(()));
        bindings.open_document = "Ctrl+N".into();
        assert_eq!(bindings.validate(), Err(CONFLICT));
        bindings.open_document = "Shift+O".into();
        assert_eq!(bindings.validate(), Err(INVALID));
        bindings.open_document = "Shift+Ctrl+O".into();
        assert_eq!(bindings.validate(), Err(INVALID));
        bindings.open_document = "Alt+Shift+F12".into();
        assert_eq!(bindings.validate(), Ok(()));
    }

    #[test]
    fn on_azerty_ctrl_z_never_closes() {
        let binds = Keybinds::default();
        assert_eq!(binds.action_for(&key("ctrl-z", Some("z"))), None);
        assert_eq!(
            binds.action_for(&key("ctrl-w", None)),
            Some(KeybindAction::CloseDocument)
        );
    }
}
