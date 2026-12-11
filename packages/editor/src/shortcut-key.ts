export type ShortcutKeyEvent = Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'altKey'>;

/**
 * The letter a shortcut key press means under the active keyboard layout, or null.
 *
 * Latin layouts report the letter in `key` (AZERTY Z reports key='z', code='KeyW'),
 * so it wins over the physical `code`. Non-Latin layouts (Cyrillic, Greek, Arabic…)
 * report a non-ASCII character, so the physical key's Latin letter is used instead,
 * as browsers and editors do. Ctrl+Alt is AltGr on Windows, where a non-ASCII
 * character is typed text, not a shortcut. Read per event, so switching layouts
 * takes effect immediately.
 */
export function shortcutLetter(event: ShortcutKeyEvent): string | null {
  if (/^[a-z]$/i.test(event.key)) return event.key.toUpperCase();
  const physical = /^Key([A-Z])$/.exec(event.code);
  if (!physical || [...event.key].length !== 1 || /^[\x20-\x7e]$/.test(event.key)) return null;
  if (event.ctrlKey && event.altKey) return null;
  return physical[1];
}
