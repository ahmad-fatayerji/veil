//! Shell links.

use std::io;
use std::path::{Path, PathBuf};

use windows::core::{Interface, HSTRING};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    STGM_READ,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

fn shell_link() -> windows::core::Result<IShellLinkW> {
    // SAFETY: COM is initialized for this thread first; an already
    // initialized thread returns S_FALSE or RPC_E_CHANGED_MODE, both usable.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
    }
}

/// Creates or overwrites `link`, starting `target` in its own folder.
pub fn create_shortcut(link: &Path, target: &Path) -> io::Result<()> {
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // SAFETY: plain COM calls on a live interface with valid wide strings.
    unsafe {
        let shell = shell_link()?;
        shell.SetPath(&HSTRING::from(target.as_os_str()))?;
        if let Some(folder) = target.parent() {
            shell.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))?;
        }
        shell
            .cast::<IPersistFile>()?
            .Save(&HSTRING::from(link.as_os_str()), true)?;
    }
    Ok(())
}

/// What `link` points at, if it is a readable shell link.
pub fn shortcut_target(link: &Path) -> Option<PathBuf> {
    if !link.is_file() {
        return None;
    }
    // SAFETY: plain COM calls on a live interface; the buffer outlives GetPath.
    unsafe {
        let shell = shell_link().ok()?;
        shell
            .cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(link.as_os_str()), STGM_READ)
            .ok()?;
        let mut buffer = [0u16; 32768];
        shell.GetPath(&mut buffer, std::ptr::null_mut(), 0).ok()?;
        let len = buffer.iter().position(|&c| c == 0)?;
        Some(PathBuf::from(String::from_utf16_lossy(&buffer[..len])))
    }
}

/// Deletes `link` only if it still points at `target`.
pub fn remove_shortcut_to(link: &Path, target: &Path) {
    let ours = shortcut_target(link).is_some_and(|t| crate::layout::same_path(&t, target));
    if ours {
        let _ = std::fs::remove_file(link);
    }
}
