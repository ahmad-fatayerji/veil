//! Where Veil installs: the real per-user locations, or an isolated preview.

use std::path::{Path, PathBuf};

/// The setup's version, resolved like the app's (see build.rs).
pub const VERSION: &str = env!("VEIL_SETUP_VERSION");

/// Where Veil keeps settings and recovery data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Profile {
    User {
        config: PathBuf,
        data: PathBuf,
    },
    /// A preview's settings and recovery data, both in one folder.
    Preview(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Layout {
    /// Registry root under HKCU: `Software`, or the preview's own key.
    pub root: String,
    pub default_dir: PathBuf,
    /// The only directories a preview may install into.
    pub allowed: Option<Vec<PathBuf>>,
    /// Start menu folder; `None` puts the shortcut in the install directory.
    pub start_menu: Option<PathBuf>,
    /// Desktop folder; `None` puts the shortcut in the install directory.
    pub desktop: Option<PathBuf>,
    pub profile: Profile,
    /// 250 ms ticks to wait for a locked file in silent mode.
    pub wait_ticks: u32,
    pub preview_id: Option<String>,
}

impl Layout {
    /// The preview when built with `VEIL_SETUP_PREVIEW_ID`, else the real one.
    pub fn current() -> Layout {
        match option_env!("VEIL_SETUP_PREVIEW_ID") {
            Some(id) if !id.is_empty() => Layout::preview(id, &std::env::temp_dir()),
            _ => Layout::release(),
        }
    }

    pub fn release() -> Layout {
        let local = dirs::data_local_dir().unwrap_or_else(std::env::temp_dir);
        let config = dirs::config_dir().unwrap_or_else(|| local.clone());
        Layout {
            root: "Software".into(),
            default_dir: local.join("Veil"),
            allowed: None,
            start_menu: Some(programs_folder(&config)),
            desktop: dirs::desktop_dir(),
            profile: Profile::User {
                config: config.join("veil"),
                data: local.join("veil"),
            },
            wait_ticks: 120,
            preview_id: None,
        }
    }

    /// Everything under `temp\VeilPackagingPreview-<id>` and its own registry key.
    pub fn preview(id: &str, temp: &Path) -> Layout {
        let base = temp.join(format!("VeilPackagingPreview-{id}"));
        Layout {
            root: format!("Software\\VeilPackagingPreview\\{id}"),
            default_dir: base.join("Veil"),
            allowed: Some(vec![base.join("Veil"), base.join("Custom Veil")]),
            start_menu: None,
            desktop: None,
            profile: Profile::Preview(base.join("Profile")),
            wait_ticks: 4,
            preview_id: Some(id.into()),
        }
    }

    pub fn is_preview(&self) -> bool {
        self.preview_id.is_some()
    }

    pub fn start_menu_shortcut(&self, dir: &Path) -> PathBuf {
        self.start_menu.as_deref().unwrap_or(dir).join("Veil.lnk")
    }

    pub fn desktop_shortcut(&self, dir: &Path) -> PathBuf {
        match &self.desktop {
            Some(desktop) => desktop.join("Veil.lnk"),
            None => dir.join("Veil (desktop).lnk"),
        }
    }

    /// Lets a preview use a folder picked in its window. Silent `/D=` stays
    /// limited to the preview's own folders.
    pub fn allow(&mut self, dir: &Path) {
        if let Some(allowed) = &mut self.allowed {
            allowed.push(dir.to_path_buf());
        }
    }

    pub fn accepts_dir(&self, dir: &Path) -> bool {
        self.allowed
            .as_ref()
            .is_none_or(|allowed| allowed.iter().any(|a| same_path(a, dir)))
    }
}

/// Windows paths ignore case.
pub fn same_path(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

/// Whether two paths name the same file, even when one uses 8.3 short names
/// (a `TEMP` such as `C:\Users\RUNNER~1`) and the other doesn't. The file
/// itself may be gone, so only its folder is resolved.
pub fn same_file(a: &Path, b: &Path) -> bool {
    let resolved = |p: &Path| {
        let folder = std::fs::canonicalize(p.parent()?).ok()?;
        Some(folder.join(p.file_name()?))
    };
    same_path(a, b) || matches!((resolved(a), resolved(b)), (Some(a), Some(b)) if same_path(&a, &b))
}

/// The Start menu's Programs folder.
fn programs_folder(config: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{FOLDERID_Programs, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
        // SAFETY: the returned buffer is freed exactly once below.
        unsafe {
            if let Ok(path) = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None) {
                let folder = path.to_string().ok().map(PathBuf::from);
                CoTaskMemFree(Some(path.0 as _));
                if let Some(folder) = folder {
                    return folder;
                }
            }
        }
    }
    config.join(r"Microsoft\Windows\Start Menu\Programs")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn preview_layout() {
        let l = Layout::preview("abc", Path::new("C:\\T"));
        assert_eq!(l.root, "Software\\VeilPackagingPreview\\abc");
        assert_eq!(
            l.default_dir,
            Path::new("C:\\T\\VeilPackagingPreview-abc\\Veil")
        );
        assert!(l.accepts_dir(Path::new("C:\\T\\VeilPackagingPreview-abc\\Custom Veil")));
        assert!(!l.accepts_dir(Path::new("C:\\Apps\\Veil")));
        assert_eq!(
            l.start_menu_shortcut(&l.default_dir),
            l.default_dir.join("Veil.lnk")
        );
        assert_eq!(
            l.desktop_shortcut(&l.default_dir),
            l.default_dir.join("Veil (desktop).lnk")
        );
        assert_eq!(l.wait_ticks, 4);
        assert!(l.is_preview());
        assert!(matches!(&l.profile, Profile::Preview(p)
            if p == Path::new("C:\\T\\VeilPackagingPreview-abc\\Profile")));
    }

    #[test]
    fn preview_accepts_a_folder_chosen_in_the_window() {
        let mut l = Layout::preview("abc", Path::new("C:\\T"));
        l.allow(Path::new("C:\\Apps\\Veil"));
        assert!(l.accepts_dir(Path::new("c:\\apps\\veil")));
        assert!(!l.accepts_dir(Path::new("C:\\Other")));
    }

    #[test]
    fn release_layout_uses_real_locations() {
        let l = Layout::release();
        assert_eq!(l.root, "Software");
        assert!(l.default_dir.ends_with("Veil") && l.allowed.is_none());
        assert_eq!(l.wait_ticks, 120);
        assert!(!l.is_preview());
        assert!(l
            .start_menu_shortcut(Path::new("C:\\X"))
            .ends_with("Programs\\Veil.lnk"));
    }
}
