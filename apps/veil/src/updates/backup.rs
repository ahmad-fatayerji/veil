use crate::app::AppDirs;
use std::{fs, io, path::PathBuf};

/// Snapshot known user files only. Leave credentials, browser caches and
/// unrelated files alone, even if both roots point at the same directory.
pub(super) fn snapshot(dirs: &AppDirs) -> io::Result<PathBuf> {
    let root = dirs.data.join("rollback-backups");
    fs::create_dir_all(&root)?;
    let temp = tempfile::Builder::new()
        .prefix("before-stable-")
        .tempdir_in(root)?;
    for (folder, source, names) in [
        (
            "settings",
            &dirs.config,
            &[
                "app.json",
                "discord.json",
                "networking.json",
                "overlay.json",
                "update-channel.json",
            ][..],
        ),
        (
            "data",
            &dirs.data,
            &["recent-files.json", "workspace.json"][..],
        ),
    ] {
        let dest = temp.path().join(folder);
        fs::create_dir(&dest)?;
        for name in names {
            let path = source.join(name);
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
                Ok(meta) if !meta.is_file() => {
                    return Err(io::Error::other("Expected a regular Veil data file."))
                }
                Ok(_) => {}
            }
            fs::copy(path, dest.join(name))?;
        }
    }
    Ok(temp.keep())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backups_are_separate_and_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = AppDirs {
            config: dir.path().into(),
            data: dir.path().into(),
        };
        fs::write(dirs.config.join("app.json"), "settings").unwrap();
        fs::write(dirs.data.join("workspace.json"), "draft").unwrap();
        let first = snapshot(&dirs).unwrap();
        assert_ne!(first, snapshot(&dirs).unwrap());
        assert_eq!(
            fs::read_to_string(first.join("settings/app.json")).unwrap(),
            "settings"
        );
        assert_eq!(
            fs::read_to_string(first.join("data/workspace.json")).unwrap(),
            "draft"
        );
        fs::create_dir(dirs.config.join("overlay.json")).unwrap();
        assert!(snapshot(&dirs).is_err());
    }
}
