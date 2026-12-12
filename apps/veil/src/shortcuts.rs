//! The two global shortcuts (1.x `overlay/mod.rs`): Restore controls
//! (default Ctrl+Alt+V) turns click-through off and brings Veil back, and
//! Show / hide overlay (default Ctrl+Alt+Shift+V) toggles the overlay. They
//! work while another app is focused. Click-through is only allowed while
//! the recovery shortcut is registered.

use futures::{channel::mpsc, StreamExt};
use gpui::{App, Global, SharedString};
use veil_platform::hotkeys::{self, HotkeyId, Hotkeys};

use crate::{keybinds::Keybinds, overlay::Overlay};

/// `shortcut_warning` in 1.x, word for word.
pub fn warning(recover: &str, toggle: &str, recovery: bool, hide: bool) -> Option<SharedString> {
    let mut unavailable = Vec::new();
    if !recovery {
        unavailable.push(recover);
    }
    if !hide {
        unavailable.push(toggle);
    }
    if unavailable.is_empty() {
        return None;
    }
    Some(
        format!(
            "Global shortcut unavailable: {}. Change it in Settings > Keybinds or use the tray to restore controls.{}",
            unavailable.join(", "),
            if recovery { "" } else { " Click-through is disabled." }
        )
        .into(),
    )
}

/// The registered shortcuts.
pub struct GlobalShortcuts {
    hotkeys: Hotkeys,
    recover: Option<String>,
    toggle: Option<String>,
}

impl Global for GlobalShortcuts {}

/// Registers the saved shortcuts and starts handling presses. Call on the
/// UI thread once the overlay exists.
pub fn init(cx: &mut App) {
    let keybinds = cx.global::<Keybinds>().clone();
    let mut hotkeys = Hotkeys::new();
    let recover = hotkeys
        .register(&keybinds.recover_controls)
        .ok()
        .map(|_| keybinds.recover_controls.clone());
    let toggle = hotkeys
        .register(&keybinds.toggle_overlay)
        .ok()
        .map(|_| keybinds.toggle_overlay.clone());
    publish(&keybinds, recover.is_some(), toggle.is_some(), cx);
    cx.set_global(GlobalShortcuts {
        hotkeys,
        recover,
        toggle,
    });

    let (send, mut presses) = mpsc::unbounded::<HotkeyId>();
    hotkeys::on_pressed(move |id| {
        let _ = send.unbounded_send(id);
    });
    cx.spawn(async move |cx| {
        while let Some(id) = presses.next().await {
            cx.update(|cx| pressed(id, cx));
        }
    })
    .detach();
}

/// Retry each missing binding independently. A busy visibility key must
/// not prevent the user from regaining the recovery shortcut.
pub(crate) fn retry_missing(cx: &mut App) {
    if !cx.has_global::<GlobalShortcuts>() {
        return;
    }
    let keys = cx.global::<Keybinds>().clone();
    let state = cx.global_mut::<GlobalShortcuts>();
    if state.recover.is_none() && state.hotkeys.register(&keys.recover_controls).is_ok() {
        state.recover = Some(keys.recover_controls.clone());
    }
    if state.toggle.is_none() && state.hotkeys.register(&keys.toggle_overlay).is_ok() {
        state.toggle = Some(keys.toggle_overlay.clone());
    }
    let (recovery, toggle) = (state.recover.is_some(), state.toggle.is_some());
    publish(&keys, recovery, toggle, cx);
}

fn publish(keybinds: &Keybinds, recovery: bool, toggle: bool, cx: &mut App) {
    let message = warning(
        &keybinds.recover_controls,
        &keybinds.toggle_overlay,
        recovery,
        toggle,
    );
    if let Some(overlay) = Overlay::global(cx) {
        overlay.update(cx, |o, cx| o.set_shortcuts(recovery, toggle, message, cx));
    }
}

fn pressed(id: HotkeyId, cx: &mut App) {
    let keybinds = cx.global::<Keybinds>().clone();
    let Some(overlay) = Overlay::global(cx) else {
        return;
    };
    if hotkeys::id_of(&keybinds.recover_controls).ok() == Some(id) {
        restore_controls(cx);
    } else if hotkeys::id_of(&keybinds.toggle_overlay).ok() == Some(id) {
        overlay.update(cx, |o, cx| o.toggle_visible(cx));
    }
}

/// Click-through off, the overlay shown, and the main window shown and
/// focused (`recover_controls`). The tray's Restore controls uses this too.
pub fn restore_controls(cx: &mut App) {
    if let Some(overlay) = Overlay::global(cx) {
        overlay.update(cx, |o, cx| o.restore_controls(cx));
    }
    crate::lifecycle::show_main(cx);
}

/// Moves the global shortcuts to `next` before keybinds are saved (1.x
/// `rebind_shortcuts`). New shortcuts are registered first; if one is
/// taken, nothing changes and 1.x's error is returned.
pub fn rebind(next: &Keybinds, cx: &mut App) -> Result<(), SharedString> {
    if !cx.has_global::<GlobalShortcuts>() {
        return Ok(());
    }
    let mut state = cx.remove_global::<GlobalShortcuts>();
    let current = cx.global::<Keybinds>().clone();
    let retry_all = next == &current;
    let wanted = [
        (
            next.recover_controls.clone(),
            state.recover.is_some()
                || retry_all
                || next.recover_controls != current.recover_controls,
        ),
        (
            next.toggle_overlay.clone(),
            state.toggle.is_some() || retry_all || next.toggle_overlay != current.toggle_overlay,
        ),
    ];
    let held: Vec<String> = [state.recover.clone(), state.toggle.clone()]
        .into_iter()
        .flatten()
        .collect();
    let mut acquired = Vec::new();
    let mut result = Ok(());
    for (binding, enabled) in &wanted {
        if !enabled || held.contains(binding) || acquired.contains(binding) {
            continue;
        }
        match state.hotkeys.register(binding) {
            Ok(_) => acquired.push(binding.clone()),
            Err(error) => {
                result = Err(SharedString::from(error.message));
                break;
            }
        }
    }
    if result.is_err() {
        for binding in acquired {
            state.hotkeys.unregister(&binding);
        }
        cx.set_global(state);
        return result;
    }
    let desired: Vec<&String> = wanted
        .iter()
        .filter(|(_, enabled)| *enabled)
        .map(|(b, _)| b)
        .collect();
    for binding in held {
        if !desired.contains(&&binding) {
            state.hotkeys.unregister(&binding);
        }
    }
    let recovery = wanted[0].1;
    let toggle = wanted[1].1;
    state.recover = recovery.then(|| next.recover_controls.clone());
    state.toggle = toggle.then(|| next.toggle_overlay.clone());
    cx.set_global(state);
    publish(next, recovery, toggle, cx);
    Ok(())
}
