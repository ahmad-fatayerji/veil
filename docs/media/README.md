# README media

Captured on 28 December 2026 on Windows 11 (build 26300) from a debug build of the
**Veil 2.1.2** source: `develop` at `207daa0`, where `apps/veil` and `crates` are
identical to tag `v2.1.2`. The build reports version 2.1.2.

Alex and Sam are fictional participants with disposable profiles and demo documents.
Sharing was captured from two real app instances connected through a loopback-only
Veil server. This shows local collaboration, not internet or relay connectivity.
A small local driver, built together with the app code and not part of this
repository, sent input to the app's windows and opened panels or changed settings
directly. The installed app, its files and its settings were not used, and Discord
activity was off. Windows were rendered at a simulated scale of 200% or more.

| Asset                   | Content                                                               | How it was made                                 |
| ----------------------- | --------------------------------------------------------------------- | ----------------------------------------------- |
| `workspace.png`         | Shared document, three tabs, Sam's cursor and the People panel (dark) | Window capture                                  |
| `workspace-light.png`   | The same workspace in the light theme                                 | Window capture                                  |
| `search.png`            | Ctrl+K results for "demo" in the document and two other tabs          | Window capture                                  |
| `overlay-settings.png`  | Overlay settings                                                      | Window capture, cropped to the dialog           |
| `write-together.gif`    | Sam ticks a task and types, then Alex replies                         | Two window recordings of the same moment        |
| `markdown-editing.gif`  | Rich text, then Markdown source, then rich text again                 | Window recording with the pointer drawn in      |
| `live-overlay.gif`      | Typing in the overlay, then font size and background opacity settings | Real overlay captures placed over a drawn slide |
| `capture-exclusion.gif` | The overlay on a slide, then a recorder's frame of the same slide     | See below                                       |
| `promo-thumbnail.jpg`   | Thumbnail for the video                                               | Composed from the capture exclusion assets      |

Still images were cropped to remove the system border, and their corners were
rounded. The GIFs show part of a window, and some have captions added. The invite link in the video is covered with a solid rectangle. No document content
or app controls were added by editing.

## Capture exclusion

In `capture-exclusion.gif`, the thumbnail and the video, "Your screen" is a real
overlay capture placed over the slide, slightly smaller and lower than it was during
the recording. "The recording" is an unedited frame from
FFmpeg `ddagrab`, taken while the overlay was on top of that slide on a real
display.

Four slides were recorded with exclusion on. The first was also recorded with
exclusion off as a control, and a separate off, on, off run on it, with the two
FFmpeg methods, confirmed that Windows still reported the overlay as visible and on
top while it was missing from the recording. The numbers are the
share of pixels in the overlay's area that differ from the bare slide.

| Capture method                   | Exclusion off | Exclusion on |
| -------------------------------- | ------------- | ------------ |
| FFmpeg `gdigrab`                 | 98.9%         | 0%           |
| FFmpeg `ddagrab`                 | 98.9%         | 0%           |
| Windows Graphics Capture, screen | 98.9%         | 0%           |

This is one Windows 11 computer and three capture methods, not a promise about every
recorder. Meeting and streaming apps were not tested. See
[capture compatibility](../capture-compatibility.md).

## Refreshing these files

Build the release source in debug mode with an isolated profile, use fictional
content, check that edits reach both participants, cover every invite link, and look
at each image and several frames of each GIF before publishing.
