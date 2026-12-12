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
    let ours = shortcut_target(link).is_some_and(|t| crate::layout::same_file(&t, target));
    if ours {
        let _ = std::fs::remove_file(link);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 8.3 form of an existing path, as a runner's `TEMP` can be.
    fn short_form(path: &Path) -> PathBuf {
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;
        let wide = HSTRING::from(path.as_os_str());
        let mut buffer = vec![0u16; 1024];
        // SAFETY: a valid wide string and a buffer of the given length.
        let len = unsafe { GetShortPathNameW(&wide, Some(&mut buffer)) } as usize;
        assert!(len > 0 && len < buffer.len());
        PathBuf::from(String::from_utf16(&buffer[..len]).unwrap())
    }

    #[test]
    fn removes_its_shortcut_when_named_by_a_short_path() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("Long folder name");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("veil-desktop.exe");
        std::fs::write(&exe, b"app").unwrap();
        let link = dir.join("Veil.lnk");
        create_shortcut(&link, &exe).unwrap();
        // Setup names the app as `<folder>\veil-desktop.exe`, so only the
        // folder can be in short form.
        let short = short_form(&dir).join("veil-desktop.exe");
        assert_ne!(short, exe, "this volume has no 8.3 names");
        // Uninstall removes the app before its shortcuts.
        std::fs::remove_file(&exe).unwrap();
        remove_shortcut_to(&link, &short);
        assert!(!link.exists());
    }
}
