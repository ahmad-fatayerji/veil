# Veil 2.0: GPUI desktop client — design

Status: approved · 2026-12-09 · branch `feature/gpui-rewrite`

## Intent

Rewrite the Veil desktop client as a native Rust app on GPUI, replacing Tauri,
WebView2, React, Tiptap and the TypeScript collaboration stack, while keeping every
user-facing feature in PROJECT_SPEC.md. The release is a clean break (2.0): it does
not need to collaborate with 1.x clients.

## Goals

- Feature parity with 1.x as described in PROJECT_SPEC.md and README "Features":
  tabs, local Markdown files, recovery, sharing (host and guest, approval mode,
  reusable links, reset/stop), live cursors/selections/activity, overlay (opacity,
  font size, always-on-top, move/resize, click-through, hide/show, capture
  exclusion, recovery shortcuts), keybind settings, tray mode, start with Windows,
  themes and accent colors, Discord activity, signed updates.
- **True rich-text editing (decided):** rich mode never shows Markdown syntax; a
  separate Markdown view shows/edits the same document as Markdown source.
- Same document schema as today: paragraph, headings 1–3, bullet/ordered/task lists
  (nested), blockquote, code block, horizontal rule, hard break; marks bold, italic,
  strike, inline code. No links or underline (matches `packages/editor/src/schema.ts`).
- Same security properties: host-signed P-256 key exchange, per-link HKDF/AES-GCM
  signaling, replay protection, verified DTLS fingerprints, credentials in Windows
  Credential Manager, no secrets/document content in logs.

## Non-goals

- Interoperating with 1.x peers (decided: clean break).
- Changing the sharing server's API, admission or signaling contract (my call —
  only the peer document protocol changes; see Compatibility).
- macOS/Linux builds. GPUI is cross-platform, but Windows remains the only target.
- New features. Anything not in 1.x is out of scope.

## Anti-goals (failure even if it "works")

- An editor that loses or duplicates text under concurrent editing.
- Claiming universal capture exclusion, or weakening any security boundary.
- Stranding 1.x users: they must be able to auto-update to 2.0 through the existing
  updater endpoint and signing key.
- Silently connecting a 2.0 client to a 1.x peer (must block with a clear message).

## Constraints

- Windows 10/11 x64, per-user install. Rust toolchain pinned in `rust-toolchain.toml`.
- **Update path from 1.x:** 1.x uses `tauri-plugin-updater` reading
  `releases/latest/download/latest.json`, verifying minisign with the existing key, and
  running an NSIS installer in `passive` mode. 2.0 must ship as an NSIS per-user
  installer at the same install location, with a Tauri-compatible `latest.json` and
  `.sig`, signed by the same key, and must keep the `veil://` scheme and the
  `markdown.nsh` file association.
- Preferences, keybinds, overlay bounds and saved host credentials from 1.x are read
  on first launch of 2.0 (same paths/keyring entries) so users keep their setup.
- AGENTS.md workflow: feature branches into `develop`, Conventional Commits, server
  impact assessed per PR, honest validation reports.
- `develop` keeps shipping 1.x fixes until cutover, so new code must not break the
  existing Tauri build.

## Approaches considered

- **A. Build alongside, 1.x-compatible document format:** gradual cutover, mixed
  versions collaborate. Rejected by user preference for a clean break.
- **B. Overlay first inside the Tauri app:** earliest visible result, but two UI
  stacks and a throwaway bridge.
- **C. Clean break 2.0 (chosen):** full native rewrite, free choice of document
  format, single cutover, 1.x↔2.0 collaboration blocked by protocol generation.

Editor model: user chose **true rich text** over a Markdown live-preview editor,
accepting that the custom GPUI rich-text editor is the largest and riskiest part.

## Design

### Workspace layout

New crates live under `crates/` and are added to the root Cargo workspace without
touching `apps/desktop` until cutover:

| Crate           | Responsibility                                                                                                                                                                       |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `veil-doc`      | Document model on Loro, editing operations, undo, Markdown codec                                                                                                                     |
| `veil-protocol` | Wire types, compatibility generations, invitations, signaling crypto (port of `packages/protocol`)                                                                                   |
| `veil-net`      | Server client, admission, signaling sockets, WebRTC peers, host star relay, awareness (port of `packages/collaboration` + `src-tauri/src/networking.rs`, `hosting.rs`, `session.rs`) |
| `veil-editor`   | GPUI rich-text and Markdown-source editor views over `veil-doc`                                                                                                                      |
| `veil-platform` | Windows code moved from `src-tauri`: overlay window styles, capture exclusion, startup registration, files/pickers, credentials, deep link + single instance, tray, global shortcuts |
| `veil-app`      | GPUI application: workspace, tabs, screens, dialogs, settings, overlay window, updates, Discord, theme                                                                               |

GUI-free crates (`veil-doc`, `veil-protocol`, `veil-net`) get unit and integration tests
and must not depend on GPUI.

### Document model (`veil-doc`)

The document title stays a separate plain Loro text named `title` (a leading H1 in
Markdown files maps to it, as in 1.x).

**CRDT engine: Loro** (switched from yrs on 2026-12-09 by user decision: well-defined
concurrent formatting via Peritext-style marks with explicit expand rules, built-in
version history for a future feature, fast position lookups). A single Loro text named
`document` per tab, using a Quill/Delta-like convention:

- Inline marks are text attributes: `bold`, `italic`, `strike`, `code`.
- Each block ends with `\n`; block formatting lives on that newline's attributes:
  `header: 1|2|3`, `list: bullet|ordered|checked|unchecked`, `indent: 0..N`
  (nesting), `blockquote: true`, `code-block: true`.
- Horizontal rule is an embed; hard break is an embed inside a block.

Why: splitting/merging blocks is inserting/deleting `\n`, which converges cleanly
under concurrency, keeps one undo manager per tab, and avoids a tree editor. Nested
lists become indent levels; quote+list combinations use both attributes.

`veil-doc` exposes a pure editing API used by both views (insert text, delete range,
toggle mark, set block type, indent/outdent, toggle check, split/join block) and the
Markdown codec (`pulldown-cmark` to parse, custom serializer) matching today's output
conventions (`- [ ]`, `1.`, fenced code, `---`). Markdown view edits go through a
diff of the serialized source applied as minimal Delta operations so remote cursors
stay stable.

The line index mirrors the body in Ropey and stores block attributes in a
chunked, line-counted RRB tree. Local commits, imports, and undo update it
from Loro text events. Full document reads and history exports scale with
the data they return. Markdown apply reuses the previous parse for isolated
text edits when it can verify the affected block and the Loro version, and
uses a line diff with per-line character diffs for larger changes. Resolving\na cursor whose anchor was deleted can require Loro to consult its history.

### Editor (`veil-editor`)

A custom GPUI `Element` that lays out blocks with GPUI's text system (shaped and
wrapped lines with per-run styles), paints selection, caret, remote cursors with name
labels, checkboxes, list markers, quote bars and code backgrounds, and implements
`EntityInputHandler` for IME. Keyboard: arrows/word/line/document motion, shift
selection, mouse click/drag/double/triple-click, copy/cut/paste (rich paste from
our own clipboard format, plain text and Markdown otherwise), Markdown-style input
shortcuts as in 1.x (`# `, `- `, `[ ] `, `> `, ` ``` `), formatting shortcuts
(Ctrl+B/I/E, Ctrl+Shift+X). Two modes on the same doc: rich and Markdown source.
The overlay uses the same editor with its own appearance settings. Its formatting
preference selects a compact toolbar, a floating selection toolbar or shortcuts only.
Click-through mode hides formatting controls.

### Keyboard layouts for shortcuts

Every shortcut (editor formatting and undo, app keybinds, keybind recording and global
shortcuts) follows the **active keyboard layout**, as 1.0.2 does (issue #91; reference
`packages/editor/src/shortcut-key.ts` and its tests). In 1.0.1, shortcuts matched
physical keys, so pressing Ctrl+Z on French AZERTY triggered Ctrl+W and closed the
document.

- **Letters:** if the key types a Latin letter on the active layout, that letter is
  the shortcut key (AZERTY Z → Z, QWERTZ Y → Y, Dvorak B → B).
- **Non-Latin layouts** (Russian, Greek, Arabic…): the key's Latin letter in the
  QWERTY position is used, so Ctrl+Z on Russian (`я`) is Ctrl+Z. On Windows this is
  the letter virtual-key code (`VK_A`–`VK_Z`).
- **AltGr:** Ctrl+Alt plus a key that types a non-ASCII character is text, not a
  shortcut (Polish AltGr+A types `ą`). Windows reports AltGr as Ctrl+Alt, so on
  non-Latin layouts in-app Ctrl+Alt+letter shortcuts are not recognized (as in 1.0.2).
  Global shortcuts are unaffected because they register by virtual key.
- **Number row:** keeps its physical digit (Ctrl+Shift+8 on both QWERTY and AZERTY);
  punctuation keys are never shortcuts. F1–F12 are unchanged.
- Read the layout per key event: switching layouts applies on the next key press,
  with no restart.
- Saved 1.x keybind strings (`Ctrl+W`) keep their meaning; no migration.

Implementation note: the pinned `gpui-pre` 0.3.16 Windows backend derives
`Keystroke.key` from the virtual key (`gpui-pre-windows` `keyboard.rs`
`get_key_from_vkey`: `MapVirtualKeyW(vkey, MAPVK_VK_TO_CHAR)`, lowercased). It uses
the scan code only for shifted punctuation. Letters therefore already follow the
active layout, and non-Latin layouts yield the `VK_A`–`VK_Z` letter: pass
`Keystroke.key` as `virtual_letter` and `key_char` as `typed`. No `ToUnicodeEx`
fallback is needed. Re-check this if `gpui-pre` is upgraded. Unit tests cover
the pure mapping; manual acceptance switches Windows between US, French AZERTY,
German QWERTZ and Russian while Veil runs.

### Collaboration and networking (`veil-protocol`, `veil-net`)

- Port signaling, admission, invitation and compatibility logic from TypeScript to
  Rust with the same server contract; reuse the existing Rust reqwest/tungstenite
  server code from `src-tauri`.
- WebRTC via the `webrtc` crate (webrtc-rs): ordered data channels, STUN then per-link
  TURN fallback, DTLS fingerprint verification against signed identities, selected
  ICE candidate-pair stats for the connection path display.
- Sync: Loro updates over the data channel (version-vector exchange, `export_since` /
  `import`), version-vector recovery on
  reconnect, awareness for name/color/cursor/activity. Same bounds on message size,
  queues and retries as 1.x.
- Runs on a tokio runtime owned by the app; GPUI entities receive events via channels.
- Overlay and main window are two GPUI windows in one process sharing the same
  document entity, so the 1.x overlay relay goes away.

### Compatibility

- `PEER_PROTOCOLS` becomes `[2]` (new document format). 1.x advertises `[1]`, so each
  side blocks joining with the existing "unsupported protocol" path; 2.0's message
  tells the user to update.
- `SERVER_PROTOCOLS` stays `[2]`; no server PR expected. Each networking PR still
  records the server-impact assessment and checks `veil-server`'s
  `src/compatibility.rs`.

### App shell (`veil-app`)

Recreate current screens and flows: borderless title bar with window controls, start
screen, tabs, document screen with toolbar, status bar, share/hosting/settings
dialogs (General, Appearance, Keybinds, Hosting, Updates), unsaved-changes prompts,
recovery, tray behaviour, overlay controls and visibility menu. The theme ports
`packages/ui/src/styles/tokens.css` and `design-system/` (light/dark, accent colors).
UI widgets may use `gpui-component` where it fits.

### Platform (`veil-platform`)

Move the existing Windows code: `overlay/platform/windows.rs` (capture exclusion via
display affinity, click-through, topmost) applied to GPUI window HWNDs through
`raw-window-handle`; `files.rs` (pickers, atomic writes, external-change detection);
`startup.rs`; `keyring` credentials; `updates/*` (download, minisign, receipt);
`discord/*`. Replace Tauri plugins: single instance + deep link (named pipe/mutex +
per-user `veil://` registry entry), tray (`tray-icon`), global shortcuts
(`global-hotkey`), autostart (existing per-user registry logic).

### Packaging and cutover

- NSIS installer built by our own script (or `cargo-packager`), per-user, same install
  directory and file association; updater artifacts produced and signed with the
  existing minisign key in the release workflow.
- Cutover PR removes `apps/desktop`, `apps/web`, the TypeScript packages, pnpm/Vite
  tooling, and updates docs (architecture, overlay, networking, testing, release).

### Delivery order

Each step is one or more PRs into `develop`:

1. `veil-doc` model, editing ops, undo, Markdown codec (tested headless).
2. `veil-protocol` + `veil-net`, with an integration test: two in-process peers
   syncing through the real `veil-server` pinned in CI.
3. `veil-editor` in a minimal GPUI window (the riskiest step, so it comes early).
4. `veil-app` main window: tabs, files, recovery, sharing UI, settings, theme.
5. Overlay window and `veil-platform` Windows features, tray, shortcuts, startup.
6. Updates, Discord, single instance/deep link, 1.x settings migration.
7. Installer, update-from-1.x test, cutover PR, docs.

## Testing

- Unit tests: Delta ops, Markdown round-trips (all schema elements, nesting),
  concurrent-edit convergence (randomized), undo, protocol crypto vectors ported
  from the TS tests.
- Integration: two peers + server, reconnect/recovery, approval mode, reset/stop.
- Manual native acceptance per `docs/testing.md`: overlay, capture exclusion
  per tool, tray/shortcuts, installer and update from the latest 1.x release.

## Left to the builder

GPUI version pinning, exact crate choices within the above (`gpui-component`,
`cargo-packager` vs. hand-written NSIS), internal module structure, rich clipboard
format, and visual details beyond matching the current design tokens.

## Calls made by Claude (approved by user 2026-12-09)

1. Delta-style single text document model instead of a ProseMirror-like tree (engine:
   Loro, see _Document model_).
2. Server contract unchanged; only the peer protocol generation bumps.
3. Legacy debug modes (`LegacyApp`, LAN/browser host, `apps/web`, `packages/host`
   loopback demo) are **dropped** at cutover, not ported. They are regression
   tooling, not user features.
4. 1.x settings files (`overlay.json` incl. keybinds, `networking.json`, `discord.json`,
   `workspace.json`) and saved credentials are read as-is, since 2.0 uses the same paths.
   Display name, theme and accent lived in WebView localStorage and are **not** migrated
   (users re-pick them once).
5. New crates land in `develop` incrementally beside the Tauri app; the Tauri app is
   deleted only in the final cutover PR.

## Performance requirement (user, 2026-12-09)

Typing and remote edits must not slow down with document size. Per-keystroke work is
O(log n) in the model (line index kept incrementally from Loro change events), the
editor re-lays out only changed paragraphs and draws only visible ones, and the
Markdown view re-serializes / re-parses only the affected paragraph group. Budgets are
enforced by release-mode tests on a 100 000-line document (see plan 1b Task 5).

## Known limitation (accepted)

Nesting is flattened to indent levels. Markdown with multiple paragraphs or a code
block inside one list item, or a heading inside a quote, is flattened on open. A
"continues previous list item" line attribute can be added later without changing
the model.
