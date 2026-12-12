# Plan 5 — Overlay Window and Windows Platform Features

> **For coding agents (Codex):** Work task by task in order and tick each `- [ ]` step as you go. This plan explicitly authorizes running the tests and commands it lists, overriding the "skip local tests" default in `AGENTS.md`. All other `AGENTS.md` rules apply (own worktree as a sibling of `Veil`, branch from `origin/develop`, Conventional Commits, PR into `develop` with a server-impact assessment). Use the names in the **Interfaces** blocks exactly; later plans depend on them.

**Goal:** The overlay as a second GPUI window editing the selected tab's document, plus every Windows-native behaviour: capture exclusion, click-through, always-on-top, opacity, move/resize, hide/show, global recovery shortcuts, tray, close-to-tray, and Start with Windows.

**Architecture:** New crate `crates/veil-platform` holds all Win32 code (moved from `apps/desktop/src-tauri/src/{overlay/platform/windows.rs, overlay/settings.rs, startup.rs, lifecycle.rs, app_icon.rs}`) behind a small safe API taking an `HWND` obtained from GPUI windows via `raw-window-handle`. `apps/veil` adds an `Overlay` view in its own window that renders an `Editor` (overlay style) bound to the selected tab's `Arc<VeilDoc>` — same process, so no relay is needed.

**Tech Stack:** `windows` (same version/features as `src-tauri/Cargo.toml`, plus what `global-hotkey`/`tray-icon` need), `windows-registry`, `raw-window-handle`, `global-hotkey 0.11`, `tray-icon 0.28`, `gpui`, `veil-editor`.

**Spec:** `docs/superpowers/specs/2026-12-09-gpui-rewrite-design.md` — _Platform_, goals; delivery step 5. Reference: `apps/desktop/src-tauri/src/overlay/*`, `lifecycle.rs`, `startup.rs`, `app_icon.rs`, `apps/desktop/src/overlay/*`, `apps/desktop/src/shell/OverlayStatus.tsx`, `docs/overlay.md`, `docs/capture-compatibility.md`, `scripts/overlay-native.ps1`, `scripts/test-overlay.mjs`, `scripts/test-tray-close.mjs`.

**Depends on:** plans 1–4.

## Global Constraints

- Overlay settings file `%APPDATA%\veil\overlay.json` keeps the 1.x schema and version handling from `overlay/settings.rs` (x, y, width, height, opacity, text_opacity, opacity_linked, always_on_top, click_through, capture_exclusion, font_size, formatting, visible, close_behavior, keybinds); validation and clamping identical; atomic writes. Existing 1.x files load unchanged.
- Capture exclusion: `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` on supported builds, on by default; report `supported | unsupported | unknown` honestly; never claim universal exclusion. Only the overlay window, never the control panel.
- Click-through requires a registered recovery shortcut; if registering Ctrl+Alt+V (or its rebinding) fails, click-through cannot be enabled. Ctrl+Alt+V restores interaction and shows the control panel; Ctrl+Alt+Shift+V toggles overlay visibility.
- Overlay: minimal chrome, no formatting toolbar, remote cursors like the main view, compact participant activity strip, follows the selected tab; appearance is device-local and never written to the doc.
- Tray: icon with Show Veil, Show/Hide overlay, Restore controls, Quit (wording from `lifecycle.rs`). Closing the main window hides to tray by default (`close_behavior`); Quit always goes through the workspace unsaved-changes flow.
- Start with Windows: per-user `HKCU\...\Run` entry with `--autostart` (same value name and args as 1.x `tauri-plugin-autostart` 2.5.1 wrote, so existing registrations keep working); off by default; never enabled automatically; `--autostart` launches hidden in the tray.

## Review Focus

1. **Click-through on, then the user forgets the shortcut** → tray "Restore controls" always works; the overlay never stays unclickable with no way back. Test in Task 4.
2. **Monitor unplugged / DPI changed while the overlay was on it** → on next show the overlay is moved fully onto a visible monitor (match `overlay_reset_position` logic). Test in Task 2.
3. **Selected tab closed while the overlay shows it** → overlay switches to the new selected tab or shows its empty state; no dangling doc. Test in Task 3.
4. **Recovery shortcut already taken by another app** → click-through stays disabled with the 1.x error message. Test in Task 4.
5. **Windows build without `WDA_EXCLUDEFROMCAPTURE`** → status "unsupported", toggle disabled, no false claim. Test in Task 1.

---

### Task 1: veil-platform crate — window styles and capture exclusion

**Interfaces — Produces:**

```rust
pub enum CaptureSupport { Supported, Unsupported, Unknown }
pub fn capture_support() -> CaptureSupport;
pub struct NativeWindow(HWND);
impl NativeWindow {
    pub fn from_gpui(window: &gpui::Window) -> Option<Self>;
    pub fn set_capture_excluded(&self, on: bool) -> Result<bool /*applied*/, PlatformError>;
    pub fn capture_excluded(&self) -> bool;                    // reads back GetWindowDisplayAffinity
    pub fn set_click_through(&self, on: bool) -> Result<(), PlatformError>; // WS_EX_TRANSPARENT | WS_EX_LAYERED
    pub fn set_topmost(&self, on: bool) -> Result<(), PlatformError>;
    pub fn set_tool_window(&self, on: bool) -> Result<(), PlatformError>;  // keep overlay out of Alt+Tab/taskbar, as 1.x
}
```

Move `overlay/platform/{mod.rs,windows.rs}` and their tests; keep a non-Windows stub returning `Unsupported`.

- [ ] Step 1: Move tests; add `capture_support_reports_unsupported_on_old_build` (pure fn over a build number). Step 2: FAIL. Step 3: implement. Step 4: `cargo test -p veil-platform` PASS. Step 5: Commit `feat(platform): native window styles and capture exclusion`.

### Task 2: Overlay settings and geometry

Move `overlay/settings.rs` (+ tests) to `veil-platform::overlay_settings` with `pub fn load() -> OverlaySettings`, `pub fn save(&OverlaySettings) -> io::Result<()>`, `pub fn visible_bounds(saved: Bounds, monitors: &[Bounds]) -> Bounds` (port of the reset-position logic). Plan 4 already reads `keybinds`/`close_behavior` from this file: switch it to these functions.

- [ ] Step 1: moved tests + `offscreen_overlay_is_moved_onto_a_monitor`. Steps 2–4: FAIL → implement → PASS. Step 5: Commit `feat(platform): overlay settings`.

### Task 3: Overlay window

`apps/veil/src/overlay/{mod.rs, controls.rs, strip.rs, visibility_menu.rs}`: a transparent, undecorated, resizable GPUI window (background alpha = `opacity`, text alpha = `text_opacity`, linked slider option), draggable by its hover control bar (`window.start_window_move()`), edge resize, font size control, visibility menu, participant activity strip (sanitized `Participant` list of the selected tab). Its `Editor` uses `EditorStyle::overlay(...)`; switching the selected tab rebinds the editor to that tab's doc and remote cursors. Applies topmost, tool-window and capture exclusion through `NativeWindow` on creation and on settings change. Persists geometry on move/resize end (debounced 500 ms).

- [ ] Step 1: Tests (`#[gpui::test]`): `overlay_follows_selected_tab`, `closing_selected_tab_rebinds_overlay`, `opacity_settings_apply`, `edit_in_overlay_appears_in_main_editor`. Steps 2–4: FAIL → implement → PASS. Step 5: Commit `feat(app): overlay window`.

### Task 4: Global shortcuts, click-through and recovery

`veil-platform::hotkeys`: wraps `global-hotkey`; `register(binding: &str) -> Result<HotkeyId, PlatformError>` using the 1.x accelerator syntax (`Ctrl+Alt+V`); re-register on keybind change. Register letters by virtual-key code (`VK_V`), never by scan code: Windows resolves virtual keys with the active layout at input time. A binding then follows the layout (issue #91), and a layout switch needs no re-registration. Click-through toggle refuses (1.x message) when the recovery shortcut is not registered. Restore controls: click-through off, show + focus main window, show overlay. Toggle overlay: show/hide and persist `visible`.

- [ ] Step 1: Tests: `accelerator_parsing_matches_1x` (table from `overlay/mod.rs` usage), `click_through_refused_without_recovery`, `restore_controls_turns_off_click_through`. Steps 2–4: FAIL → implement → PASS. Manual: run `scripts/overlay-native.ps1`-equivalent checks by hand and record results, including Ctrl+Alt+V on French AZERTY and on Russian, switching layouts while Veil runs. Step 5: Commit `feat(app): global shortcuts and click-through recovery`.

### Task 5: Tray, close-to-tray, lifecycle

Move `lifecycle.rs` logic (close behaviour, show_main, quit) and `app_icon.rs` (light/dark icon) into `apps/veil/src/lifecycle.rs` + `veil-platform::tray`. Tray menu per Global Constraints; tray Quit and window Quit both call `Workspace::request_quit` and exit only on `QuitResolved`.

- [ ] Step 1: Tests: `close_hides_to_tray_by_default`, `close_behavior_quit_runs_unsaved_flow`, `tray_quit_cancel_keeps_running`. Steps 2–4: FAIL → implement → PASS. Step 5: Commit `feat(app): tray and window lifecycle`.

### Task 6: Start with Windows

Move `startup.rs` (+ tests) to `veil-platform::startup` (`status() -> bool`, `configure(on: bool) -> Result<(), PlatformError>`, `is_background_launch(args) -> bool`); enable the Settings → General row from plan 4. Verify against a 1.x registration: read the exact value name/args 1.x wrote (inspect `tauri-plugin-autostart` 2.5.1 source / an installed 1.0.1) and keep them.

- [ ] Step 1: moved tests + `existing_1x_registration_is_recognized`. Steps 2–4: FAIL → implement → PASS. Step 5: Commit `feat(platform): start with Windows`.

### Task 7: PR

- [ ] `cargo fmt --check`, `cargo clippy --workspace -- -D warnings` (new crates), `cargo test -p veil-platform -p veil` → pass.
- [ ] Manual native acceptance on this machine per `docs/testing.md` overlay section and `docs/capture-compatibility.md` (OBS window/display capture, Windows Snipping Tool recording, Teams/Discord screen share as available): record tool, mode, Windows build and actual result. Do not claim results you did not observe.
- [ ] PR `feat(app): overlay and Windows integration for the GPUI client` into `develop`. "No server contract change."
