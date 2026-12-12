//! Which screen the setup window shows, and its main action. No GPUI here,
//! so it is tested directly.

use std::path::{Path, PathBuf};

use crate::engine::detect::Existing;
use crate::engine::identity::Installed;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Screen {
    Install,
    Update(Installed),
    Installed(Installed),
    Newer(Installed),
    /// Veil holds a file open; continues by itself once it quits.
    Waiting,
    Working {
        label: &'static str,
        done: u64,
        total: u64,
    },
    Done {
        updated: bool,
    },
    ConfirmUninstall {
        dir: PathBuf,
    },
    Uninstalled,
    Error {
        message: String,
        details: String,
    },
}

impl Screen {
    pub fn opening(existing: Existing) -> Screen {
        match existing {
            Existing::Fresh => Screen::Install,
            Existing::Older(found) => Screen::Update(found),
            Existing::Same(found) => Screen::Installed(found),
            Existing::Newer(found) => Screen::Newer(found),
        }
    }

    /// The full-width button's label; `None` while work runs.
    pub fn primary_label(&self) -> Option<&'static str> {
        Some(match self {
            Screen::Install => "Install",
            Screen::Update(_) => "Update",
            Screen::Installed(_) => "Reinstall",
            Screen::Newer(_) | Screen::Uninstalled | Screen::Error { .. } => "Close",
            Screen::Waiting => "Cancel",
            Screen::Working { .. } => return None,
            Screen::Done { .. } => "Open Veil",
            Screen::ConfirmUninstall { .. } => "Uninstall",
        })
    }

    pub fn offers_uninstall(&self) -> bool {
        matches!(
            self,
            Screen::Update(_) | Screen::Installed(_) | Screen::Newer(_)
        )
    }
}

/// A folder picked with Change gets its own `Veil` subfolder, as NSIS's
/// directory page did, so Veil never installs loose into Documents.
pub fn install_folder(chosen: &Path) -> PathBuf {
    let named_veil = chosen
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("veil"));
    if named_veil {
        chosen.to_path_buf()
    } else {
        chosen.join("Veil")
    }
}

pub fn whats_new_url(version: &str) -> String {
    format!("https://github.com/ahmad-fatayerji/veil/releases/tag/v{version}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::detect::Existing;
    use crate::engine::identity::Installed;

    fn found(v: &str) -> Installed {
        Installed {
            dir: "C:\\Veil".into(),
            version: semver::Version::parse(v).ok(),
        }
    }

    #[test]
    fn opening_screen_follows_the_installed_version() {
        assert_eq!(Screen::opening(Existing::Fresh), Screen::Install);
        assert_eq!(
            Screen::opening(Existing::Older(found("1.0.0"))),
            Screen::Update(found("1.0.0"))
        );
        assert_eq!(
            Screen::opening(Existing::Same(found("1.1.0"))),
            Screen::Installed(found("1.1.0"))
        );
        assert_eq!(
            Screen::opening(Existing::Newer(found("2.0.0"))),
            Screen::Newer(found("2.0.0"))
        );
    }

    #[test]
    fn each_screen_has_its_main_action() {
        let dir = std::path::PathBuf::from("C:\\Veil");
        for (screen, label) in [
            (Screen::Install, Some("Install")),
            (Screen::Update(found("1.0.0")), Some("Update")),
            (Screen::Installed(found("1.0.0")), Some("Reinstall")),
            (Screen::Newer(found("2.0.0")), Some("Close")),
            (Screen::Waiting, Some("Cancel")),
            (
                Screen::Working {
                    label: "Installing Veil",
                    done: 0,
                    total: 1,
                },
                None,
            ),
            (Screen::Done { updated: false }, Some("Open Veil")),
            (Screen::ConfirmUninstall { dir }, Some("Uninstall")),
            (Screen::Uninstalled, Some("Close")),
            (
                Screen::Error {
                    message: "x".into(),
                    details: "y".into(),
                },
                Some("Close"),
            ),
        ] {
            assert_eq!(screen.primary_label(), label, "{screen:?}");
        }
    }

    #[test]
    fn uninstall_link_only_where_veil_is_installed() {
        assert!(!Screen::Install.offers_uninstall());
        assert!(Screen::Update(found("1.0.0")).offers_uninstall());
        assert!(Screen::Installed(found("1.0.0")).offers_uninstall());
        assert!(Screen::Newer(found("2.0.0")).offers_uninstall());
        assert!(!Screen::Done { updated: true }.offers_uninstall());
    }

    #[test]
    fn chosen_folder_gets_a_veil_subfolder() {
        assert_eq!(
            install_folder("C:\\Apps".as_ref()),
            std::path::Path::new("C:\\Apps\\Veil")
        );
        assert_eq!(
            install_folder("C:\\Apps\\Veil".as_ref()),
            std::path::Path::new("C:\\Apps\\Veil")
        );
        assert_eq!(
            install_folder("D:\\veil".as_ref()),
            std::path::Path::new("D:\\veil")
        );
    }

    #[test]
    fn whats_new_points_at_the_release_tag() {
        assert_eq!(
            whats_new_url("1.1.0-beta.2"),
            "https://github.com/ahmad-fatayerji/veil/releases/tag/v1.1.0-beta.2"
        );
    }
}
