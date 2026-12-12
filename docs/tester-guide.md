# Test Veil 2 on Windows

Download the x64 setup EXE from [Veil Releases](https://github.com/ahmad-fatayerji/veil/releases/latest) on Windows 10 or 11.
Save your documents and finish live sessions before upgrading. Run the installer
and open Veil from Start. Veil 2 runs natively and does not need WebView2.

Windows may display a SmartScreen warning because the installer lacks a Windows
publisher certificate. Verify the download source and keep security software
enabled. The updater verifies the installer signature before installation.

## Try the workspace

1. From Home, create a document, save it as Markdown and reopen it from Recent files.
2. Open another document. Hold Ctrl and press Tab to preview tabs. Release Ctrl to switch.
3. Show the overlay and check editing and selection in both windows. Capture exclusion depends on the capture method.
4. Right-click the tray icon to show or hide the overlay, restore controls or quit.

## Share a document

**Everyone in a session needs Veil 2.** Veil 1.x and Veil 2 use incompatible document formats on the network. Update all participants and start a fresh session. Local Markdown files remain portable.

1. Choose Share and create an invite using the public service or your own compatible server.
2. Send the link privately. The guest opens Join with a link, pastes the invite and confirms joining.
3. Open People and check the route and round-trip time for each direct connection. Guests measure their connection to the host.
4. Switch both editors to Markdown. Try typing, selecting text across lines and editing simultaneously. In different modes, People still shows activity and the editors hide the other mode's cursors.
5. The host can stop new admissions without disconnecting existing guests. Keep the host running during collaboration.

## Updates

Open Settings and select Updates. Veil checks for updates automatically and can
also check on demand. Save and close open documents and leave shared sessions
before installing a verified update.

## Useful test report

Send the app version shown under **Settings > Updates**, both Windows versions, whether PCs are on the same or different networks, whether a VPN is active, the displayed direct/relay path, the exact error, and steps to reproduce. Test offline creation, sharing existing edits, simultaneous joins/edits, reset/stop, reconnect, leaving, overlays, both themes, URL activation, and restart preferences. Redact invitations, response codes, credentials and private document text from screenshots.

## Short links and approval

Copy link now produces `veil://join/<server>/<22-character-code>`. New sharing
requires a server advertising short-link support; guests need an updated Veil.
Existing long links remain accepted. In Share document, choose Auto join or
Require approval. Approve or Reject waiting guests under People. Names are supplied
by guests, not verified identities. Guests can cancel; requests expire after two
minutes. Selecting Auto join also admits waiting guests after their encrypted
handshakes are validated. Changing mode keeps the link and connected guests. Reset/Stop
cancel pending requests while connected guests continue editing.

Test both join modes, a rejected request followed by a fresh retry, cancellation,
two-minute expiry, mode changes while someone waits, and Reset/Stop with both a
waiting and connected guest. Confirm waiting guests have no shared editor and
cannot receive document updates. Check Windows link activation and pasted links,
old long links, unsupported servers, and retry after an outage. Redact all codes.
