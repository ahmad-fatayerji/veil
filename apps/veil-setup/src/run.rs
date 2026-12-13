//! Silent runs, the single-instance lock, and the uninstaller's relaunch.

use std::io;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::cli::{Args, Exit};
use crate::engine::identity::{installed, EXE};
use crate::engine::install::{install, Options, Payload};
use crate::engine::uninstall::uninstall;
use crate::layout::Layout;
use crate::log::Log;

/// One setup or uninstaller per layout at a time. `None` if another holds it.
pub fn single_instance(layout: &Layout) -> Option<OwnedHandle> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    let name = match &layout.preview_id {
        Some(id) => format!(r"Local\VeilSetup-{id}"),
        None => r"Local\VeilSetup".to_owned(),
    };
    // SAFETY: the handle is owned exactly once, by the returned OwnedHandle.
    unsafe {
        let handle = CreateMutexW(None, true, &HSTRING::from(name)).ok()?;
        let owned = OwnedHandle::from_raw_handle(handle.0);
        (GetLastError() != ERROR_ALREADY_EXISTS).then_some(owned)
    }
}

/// `/S` or `/P` with a payload, following the former `veil.nsi .onInit`.
pub fn run_silent(layout: &Layout, payload: &dyn Payload, args: &Args, log: &Log) -> Exit {
    let Some(_lock) = single_instance(layout) else {
        log.line("Another setup is running.");
        return Exit::Busy;
    };
    let found = installed(layout);
    let dir = if args.update {
        match found {
            Some(found) => found.dir,
            None => {
                log.line("/UPDATE without a valid installation.");
                return Exit::NoInstall;
            }
        }
    } else {
        let chosen = args.dir.clone().filter(|_| !layout.is_preview());
        chosen
            .or(found.map(|f| f.dir))
            .unwrap_or_else(|| layout.default_dir.clone())
    };
    log.line(&format!("Installing into {}", dir.display()));
    let opts = Options {
        dir: dir.clone(),
        startup: None,
        desktop: None,
    };
    let cancel = AtomicBool::new(false);
    let result = install(
        layout,
        payload,
        &opts,
        Some(layout.wait_ticks),
        &cancel,
        &mut |p| {
            if let crate::engine::install::Progress::Waiting(file) = p {
                log.line(&format!("Waiting for {}", file.display()));
            }
        },
    );
    if let Err(failure) = result {
        log.line(&format!("Failed: {failure}"));
        return failure.exit();
    }
    log.line("Installed.");
    if args.relaunch && !layout.is_preview() {
        if let Err(e) = crate::engine::install::launch(&dir.join(EXE)).spawn() {
            log.line(&format!("Couldn't start Veil: {e}"));
        }
    }
    Exit::Ok
}

/// The uninstaller with `/S`.
pub fn run_uninstall_silent(layout: &Layout, dir: &Path, log: &Log) -> Exit {
    let Some(_lock) = single_instance(layout) else {
        return Exit::Busy;
    };
    log.line(&format!("Uninstalling {}", dir.display()));
    match uninstall(
        layout,
        dir,
        false,
        Some(layout.wait_ticks),
        &AtomicBool::new(false),
    ) {
        Ok(()) => {
            log.line("Uninstalled.");
            Exit::Ok
        }
        Err(failure) => {
            log.line(&format!("Failed: {failure}"));
            failure.exit()
        }
    }
}

/// An uninstaller can't delete itself, so it runs from a copy in %TEMP%,
/// as NSIS uninstallers do. The copy is left behind.
pub fn relaunch_from_temp(dir: &Path, args: &Args) -> io::Result<()> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let copy: PathBuf = std::env::temp_dir().join(format!("veil-uninstall-{nanos}.exe"));
    std::fs::copy(std::env::current_exe()?, &copy)?;
    // Run from %TEMP% so the install folder isn't held open as the copy's
    // working directory, which would stop it from being removed.
    std::process::Command::new(copy)
        .args(crate::cli::relaunch_args(args, dir))
        .current_dir(std::env::temp_dir())
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::testing::Sandbox;

    #[test]
    fn second_instance_lock_fails() {
        let s = Sandbox::new();
        let first = single_instance(&s.layout);
        assert!(first.is_some());
        assert!(single_instance(&s.layout).is_none());
        drop(first);
        assert!(single_instance(&s.layout).is_some());
    }
}
