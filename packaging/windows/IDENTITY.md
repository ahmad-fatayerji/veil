# Windows installer identity

On 11 December 2026 the installed per-user copy was Veil 1.0.2 on Windows 11 Pro
build 26300. The existing installation was inspected in place and left intact.
The 1.0.1 and 1.0.2 tags have identical Markdown hooks and differ only in the
version field of `tauri.conf.json`. Direct observation of a clean 1.0.1 install
and a signed upgrade are still pending.

## Observed values

`<dir>` stands for the user-selected directory, which contained a space and was
outside LocalAppData. Preserve it on update. The GPUI Cargo binary is
`veil.exe` and the installed filename remains `veil-desktop.exe`. The shortcut
is `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Veil.lnk` targeting
`<dir>\veil-desktop.exe`.

All keys below are relative to `HKEY_CURRENT_USER\Software`. Values are
`REG_SZ` unless marked otherwise. Quotes in the data are literal.

| Key                                                    | Value                     | Data                          |
| ------------------------------------------------------ | ------------------------- | ----------------------------- |
| `veil\Veil`                                            | Default                   | `<dir>`                       |
| `Microsoft\Windows\CurrentVersion\Uninstall\Veil`      | MainBinaryName            | `veil-desktop.exe`            |
| Same                                                   | DisplayName               | `Veil`                        |
| Same                                                   | DisplayVersion            | `1.0.2`                       |
| Same                                                   | Publisher                 | `veil`                        |
| Same                                                   | DisplayIcon               | `"<dir>\veil-desktop.exe"`    |
| Same                                                   | InstallLocation           | `"<dir>"`                     |
| Same                                                   | UninstallString           | `"<dir>\uninstall.exe"`       |
| Same                                                   | NoModify, NoRepair        | DWORD 1 each                  |
| Same                                                   | EstimatedSize             | DWORD 0x51e3, varies by build |
| `Classes\veil`                                         | Default                   | `URL:veil protocol`           |
| `Classes\veil`                                         | URL Protocol              | Empty string                  |
| `Classes\dev.veil.desktop.Markdown`                    | Default                   | `Markdown document`           |
| `Classes\dev.veil.desktop.Markdown\shell\open`         | FriendlyAppName           | `Veil`                        |
| `Classes\.md\OpenWithProgids`                          | dev.veil.desktop.Markdown | Empty string                  |
| `Classes\Applications\veil-desktop.exe`                | FriendlyAppName           | `Veil`                        |
| `Classes\Applications\veil-desktop.exe\SupportedTypes` | .md                       | Empty string                  |

The default value of `DefaultIcon` for both the protocol and Markdown ProgID
is `"<dir>\veil-desktop.exe",0`. All three handlers (protocol, Markdown ProgID,
and executable application) use `"<dir>\veil-desktop.exe" "%1"` as the default
value of `shell\open\command`.

## Isolated acceptance

The GPUI setup is `apps/veil-setup`, a GPUI program themed like Veil. It keeps
the observable behavior of the former NSIS script: the files, registry values,
ownership checks, command line (`/S`, `/P /UPDATE /R /ARGS`, `/D=`, and `_?=`
for the uninstaller) and exit codes (0, 1, 2 and 32).

Run `node scripts/test-gpui-installer.mjs` from the repository root on x64
Windows with Cargo. The test builds the locked GPUI debug binary and a preview
setup, `target/debug/bundle/setup/Veil-preview.exe`. It redirects registration
under `HKCU\Software\VeilPackagingPreview\<guid>` and puts the shortcuts
inside the temporary installation. The preview suppresses restart and shell
broadcasts. It tests replacement using a synthetic prior payload. It leaves the
actual Run entry, Markdown default, Start Menu and installed copy alone.

`node scripts/build-gpui-installer.mjs` builds only the preview by default. It
builds `veil`, then `veil-setup` without a payload (installed as
`uninstall.exe`), then `veil-setup` carrying both. Open the preview to see the
setup window. It follows the Windows light or dark setting and accent color.
After installing, choose **Open Veil**, or launch Veil from the shortcut in the
preview folder. Each preview uses a sibling `Profile` folder for settings and
recovery data, its own instance identifier and separate Windows Credential
Manager entries. Its startup option writes under the preview's own registry
key, so Windows never runs it at sign-in. Global shortcuts are still shared
across the desktop. Quit other copies of Veil and select **Retry** in
Settings → Overlay if needed.

Uninstall keeps the profile and credentials unless **Also remove my settings
and sign-ins** is checked. Recovery data (`workspace.json`) always stays.

The separate unsigned `--release` build rejects the placeholder version
`0.0.0`. It takes its version from `VEIL_RELEASE_VERSION` when set, as the app
does. Release workflows still package the GPUI binary with Tauri's NSIS
bundler until they move to this setup.
