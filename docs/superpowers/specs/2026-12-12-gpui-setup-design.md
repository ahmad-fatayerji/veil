# Veil setup in GPUI

Date: 12 December 2026. Status: approved 12 December 2026.

Decisions at approval: uninstall keeps recovery data (unsaved-document
recovery). The checkbox reads **Also remove my settings and sign-ins**. Moving
the release workflow onto this setup is a follow-up. Since `629fb79`, releases
ship the GPUI binary through Tauri's NSIS bundler, so this setup replaces
`veil.nsi` only.

## Intent

Veil's GPUI port is installed by an NSIS wizard (`packaging/windows/veil.nsi`):
stock grey Windows pages that look nothing like the app. Replace it with a
setup program written in GPUI that uses Veil's own theme, so the first thing a
new user sees looks like Veil. It must remain a drop-in replacement for the
NSIS installer: Veil 1.x and the GPUI app's updater both download
`Veil_<version>_x64-setup.exe` and run it with `/P /UPDATE /R /ARGS`. Existing
installs must upgrade through it without noticing the change.

Only fresh and manual installs show a window. Updates run silently.

## Goals

- A separate `veil-setup` GPUI program that replaces `veil.nsi` for both the
  preview and the `--release` builds of `scripts/build-gpui-installer.mjs`.
- Layout A from the mockups: one compact card-style window with one primary
  action, which changes in place through ready → installing → done.
- Follow Windows light/dark and the Windows accent color, switching live, with
  Veil's tokens, fonts (Segoe UI Variable) and brand glyph.
- Detect an existing install and offer the matching action (see Screens).
- Uninstall from the setup window and from Settings → Apps.
- The seven chosen options:
  1. **Open Veil** button on the finish screen.
  2. **Start Veil when I sign in** checkbox, off by default.
  3. **Desktop shortcut** checkbox, off by default.
  4. **Wait for Veil to quit, then continue** with no Retry click. Never
     force-close Veil.
  5. **What's new** link on the Update screen.
  6. **Error details for testers**: a plain message, **Copy details**, and a log
     file.
  7. **Also remove my settings** on the uninstall confirm screen, off by
     default.

## Non-goals

- Installing for all users, or anything needing administrator access.
- Making Veil the default `.md` editor. Keep the Open With registration only.
- Choosing a stable or beta channel in setup.
- Switching the release workflows (`publish.yml` on `feature/native-release`)
  from `tauri bundle --bundles nsis` to this setup. That's a follow-up change
  once this lands. *(My call: keeps this change reviewable on `develop`.)*
- Authenticode signing. The minisign updater signature is unchanged and
  applies to whatever file is published.
- Changing the GPUI app's updater, receipt handling or update feed.
- Cleaning up data left by the 1.x Tauri app (WebView2 data and so on).

## Anti-goals

These would make the work a failure even if setup looked right:

- Any change that breaks a 1.x → GPUI or GPUI → GPUI passive update.
- Any window, prompt or focus steal during `/S` or `/P`.
- Force-closing a running Veil, which may hold unsaved documents.
- Deleting anything Veil doesn't own. `%LOCALAPPDATA%\veil` (Veil's data
  folder) is the same folder as the default install directory
  `%LOCALAPPDATA%\Veil`, because Windows paths ignore case. Never delete an
  install directory recursively.
- Registry values that differ from `packaging/windows/IDENTITY.md`.
- Touching the user's `.md` default, `UserChoice`, or other apps' handlers.
- A preview build that writes outside its isolated root.

## The contract to keep

The new setup must reproduce `veil.nsi` exactly where it is observable. Read
that file and `IDENTITY.md` as the specification. In summary:

**Files.** The preview output is `Veil-preview.exe`. The release output is
`Veil_<version>_x64-setup.exe`. It installs `veil-desktop.exe` and
`uninstall.exe` into the install directory. The release Start menu shortcut is
`%APPDATA%\Microsoft\Windows\Start Menu\Programs\Veil.lnk`; the preview puts it
in the install directory.

**Command line.**

| Argument            | Behavior                                                                                                                                                  |
| ------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `/S`                | Silent fresh install or reinstall, default options (startup off, no desktop shortcut).                                                                    |
| `/P`                | Passive. Treated as silent.                                                                                                                               |
| `/UPDATE`           | Requires `HKCU\<root>\veil\Veil` to name a directory containing `veil-desktop.exe`, else exit 2. In the preview, that directory must also be one of the two preview paths. |
| `/R`                | After success, launch Veil (release only).                                                                                                                |
| `/ARGS …`           | Ignored. Never execute forwarded arguments.                                                                                                               |
| `/D=…`              | Ignored in the preview. *(Release: honor it as NSIS does; my call.)*                                                                                      |

**Exit codes.** 0 success. 1 failure (nothing half-written). 2 no valid
install for `/UPDATE`, or a preview guard tripped. 32 a file stayed locked in
silent mode, or the user cancelled waiting.

**Locked files.** Before replacing, open `veil-desktop.exe` and then
`uninstall.exe` for write with no sharing. Retry every 250 ms, 120 times in
release and 4 in the preview. Silent mode exits 32. The window shows the
waiting screen (option 4) and keeps polling until the file is free or the
user cancels.

**Replacement.** Write each new file to a temporary name inside the install
directory, then `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`.
On any failure, delete the temporaries, leave the old files untouched, exit 1.

**Registry.** All values as in `veil.nsi`, under HKCU, 64-bit view: install
location, the Apps list entry (`DisplayVersion`, `EstimatedSize` in KiB of the
binary, `NoModify`/`NoRepair`, and so on), the `veil` protocol, the
`dev.veil.desktop.Markdown` ProgID, the `.md` `OpenWithProgids` value and the
`Applications\veil-desktop.exe` entry. The release build calls
`SHChangeNotify(SHCNE_ASSOCCHANGED)` after installing and uninstalling. The
preview doesn't.

**Startup value.** On update, preserve the existing `Run\Veil` value. Option 2
writes `"<dir>\veil-desktop.exe" --autostart`, the exact string
`veil_platform::startup` writes.

**Uninstall ownership.** Remove a handler, the Run value, the Apps list entry or
a shortcut only if it still points at this install, exactly as `veil.nsi`'s
uninstall section checks. Delete only `veil-desktop.exe`, `uninstall.exe` and
our shortcuts, then remove the directory only if it is empty. `uninstall.exe`
accepts `/S` and `_?=<dir>`.

**Preview isolation.** The preview ID is fixed when the setup is built (today
NSIS's `PREVIEW_ID`; here an environment variable read at compile time). It
redirects:
- the registry root to `Software\VeilPackagingPreview\<id>`;
- the install directory to `%TEMP%\VeilPackagingPreview-<id>\Veil`, with
  `…\Custom Veil` as the only other accepted directory;
- both shortcuts into the install directory.

The preview never broadcasts shell changes and never relaunches.

**Proof.** `node scripts/test-gpui-installer.mjs` and
`packaging/windows/test-preview.ps1` must pass unchanged against the new
setup. They test it as a black box.

## Approaches considered

1. **Keep NSIS and theme it.** Colors and artwork only. Buttons, progress bar
   and title bar stay standard Windows. Cheapest, but it can't look like Veil.
2. **A separate GPUI setup program (chosen).** A new crate carrying
   `veil-desktop.exe` as its payload. Installer code stays out of the app.
   The registry entries and `uninstall.exe` stay as they are, so the existing
   acceptance test proves compatibility. Costs a larger download (GPUI twice,
   offset by compressing the payload) and moving the theme into a shared
   crate.
3. **The app installs itself.** One binary, the smallest download, direct
   reuse of the app's UI. But install bugs ship inside the app, uninstall
   needs a self-delete trick, and the uninstall registry entry and acceptance
   test would change.

MSI, MSIX and Velopack were ruled out because none of them honors the 1.x
updater's `/P /UPDATE /R /ARGS` handoff. Inno Setup would be another stock
wizard.

## Design

### Crates

- **`crates/veil-theme`** (new). Moves `apps/veil/src/theme.rs` (tokens,
  accent shades, `system_palette`, the gpui-component mapping in `install`,
  font constants) out of the app. Setup includes the brand glyph directly from
  `apps/veil/assets/veil.svg`. `apps/veil` re-exports it, so app code doesn't change. Only depends on
  `gpui` and `gpui-component`.
- **`apps/veil-setup`** (new, workspace member). Binary `veil-setup`, always
  `windows_subsystem = "windows"` so no console window flashes. Modules:
  - `engine`: install, update and uninstall with no UI. Paths and the registry
    root are injected, so it can be unit-tested without touching the real
    registry. It emits progress events.
  - `cli`: argument parsing, silent paths and exit codes. Silent runs never
    start GPUI.
  - `ui`: the GPUI window and screens.
  - `payload`: the embedded, compressed `veil-desktop.exe` and `uninstall.exe`.
  - `log`: the setup log.
  - Version resource: ProductName `Veil`, FileDescription `Veil setup`, the
    Veil icon. The version is resolved exactly as `apps/veil/build.rs` does:
    `VEIL_RELEASE_VERSION` if set, else the package version. Setup and the
    `veil-desktop.exe` it carries therefore always agree.

### Payload and uninstaller

`uninstall.exe` is `veil-setup` built **without** its payload. It shows only
the uninstall screens.

`build-gpui-installer.mjs` runs three steps:
1. Build `veil`.
2. Build `veil-setup` without the payload feature, which produces the
   uninstaller.
3. Build `veil-setup` with the payload feature, embedding the compressed
   `veil.exe` (installed as `veil-desktop.exe`) and the uninstaller. The
   payload paths reach the build through environment variables, with
   `rerun-if-changed`.

The script keeps its current command line (`--release` or nothing), its
output paths and its return value (`{ output, version, binary, id }`), so
`test-gpui-installer.mjs` doesn't change. The release build still refuses
version `0.0.0`. Delete `packaging/windows/veil.nsi` once acceptance passes on
the new setup, and update `IDENTITY.md`'s "Isolated acceptance" section to
match.

When launched from the install directory, `uninstall.exe` copies itself to
`%TEMP%` and relaunches with `_?=<dir>` so it can delete the original, as NSIS
does. The temporary copy is left behind, as with NSIS.

### Startup

- **Silent arguments:** run the engine, write the log, exit with the contract
  code. Then `/R` launches Veil (release only).
- **No arguments:** open the window. The engine work runs on a background
  task and reports progress to the UI.
- **Lock:** a named mutex (per preview ID in the preview) stops two setups or
  uninstallers running at once. A second interactive copy brings the first to
  the front. A second silent copy exits 32.

### Window

- **Size and frame:** one fixed-size, non-resizable window of about 340 × 380
  logical pixels, centered, with Veil's caption buttons (minimize and close).
  It uses the same window decoration approach as the app's main window.
- **Theme:** `cx.window_appearance()` picks light or dark, and
  `observe_window_appearance` switches it live. `system_palette()` supplies the
  Windows accent. Veil's saved theme preference is not read.
- **Content:** the brand tile and glyph on top, a title in Segoe UI Variable
  Display 20/600, secondary text in `--fg-muted` 12px, one full-width primary
  button. Wording is sentence case with no marketing copy, per
  `design-system/veil/MASTER.md`.
- **Closing:** closing during install asks for confirmation. Cancel stops the
  install before the replacement step. Once replacement starts, setup
  finishes it.

### Screens

Mockups: `.superpowers/brainstorm/632-1797108971/content/setup-layout.html`
(option A) and `setup-existing.html`.

| Screen               | Shown when                                     | Content                                                                                                                                                                                                                               |
| -------------------- | ---------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Install              | No valid install recorded                      | Title "Veil", version. Folder line with **Change** (folder picker). Checkboxes **Start Veil when I sign in** and **Desktop shortcut**, both off. Primary **Install**.                                                                          |
| Update               | Installed version is older than this setup     | "Update Veil", "Version X is installed. This is Y." **What's new** link to `https://github.com/ahmad-fatayerji/veil/releases/tag/v<version>` (hidden in the preview). Primary **Update**. Red link **Uninstall Veil**.                     |
| Installed            | Same version                                   | "Veil is installed", version and folder. Primary **Reinstall**. Red link **Uninstall Veil**.                                                                                                                                            |
| Newer installed      | Installed version is newer                     | "A newer Veil is installed", both versions. Secondary **Close**. Red link **Uninstall Veil**. No downgrade.                                                                                                                             |
| Waiting              | A file is locked                               | "Quit Veil to continue", "Right-click Veil in the system tray and choose Quit." **Cancel**. Continues on its own when the file frees.                                                                                                     |
| Installing           | Engine running                                 | "Installing Veil" or "Updating Veil", a status line, an accent progress bar driven by bytes written.                                                                                                                                   |
| Done                 | Success                                        | "Veil is installed" or "Veil is updated". Primary **Open Veil**, secondary **Close**.                                                                                                                                                  |
| Uninstall            | Link clicked, or `uninstall.exe` opened        | "Uninstall Veil?", "Removes the app, its shortcuts and file associations. Your documents stay where they are." Checkbox **Also remove my settings** (off). Danger **Uninstall**. **Cancel**.                                            |
| Uninstalled          | Uninstall finished                             | "Veil is uninstalled". **Close**.                                                                                                                                                                                                     |
| Error                | Any failure                                    | Plain message ("Setup couldn't replace Veil's files. Nothing was changed."). **Copy details**, **Open log**, **Close**.                                                                                                                  |

Versions are compared as semver, with prerelease ordering. An install is
"recorded" only when the location key names a directory containing
`veil-desktop.exe`. Update and Reinstall keep the recorded folder, the current
Run value and the existing shortcuts, so their screens show no options.

Option behavior:
- **Open Veil** starts `veil-desktop.exe` with no arguments, at normal
  privilege, then closes setup.
- **Desktop shortcut** goes in `%USERPROFILE%\Desktop` in release builds, and
  in the install directory as `Veil (desktop).lnk` in the preview. Uninstall
  removes it only if it targets this install.
- **Start Veil when I sign in** writes the Run value. In the preview it goes
  under the preview root, like everything else.

### Log and error details

Every run, silent or not, writes `%TEMP%\Veil-setup-<yyyyMMdd-HHmmss>.log`:
arguments, setup version, detected install, each step, and any Windows error
codes. It never contains credentials. **Copy details** copies the error, the
setup version, the Windows build and the log path.

### Removing settings

When **Also remove my settings and sign-ins** is checked:
- **Config folder:** delete every entry in Veil's config folder
  (`dirs::config_dir()\veil`, normally `%APPDATA%\veil`) except the recovery
  files, then remove the folder if it's empty. The recovery files are
  `workspace.json` and `workspace-damaged-*.json`. Skip any entry that is, or
  contains, the install directory.
- **Data folder:** in Veil's data folder (`dirs::data_local_dir()\veil`),
  delete only `recent-files.json`. Recovery data lives here too and is kept.
  Never recurse this folder, because it can be the install directory.
- **Saved sign-ins:** delete the generic Credential Manager entries whose
  target ends in `.dev.veil.desktop.networking`. These are shared with 1.x,
  which used the same entries.
- **Preview:** config and data are both the preview's `Profile` folder, so
  the same rules apply there. Sign-ins are the entries ending in
  `.dev.veil.desktop.networking.preview.<hash>` for that profile only.

The file names come from `apps/veil/src/files.rs`. Keep them in one constant
with a comment pointing there.

### Testing

- `test-preview.ps1` passes unchanged. This is the compatibility gate.
- Engine unit tests, with an injected registry root and temporary
  directories, for:
  - each option: startup, desktop shortcut, remove settings;
  - version comparison and screen choice;
  - the ownership checks;
  - the data folder equal to the install folder;
  - cancelling before replacement.
- A manual pass on the interactive preview in light and dark, with an accent
  change while open, a locked `veil-desktop.exe`, and **Change** folder.

## Left to the builder

- Payload compression library (zstd or LZMA). Pick by measured download size.
- Exact window size, spacing and motion, within `MASTER.md`.
- Exact wording of status lines and error messages.
- Crate-internal structure beyond the modules above.
