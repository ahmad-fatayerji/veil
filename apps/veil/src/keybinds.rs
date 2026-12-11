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
}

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

    /// The action bound to `keystroke`, if any.
    pub fn action_for(&self, keystroke: &Keystroke) -> Option<KeybindAction> {
        let shortcut = shortcut_from_keystroke(keystroke)?;
        KeybindAction::ALL
            .into_iter()
            .find(|action| self.get(*action) == shortcut)
    }
}

impl gpui::Global for Keybinds {}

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
    fn on_azerty_ctrl_z_never_closes() {
        let binds = Keybinds::default();
        assert_eq!(binds.action_for(&key("ctrl-z", Some("z"))), None);
        assert_eq!(
            binds.action_for(&key("ctrl-w", None)),
            Some(KeybindAction::CloseDocument)
        );
    }
}
