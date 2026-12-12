# Plan 6 — Updates, Discord, Single Instance and Links

> **For coding agents (Codex):** Work task by task in order and tick each `- [ ]` step as you go. This plan explicitly authorizes running the tests and commands it lists, overriding the "skip local tests" default in `AGENTS.md`. All other `AGENTS.md` rules apply (own worktree as a sibling of `Veil`, branch from `origin/develop`, Conventional Commits, PR into `develop` with a server-impact assessment). Use the names in the **Interfaces** blocks exactly; later plans depend on them.

**Goal:** Signed self-updates on stable/beta channels, Discord activity, one running instance that receives `veil://` links and `.md` paths from later launches.

**Architecture:** Port `apps/desktop/src-tauri/src/{updates.rs, updates/*, discord/*}` into `apps/veil/src/{updates/, discord/}`, replacing `tauri-plugin-updater` with our own feed fetch + the existing `minisign-verify` download path. Single instance and argument forwarding live in `veil-platform::instance` (named mutex + named pipe).

**Tech Stack:** `reqwest`, `minisign-verify 0.2`, `semver`, `httpdate`, `discord-rich-presence` (same versions as `src-tauri/Cargo.toml`), `windows` (named pipes/mutex).

**Spec:** `docs/superpowers/specs/2026-12-09-gpui-rewrite-design.md` — _Platform_, _Constraints_ (update path); delivery step 6. Reference: `updates.rs`, `updates/download.rs`, `updates/receipt.rs`, `updates/download/tests.rs`, `discord/mod.rs`, `discord/transport.rs`, `main.rs` (single instance), `files.rs::receive_paths`, `startup.rs`, `apps/desktop/src/{Updates.tsx, update-progress.ts, discord.ts}`, `docs/releasing.md`, `scripts/test-updates.mjs`, `scripts/test-deep-links.mjs`.

**Depends on:** plans 1–5.

## Global Constraints

- Feeds: stable `https://github.com/ahmad-fatayerji/veil/releases/latest/download/latest.json`, beta `https://raw.githubusercontent.com/ahmad-fatayerji/veil/main/updates/beta.json`; Tauri v2 feed format (`version`, `notes`, `pub_date`, `platforms["windows-x86_64"].{url, signature}`), parsed and validated as strictly as `tauri-plugin-updater` does today.
- Signature: minisign over the installer, public key = `plugins.updater.pubkey` from `apps/desktop/src-tauri/tauri.conf.json` (embed it as a constant in `apps/veil/src/updates/key.rs`); `requireSignedVersion` policy kept (trusted comment must name the version). Invalid signatures are rejected.
- Checks quietly at startup and every 6 hours, including in the tray; persistent attention badge on Settings while an update is available or an install is incomplete; viewing Updates doesn't clear it. Download and install are explicit. Installing is blocked while any document session or tab connection is active (`UpdateGate`, as in `updates.rs`).
- Installer run: same arguments Tauri's passive NSIS install used (read them from the `tauri-plugin-updater` 2.x source for `installMode: passive` and copy them; document the source line in a comment), then the app exits through the quit flow. Install receipt (`receipt.rs`) behaviour kept.
- Discord: preferences in `%APPDATA%\veil\discord.json` (same schema), same activity text, privacy defaults and controls as 1.x.
- Single instance in release builds; a second launch forwards its args (`veil://…` links, `.md` paths, ignores `--autostart`) to the first, which shows and focuses the main window (unless `--autostart`). Debug builds with `VEIL_TEST_SETTINGS_DIR` and without `VEIL_TEST_SINGLE_INSTANCE` allow multiple instances (as 1.x does), and `VEIL_TEST_SETTINGS_DIR` redirects all settings paths.
- A received `veil://join/…` link opens a Join tab pre-filled; a `.md` path opens (or selects) its tab.

## Review Focus

1. **Update available while a guest session is active** → Install disabled with the 1.x explanation; enabled again after leaving. Test in Task 2.
2. **Feed returns a version lower than or equal to the current one, or a malformed signature** → "up to date" / clear error; nothing downloaded or run. Test in Task 1.
3. **Double-clicking a `.md` file while Veil is in the tray** → existing instance opens the file and comes to front; no second window. Test in Task 4.
4. **Discord not running** → no errors shown, retried quietly; activity appears when Discord starts. Test in Task 3.
5. **Two links clicked rapidly** → both arrive, two Join tabs, none lost. Test in Task 4.

---

### Task 1: Update feed, verification, download

**Interfaces — Produces:**

```rust
pub enum Channel { Stable, Beta }
pub struct UpdateInfo { pub version: semver::Version, pub notes: String, pub pub_date: Option<String>, pub url: String, pub signature: String }
pub async fn check(channel: Channel, current: &semver::Version) -> Result<Option<UpdateInfo>, UpdateError>;
pub async fn download(info: &UpdateInfo, progress: impl Fn(u64, Option<u64>)) -> Result<PathBuf, UpdateError>; // verified file in a temp dir
pub fn run_installer(path: &Path) -> Result<(), UpdateError>;
```

Move `updates/download.rs`, `receipt.rs` and their tests (they don't depend on Tauri beyond types; drop `tauri.conf.json` reads in favour of the embedded constants).

- [x] Step 1: moved tests + `feed_parsing_matches_tauri_format` (fixture copied from a real `latest.json` of release 1.0.1), `lower_version_is_not_an_update`, `bad_signature_rejected`, `unsigned_version_rejected`. Steps 2–4: FAIL → implement → PASS (`cargo test -p veil updates`). Step 5: Commit `feat(app): native update feed and verification`.

### Task 2: Update service and UI

`UpdateService` entity: periodic checks, channel setting (persisted as 1.x did), state machine (Idle/Checking/Available/Downloading/ReadyToInstall/Failed), `UpdateGate` reading workspace session state, Settings → Updates section and badge (port `Updates.tsx`, `update-progress.ts` strings), Cancel and Dismiss.

- [x] Step 1: Tests: `install_blocked_during_session` (Review Focus 1), `badge_persists_until_installed_or_dismissed`, `checks_every_six_hours` (fake clock). Steps 2–4: FAIL → implement → PASS. Step 5: Commit `feat(app): updates settings and gate`.

### Task 3: Discord activity

Move `discord/mod.rs` + `transport.rs` (+ tests) into `apps/veil/src/discord/`; drive it from workspace state (selected tab, sharing/joined, participant count per 1.x rules in `discord.ts`); Settings rows from `SettingsDialog.tsx`.

- [x] Step 1: moved tests + `discord_absent_is_silent`. Steps 2–4: FAIL → implement → PASS. Step 5: Commit `feat(app): Discord activity`.

### Task 4: Single instance, deep links, open-with

**Interfaces — Produces:**

```rust
pub enum Instance { Primary(mpsc::Receiver<Vec<String>>), Forwarded }
pub fn acquire(args: &[String]) -> Instance; // mutex name "Local\\dev.veil.desktop", pipe "\\\\.\\pipe\\dev.veil.desktop.<user SID>"
```

`main.rs`: on `Forwarded` exit 0 immediately; on `Primary`, handle initial args and every received batch: links → Join tab, `.md` paths (resolved against the sender's cwd, which is sent along) → open/select tab; show + focus unless `--autostart`.

- [x] Step 1: Tests: `second_instance_forwards_args` (spawn the test binary twice), `rapid_links_all_delivered`, `autostart_does_not_focus`, `test_settings_dir_allows_multiple_instances`. Steps 2–4: FAIL → implement → PASS. Step 5: Commit `feat(platform): single instance and link handling`.

### Task 5: PR

- [x] `cargo fmt --check`, `cargo clippy -p veil -p veil-platform -- -D warnings`, `cargo test -p veil -p veil-platform` → pass.
- [x] [Draft PR #102](https://github.com/ahmad-fatayerji/veil/pull/102) `feat(app): updates, Discord and link handling for the GPUI client` into `develop`. "No server contract change." Note the end-to-end update from 1.x is verified in plan 7, not here.
