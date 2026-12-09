# Veil 2.0 (GPUI) implementation plans

Design: [`../specs/2026-12-09-gpui-rewrite-design.md`](../specs/2026-12-09-gpui-rewrite-design.md)

Run the plans **in order**. Each plan is one PR into `develop` and depends on the ones before it being merged.
Hand each plan to one coding agent together with the design doc and `AGENTS.md`.

| #   | Plan                                                             | Delivers                                                                     | Depends on           |
| --- | ---------------------------------------------------------------- | ---------------------------------------------------------------------------- | -------------------- |
| 1   | [veil-doc](2026-12-09-1-veil-doc.md)                             | Document model behaviour + tests (Tasks 1–6 built on yrs; superseded engine) | —                    |
| 1b  | [veil-doc on Loro](2026-12-09-1b-veil-doc-loro.md)               | Switch engine to Loro, line index, perf budgets, Markdown apply              | 1                    |
| 2   | [veil-protocol + veil-net](2026-12-09-2-veil-net.md)             | Sharing protocol, crypto, WebRTC, sessions                                   | 1b                   |
| 3   | [veil-editor](2026-12-09-3-veil-editor.md)                       | GPUI rich-text + Markdown editor                                             | 1b, 2                |
| 4   | [veil-app](2026-12-09-4-veil-app.md)                             | Main window, tabs, files, sharing UI, settings                               | 1–3                  |
| 5   | [Overlay + platform](2026-12-09-5-overlay-platform.md)           | Overlay window, capture exclusion, shortcuts, tray, startup                  | 1–4                  |
| 6   | [Updates, Discord, links](2026-12-09-6-updates-discord-links.md) | Self-update, Discord, single instance, deep links                            | 1–5                  |
| 7   | [Packaging + cutover](2026-12-09-7-packaging-cutover.md)         | Installer, release pipeline, 1.x upgrade, remove Tauri                       | 1–6, user acceptance |

Plans 2 and 3 can run in parallel once plan 1b is merged (plan 3 only needs the `Activity` type from plan 2; define it first).

Rules for agents:

- Use the exact names in each plan's **Interfaces** blocks. If something can't be built as specified, stop and report instead of renaming.
- Each plan authorizes running its own tests (overriding AGENTS.md's default of skipping local tests).
- Nothing here authorizes a release, version bump, or use of signing secrets.
