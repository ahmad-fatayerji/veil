<div align="center">

<img src="packages/ui/src/assets/veil-icon.png" alt="Veil logo" width="88" />

# Veil

**Your notes. Your collaborators. Your overlay.**

Shared Markdown notes for Windows, with an overlay that stays above your other windows and out of compatible screen recordings.

[**Download for Windows**](https://github.com/ahmad-fatayerji/veil/releases/latest) · [Report an issue](https://github.com/ahmad-fatayerji/veil/issues) · [Self-hosting](https://github.com/ahmad-fatayerji/veil-server)

[![Latest release](https://img.shields.io/github/v/release/ahmad-fatayerji/veil)](https://github.com/ahmad-fatayerji/veil/releases/latest) [![MIT license](https://img.shields.io/github/license/ahmad-fatayerji/veil)](LICENSE) [![Windows 10 / 11 x64](https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D4)](https://github.com/ahmad-fatayerji/veil/releases/latest)

[![Watch the Veil video on YouTube](docs/media/promo-thumbnail.jpg)](https://youtu.be/_OFk0o0yOP4)

</div>

## Your screen and the recording

<img src="docs/media/capture-exclusion.gif" alt="A slide with Veil's overlay on it, then the same slide in a screen recording without the overlay" width="800" />

The overlay stays on your screen. A compatible recorder captures only what is underneath.

Capture exclusion asks Windows to leave the overlay out of screen capture. It needs
Windows 10 version 2004 or later, and results depend on the recording or sharing
tool. The main window can still be captured.

Test your own setup first: type a line in the overlay, record a few seconds and
check the saved file. The [compatibility notes](docs/capture-compatibility.md) list
earlier results, recorded with Veil 1.x.

## Write together

<img src="docs/media/write-together.gif" alt="Alex and Sam editing the same document side by side, each seeing the other's cursor" width="1000" />

Share a link and edit the same document live. You see each other's cursors, and who
is typing or away. Anyone with the link can join, or you can approve each guest.
Everyone who joins can edit. The session lasts while the person who shared the
document keeps Veil running.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/media/workspace-light.png" />
  <img src="docs/media/workspace.png" alt="Veil's workspace with three tabs, a shared document and the People panel" width="1000" />
</picture>

## Keep it on top

<img src="docs/media/live-overlay.gif" alt="Typing in the overlay, then changing its font size and background opacity" width="800" />

Type in the overlay, move it, resize it, or let clicks pass through to the window
underneath. Font size, window opacity (the background) and text opacity each have
their own setting. The overlay follows the tab you select.

<img src="docs/media/overlay-settings.png" alt="Overlay settings with separate sliders for window opacity, text opacity and font size" width="640" />

## Rich text or Markdown

<img src="docs/media/markdown-editing.gif" alt="Writing a checklist in rich text, adding a line in Markdown, then ticking an item" width="800" />

Switch views at any time while editing the same document. Headings, lists,
checklists, quotes, code blocks and dividers work in both. Your files are ordinary
`.md` files.

## Find anything

<img src="docs/media/search.png" alt="Search results for the word demo in the current document and two other tabs" width="1000" />

Ctrl+K searches the document you are in, your other open tabs and Veil's own
actions.

## Get started

1. [Download the latest setup](https://github.com/ahmad-fatayerji/veil/releases/latest) and run it. Windows may show an unknown publisher warning, because the setup does not have a publisher certificate yet.
2. Create a document, or open a `.md` file. No account is needed.
3. Select **Share** and send the link. Guests need Veil installed too.

| Shortcut                       | What it does                                                |
| ------------------------------ | ----------------------------------------------------------- |
| Ctrl+N, Ctrl+O, Ctrl+S         | New, open and save a document                               |
| Ctrl+J                         | Join with a link                                            |
| Ctrl+K                         | Search                                                      |
| Ctrl+Tab, or Ctrl+1 to Ctrl+9  | Switch tabs                                                 |
| Ctrl+Shift+C                   | Copy the invite link while hosting                          |
| Ctrl+Alt+Shift+V, from any app | Show or hide the overlay                                    |
| Ctrl+Alt+V, from any app       | Turn off click-through and show the overlay and main window |

The other shortcuts work in Veil's main window. You can change all of these in
Settings, except Ctrl+K and the ones that switch tabs.

## Good to know

- **Tabs.** Each tab has its own sharing session. Background sessions stay connected.
- **Recovery.** Off by default. Turn on **Reopen tabs and unsaved drafts** in Settings to reopen your tabs when Veil starts and recover drafts after an unexpected exit. Drafts are stored unencrypted on your computer.
- **Connections.** Traffic between participants is encrypted. The People panel shows whether you are connected directly or through a relay. Everyone in a session can save their own copy of the document. [Security details](docs/security.md).
- **Servers.** Veil's public servers are free. They allow up to 5 guests per document and 3 active sessions per IP address, with no uptime guarantee. For larger or more reliable sessions, [run your own](https://github.com/ahmad-fatayerji/veil-server).
- **Appearance.** Light, dark or system theme, with your Windows accent color or one you pick.
- **Discord.** While Discord is running, your status shows the document title and participant count. This is on by default. You can turn off either detail, or all of it, in Settings.
- **Updates.** Veil checks each update's signature before installing it. Choose the Stable or Beta channel.

## Upgrading from Veil 1.x

Save your Markdown files and finish live sessions before you update. Veil 2 is a new
native app with a different collaboration format, so everyone in a session needs
Veil 2. Create a new invitation after updating.

[MIT](LICENSE) · Made by [Ahmad Fatayerji](https://ahmadfatayerji.com).
