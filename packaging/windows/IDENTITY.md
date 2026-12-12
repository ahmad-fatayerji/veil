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

Run `node scripts/test-gpui-installer.mjs` from the repository root on x64
Windows with Cargo and NSIS 3. Set `MAKENSIS` to the compiler path if it is
outside the local Tauri NSIS cache and PATH. The test builds the locked GPUI
debug binary and a preview installer. It redirects registration under
`HKCU\Software\VeilPackagingPreview\<guid>` and puts the shortcut inside the
temporary installation. The preview suppresses restart and shell broadcasts.
It tests replacement using a synthetic prior payload. It leaves the actual
Run entry, Markdown default, Start Menu and installed copy alone.

`node scripts/build-gpui-installer.mjs` builds only the preview by default.
The interactive preview offers to open the installation folder when setup
finishes. Launch Veil from the shortcut there. Each preview uses a sibling
`Profile` folder for settings and recovery data, its own instance identifier and
separate Windows Credential Manager entries. Windows startup changes are
disabled. Global shortcuts are still shared across the desktop. Quit other
copies of Veil and select **Retry** in Settings ? Overlay if needed.

Uninstall leaves the profile and credentials in place. To discard a test
credential, forget it in Sharing settings before running `uninstall.exe`.

The separate unsigned `--release` build rejects the placeholder version
`0.0.0`. Production workflows continue to use the 1.x builder until cutover.
