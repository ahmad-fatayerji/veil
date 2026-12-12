# Windows overlay

In **Settings → Overlay**, hover over either opacity percentage, the font size, or the window width or height to reveal an input box. Click to select the number and type a whole value. Enter or clicking away applies it. Escape cancels the edit. Opacity ranges from 0 to 100% and font size from 12 to 48 px. Window dimensions use physical pixels and stay within the overlay size limits and available work area.

The desktop has two native windows: `main` is the control panel and collaborative editor; `overlay` is a compact editor for the same live document. The retained debug LAN mode adds embedded session hosting to the control panel; the overlay never starts or manages the listener. The overlay shows the same named remote cursors and colored selections as the regular document view. Its slim header holds a connection dot, the document title, participant avatars, a Markdown view toggle and the hide button. With two or more documents open, the title is a switcher listing them; choosing one also selects that tab in the control panel. Hovering an avatar shows the participant's name and their typing, selection, in-document or away activity; a typing participant's avatar pulses and away participants are dimmed. The main window relays sanitized participant snapshots, remote awareness and the open-document list initially and whenever they change; departing participants disappear and leaving clears the avatars and cursor decorations. Presence is visible in click-through mode and hidden while displaying the capture test card. In click-through mode the header shows the recovery shortcut; it is hidden while the overlay is editable.

**Settings → Overlay → Formatting controls** chooses how the overlay offers formatting: **On selection** (default), a small bubble above selected text with bold, italic, strikethrough, inline code and a **⋯** menu for text styles, lists and blocks; or **Shortcuts only**. The overlay has no toolbar row; a previously saved toolbar choice now means On selection. The right-click menu always offers formatting. Shortcuts and Markdown typing always work. The Markdown toggle switches only the overlay's own view, as in the control panel, and the overlay's formatting controls insert Markdown syntax there. Text opacity fades the document text, not the formatting controls. Start and join a session in the control panel, then show the overlay. Disable click-through to write in it.

The main window owns the collaboration network connection; normal sessions use WebRTC peers, while the retained debug LAN mode uses an authenticated WebSocket. A desktop-only native relay sends initial Yjs state and subsequent incremental updates between the two WebViews. Independent CRDT replicas preserve simultaneous edits. Each editor keeps its own local cursor and activity; the active editor publishes through the main participant's network awareness identity. This prevents a blurred control-panel editor from clearing an overlay selection, and opening the overlay does not add a participant. Remote awareness updates reach both editors separately. Leaving clears the overlay; rejoining binds a fresh replica. No credentials pass through this relay, and documents and presence are not stored with preferences. Relay commands run off the UI thread to avoid startup IPC blocking native window creation; frontend queues preserve message order.

Desktop React code calls typed Tauri commands and listens for `overlay-changed`. Shared React accepts a control slot and contains no Tauri or Windows imports. Rust exposes the specification's `OverlayCapabilities` contract. Windows supports transparency, always on top, and click-through. The overlay has a capture-exclusion preference enabled by default and runtime supported/unsupported/unknown capability. The native adapter checks the actual OS build and desktop composition, sets display affinity only on this process's overlay HWND and verifies readback. A separate disabled/applied/unsupported/error status reports the outcome without claiming recorder compatibility. Other platforms report unsupported controls; they have not been runtime-tested. See [capture compatibility](capture-compatibility.md).

The Windows adapter keeps native layered-window alpha at 100% and manages z-order and cursor-event controls. Window opacity (0–100%) fades only a separate WebView background layer and its outer border. Text opacity (0–100%, default 100%) independently fades overlay document content, including its collaboration decorations. At 0% window opacity, document text retains its selected opacity. The **Link opacities** button between the sliders shows an accent-colored chain when linked and a broken chain when unlinked. While linked, moving either slider moves the other by the same amount, preserving the gap captured when linking (clamped to 0–100% and restored when dragged back). The linked state is saved with the other settings. Header controls, participant activity, and the capture test card remain visible. Neither slider changes document appearance in the control panel or on another device. Existing settings retain their saved window opacity as background opacity; text defaults to 100%.

Slider values update immediately while preference writes run serially, coalescing pending values. A native acknowledgment cannot overwrite a newer drag value, and sliders stay enabled throughout the gesture. Opacity and font-size changes avoid native window style calls. Showing a window or changing toolkit styles can replace extended styles, so native alpha is restored to 100% after those operations, including capture-surface refreshes. Real compositor sampling is part of native acceptance; reading a successful API result alone is insufficient.

By default, Ctrl+Alt+V restores interaction, shows the overlay, and brings back the control panel. Ctrl+Alt+Shift+V toggles visibility. Shortcuts are registered natively and work outside the WebView. If the recovery shortcut is unavailable at startup, click-through is disabled and its saved preference is cleared. The system tray icon also reopens the control panel with a left click or **Open Veil** in its menu.

**Settings > Keybinds** lets you rebind New document, Join with a link, Copy invite link, Close document, Restore controls, and Show / hide overlay. Select a shortcut button and press Ctrl or Alt, optionally with Shift, plus a letter, number, or F1-F12. Escape cancels capture; Tab cancels and moves focus. Letter bindings follow the active keyboard layout: pressing A on AZERTY records A, not Q, and Ctrl+Z on AZERTY undoes instead of closing the document. On non-Latin layouts such as Russian or Greek, a letter binding uses the key in that letter's QWERTY position. Switching layouts takes effect on the next key press without restarting. Number-row bindings retain their digit names when Shift or the layout produces punctuation. Existing saved bindings keep their displayed names; re-record any binding that was previously captured under the wrong letter. Each action needs a unique combination. Changes save on this device and update shortcut hints in both windows. Each action has a Reset button; Reset all keybinds restores the defaults. New document and Join with a link work from both the start screen and an open document in the control panel. From an open document, they ask for confirmation before closing it and creating a new document or opening the join form. Cancel preserves the current document and connections. Copy invite link and Close document run while their document is open. Open, Save, and Save As also have configurable document shortcuts. New and Join create tabs without replacing current documents. App keybinds take priority over editor shortcuts and pause while a dialog is open. Only Restore controls and Show / hide overlay are global. Replacement global shortcuts are acquired before old registrations are retired; an unavailable replacement leaves the previous bindings active. A global shortcut unavailable at startup can be changed individually, and the tray remains available for recovery. WebView2 browser accelerators are disabled in both desktop windows so Ctrl+J does not open Downloads, and browser commands do not compete with custom bindings. DOM key events and standard text-editing shortcuts remain available.

Settings include physical pixel bounds, window and text opacity, whether the opacities are linked, topmost, click-through, font size, and visibility. They are validated and stored separately from documents in the app's configuration directory. Writes use a temporary file in the same directory followed by atomic replacement. Move/resize saves are debounced by 250 ms; clean shutdown flushes the current values. Corrupt or incompatible settings restore defaults with a visible message. Monitor work areas constrain saved bounds after monitor removal. Window events query current bounds to avoid replaying stale startup positions.

Native window-setting commands require the `main` window. The overlay can read settings, initiate its own drag/resize, and relay document updates and ephemeral editor presence to the main window. The relay accepts only the two known window labels and bounds message size. Capabilities permit local event subscriptions only. Click-through cannot be enabled without a registered recovery shortcut. **Settings → General → When closing the main window** saves a device-local choice between **Minimize to tray** (default for new and existing settings) and **Quit app**. Minimizing preserves the document, connections and current overlay visibility; a hidden overlay stays hidden. Quit app resolves unsaved documents with Save / Discard / Cancel before closing both windows. **Quit Veil** in the tray follows the same workspace flow, regardless of the close preference. Cancelling keeps all tabs and sessions open; completing quit ends their sessions. Native quit administration is restricted to the control panel and refuses during update installation. The tray's **Show overlay / Hide overlay** action toggles only the overlay, and its label follows changes from Settings and shortcuts too.

## Verification

The overlay is a rounded card. Its edge stays visible at any background
opacity, even 0, so a click that looks outside the card goes to the app behind
it. At rest the card shows only your text, below a thin empty strip. While the
pointer is over the overlay, a slim header fades into that strip, so it never
covers text: the connection dot, the document (a switcher when several are open), the
people here (hidden when the overlay is narrower than 300 px), a **⋯** menu with
**Show Markdown** / **Show rich text** and **Hide overlay**, and a **×** button
that hides the overlay without ending the document or session. The header stays
while one of its menus is open. Drag the strip or an empty part of the header to
move the overlay; drag any edge or corner to resize it. The overlay and the
main window show one caret and selection for the document while both show rich
text. In click-through mode
the edge is dashed and a chip shows the restore shortcut ("Ctrl+Alt+V to edit")
or "Restore from the tray".

With capture exclusion enabled, the mouse pointer stays the default arrow
everywhere over the overlay: the edges, the strip, buttons, menus and text. A
pointer that changed shape over empty-looking screen would give the hidden
window away. Visual hover highlights remain, and hovering the strip or an edge
shows a small **Move** or **Resize** label at the card's bottom-left instead.

Right-clicking the document in either window opens the same context menu: Cut,
Copy, Paste and Select all; Bold, Italic, Strikethrough and Inline code; **Text
style** and **Lists and blocks** submenus with the toolbar's commands, checked
where they apply; and **Hide overlay** or **Show overlay**, whichever changes
it. In the overlay that item is always **Hide overlay**. A right click outside
the selection first moves the caret there, so the menu acts on the clicked text;
a right click inside the selection keeps it. Editing keyboard shortcuts remain
available. The overlay's menu is drawn inside the overlay window and stays
within it, scrolling when the overlay is shorter than the menu; Escape or an
outside click dismisses it, and the arrow keys and Enter choose an item.
You can also show it from the control panel, the tray,
or Ctrl+Alt+Shift+V. Ctrl+Alt+V also restores interaction. In click-through mode,
use these recovery controls before clicking the button. The overlay can hide
itself; showing it and changing settings remain control-panel operations.

```powershell
pnpm --filter @veil/desktop tauri build --debug --no-bundle
pnpm test:overlay
node scripts/test-tray-close.mjs
```

Run on an interactive Windows desktop, close other Veil instances, and avoid moving the mouse during the test. Ports 4445, 9223 and 9224 must be free. The script starts an embedded session through the desktop controls and uses its bundled browser editor. The debug executable honors `VEIL_TEST_SETTINGS_DIR` solely for test isolation; release builds use the normal app configuration directory. The test process uses isolated WebView2 profiles and enables loopback remote debugging through its own environment.

The test connects Playwright to actual WebView2 targets and uses OS input and Win32 inspection. It verifies continuous native mouse drags of all three sliders, bidirectional control-panel/overlay/browser editing, concurrent convergence, cursor/selection presence with one desktop identity, reconnect, leave/rejoin, separate windows, keyboard-operated settings, real drag/resize, window opacity down to 0%, independent text opacity, compositor blending over another process, click interception/passthrough, global recovery and hide/show, atomic settings writes, non-default preferences after restart, and shortcut-collision rejection in both UI and Rust. Screenshots and isolated settings are saved under `target/overlay-acceptance`.

Unit tests cover atomic replacement, missing/corrupt files, invalid settings, and bounds fitting with removed and negative-coordinate monitors. Browser collaboration tests remain independent.

Multi-monitor/DPI hardware combinations and assistive technologies need a broader manual matrix. Capture compatibility is tracked separately in the linked results. Documents remain temporary. Installer and upgrade acceptance records, including unverified clean-machine checks, are documented in [testing](testing.md).

API references: [Tauri global shortcuts](https://v2.tauri.app/plugin/global-shortcut/), [Tauri native windows](https://docs.rs/tauri/latest/tauri/webview/struct.WebviewWindow.html), and [Windows layered alpha](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setlayeredwindowattributes).
