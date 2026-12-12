//! Veil's registry identity, value for value as `packaging/windows/IDENTITY.md`.

use std::io;
use std::path::{Path, PathBuf};

use windows_registry::{Key, CURRENT_USER};

use crate::layout::{same_path, Layout};

pub const EXE: &str = "veil-desktop.exe";
pub const UNINSTALLER: &str = "uninstall.exe";
const LOCATION: &str = r"veil\Veil";
const ARP: &str = r"Microsoft\Windows\CurrentVersion\Uninstall\Veil";
const RUN: &str = r"Microsoft\Windows\CurrentVersion\Run";
const SCHEME: &str = r"Classes\veil";
const MARKDOWN: &str = r"Classes\dev.veil.desktop.Markdown";
const APP: &str = r"Classes\Applications\veil-desktop.exe";
const OPEN_WITH: &str = r"Classes\.md\OpenWithProgids";
const PROG_ID: &str = "dev.veil.desktop.Markdown";

/// A recorded installation whose executable still exists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub dir: PathBuf,
    pub version: Option<semver::Version>,
}

fn path(layout: &Layout, key: &str) -> String {
    format!(r"{}\{key}", layout.root)
}

fn create(layout: &Layout, key: &str) -> io::Result<Key> {
    Ok(CURRENT_USER.create(path(layout, key))?)
}

fn read(layout: &Layout, key: &str, name: &str) -> Option<String> {
    CURRENT_USER
        .open(path(layout, key))
        .ok()?
        .get_string(name)
        .ok()
}

fn remove_tree(layout: &Layout, key: &str) -> io::Result<()> {
    match CURRENT_USER.remove_tree(path(layout, key)) {
        Err(e) if io::Error::from(e.clone()).kind() != io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

fn remove_value(layout: &Layout, key: &str, name: &str) -> io::Result<()> {
    let Ok(key) = CURRENT_USER
        .options()
        .read()
        .write()
        .open(path(layout, key))
    else {
        return Ok(());
    };
    match key.remove_value(name) {
        Err(e) if io::Error::from(e.clone()).kind() != io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Registry comparisons ignore case, as NSIS's did.
fn is(value: Option<String>, expected: &str) -> bool {
    value.is_some_and(|v| v.eq_ignore_ascii_case(expected))
}

fn exe(dir: &Path) -> String {
    dir.join(EXE).to_string_lossy().into_owned()
}

fn command(dir: &Path) -> String {
    format!("\"{}\" \"%1\"", exe(dir))
}

/// Whether setup may install into or remove `dir`: a folder the layout
/// accepts, or the one this layout's registry records. Only a preview
/// writes under its own root, so its record is a folder picked in its window.
pub fn owns(layout: &Layout, dir: &Path) -> bool {
    layout.accepts_dir(dir) || recorded(layout).is_some_and(|r| same_path(&r, dir))
}

fn recorded(layout: &Layout) -> Option<PathBuf> {
    read(layout, LOCATION, "")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
}

/// The installation the location key records, if its executable exists.
pub fn installed(layout: &Layout) -> Option<Installed> {
    let dir = recorded(layout)?;
    if !dir.join(EXE).is_file() {
        return None;
    }
    let version = read(layout, ARP, "DisplayVersion").and_then(|v| semver::Version::parse(&v).ok());
    Some(Installed { dir, version })
}

/// Every value `veil.nsi` wrote, with the same data.
pub fn write_identity(layout: &Layout, dir: &Path, version: &str, size_kib: u32) -> io::Result<()> {
    let d = dir.to_string_lossy();
    let exe = exe(dir);
    let command = command(dir);
    let icon = format!("\"{exe}\",0");
    create(layout, LOCATION)?.set_string("", &d)?;
    let arp = create(layout, ARP)?;
    arp.set_string("MainBinaryName", EXE)?;
    arp.set_string("DisplayName", "Veil")?;
    arp.set_string("DisplayIcon", format!("\"{exe}\""))?;
    arp.set_string("DisplayVersion", version)?;
    arp.set_string("Publisher", "veil")?;
    arp.set_string("InstallLocation", format!("\"{d}\""))?;
    arp.set_string(
        "UninstallString",
        format!("\"{}\"", dir.join(UNINSTALLER).display()),
    )?;
    arp.set_u32("NoModify", 1)?;
    arp.set_u32("NoRepair", 1)?;
    arp.set_u32("EstimatedSize", size_kib)?;
    let scheme = create(layout, SCHEME)?;
    scheme.set_string("", "URL:veil protocol")?;
    scheme.set_string("URL Protocol", "")?;
    create(layout, &format!(r"{SCHEME}\DefaultIcon"))?.set_string("", &icon)?;
    create(layout, &format!(r"{SCHEME}\shell\open\command"))?.set_string("", &command)?;
    // Open With only. Never the default editor or UserChoice.
    create(layout, MARKDOWN)?.set_string("", "Markdown document")?;
    create(layout, &format!(r"{MARKDOWN}\DefaultIcon"))?.set_string("", &icon)?;
    create(layout, &format!(r"{MARKDOWN}\shell\open"))?.set_string("FriendlyAppName", "Veil")?;
    create(layout, &format!(r"{MARKDOWN}\shell\open\command"))?.set_string("", &command)?;
    create(layout, OPEN_WITH)?.set_string(PROG_ID, "")?;
    create(layout, APP)?.set_string("FriendlyAppName", "Veil")?;
    create(layout, &format!(r"{APP}\SupportedTypes"))?.set_string(".md", "")?;
    create(layout, &format!(r"{APP}\shell\open\command"))?.set_string("", &command)?;
    Ok(())
}

/// Removes only what still belongs to the installation in `dir`, as the
/// uninstall section of `veil.nsi` did.
pub fn remove_identity(layout: &Layout, dir: &Path) -> io::Result<()> {
    let command = command(dir);
    set_startup(layout, dir, false)?;
    if is(
        read(layout, &format!(r"{SCHEME}\shell\open\command"), ""),
        &command,
    ) {
        remove_tree(layout, SCHEME)?;
    }
    if is(
        read(layout, &format!(r"{MARKDOWN}\shell\open\command"), ""),
        &command,
    ) {
        remove_value(layout, OPEN_WITH, PROG_ID)?;
        remove_tree(layout, MARKDOWN)?;
    }
    if is(
        read(layout, &format!(r"{APP}\shell\open\command"), ""),
        &command,
    ) {
        remove_tree(layout, APP)?;
    }
    let location = format!("\"{}\"", dir.to_string_lossy());
    if is(read(layout, ARP, "InstallLocation"), &location) {
        remove_tree(layout, ARP)?;
    }
    if is(read(layout, LOCATION, ""), &dir.to_string_lossy()) {
        remove_value(layout, LOCATION, "")?;
        if let Ok(key) = CURRENT_USER.open(path(layout, LOCATION)) {
            let empty = key.keys().map_or(false, |mut k| k.next().is_none())
                && key.values().map_or(false, |mut v| v.next().is_none());
            drop(key);
            if empty {
                remove_tree(layout, LOCATION)?;
            }
        }
    }
    Ok(())
}

/// The sign-in launch command, if any.
pub fn startup(layout: &Layout) -> Option<String> {
    read(layout, RUN, "Veil")
}

/// Turning startup off removes the value only if it is this install's.
pub fn set_startup(layout: &Layout, dir: &Path, on: bool) -> io::Result<()> {
    let value = format!("\"{}\" --autostart", exe(dir));
    if on {
        create(layout, RUN)?.set_string("Veil", &value)?;
    } else if is(startup(layout), &value) {
        remove_value(layout, RUN, "Veil")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::testing::Sandbox;

    const ARP: &str = r"Microsoft\Windows\CurrentVersion\Uninstall\Veil";
    const SCHEME: &str = r"Classes\veil";
    const MARKDOWN: &str = r"Classes\dev.veil.desktop.Markdown";
    const APP: &str = r"Classes\Applications\veil-desktop.exe";
    const OPEN_WITH: &str = r"Classes\.md\OpenWithProgids";

    fn installed_dir(s: &Sandbox) -> std::path::PathBuf {
        let dir = s.layout.default_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("veil-desktop.exe"), b"app").unwrap();
        dir
    }

    #[test]
    fn identity_matches_nsis() {
        let s = Sandbox::new();
        let dir = installed_dir(&s);
        let d = dir.display().to_string();
        write_identity(&s.layout, &dir, "1.2.3", 42).unwrap();
        let exe = format!("{d}\\veil-desktop.exe");
        let command = format!("\"{exe}\" \"%1\"");
        let icon = format!("\"{exe}\",0");
        assert_eq!(s.string(r"veil\Veil", "").as_deref(), Some(d.as_str()));
        for (name, value) in [
            ("MainBinaryName", "veil-desktop.exe".to_owned()),
            ("DisplayName", "Veil".into()),
            ("DisplayIcon", format!("\"{exe}\"")),
            ("DisplayVersion", "1.2.3".into()),
            ("Publisher", "veil".into()),
            ("InstallLocation", format!("\"{d}\"")),
            ("UninstallString", format!("\"{d}\\uninstall.exe\"")),
        ] {
            assert_eq!(s.string(ARP, name), Some(value), "{name}");
        }
        assert_eq!(s.dword(ARP, "NoModify"), Some(1));
        assert_eq!(s.dword(ARP, "NoRepair"), Some(1));
        assert_eq!(s.dword(ARP, "EstimatedSize"), Some(42));
        assert_eq!(s.string(SCHEME, "").as_deref(), Some("URL:veil protocol"));
        assert_eq!(s.string(SCHEME, "URL Protocol").as_deref(), Some(""));
        assert_eq!(s.string(MARKDOWN, "").as_deref(), Some("Markdown document"));
        assert_eq!(
            s.string(&format!(r"{MARKDOWN}\shell\open"), "FriendlyAppName")
                .as_deref(),
            Some("Veil")
        );
        assert_eq!(
            s.string(OPEN_WITH, "dev.veil.desktop.Markdown").as_deref(),
            Some("")
        );
        assert_eq!(s.string(APP, "FriendlyAppName").as_deref(), Some("Veil"));
        assert_eq!(
            s.string(&format!(r"{APP}\SupportedTypes"), ".md")
                .as_deref(),
            Some("")
        );
        for key in [SCHEME, MARKDOWN] {
            assert_eq!(
                s.string(&format!(r"{key}\DefaultIcon"), ""),
                Some(icon.clone())
            );
        }
        for key in [SCHEME, MARKDOWN, APP] {
            assert_eq!(
                s.string(&format!(r"{key}\shell\open\command"), ""),
                Some(command.clone())
            );
        }
        let found = installed(&s.layout).unwrap();
        assert_eq!(found.dir, dir);
        assert_eq!(found.version, Some(semver::Version::new(1, 2, 3)));
    }

    #[test]
    fn stale_location_is_not_installed() {
        let s = Sandbox::new();
        s.set(
            r"veil\Veil",
            "",
            &s.layout.default_dir.display().to_string(),
        );
        assert!(installed(&s.layout).is_none());
    }

    #[test]
    fn preview_recognizes_the_folder_it_recorded() {
        // Only the preview writes under its own registry root, so a folder
        // recorded there was chosen in its window.
        let s = Sandbox::new();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::write(elsewhere.path().join("veil-desktop.exe"), b"app").unwrap();
        s.set(r"veil\Veil", "", &elsewhere.path().display().to_string());
        assert_eq!(
            installed(&s.layout).map(|i| i.dir),
            Some(elsewhere.path().to_path_buf())
        );
        assert!(owns(&s.layout, elsewhere.path()));
        assert!(!owns(&s.layout, Path::new("C:\\Somewhere\\Else")));
    }

    #[test]
    fn remove_identity_spares_foreign_handlers() {
        let s = Sandbox::new();
        let dir = installed_dir(&s);
        write_identity(&s.layout, &dir, "1.2.3", 42).unwrap();
        for key in [SCHEME, MARKDOWN, APP] {
            s.set(&format!(r"{key}\shell\open\command"), "", "foreign-command");
        }
        s.set(
            r"Microsoft\Windows\CurrentVersion\Run",
            "Veil",
            "foreign-startup",
        );
        remove_identity(&s.layout, &dir).unwrap();
        for key in [SCHEME, MARKDOWN, APP] {
            assert_eq!(
                s.string(&format!(r"{key}\shell\open\command"), "")
                    .as_deref(),
                Some("foreign-command")
            );
        }
        assert_eq!(startup(&s.layout).as_deref(), Some("foreign-startup"));
        assert!(s.key(ARP).is_none());
        assert!(s.string(r"veil\Veil", "").is_none());
    }

    #[test]
    fn remove_identity_removes_owned_entries() {
        let s = Sandbox::new();
        let dir = installed_dir(&s);
        s.set(r"Classes\.md", "", "OtherEditor");
        s.set(OPEN_WITH, "OtherEditor", "");
        write_identity(&s.layout, &dir, "1.2.3", 42).unwrap();
        set_startup(&s.layout, &dir, true).unwrap();
        remove_identity(&s.layout, &dir).unwrap();
        for key in [ARP, SCHEME, MARKDOWN, APP] {
            assert!(s.key(key).is_none(), "{key}");
        }
        assert!(startup(&s.layout).is_none());
        assert!(s.string(OPEN_WITH, "dev.veil.desktop.Markdown").is_none());
        assert_eq!(s.string(r"Classes\.md", "").as_deref(), Some("OtherEditor"));
        assert_eq!(s.string(OPEN_WITH, "OtherEditor").as_deref(), Some(""));
    }

    #[test]
    fn startup_uses_the_apps_exact_value() {
        let s = Sandbox::new();
        let dir = installed_dir(&s);
        set_startup(&s.layout, &dir, true).unwrap();
        let expected = format!("\"{}\\veil-desktop.exe\" --autostart", dir.display());
        assert_eq!(startup(&s.layout), Some(expected));
        set_startup(&s.layout, &dir, false).unwrap();
        assert!(startup(&s.layout).is_none());
    }

    #[test]
    fn ownership_ignores_case_like_nsis() {
        let s = Sandbox::new();
        let dir = installed_dir(&s);
        write_identity(&s.layout, &dir, "1.2.3", 42).unwrap();
        set_startup(&s.layout, &dir, true).unwrap();
        let shouted = std::path::PathBuf::from(dir.to_string_lossy().to_uppercase());
        remove_identity(&s.layout, &shouted).unwrap();
        for key in [ARP, SCHEME, MARKDOWN, APP] {
            assert!(s.key(key).is_none(), "{key}");
        }
        assert!(startup(&s.layout).is_none());
        assert!(s.string(r"veil\Veil", "").is_none());
    }
}
