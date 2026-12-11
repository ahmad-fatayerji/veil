import { describe, expect, it } from 'vitest';
import { shortcutLetter } from './shortcut-key';

const press = (key: string, code: string, ctrlKey = true, altKey = false) =>
  shortcutLetter({ key, code, ctrlKey, altKey });

describe('layout-aware shortcut letters', () => {
  it.each([
    ['z', 'KeyW', 'Z'], // AZERTY
    ['w', 'KeyZ', 'W'], // AZERTY
    ['y', 'KeyZ', 'Y'], // QWERTZ
    ['z', 'KeyY', 'Z'], // QWERTZ
    ['m', 'Semicolon', 'M'], // AZERTY
    ['Z', 'KeyZ', 'Z'], // QWERTY with Shift
  ])('uses the typed Latin letter %s from physical %s', (key, code, expected) => {
    expect(press(key, code)).toBe(expected);
  });

  it('uses the physical letter on non-Latin layouts', () => {
    expect(press('я', 'KeyZ')).toBe('Z');
    expect(press('ς', 'KeyW')).toBe('W');
  });

  it('ignores punctuation, named keys and AltGr text', () => {
    expect(press(',', 'KeyM')).toBeNull(); // AZERTY
    expect(press(';', 'Semicolon')).toBeNull();
    expect(press('Unidentified', 'KeyA')).toBeNull();
    expect(press('Dead', 'KeyE')).toBeNull();
    expect(press('я', 'Semicolon')).toBeNull();
    expect(press('ą', 'KeyA', true, true)).toBeNull(); // Polish AltGr+A
  });
});
