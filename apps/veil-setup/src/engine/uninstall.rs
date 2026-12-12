//! Removes Veil, the way the uninstall section of the former `veil.nsi` did.

use std::io;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use crate::engine::identity::{remove_identity, EXE, UNINSTALLER};
pub use crate::engine::install::Failure;
use crate::engine::install::{io_step, notify_associations};

use crate::engine::lock::wait_unlocked;
use crate::engine::settings::{credential_suffix, remove_credentials, remove_settings};
use crate::engine::shortcut::remove_shortcut_to;
use crate::layout::Layout;

/// Waits for Veil to close, removes its executable, then everything that
/// still belongs to this installation. Other files in `dir` stay, and `dir`
/// is removed only if nothing else is left in it.
pub fn uninstall(
    layout: &Layout,
    dir: &Path,
    remove_user_settings: bool,
    ticks: Option<u32>,
    cancel: &AtomicBool,
) -> Result<(), Failure> {
    if !crate::engine::identity::owns(layout, dir) {
        return Err(Failure::NotAllowed);
    }
    let exe = dir.join(EXE);
    wait_unlocked(&exe, ticks, cancel)?;
    match std::fs::remove_file(&exe) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            return Err(Failure::Io {
                step: "remove Veil",
                error: e,
            });
        }
        _ => {}
    }
    remove_identity(layout, dir).map_err(io_step("unregister Veil"))?;
    remove_shortcut_to(&layout.start_menu_shortcut(dir), &exe);
    remove_shortcut_to(&layout.desktop_shortcut(dir), &exe);
    // Best effort: Veil is already gone, so a held settings file or one
    // stubborn credential must not leave the uninstall half done.
    if remove_user_settings {
        let _ = remove_settings(layout, dir);
        let _ = remove_credentials(&credential_suffix(layout));
    }
    // An uninstaller running in place can't delete itself; that's fine.
    let _ = std::fs::remove_file(dir.join(UNINSTALLER));
    let _ = std::fs::remove_dir(dir);
    if !layout.is_preview() {
        notify_associations();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::identity::installed;
    use crate::engine::install::tests::FakePayload;
    use crate::engine::install::{install, Options};
    use crate::engine::testing::Sandbox;
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::atomic::AtomicBool;

    fn installed_sandbox() -> Sandbox {
        let s = Sandbox::new();
        let opts = Options {
            dir: s.layout.default_dir.clone(),
            startup: Some(true),
            desktop: Some(true),
        };
        install(
            &s.layout,
            &FakePayload(b"app"),
            &opts,
            Some(4),
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
        s
    }

    #[test]
    fn preview_uninstalls_a_folder_chosen_in_the_window() {
        let s = Sandbox::new();
        let chosen = tempfile::tempdir().unwrap();
        let dir = chosen.path().join("Veil");
        let mut picked = s.layout.clone();
        picked.allow(&dir);
        let opts = Options {
            dir: dir.clone(),
            startup: None,
            desktop: None,
        };
        let never = AtomicBool::new(false);
        install(
            &picked,
            &FakePayload(b"app"),
            &opts,
            Some(4),
            &never,
            &mut |_| {},
        )
        .unwrap();
        // A later run doesn't know what was picked; the record is enough.
        uninstall(&s.layout, &dir, false, Some(4), &never).unwrap();
        assert!(!dir.exists());
        assert!(installed(&s.layout).is_none());
    }

    #[test]
    fn uninstall_keeps_foreign_files() {
        let s = installed_sandbox();
        let dir = s.layout.default_dir.clone();
        std::fs::write(dir.join("keep-me.txt"), b"keep").unwrap();
        uninstall(&s.layout, &dir, false, Some(4), &AtomicBool::new(false)).unwrap();
        assert_eq!(std::fs::read(dir.join("keep-me.txt")).unwrap(), b"keep");
        for gone in [
            "veil-desktop.exe",
            "uninstall.exe",
            "Veil.lnk",
            "Veil (desktop).lnk",
        ] {
            assert!(!dir.join(gone).exists(), "{gone}");
        }
        assert!(installed(&s.layout).is_none());
        assert!(s
            .key(r"Microsoft\Windows\CurrentVersion\Uninstall\Veil")
            .is_none());
        assert!(crate::engine::identity::startup(&s.layout).is_none());
    }

    #[test]
    fn uninstall_removes_an_empty_folder() {
        let s = installed_sandbox();
        let dir = s.layout.default_dir.clone();
        uninstall(&s.layout, &dir, false, Some(4), &AtomicBool::new(false)).unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn uninstall_waits_for_running_app() {
        let s = installed_sandbox();
        let dir = s.layout.default_dir.clone();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(dir.join("veil-desktop.exe"))
            .unwrap();
        let failure =
            uninstall(&s.layout, &dir, false, Some(4), &AtomicBool::new(false)).unwrap_err();
        drop(held);
        assert!(matches!(failure, Failure::Busy));
        assert!(dir.join("veil-desktop.exe").exists());
        assert!(installed(&s.layout).is_some());
    }

    #[test]
    fn settings_trouble_does_not_stop_the_uninstall() {
        let s = installed_sandbox();
        let dir = s.layout.default_dir.clone();
        let crate::layout::Profile::Preview(profile) = s.layout.profile.clone() else {
            unreachable!()
        };
        std::fs::create_dir_all(&profile).unwrap();
        let held = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .share_mode(0)
            .open(profile.join("app.json"))
            .unwrap();
        let result = uninstall(&s.layout, &dir, true, Some(4), &AtomicBool::new(false));
        drop(held);
        assert!(result.is_ok(), "{result:?}");
        assert!(!dir.exists());
        assert!(installed(&s.layout).is_none());
    }
}
