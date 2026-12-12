//! Markdown files and opt-in workspace recovery (port of
//! apps/desktop/src-tauri/src/files.rs without Tauri).

use std::{
    hash::{Hash, Hasher},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub const LIMIT: u64 = 16 * 1024 * 1024;
pub(crate) const RECENT_LIMIT: usize = 6;

/// File history is separate from draft recovery. Never read a document
/// (which may live on a disconnected drive) just to render Home.
pub(crate) fn recent_files(dir: &Path) -> Vec<PathBuf> {
    let paths = std::fs::read(dir.join("recent-files.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<PathBuf>>(&bytes).ok())
        .unwrap_or_default();
    paths
        .into_iter()
        .filter(|p| p.is_absolute() && markdown_path(p).is_ok())
        .take(RECENT_LIMIT)
        .collect()
}

pub(crate) fn save_recent(dir: &Path, paths: &[PathBuf]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    crate::prefs::atomic_write(&dir.join("recent-files.json"), &serde_json::to_vec(paths)?)
}

/// What a file held when Veil last read or wrote it, to detect changes made
/// by other programs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    len: u64,
    hash: u64,
}

impl FileStamp {
    fn of(bytes: &[u8]) -> Self {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        Self {
            len: bytes.len() as u64,
            hash: hasher.finish(),
        }
    }
}

/// Errors with the 1.x wording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileError {
    NotMarkdown,
    Open,
    Read,
    TooLarge,
    DocumentTooLarge,
    NotUtf8,
    Unavailable,
    Folder,
    Create,
    Write,
    Replace,
    AlreadyOpen,
    /// The file changed on disk since Veil last read or wrote it.
    ChangedOnDisk,
}

impl std::fmt::Display for FileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotMarkdown => "Choose a Markdown (.md) file.",
            Self::Open => "Could not open the file. Check that it exists and you have permission.",
            Self::Read => "Could not read the file.",
            Self::TooLarge => "The file exceeds Veil's 16 MiB document limit.",
            Self::DocumentTooLarge => "The document exceeds Veil's 16 MiB limit.",
            Self::NotUtf8 => {
                "This file is not UTF-8 Markdown. Convert its encoding before opening it."
            }
            Self::Unavailable => "This file is no longer available.",
            Self::Folder => "Choose a valid folder.",
            Self::Create => "Could not create a file in this folder.",
            Self::Write => "Could not write the file. Check permissions and available disk space.",
            Self::Replace => "Could not replace the file. It may be read-only or in use.",
            Self::AlreadyOpen => {
                "This file is already open in another tab. Choose a different filename."
            }
            Self::ChangedOnDisk => "File changed outside Veil",
        })
    }
}

pub fn markdown_path(path: &Path) -> Result<(), FileError> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
    {
        Ok(())
    } else {
        Err(FileError::NotMarkdown)
    }
}

/// The canonical form of an existing file's path, or of a new file's path
/// in an existing folder.
pub fn canonical(path: &Path) -> Result<PathBuf, FileError> {
    if path.exists() {
        path.canonicalize().map_err(|_| FileError::Unavailable)
    } else {
        let name = path.file_name().ok_or(FileError::Folder)?;
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Ok(parent
            .canonicalize()
            .map_err(|_| FileError::Folder)?
            .join(name))
    }
}

/// The path as shown to people (no `\\?\` prefix).
pub fn display_path(path: &Path) -> String {
    let display = path.to_string_lossy();
    if let Some(unc) = display.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        display.strip_prefix(r"\\?\").unwrap_or(&display).to_owned()
    }
}

fn read(path: &Path) -> Result<Vec<u8>, FileError> {
    let file = std::fs::File::open(path).map_err(|_| FileError::Open)?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FileError::Read)?;
    if bytes.len() as u64 > LIMIT {
        return Err(FileError::TooLarge);
    }
    Ok(bytes)
}

fn text(bytes: &[u8]) -> Result<String, FileError> {
    std::str::from_utf8(bytes)
        .map(|s| s.trim_start_matches('\u{feff}').to_owned())
        .map_err(|_| FileError::NotUtf8)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), FileError> {
    let parent = path.parent().ok_or(FileError::Folder)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| FileError::Create)?;
    file.write_all(bytes)
        .and_then(|()| file.flush())
        .and_then(|()| file.as_file().sync_all())
        .map_err(|_| FileError::Write)?;
    file.persist(path).map_err(|_| FileError::Replace)?;
    Ok(())
}

pub fn read_markdown(path: &Path) -> Result<(String, FileStamp), FileError> {
    markdown_path(path)?;
    let bytes = read(path)?;
    Ok((text(&bytes)?, FileStamp::of(&bytes)))
}

/// Replaces `path` atomically. With `expected`, refuses when the file on
/// disk is no longer what Veil last read or wrote.
pub fn write_markdown(
    path: &Path,
    text: &str,
    expected: Option<FileStamp>,
) -> Result<FileStamp, FileError> {
    if text.len() as u64 > LIMIT {
        return Err(FileError::DocumentTooLarge);
    }
    markdown_path(path)?;
    if let Some(expected) = expected {
        let on_disk = read(path).ok().map(|bytes| FileStamp::of(&bytes));
        if on_disk != Some(expected) {
            return Err(FileError::ChangedOnDisk);
        }
    }
    atomic_write(path, text.as_bytes())?;
    Ok(FileStamp::of(text.as_bytes()))
}

/// The open-file dialog (Markdown files), parented to `window`.
pub fn open_dialog(
    window: &gpui::Window,
) -> impl std::future::Future<Output = Option<PathBuf>> + use<> {
    let dialog = rfd::AsyncFileDialog::new()
        .add_filter("Markdown", &["md"])
        .set_parent(window);
    async move { dialog.pick_file().await.map(|f| f.path().to_owned()) }
}

/// The save dialog; adds `.md` when no extension was typed.
pub fn save_dialog(
    window: &gpui::Window,
    suggested: &str,
    directory: Option<&Path>,
) -> impl std::future::Future<Output = Option<PathBuf>> + use<> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .add_filter("Markdown", &["md"])
        .set_file_name(suggested)
        .set_parent(window);
    if let Some(directory) = directory {
        dialog = dialog.set_directory(directory);
    }
    async move {
        let mut path = dialog.save_file().await?.path().to_owned();
        if path.extension().is_none() {
            path.set_extension("md");
        }
        Some(path)
    }
}

// Recovery ---------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecoveryTab {
    pub id: String,
    pub path: Option<String>,
    pub markdown: String,
    pub dirty: bool,
    #[serde(default)]
    pub baseline: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecoveryWorkspace {
    pub tabs: Vec<RecoveryTab>,
    pub active_id: String,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Recovery {
    enabled: bool,
    workspace: Option<RecoveryWorkspace>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RecoverySnapshot {
    pub enabled: bool,
    pub workspace: Option<RecoveryWorkspace>,
    pub warning: Option<String>,
}

/// `workspace.json` in `dir` (`%LOCALAPPDATA%\veil`, shared with 1.x).
const DAMAGED: &str = "Saved workspace recovery is damaged. Existing files have not been changed.";

fn load_recovery(dir: &Path) -> Result<Recovery, String> {
    let path = dir.join("workspace.json");
    if !path.exists() {
        return Ok(Recovery::default());
    }
    let bytes = read(&path).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|_| DAMAGED.to_owned())
}

pub fn load_workspace(dir: &Path) -> RecoverySnapshot {
    match load_recovery(dir) {
        Ok(recovery) => RecoverySnapshot {
            enabled: recovery.enabled,
            workspace: recovery.workspace,
            warning: None,
        },
        Err(warning) => RecoverySnapshot {
            enabled: false,
            workspace: None,
            warning: Some(warning),
        },
    }
}

/// Writes recovery; a damaged file is kept as `workspace-damaged-<stamp>.json`
/// first, and turning recovery off deletes those backups.
pub fn store_workspace(
    dir: &Path,
    enabled: bool,
    workspace: Option<&RecoveryWorkspace>,
) -> Result<(), String> {
    let recovery = Recovery {
        enabled,
        workspace: if enabled { workspace.cloned() } else { None },
    };
    let bytes =
        serde_json::to_vec(&recovery).map_err(|_| "Could not prepare workspace recovery.")?;
    if bytes.len() as u64 > LIMIT {
        return Err(
            "Workspace recovery exceeds 16 MiB. Save documents to files to keep them.".into(),
        );
    }
    std::fs::create_dir_all(dir).map_err(|_| "Could not create the recovery folder.")?;
    let path = dir.join("workspace.json");
    // Keep damaged recovery available for manual recovery before replacing it.
    if !enabled {
        // These are only backups created by this module, inside the recovery directory.
        for entry in std::fs::read_dir(dir).map_err(|_| "Could not clear recovery backups.")? {
            let entry = entry.map_err(|_| "Could not clear recovery backups.")?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name
                .strip_prefix("workspace-damaged-")
                .and_then(|value| value.strip_suffix(".json"))
                .is_some_and(|stamp| !stamp.is_empty() && stamp.bytes().all(|c| c.is_ascii_digit()))
            {
                std::fs::remove_file(entry.path()).map_err(|_| {
                    "Could not clear a recovery backup. Your current documents are still open."
                })?;
            }
        }
    } else if path.exists() && load_recovery(dir).is_err() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "Could not back up damaged recovery.")?
            .as_nanos();
        std::fs::rename(&path, dir.join(format!("workspace-damaged-{stamp}.json")))
            .map_err(|_| "Could not back up damaged recovery. Existing recovery was preserved.")?;
    }
    atomic_write(&path, &bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_replacement_keeps_unicode_and_detects_external_edits() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Réunion 日本語.md");
        let stamp = write_markdown(&path, "before", None).unwrap();
        assert_eq!(read_markdown(&path).unwrap().1, stamp);
        std::fs::write(&path, b"external change").unwrap();
        assert_eq!(
            write_markdown(&path, "mine", Some(stamp)),
            Err(FileError::ChangedOnDisk)
        );
        assert_eq!(read_markdown(&path).unwrap().0, "external change");
        let (_, disk) = read_markdown(&path).unwrap();
        write_markdown(&path, "# Réunion\n", Some(disk)).unwrap();
        assert_eq!(read_markdown(&path).unwrap().0, "# Réunion\n");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            write_markdown(&path, "again", Some(disk)),
            Err(FileError::ChangedOnDisk),
            "a deleted file is a change"
        );
    }

    #[test]
    fn failed_atomic_write_does_not_truncate_the_existing_document() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notes.md");
        std::fs::write(&path, b"keep this").unwrap();
        assert!(atomic_write(&path.join("invalid.md"), b"replacement").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"keep this");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn encoding_size_and_extension_failures_are_explicit() {
        assert_eq!(text(&[0xff, 0xfe]), Err(FileError::NotUtf8));
        assert_eq!(text(b"\xef\xbb\xbf# Title").unwrap(), "# Title");
        assert!(markdown_path(Path::new("notes.MD")).is_ok());
        assert_eq!(
            markdown_path(Path::new("notes.exe")),
            Err(FileError::NotMarkdown)
        );
        let file = tempfile::NamedTempFile::new().unwrap();
        file.as_file().set_len(LIMIT + 1).unwrap();
        assert_eq!(read(file.path()), Err(FileError::TooLarge));
        assert!(FileError::TooLarge.to_string().contains("16 MiB"));
    }

    #[test]
    fn recovery_rejects_unexpected_session_or_credential_fields() {
        assert!(serde_json::from_str::<Recovery>(
            r#"{"enabled":true,"workspace":null,"ticket":"secret"}"#
        )
        .is_err());
        assert!(serde_json::from_str::<RecoveryTab>(
            r#"{"id":"a","path":null,"markdown":"notes","dirty":true,"invitation":"secret"}"#
        )
        .is_err());
    }

    #[test]
    fn recovery_round_trips_and_keeps_damaged_files() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_workspace(dir.path()), RecoverySnapshot::default());
        let workspace = RecoveryWorkspace {
            tabs: vec![RecoveryTab {
                id: "1".into(),
                path: None,
                markdown: "draft".into(),
                dirty: true,
                baseline: None,
            }],
            active_id: "1".into(),
        };
        store_workspace(dir.path(), true, Some(&workspace)).unwrap();
        let loaded = load_workspace(dir.path());
        assert!(loaded.enabled);
        assert_eq!(loaded.workspace, Some(workspace.clone()));

        std::fs::write(dir.path().join("workspace.json"), "{ damaged").unwrap();
        let damaged = load_workspace(dir.path());
        assert!(!damaged.enabled && damaged.workspace.is_none());
        assert_eq!(
            damaged.warning.as_deref(),
            Some("Saved workspace recovery is damaged. Existing files have not been changed.")
        );
        store_workspace(dir.path(), true, Some(&workspace)).unwrap();
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.iter().any(|n| n.starts_with("workspace-damaged-")));

        // Turning recovery off clears the backups and the workspace.
        store_workspace(dir.path(), false, Some(&workspace)).unwrap();
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["workspace.json"]);
        assert_eq!(load_workspace(dir.path()).workspace, None);
    }
}
