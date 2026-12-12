# Plan 7 — Installer, Release Pipeline and Cutover to 2.0

> **For coding agents (Codex):** Work task by task in order and tick each `- [ ]` step as you go. This plan explicitly authorizes running the tests and commands it lists, overriding the "skip local tests" default in `AGENTS.md`. All other `AGENTS.md` rules apply (own worktree as a sibling of `Veil`, branch from `origin/develop`, Conventional Commits, PR into `develop` with a server-impact assessment). This plan does **not** authorize publishing a release, bumping versions by hand, or touching signing secrets; releases go through the existing Prepare/Publish/Finalize workflows only when the user asks.

**Goal:** Ship the GPUI app as Veil 2.0 through the existing release pipeline so 1.x users auto-update into it, then remove the Tauri/React stack.

**Architecture:** A hand-written NSIS script (`packaging/windows/veil.nsi`) reproduces the 1.x Tauri installer's identity (install dir, uninstall key, executable name, `veil://` scheme, Markdown handler hooks) for the GPUI binary. Release scripts switch their version source and build commands from Tauri to Cargo. One cutover PR then deletes the TypeScript workspace and updates docs and CI.

**Tech Stack:** NSIS 3 (`makensis`), existing Node release scripts in `scripts/`, minisign-compatible signing (the existing `TAURI_SIGNING_PRIVATE_KEY` secret and format).

**Spec:** `docs/superpowers/specs/2026-12-09-gpui-rewrite-design.md` — _Constraints_ (update path), _Packaging and cutover_, _Compatibility_; delivery step 7. Reference: `apps/desktop/src-tauri/tauri.conf.json` (bundle section), `apps/desktop/src-tauri/nsis/markdown.nsh`, `scripts/{build-installer.mjs, release-*.mjs, update-feed.mjs, publish-release.mjs, gitflow.mjs, native-build-*.mjs, test-installer.mjs, test-release-upgrade.mjs}`, `.github/workflows/{ci.yml, build-release.yml, publish.yml, beta.yml, prepare-release.yml}`, `docs/releasing.md`.

**Depends on:** plans 1–6 merged and manually accepted by the user.

## Global Constraints

- Installer identity must equal 1.x's, read from an actual 1.0.1 install (not assumed): per-user install directory, `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\<key>` name and values, main executable file name, Start Menu shortcut name, `veil://` URL protocol registration, and the `markdown.nsh` registry entries (`dev.veil.desktop.Markdown`, `.md\OpenWithProgids`, `Applications\<exe>`). Record the observed values in `packaging/windows/IDENTITY.md`.
- The installer must accept the arguments Tauri's updater passes in passive mode (plan 6 Task 1) and close a running Veil before replacing files.
- Updater artifacts: the setup `.exe` plus `.sig` produced with the existing minisign key (same signing step and secret the workflows already use, `requireSignedVersion` trusted comment), and a feed entry in the existing format, so `tauri-plugin-updater` in 1.x verifies and installs 2.0.
- Version source of truth becomes `apps/veil/Cargo.toml`; `scripts/gitflow.mjs` and release scripts read/write it instead of `tauri.conf.json` + `src-tauri/Cargo.toml`. Versions are bumped only by the Prepare release workflow.
- Keep: release tags, published assets, download URLs, updater endpoints, signing identity, MIT notices, third-party notices (regenerate for the new dependency set).
- No WebView2 bootstrapper (no longer needed).

## Review Focus

1. **1.0.x user clicks Install update** → 1.x verifies the 2.0 signature, runs the 2.0 installer passively, and 2.0 starts with the user's overlay position, keybinds, hosting server/credential and Discord settings intact. Test in Task 3.
2. **User uninstalls 2.0** → no leftover Run key, protocol or Markdown handler entries pointing at the removed exe; settings folders left as 1.x left them. Test in Task 3.
3. **2.0 guest receives a link from a 1.x host (and vice versa)** → clear update message, no crash. Test in Task 3.
4. **Fresh install on a machine that never had Veil** → app starts, `veil://` links and Open with Veil work. Test in Task 3.
5. **Beta channel users** → beta feed entry points at the 2.0 beta installer and verifies. Test in Task 2.

---

### Task 1: NSIS installer for the GPUI binary

- [ ] Step 1: Install 1.0.1 from the published release on this machine; record identity values in `packaging/windows/IDENTITY.md` (registry export of the uninstall key, protocol key, Markdown keys; install path; exe name).
- [ ] Step 2: Write `packaging/windows/veil.nsi` (per-user, those values, `markdown.nsh` hooks ported, close-running-app step, passive-mode flags) and `scripts/build-installer.mjs` changes to build `cargo build -p veil --release --locked` and run `makensis`.
- [ ] Step 3: Extend `scripts/test-installer.mjs` to assert every IDENTITY value after install and their removal after uninstall; run it → PASS.
- [ ] Step 4: Commit `build(installer): NSIS installer for the GPUI app`.

### Task 2: Release scripts and workflows

- [ ] Step 1: Update `scripts/*.test.mjs` expectations for the new version source, build commands and artifact paths first; run `pnpm test:release` → FAIL.
- [ ] Step 2: Update `gitflow.mjs`, `release-*.mjs`, `native-build-*.mjs`, `update-feed.mjs`, `publish-release.mjs`, and workflows `ci.yml` (Rust checks for all crates, `veil-net` integration test with pinned server source), `build-release.yml`, `publish.yml` (build + sign installer, produce `.sig` with the existing secret), `beta.yml`.
- [ ] Step 3: `pnpm test:release` → PASS; `node --test scripts/workflows.test.mjs` → PASS.
- [ ] Step 4: Commit `ci: build and sign the GPUI app in the release pipeline`.

### Task 3: Upgrade and compatibility acceptance

- [ ] Step 1: Extend `scripts/test-release-upgrade.mjs`: install 1.0.1, write known settings (overlay position, a custom keybind, hosting server + credential, Discord prefs), serve a local feed pointing at a locally built and test-key-signed 2.0 installer, trigger the 1.x update, then assert 2.0 runs and every setting is intact (Review Focus 1); uninstall and assert Review Focus 2.
- [ ] Step 2: Cross-version sharing check against a loopback server: 1.0.1 host + 2.0 guest and the reverse → both show the update message (Review Focus 3).
- [ ] Step 3: Run on this machine; record environment and actual results in `docs/testing.md`. Do not claim unobserved results.
- [ ] Step 4: Commit `test(release): 1.x to 2.0 upgrade acceptance`.

### Task 4: Cutover PR

- [ ] Step 1: Delete `apps/desktop`, `apps/web`, `packages/{collaboration, editor, protocol, ui}` (move `packages/protocol/fixtures/signaling-v2.json` to `crates/veil-protocol/tests/fixtures/` first and update the CI `cmp` path), `packages/host` and its legacy LAN/browser test scripts (`test-host.mjs`, `test-peer.mjs`, `test-network.mjs`, `dev-multi.mjs` as applicable), Vite/Vitest/Playwright/ESLint/TS configs and app dependencies from `package.json` (keep Node only for release scripts and Prettier on docs).
- [ ] Step 2: Rewrite `docs/architecture.md`, `docs/overlay.md`, `docs/networking.md` (remove legacy modes), `docs/automatic-networking.md` (peer generation 2), `docs/testing.md`, `docs/releasing.md`, `README.md` (stack mentions), `PROJECT_SPEC.md` ("React, TypeScript, Tiptap, and Yjs" → GPUI/yrs; "Tauri windows" → GPUI windows; frontend CSP item removed), and `AGENTS.md` (shared React packages rule → crate boundaries).
- [ ] Step 3: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `pnpm test:release`, `pnpm format:check` → PASS.
- [ ] Step 4: PR `feat!: replace the Tauri client with the GPUI client` into `develop`. Server impact: "Server API generation unchanged (2). Peer protocol generation changes 1 → 2; 1.x and 2.0 clients cannot join each other's sessions and show the update message. Server `src/compatibility.rs` reviewed: no change needed unless it validates peer generations — if it does, open a coordinated `veil-server` PR into `develop` and cross-link." Server-before-client order: not required (server unchanged).
