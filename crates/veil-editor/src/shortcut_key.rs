//! Which letter a shortcut key press means under the active keyboard layout.
//! A port of `packages/editor/src/shortcut-key.ts` (issue #91), shared with
//! the app (plan 4).

/// The letter (uppercase A–Z) a key press means for shortcuts, or `None`.
///
/// `typed` is the character the key produces under the active layout and
/// `virtual_letter` the layout's Latin letter for the key (Windows
/// `VK_A`–`VK_Z`; gpui reports it as `Keystroke::key`).
///
/// Latin layouts type the letter itself (AZERTY Z types `z`), so it wins.
/// Non-Latin layouts (Cyrillic, Greek, Arabic…) type a non-ASCII character,
/// so the virtual key's Latin letter is used instead, as browsers and
/// editors do. Ctrl+Alt is AltGr on Windows, where a non-ASCII character is
/// typed text, not a shortcut. Windows types nothing for most Ctrl
/// combinations; then the virtual letter is used. Read per key press, so
/// switching layouts takes effect immediately.
pub fn shortcut_letter(
    typed: Option<&str>,
    virtual_letter: Option<char>,
    ctrl: bool,
    alt: bool,
) -> Option<char> {
    let mut chars = typed.map(str::chars);
    let single = chars.as_mut().and_then(|c| {
        let first = c.next()?;
        c.next().is_none().then_some(first)
    });
    if let Some(c) = single.filter(char::is_ascii_alphabetic) {
        return Some(c.to_ascii_uppercase());
    }
    let physical = virtual_letter
        .filter(char::is_ascii_alphabetic)?
        .to_ascii_uppercase();
    match (typed, single) {
        // Nothing typed (Windows Ctrl+letter): the virtual letter.
        (None, _) => Some(physical),
        // Several characters, or printable ASCII that is not a letter.
        (Some(_), None) => None,
        (Some(_), Some(c)) if (' '..='~').contains(&c) => None,
        // AltGr text.
        _ if ctrl && alt => None,
        _ => Some(physical),
    }
}

#[cfg(test)]
mod tests {
    use super::shortcut_letter;

    #[test]
    fn layouts() {
        /// (typed, virtual letter, ctrl, alt) → letter
        type Case = (Option<&'static str>, Option<char>, bool, bool, Option<char>);
        let cases: &[Case] = &[
            // AZERTY: the Z key types z and is VK_Z; the W key likewise.
            (Some("z"), Some('z'), true, false, Some('Z')),
            (Some("w"), Some('w'), true, false, Some('W')),
            // AZERTY comma is not a letter shortcut.
            (Some(","), None, true, false, None),
            // QWERTZ and Dvorak follow the typed letter.
            (Some("y"), Some('y'), true, false, Some('Y')),
            (Some("b"), Some('x'), true, false, Some('B')),
            // Russian: я on VK_Z, и on VK_B.
            (Some("я"), Some('z'), true, false, Some('Z')),
            (Some("и"), Some('b'), true, false, Some('B')),
            // Greek final sigma on VK_W.
            (Some("ς"), Some('w'), true, false, Some('W')),
            // Polish AltGr: ą on Ctrl+Alt+A is text.
            (Some("ą"), Some('a'), true, true, None),
            // Windows types nothing for Ctrl+letter.
            (None, Some('z'), true, false, Some('Z')),
            (None, Some('c'), true, true, Some('C')),
            // A non-letter key typing a non-ASCII character has no letter.
            (Some("é"), None, true, false, None),
            // Uppercase from Shift.
            (Some("Z"), Some('z'), true, false, Some('Z')),
        ];
        for &(typed, virtual_letter, ctrl, alt, want) in cases {
            assert_eq!(
                shortcut_letter(typed, virtual_letter, ctrl, alt),
                want,
                "{typed:?} {virtual_letter:?} ctrl={ctrl} alt={alt}"
            );
        }
    }
}
