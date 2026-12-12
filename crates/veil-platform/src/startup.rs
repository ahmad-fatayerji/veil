//! Per-user sign-in registration shared with Veil 1.x.
use crate::PlatformError;
use std::ffi::OsString;

pub const FLAG: &str = "--autostart";

/// Explicit files and invitations take priority over a quiet launch.
pub fn is_background_launch(args: &[OsString]) -> bool {
    cfg!(windows) && !args.is_empty() && args.iter().all(|arg| arg == FLAG)
}

#[cfg(any(windows, test))]
fn command(exe: &str) -> String {
    format!("\"{exe}\" {FLAG}")
}

#[cfg(windows)]
mod registry {
    use super::*;
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows_registry::CURRENT_USER;

    const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "Veil";

    pub fn status() -> Result<bool, PlatformError> {
        read_registration(RUN)
    }

    fn read_registration(path: &str) -> Result<bool, PlatformError> {
        match CURRENT_USER.open(path).and_then(|key| key.get_string(NAME)) {
            Ok(value) => Ok(!value.trim().is_empty()),
            Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(false),
            Err(e) => Err(PlatformError::storage(e)),
        }
    }

    #[test]
    fn existing_1x_registration_is_recognized() {
        // Use an isolated test key, never the real Run key.
        let path = format!(r"Software\VeilStartupTest-{}", std::process::id());
        let key = CURRENT_USER.create(&path).unwrap();
        assert!(!read_registration(&path).unwrap());
        key.set_string("Veil", r#""C:\Program Files\Veil\Veil.exe" --autostart"#)
            .unwrap();
        let enabled = read_registration(&path);
        drop(key);
        CURRENT_USER.remove_tree(&path).unwrap();
        assert!(enabled.unwrap());
    }

    pub fn configure(on: bool) -> Result<(), PlatformError> {
        if on {
            let exe = std::env::current_exe().map_err(PlatformError::storage)?;
            let path = exe
                .to_str()
                .ok_or_else(|| PlatformError::storage("Invalid executable path."))?;
            CURRENT_USER
                .create(RUN)
                .and_then(|key| key.set_string(NAME, command(path)))
                .map_err(PlatformError::storage)
        } else {
            match CURRENT_USER
                .options()
                .write()
                .open(RUN)
                .and_then(|key| key.remove_value(NAME))
            {
                Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
                result => result.map_err(PlatformError::storage),
            }
        }
    }
}

#[cfg(windows)]
pub use registry::{configure, status};

#[cfg(not(windows))]
pub fn status() -> Result<bool, PlatformError> {
    Ok(false)
}

#[cfg(not(windows))]
pub fn configure(_: bool) -> Result<(), PlatformError> {
    Err(PlatformError::unsupported(
        "Windows startup is only available on Windows.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_launch_stays_visible() {
        assert!(!is_background_launch(&[]));
        assert!(!is_background_launch(&["--autostart-other".into()]));
        assert!(!is_background_launch(&[FLAG.into(), "notes.md".into()]));
    }

    #[test]
    fn sign_in_launch_is_quiet_only_on_windows() {
        assert_eq!(is_background_launch(&[FLAG.into()]), cfg!(windows));
    }

    #[test]
    fn invitation_takes_priority_over_background_flag() {
        assert!(!is_background_launch(&[
            FLAG.into(),
            "veil://join/example".into()
        ]));
    }

    #[test]
    fn registration_matches_1x() {
        assert_eq!(
            command(r"C:\Program Files\Veil\Veil.exe"),
            r#""C:\Program Files\Veil\Veil.exe" --autostart"#
        );
    }
}
