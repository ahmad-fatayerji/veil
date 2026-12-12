//! "Also remove my settings and sign-ins". Recovery data always stays.

use std::io;
use std::path::Path;

use crate::layout::{same_path, Layout, Profile};

/// Unsaved-document recovery, kept on uninstall. See `load_recovery` and its
/// damaged-file rename in `apps/veil/src/files.rs`.
pub const RECOVERY: &str = "workspace.json";
pub const RECOVERY_DAMAGED_PREFIX: &str = "workspace-damaged-";
/// Settings Veil keeps in its data folder (`recent_files` in files.rs). The
/// data folder can be the install folder, so only these are removed there.
pub const DATA_SETTINGS: &[&str] = &["recent-files.json"];
const KEYRING_SERVICE: &str = "dev.veil.desktop.networking";

fn is_recovery(name: &str) -> bool {
    name.eq_ignore_ascii_case(RECOVERY) || name.starts_with(RECOVERY_DAMAGED_PREFIX)
}

/// True if `inner` is `outer` or inside it. Windows paths ignore case.
fn within(inner: &Path, outer: &Path) -> bool {
    let lower = |p: &Path| std::path::PathBuf::from(p.to_string_lossy().to_lowercase());
    lower(inner).starts_with(lower(outer))
}

fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Clears Veil's settings, keeping recovery data and never touching
/// anything that is or contains `install_dir`. Removes everything it can and
/// returns the first error.
pub fn remove_settings(layout: &Layout, install_dir: &Path) -> io::Result<()> {
    let (config, data) = match &layout.profile {
        Profile::User { config, data } => (config, Some(data)),
        Profile::Preview(profile) => (profile, None),
    };
    let mut first = None;
    let mut note = |result: io::Result<()>| {
        if let Err(e) = ignore_missing(result) {
            first.get_or_insert(e);
        }
    };
    if config.is_dir() {
        for entry in std::fs::read_dir(config)?.flatten() {
            let path = entry.path();
            if is_recovery(&entry.file_name().to_string_lossy()) || within(install_dir, &path) {
                continue;
            }
            if path.is_dir() {
                note(std::fs::remove_dir_all(&path));
            } else {
                note(std::fs::remove_file(&path));
            }
        }
        let _ = std::fs::remove_dir(config);
    }
    if let Some(data) = data.filter(|d| !same_path(d, config)) {
        for name in DATA_SETTINGS {
            note(std::fs::remove_file(data.join(name)));
        }
    }
    first.map_or(Ok(()), Err)
}

/// The ending of Veil's Credential Manager targets (`<server>.<service>`).
/// A preview's service carries a hash of its profile folder, as
/// `veil_net::keyring_service` derives it.
pub fn credential_suffix(layout: &Layout) -> String {
    match &layout.profile {
        Profile::User { .. } => format!(".{KEYRING_SERVICE}"),
        Profile::Preview(profile) => {
            use std::hash::{Hash, Hasher};
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            profile.as_os_str().hash(&mut hash);
            format!(".{KEYRING_SERVICE}.preview.{:x}", hash.finish())
        }
    }
}

/// Deletes every generic credential whose target ends in `suffix`, carrying
/// on past any that fail. Returns how many were deleted.
pub fn remove_credentials(suffix: &str) -> io::Result<usize> {
    use windows::Win32::Security::Credentials::{
        CredDeleteW, CredEnumerateW, CredFree, CRED_TYPE_GENERIC,
    };
    let mut count = 0;
    let mut list = std::ptr::null_mut();
    // SAFETY: CredEnumerateW fills `list` with `count` valid pointers, freed
    // once with CredFree after the targets are copied out.
    let targets: Vec<String> = unsafe {
        if CredEnumerateW(windows::core::PCWSTR::null(), None, &mut count, &mut list).is_err() {
            return Ok(0);
        }
        let creds = std::slice::from_raw_parts(list, count as usize);
        let targets = creds
            .iter()
            .filter_map(|c| c.as_ref())
            .filter(|c| c.Type == CRED_TYPE_GENERIC)
            .filter_map(|c| c.TargetName.to_string().ok())
            .filter(|t| t.ends_with(suffix))
            .collect();
        CredFree(list as _);
        targets
    };
    let mut removed = 0;
    for target in &targets {
        // SAFETY: a valid wide string for a credential just enumerated.
        let deleted = unsafe {
            CredDeleteW(
                &windows::core::HSTRING::from(target),
                CRED_TYPE_GENERIC,
                None,
            )
        };
        removed += usize::from(deleted.is_ok());
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Layout, Profile};
    use std::path::Path;

    fn user_layout(config: &Path, data: &Path) -> Layout {
        let mut layout = Layout::preview("settings-test", Path::new("C:\\unused"));
        layout.profile = Profile::User {
            config: config.into(),
            data: data.into(),
        };
        layout
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }

    #[test]
    fn remove_settings_keeps_recovery_when_data_is_install_dir() {
        let temp = tempfile::tempdir().unwrap();
        let (config, install) = (
            temp.path().join("Roaming\\veil"),
            temp.path().join("Local\\Veil"),
        );
        for f in ["app.json", "overlay.json"] {
            touch(&config.join(f));
        }
        for f in [
            "veil-desktop.exe",
            "workspace.json",
            "workspace-damaged-1.json",
            "recent-files.json",
        ] {
            touch(&install.join(f));
        }
        remove_settings(&user_layout(&config, &install), &install).unwrap();
        assert!(!config.exists());
        assert!(!install.join("recent-files.json").exists());
        for kept in [
            "veil-desktop.exe",
            "workspace.json",
            "workspace-damaged-1.json",
        ] {
            assert!(install.join(kept).exists(), "{kept}");
        }
    }

    #[test]
    fn recovery_in_config_is_kept() {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("Profile");
        for f in [
            "app.json",
            "keybinds.json",
            "workspace.json",
            "recent-files.json",
            "logs\\a.txt",
        ] {
            touch(&profile.join(f));
        }
        let mut layout = Layout::preview("settings-test", temp.path());
        layout.profile = Profile::Preview(profile.clone());
        remove_settings(&layout, &temp.path().join("Veil")).unwrap();
        let mut left: Vec<_> = std::fs::read_dir(&profile)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["workspace.json"]);
    }

    #[test]
    fn config_containing_install_dir_is_not_recursed() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("veil");
        let install = config.join("Veil App");
        touch(&install.join("veil-desktop.exe"));
        touch(&config.join("app.json"));
        touch(&config.join("cache\\x.bin"));
        remove_settings(&user_layout(&config, &temp.path().join("data")), &install).unwrap();
        assert!(install.join("veil-desktop.exe").exists());
        assert!(!config.join("app.json").exists() && !config.join("cache").exists());
    }

    #[test]
    fn credential_suffixes() {
        let release = user_layout(Path::new("C:\\c"), Path::new("C:\\d"));
        assert_eq!(credential_suffix(&release), ".dev.veil.desktop.networking");
        let preview = Layout::preview("abc", Path::new("C:\\T"));
        let Profile::Preview(profile) = &preview.profile else {
            unreachable!()
        };
        assert_eq!(
            credential_suffix(&preview),
            format!(".{}", veil_net::keyring_service(Some(profile.as_os_str())))
        );
        assert_ne!(credential_suffix(&preview), credential_suffix(&release));
    }

    fn write_credential(target: &str) {
        use windows::core::PWSTR;
        use windows::Win32::Security::Credentials::{
            CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
        };
        let mut name: Vec<u16> = target.encode_utf16().chain([0]).collect();
        let mut secret = *b"secret";
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_mut_ptr()),
            CredentialBlobSize: secret.len() as u32,
            CredentialBlob: secret.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        unsafe { CredWriteW(&cred, 0) }.unwrap();
    }

    fn credential_exists(target: &str) -> bool {
        use windows::core::HSTRING;
        use windows::Win32::Security::Credentials::{CredFree, CredReadW, CRED_TYPE_GENERIC};
        let mut out = std::ptr::null_mut();
        let found =
            unsafe { CredReadW(&HSTRING::from(target), CRED_TYPE_GENERIC, None, &mut out) }.is_ok();
        if found {
            unsafe { CredFree(out as _) };
        }
        found
    }

    #[test]
    fn remove_credentials_only_matches_suffix() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let suffix = format!(".veil-setup-test-{nanos}");
        let (ours, other) = (
            format!("https://a.test{suffix}"),
            format!("https://a.test{suffix}.other"),
        );
        write_credential(&ours);
        write_credential(&other);
        let removed = remove_credentials(&suffix).unwrap();
        let (ours_left, other_left) = (credential_exists(&ours), credential_exists(&other));
        if other_left {
            use windows::Win32::Security::Credentials::{CredDeleteW, CRED_TYPE_GENERIC};
            let _ = unsafe {
                CredDeleteW(
                    &windows::core::HSTRING::from(&other),
                    CRED_TYPE_GENERIC,
                    None,
                )
            };
        }
        assert_eq!(removed, 1);
        assert!(!ours_left && other_left);
    }
}
