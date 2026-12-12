# Veil setup in GPUI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace `packaging/windows/veil.nsi` with `veil-setup`, a GPUI setup and uninstall program themed like Veil. It must stay a drop-in for the NSIS installer's command line, exit codes, files and registry.

**Architecture:** Shared tokens move into a new `veil-theme` crate. A new `apps/veil-setup` binary has four parts:
- `engine`: install, update and uninstall with no UI, driven by an injected `Layout`, so tests can use isolated registry roots and temporary directories;
- `cli`: silent paths that never start GPUI;
- `ui`: the GPUI window;
- `payload`: a zstd-compressed `veil-desktop.exe` and uninstaller, embedded only with the `payload` feature.

`scripts/build-gpui-installer.mjs` builds `veil`, then `veil-setup` without the payload (this is `uninstall.exe`), then `veil-setup` with the payload (this is the setup).

**Tech Stack:** Rust 2021, gpui-pre 0.3.16, gpui-component 0.13 (vendored), windows 0.62, windows-registry 0.6, zstd, semver, tempfile; Node 22 build script; PowerShell acceptance.

**Spec:** `docs/superpowers/specs/2026-12-12-gpui-setup-design.md`

**Branch:** a worktree from the latest `develop` commit (use superpowers:using-git-worktrees), branch `feature/gpui-setup`.

## Global Constraints

- The observable behavior of `packaging/windows/veil.nsi` (files, registry values, ownership checks, exit codes) is the specification. `packaging/windows/test-preview.ps1` and `scripts/test-gpui-installer.mjs` must pass **unchanged**.
- Exit codes: `0` success, `1` failure with nothing half-written, `2` no valid install for `/UPDATE` or preview guard, `32` locked in silent mode or cancelled while waiting.
- Lock wait: 250 ms ticks, `120` in release, `4` in the preview. Silent only; interactive waits until the file frees or the user cancels.
- Registry: HKCU only. Release root `Software`; preview root `Software\VeilPackagingPreview\<id>`.
- Installed names: `veil-desktop.exe`, `uninstall.exe`, `Veil.lnk`.
- Startup value: `"<dir>\veil-desktop.exe" --autostart` (`veil_platform::startup::command`). It is preserved on update.
- Preview: never broadcast `SHChangeNotify`, never relaunch, never write outside its root, its `%TEMP%\VeilPackagingPreview-<id>` folder, or its own credentials.
- Silent runs (`/S` or `/P`) never initialize GPUI or show any window.
- Never delete an install directory recursively. `%LOCALAPPDATA%\veil` (data) can be the install directory.
- Version: `VEIL_RELEASE_VERSION` if set, else `CARGO_PKG_VERSION`, parsed as semver. This is the same rule as `apps/veil/build.rs`.
- Copy: sentence case, no marketing (`design-system/veil/MASTER.md`). Window title `Veil Setup`, and `Veil Preview Setup` in the preview.
- Fonts: `Segoe UI Variable Text` and `Segoe UI Variable Display`. Weights 400/500/600 only. Accent for the primary action only.
- Uninstall checkbox label: `Also remove my settings and sign-ins`. It keeps `workspace.json` and `workspace-damaged-*.json`.

## Review Focus

1. **The default install directory is also Veil's data folder** (`%LOCALAPPDATA%\Veil` and `%LOCALAPPDATA%\veil`). Uninstalling with "remove settings" must keep `workspace.json` and remove the directory only when it is empty. Test `remove_settings_keeps_recovery_when_data_is_install_dir` (Task 5).
2. **The user picks a folder with other files in it, or one they can't write to,** with Change (for example `Documents`, or `C:\Program Files`). Install writes nothing else, and uninstall leaves other files alone. An unwritable folder gives an error, exit 1 and no registry writes. Tests `install_into_unwritable_dir_fails_cleanly` (Task 4) and `uninstall_keeps_foreign_files` (Task 5).
3. **Veil is running during an interactive install.** Setup waits, continues on its own when the file is released, and Cancel leaves the old copy byte-identical. Tests `wait_resumes_when_file_unlocks` and `cancel_while_waiting_leaves_old_install` (Task 4).
4. **Forwarded updater arguments contain flags** (`/P /UPDATE /R /ARGS /S /D=C:\x`), and paths contain spaces. Anything after `/ARGS` is ignored. `/D=` and `_?=` take the rest of the command line. Tests `args_after_ARGS_are_ignored` and `dir_with_spaces` (Task 2).
5. **Setup is double-clicked twice.** The second copy doesn't run the engine concurrently. Test `second_instance_lock_fails` (Task 6).

---

### Task 1: Extract `veil-theme`

**Files:**
- Create: `crates/veil-theme/Cargo.toml`, `crates/veil-theme/src/lib.rs` (moved from `apps/veil/src/theme.rs`, tests included)
- Modify: `Cargo.toml` (members), `apps/veil/Cargo.toml` (add `veil-theme`), `apps/veil/src/lib.rs` (`pub mod theme;` becomes `pub use veil_theme as theme;`), and delete `apps/veil/src/theme.rs`

**Interfaces:**
- Produces: `veil_theme::{Theme, Theme::new(dark: bool, accent: Option<&str>, palette: Option<&[String]>) -> Theme, Theme::install(self, &mut App), system_palette() -> Option<Vec<String>>, FONT_UI, FONT_DISPLAY, hex}` with unchanged signatures. `impl Global for Theme` moves with it.

- [ ] **Step 1:** `git mv apps/veil/src/theme.rs crates/veil-theme/src/lib.rs`. Create its `Cargo.toml` with dependencies `gpui` (`gpui-pre =0.3.16`), `gpui-component =0.13.0`, and `windows-registry 0.6` for Windows only. Add the crate to workspace `members` and as a path dependency of `apps/veil`, and re-export it from `apps/veil/src/lib.rs`.
- [ ] **Step 2:** Run `cargo test -p veil-theme --locked` (the moved tests pass) and `cargo build -p veil` (no app code changes needed). If `--locked` rejects the new crate, run once without it, then commit `Cargo.lock`.
- [ ] **Step 3:** Commit `refactor(theme): share Veil's theme tokens through a veil-theme crate`.

### Task 2: `veil-setup` crate, layout and arguments

**Files:**
- Create: `apps/veil-setup/Cargo.toml`, `build.rs`, `windows.rc`, `src/main.rs`, `src/lib.rs`, `src/layout.rs`, `src/cli.rs`
- Modify: `Cargo.toml` (members)

**Interfaces:**
- Produces, in `layout.rs`:

```rust
pub enum Profile { User { config: PathBuf, data: PathBuf }, Preview(PathBuf) }
pub struct Layout {
    pub root: String,                 // "Software" or "Software\\VeilPackagingPreview\\<id>"
    pub default_dir: PathBuf,
    pub allowed: Option<[PathBuf; 2]>, // preview: [<base>\Veil, <base>\Custom Veil]
    pub start_menu: Option<PathBuf>,   // folder; None = inside the install dir
    pub desktop: Option<PathBuf>,      // folder; None = inside the install dir
    pub profile: Profile,
    pub wait_ticks: u32,
    pub preview_id: Option<String>,
}
impl Layout {
    pub fn current() -> Layout;                         // preview if option_env!("VEIL_SETUP_PREVIEW_ID")
    pub fn preview(id: &str, temp: &Path) -> Layout;    // base = temp\VeilPackagingPreview-<id>
    pub fn is_preview(&self) -> bool;
    pub fn start_menu_shortcut(&self, dir: &Path) -> PathBuf; // <start_menu|dir>\Veil.lnk
    pub fn desktop_shortcut(&self, dir: &Path) -> PathBuf;    // <desktop>\Veil.lnk, preview <dir>\Veil (desktop).lnk
    pub fn accepts_dir(&self, dir: &Path) -> bool;            // allowed.is_none() || allowed contains dir
}
pub const VERSION: &str = env!("VEIL_SETUP_VERSION");
```

  Release values:
  - `default_dir`: `%LOCALAPPDATA%\Veil`;
  - `start_menu`: `FOLDERID_Programs` (via `SHGetKnownFolderPath`);
  - `desktop`: `dirs::desktop_dir()`;
  - `profile`: `User { config: dirs::config_dir()\veil, data: dirs::data_local_dir()\veil }`;
  - `wait_ticks`: `120`.

  Preview values:
  - `default_dir`: `<base>\Veil`;
  - `profile`: `Preview(<base>\Profile)`;
  - `wait_ticks`: `4`.
- Produces, in `cli.rs`:

```rust
pub struct Args { pub silent: bool, pub update: bool, pub relaunch: bool, pub dir: Option<PathBuf>, pub in_place: Option<PathBuf> }
pub fn parse(args: &[OsString]) -> Args;
#[repr(i32)] pub enum Exit { Ok = 0, Failed = 1, NoInstall = 2, Busy = 32 }
```

  `parse` rules:
  - Scan tokens up to the first `/ARGS`.
  - `/S` or `/P` sets `silent`. `/UPDATE` sets `update`. `/R` sets `relaunch`.
  - `/D=` and `_?=` take the rest of the arguments joined with spaces.
  - Other tokens are ignored.

- [ ] **Step 1: Write failing tests** in `cli.rs` and `layout.rs`:

```rust
#[test] fn updater_flags() { let a = parse(&os(["/P","/UPDATE","/R","/ARGS"])); assert!(a.silent && a.update && a.relaunch && a.dir.is_none()); }
#[test] fn args_after_ARGS_are_ignored() { let a = parse(&os(["/P","/ARGS","/UPDATE","/D=C:\\x"])); assert!(a.silent && !a.update && a.dir.is_none()); }
#[test] fn dir_with_spaces() { assert_eq!(parse(&os(["/S","/D=C:\\My","Apps\\Veil"])).dir, Some("C:\\My Apps\\Veil".into()));
                               assert_eq!(parse(&os(["/S","_?=C:\\T\\Custom","Veil"])).in_place, Some("C:\\T\\Custom Veil".into())); }
#[test] fn preview_layout() { let l = Layout::preview("abc", Path::new("C:\\T"));
    assert_eq!(l.root, "Software\\VeilPackagingPreview\\abc");
    assert_eq!(l.default_dir, Path::new("C:\\T\\VeilPackagingPreview-abc\\Veil"));
    assert!(l.accepts_dir(Path::new("C:\\T\\VeilPackagingPreview-abc\\Custom Veil")) && !l.accepts_dir(Path::new("C:\\Apps\\Veil")));
    assert_eq!(l.start_menu_shortcut(&l.default_dir), l.default_dir.join("Veil.lnk")); assert_eq!(l.wait_ticks, 4); }
```

- [ ] **Step 2:** Run `cargo test -p veil-setup`. Expected: FAIL, because the crate doesn't exist yet.
- [ ] **Step 3: Implement.**
  - `build.rs` resolves the version as `apps/veil/build.rs` does, emits `cargo:rustc-env=VEIL_SETUP_VERSION`, and declares `rerun-if-env-changed` for `VEIL_RELEASE_VERSION`, `VEIL_SETUP_PREVIEW_ID`, `VEIL_SETUP_APP` and `VEIL_SETUP_UNINSTALLER`.
  - `windows.rc` mirrors `apps/veil/windows.rc`, with FileDescription `Veil setup` and OriginalFilename `veil-setup.exe`.
  - `main.rs` is `#![windows_subsystem = "windows"]` and, for now, only parses arguments and exits `0`.
  - Dependencies: `semver`, `tempfile`, `dirs`, `zstd` (optional, feature `payload`), `windows 0.62` with features `Win32_Foundation`, `Win32_Storage_FileSystem`, `Win32_System_Com`, `Win32_UI_Shell`, `Win32_Security_Credentials`, `Win32_System_Threading` and `Win32_UI_WindowsAndMessaging`, plus `windows-registry`. Build-dependencies: `embed-resource`, `semver`, and `zstd` (optional).
- [ ] **Step 4:** Run `cargo test -p veil-setup`. Expected: PASS.
- [ ] **Step 5:** Commit `feat(setup): add the veil-setup crate with installer layout and arguments`.

### Task 3: Registry identity and existing-install detection

**Files:**
- Create: `apps/veil-setup/src/engine/mod.rs`, `src/engine/identity.rs`, `src/engine/detect.rs`

**Interfaces:**
- Consumes: `Layout`, `VERSION`.
- Produces:

```rust
pub struct Installed { pub dir: PathBuf, pub version: Option<semver::Version> }
pub fn installed(layout: &Layout) -> Option<Installed>;   // location key names a dir containing veil-desktop.exe (and accepts_dir in preview)
pub fn write_identity(layout: &Layout, dir: &Path, version: &str, size_kib: u32) -> io::Result<()>;
pub fn remove_identity(layout: &Layout, dir: &Path) -> io::Result<()>;   // ownership-checked, exactly as veil.nsi Section "Uninstall"
pub fn startup(layout: &Layout) -> Option<String>;
pub fn set_startup(layout: &Layout, dir: &Path, on: bool) -> io::Result<()>; // off removes only our exact value
pub enum Existing { Fresh, Older(Installed), Same(Installed), Newer(Installed) }
pub fn classify(found: Option<Installed>, setup: &semver::Version) -> Existing; // unparseable version counts as Older
```

  `write_identity` writes every value in `veil.nsi` Section "Veil", from `WriteRegStr HKCU "${LOCATION}"` through the `APP` command. Values are byte-for-byte identical, including the literal quotes.

- [ ] **Step 1: Write failing tests.** Each uses `Layout::preview(&uuid, &tempdir)` and a `Drop` guard that deletes `HKCU\<root>`.
  - `identity_matches_nsis`: writes, then reads back every value `test-preview.ps1`'s `Assert-Identity` checks, with the same expected strings.
  - `stale_location_is_not_installed`: location points at a dir without the exe, so `installed()` is `None`.
  - `remove_identity_spares_foreign_handlers`: overwrite the three commands and the Run value with `foreign-command` and `foreign-startup`. After `remove_identity`, all four are unchanged.
  - `classify_orders_prerelease`: `1.1.0-beta.1` installed with setup `1.1.0` gives `Older`; equal gives `Same`; `1.2.0` gives `Newer`; none gives `Fresh`.
- [ ] **Step 2:** Run `cargo test -p veil-setup engine::`. Expected: FAIL.
- [ ] **Step 3:** Implement with `windows_registry::CURRENT_USER` under `layout.root`.
- [ ] **Step 4:** Run `cargo test -p veil-setup engine::`. Expected: PASS.
- [ ] **Step 5:** Commit `feat(setup): write and detect Veil's registry identity`.

### Task 4: Install engine

**Files:**
- Create: `apps/veil-setup/src/engine/install.rs`, `src/engine/lock.rs`, `src/engine/shortcut.rs`

**Interfaces:**
- Consumes: Task 3.
- Produces:

```rust
pub trait Payload: Sync { fn app_size(&self) -> u64;
    fn write_app(&self, to: &mut dyn Write, on: &mut dyn FnMut(u64)) -> io::Result<()>;
    fn write_uninstaller(&self, to: &mut dyn Write) -> io::Result<()>; }
pub struct Options { pub dir: PathBuf, pub startup: Option<bool>, pub desktop: Option<bool> } // None = keep as is
pub enum Progress { Waiting(PathBuf), Copying { done: u64, total: u64 }, Registering }
#[derive(Debug)] pub enum Failure { Busy, Cancelled, NotAllowed, Io { step: &'static str, error: io::Error } }
pub fn wait_unlocked(path: &Path, ticks: Option<u32>, cancel: &AtomicBool) -> Result<(), Failure>; // OpenOptions write + share_mode(0); 250 ms
pub fn install(layout: &Layout, payload: &dyn Payload, opts: &Options, ticks: Option<u32>,
               cancel: &AtomicBool, on: &mut dyn FnMut(Progress)) -> Result<(), Failure>;
pub fn create_shortcut(link: &Path, target: &Path) -> io::Result<()>;  // IShellLinkW + IPersistFile
pub fn shortcut_target(link: &Path) -> Option<PathBuf>;
impl Failure { pub fn exit(&self) -> Exit; }  // Busy|Cancelled → 32, NotAllowed → 2, Io → 1
```

  `install` runs these steps in order:
  1. Fail `NotAllowed` if `!layout.accepts_dir(&opts.dir)`. `create_dir_all`.
  2. Wait on `veil-desktop.exe`, then `uninstall.exe` (`Progress::Waiting`). Check `cancel` between ticks.
  3. Write both payloads to `tempfile_in(dir)` and keep them. Report `Copying`. A `cancel` set before step 4 deletes the temporaries and returns `Cancelled`.
  4. `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` for both. From here on, ignore `cancel`.
  5. Write the identity. Create the start menu shortcut. Apply `desktop` and `startup` when they are `Some`. Release only: `SHChangeNotify(SHCNE_ASSOCCHANGED)`.

  Any error deletes the temporaries and returns `Io`, leaving the old files intact.

- [ ] **Step 1: Write failing tests**, with a `FakePayload` of fixed bytes:
  - `fresh_install_writes_files_and_identity`: file hashes match, `shortcut_target` is the exe, `startup()` is `None`.
  - `options_add_startup_and_desktop`: `startup()` returns the exact `--autostart` string, and the desktop link exists in the dir as `Veil (desktop).lnk`.
  - `update_keeps_startup_when_none`.
  - `wait_resumes_when_file_unlocks`: hold the exe open with `share_mode(1)` on a thread, release it after 600 ms, use `ticks: None`. Returns `Ok` and the exe is replaced.
  - `cancel_while_waiting_leaves_old_install`: hold the lock, set `cancel` after 300 ms. Returns `Cancelled`, the old bytes are unchanged, and there are no extra files in the dir.
  - `silent_lock_is_busy`: `ticks: Some(4)` with a held lock gives `Busy` and `exit() == 32`.
  - `install_into_unwritable_dir_fails_cleanly`: point `opts.dir` at an existing *file* path, which is reliably unwritable as a directory. Returns `Io` and no registry root exists.
  - `preview_rejects_foreign_dir`: gives `NotAllowed`.
- [ ] **Step 2:** Run `cargo test -p veil-setup engine::install`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the same command. Expected: PASS.
- [ ] **Step 5:** Commit `feat(setup): install and replace Veil without touching a running copy`.

### Task 5: Uninstall engine and removing settings

**Files:**
- Create: `apps/veil-setup/src/engine/uninstall.rs`, `src/engine/settings.rs`
- Modify: `crates/veil-net/src/server.rs` to extract `pub fn keyring_service(settings_dir: Option<&OsStr>) -> String` from `Credentials::entry`, with behavior unchanged; `apps/veil-setup/Cargo.toml` adds `veil-net` as a dev-dependency.

**Interfaces:**
- Consumes: Tasks 3 and 4 (`wait_unlocked`, `shortcut_target`, `remove_identity`, `set_startup`).
- Produces:

```rust
pub fn uninstall(layout: &Layout, dir: &Path, remove_settings: bool, ticks: Option<u32>, cancel: &AtomicBool) -> Result<(), Failure>;
pub const RECOVERY: &[&str] = &["workspace.json"];          // plus prefix "workspace-damaged-" — see apps/veil/src/files.rs
pub const DATA_SETTINGS: &[&str] = &["recent-files.json"];
pub fn remove_settings(layout: &Layout, install_dir: &Path) -> io::Result<()>;
pub fn credential_suffix(layout: &Layout) -> String;        // ".dev.veil.desktop.networking" or ".dev.veil.desktop.networking.preview.<hash>"
pub fn remove_credentials(suffix: &str) -> io::Result<usize>; // CredEnumerateW(null), CRED_TYPE_GENERIC, target ends_with suffix → CredDeleteW
```

  The preview hash is `DefaultHasher` over `profile.clone().into_os_string()`. It must be an `OsString`, not a `Path`, because the app hashes the environment value.

  `uninstall` runs these steps in order:
  1. Wait on the exe.
  2. Delete `veil-desktop.exe`, failing `Io` if that fails.
  3. Run `remove_identity`.
  4. Delete the start menu and desktop links only if `shortcut_target == dir\veil-desktop.exe`.
  5. If `remove_settings`, remove settings and then credentials.
  6. Delete `uninstall.exe`, ignoring errors (the in-place `_?=` case can't delete itself).
  7. `remove_dir` only if empty. Release only: `SHChangeNotify`.

- [ ] **Step 1: Write failing tests:**
  - `uninstall_keeps_foreign_files`: a `keep-me.txt` sentinel survives, the dir remains, and the identity keys are gone.
  - `remove_settings_keeps_recovery_when_data_is_install_dir`: a `User` profile whose `data` equals the install dir, holding `workspace.json`, `workspace-damaged-1.json` and `recent-files.json`. Afterwards only the recovery files and the dir remain. `config` holds `app.json` and `overlay.json`, and both are gone.
  - `config_containing_install_dir_is_not_recursed`.
  - `preview_credential_suffix_matches_app`: set `VEIL_TEST_SETTINGS_DIR` to the profile and compare `veil_net::keyring_service(Some(..))` with the suffix minus its leading `.`.
  - `remove_credentials_only_matches_suffix`: write `https://a.test.<suffix>` and `https://a.test.other` with `CredWriteW` (random suffix). Only the first is deleted.
- [ ] **Step 2:** Run `cargo test -p veil-setup engine::uninstall engine::settings` and `cargo test -p veil-net`. Expected: setup FAILS, veil-net PASSES.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the same commands. Expected: PASS.
- [ ] **Step 5:** Commit `feat(setup): uninstall Veil and optionally remove its settings and sign-ins`.

### Task 6: Payload, silent command line, log, and the build script (compatibility gate)

**Files:**
- Create: `apps/veil-setup/src/payload.rs`, `src/log.rs`, `src/run.rs`
- Modify: `apps/veil-setup/build.rs`, `src/main.rs`, `scripts/build-gpui-installer.mjs`

**Interfaces:**
- Consumes: Tasks 2 to 5.
- Produces:

```rust
pub fn embedded() -> Option<&'static dyn Payload>;   // Some only with feature "payload"
pub struct Log; impl Log { pub fn open() -> Log; pub fn line(&self, text: &str); pub fn path(&self) -> &Path; }
                                                     // %TEMP%\Veil-setup-YYYYMMDD-HHMMSS.log, append, never fails the run
pub fn single_instance(layout: &Layout) -> Option<OwnedHandle>; // CreateMutexW "Local\\VeilSetup[-<preview id>]"; None if held
pub fn run_silent(layout: &Layout, args: &Args, log: &Log) -> Exit;
pub fn relaunch_from_temp(dir: &Path, args: &[OsString]) -> io::Result<()>; // copy self to %TEMP%\veil-uninstall-<rand>.exe, spawn with "_?=<dir>" appended
```

  Build behavior: with `payload`, `build.rs` zstd-compresses `VEIL_SETUP_APP` and `VEIL_SETUP_UNINSTALLER` into `OUT_DIR` (level 19 in release, 3 in debug) and emits the uncompressed app size.

  `main` decision order:
  1. Parse the arguments and open the log.
  2. With no payload (`uninstall.exe`): if `in_place` is `None` and the exe sits in an install dir, call `relaunch_from_temp` and exit `0`. Otherwise uninstall `in_place`, silently or through the UI.
  3. With a payload and `silent`, call `run_silent`.
  4. Otherwise open the UI (Task 7).

  `run_silent` follows `veil.nsi .onInit`:
  - With `update`, it requires `installed()`, else exits `2`.
  - It uses `/D=` only when not in the preview.
  - It uses `ticks = Some(layout.wait_ticks)`.
  - With `/R`, release only, it launches the exe after success.
  - It takes `single_instance` first, and exits `32` if that is held.

  `scripts/build-gpui-installer.mjs` keeps its arguments, output names and return value. It replaces the `makensis` call with three cargo builds:
  1. `-p veil`;
  2. `-p veil-setup`, with `VEIL_SETUP_PREVIEW_ID` set when previewing, then copy the result to `<dir>/setup-stage/uninstall.exe`;
  3. `-p veil-setup --features payload`, with `VEIL_SETUP_APP` and `VEIL_SETUP_UNINSTALLER` set, then copy the result to `<dir>/bundle/setup/<Veil-preview.exe | Veil_<v>_x64-setup.exe>`.

  All three use `--locked` and `--release` when releasing. The `0.0.0` release refusal stays.

- [ ] **Step 1: Write failing test** `second_instance_lock_fails`: the first `single_instance` is `Some` and the second is `None`.
- [ ] **Step 2:** Run `cargo test -p veil-setup run::`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test -p veil-setup`. Expected: PASS.
- [ ] **Step 5: Compatibility gate.** Run `node scripts/test-gpui-installer.mjs`. Expected: `Fresh install, locked file, passive replacement, custom path and uninstall passed.` and exit code 0, with `test-preview.ps1` unmodified. Confirm `git diff --stat -- packaging/windows/test-preview.ps1 scripts/test-gpui-installer.mjs` is empty.
- [ ] **Step 6:** Commit `feat(setup): build the GPUI setup in place of NSIS and keep its silent contract`.

### Task 7: The setup window

**Files:**
- Create: `apps/veil-setup/src/ui/mod.rs` (window, theme, state), `src/ui/screens.rs` (rendering), `src/ui/caption.rs` (modeled on `apps/veil/src/shell/window_controls.rs`), `src/ui/assets.rs` (`veil.svg` via `include_bytes!("../../../veil/assets/veil.svg")` plus `gpui-kit-assets` icons)

**Interfaces:**
- Consumes: Tasks 3 to 6. Engine calls run on `cx.background_spawn`; progress is sent through a channel to the view.
- Produces: `pub fn open(layout: Layout, start: Start, log: Log)`, where `pub enum Start { Setup(&'static dyn Payload), Uninstall(PathBuf) }`, and:

```rust
enum Screen { Install, Update(Installed), Installed(Installed), Newer(Installed), Waiting,
              Working { label: &'static str, done: u64, total: u64 }, Done { updated: bool },
              ConfirmUninstall { dir: PathBuf }, Uninstalled, Error { message: String, details: String } }
```

  Window: 340 × 380, not resizable, centered, `WindowDecorations::Client`, titled per the Global Constraints. Theme:
  - `dark` comes from `cx.window_appearance()`;
  - apply `Theme::new(dark, None, system_palette().as_deref()).install(cx)`;
  - re-apply in `observe_window_appearance`.

  Screen content and copy follow the spec's Screens table and the mockups in `.superpowers/brainstorm/632-1797108971/content/`.

  Actions:
  - **Change:** `cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false })`.
  - **Open Veil:** `Command::new(dir.join("veil-desktop.exe")).spawn()`, then quit.
  - **What's new:** `cx.open_url("https://github.com/ahmad-fatayerji/veil/releases/tag/v{VERSION}")`. Hidden when `layout.is_preview()`.
  - **Copy details:** `cx.write_to_clipboard` with the message, `VERSION`, the Windows build and `log.path()`.
  - **Closing during `Working`:** a confirm dialog. If confirmed, set `cancel`. Setup quits after the engine returns.
  - **Second interactive copy:** `FindWindowW(None, title)` plus `SetForegroundWindow`, then exit `0`.

- [ ] **Step 1:** Implement the view and screens. Each screen gets one `#[gpui::test]` that builds the view in that state and asserts its primary button label: `Install`, `Update`, `Reinstall`, `Close`, `Uninstall`, `Open Veil`.
- [ ] **Step 2:** Run `cargo test -p veil-setup ui::`. Expected: PASS.
- [ ] **Step 3: Manual pass.** Run `node scripts/build-gpui-installer.mjs` and open the printed setup.
  - In light mode and in dark mode, confirm the theme switches live when the Windows setting changes. Change the accent and confirm the button follows.
  - Click Change, then install with both checkboxes on.
  - Open Veil from Done.
  - Run setup again and confirm the "Veil is installed" screen. Uninstall with "remove settings" on.
  - Run setup again while the preview Veil is running and confirm the Waiting screen continues after Quit.
- [ ] **Step 4:** Rerun `node scripts/test-gpui-installer.mjs`. Expected: same success line.
- [ ] **Step 5:** Commit `feat(setup): add the themed setup window`.

### Task 8: Remove NSIS and update the docs

**Files:**
- Delete: `packaging/windows/veil.nsi`
- Modify: `packaging/windows/IDENTITY.md` ("Isolated acceptance": NSIS 3 and `MAKENSIS` are no longer needed; the output is under `bundle/setup`), the first-line comment of `scripts/test-gpui-installer.mjs` (it says "NSIS sections"; the only allowed change to either acceptance file), `.gitignore` (add `.superpowers/`), and the spec status line, which becomes "implemented"

- [ ] **Step 1:** Make the edits, then run `node scripts/test-gpui-installer.mjs` and `cargo test -p veil-setup -p veil-theme -p veil-net`. Expected: all pass.
- [ ] **Step 2:** Commit `chore(setup): retire the GPUI NSIS script`.
