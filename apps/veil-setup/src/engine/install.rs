//! Installs or replaces Veil, the way the former `veil.nsi` Section "Veil" did.

use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::cli::Exit;
use crate::engine::identity::{set_startup, write_identity, EXE, UNINSTALLER};
use crate::engine::lock::{is_locked, wait_unlocked};
use crate::engine::shortcut::{create_shortcut, remove_shortcut_to};
use crate::layout::{Layout, VERSION};

/// The files setup carries.
pub trait Payload: Sync {
    /// Uncompressed size of `veil-desktop.exe`, in bytes.
    fn app_size(&self) -> u64;
    /// Writes `veil-desktop.exe`, reporting the bytes written so far.
    fn write_app(&self, to: &mut dyn Write, on: &mut dyn FnMut(u64)) -> io::Result<()>;
    fn write_uninstaller(&self, to: &mut dyn Write) -> io::Result<()>;
}

/// `None` keeps the current setting, as an update does.
#[derive(Clone, Debug)]
pub struct Options {
    pub dir: PathBuf,
    pub startup: Option<bool>,
    pub desktop: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Another process holds this file; waiting for it to close.
    Waiting(PathBuf),
    Copying {
        done: u64,
        total: u64,
    },
    Registering,
}

#[derive(Debug)]
pub enum Failure {
    /// A file stayed locked (silent mode).
    Busy,
    Cancelled,
    /// Outside the folders this build may touch.
    NotAllowed,
    Io {
        step: &'static str,
        error: io::Error,
    },
}

impl Failure {
    pub fn exit(&self) -> Exit {
        match self {
            Failure::Busy | Failure::Cancelled => Exit::Busy,
            Failure::NotAllowed => Exit::NoInstall,
            Failure::Io { .. } => Exit::Failed,
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Busy => f.write_str("Veil is still running."),
            Failure::Cancelled => f.write_str("Cancelled."),
            Failure::NotAllowed => f.write_str("This build can't install into that folder."),
            Failure::Io { step, error } => write!(f, "Couldn't {step}: {error}"),
        }
    }
}

pub(crate) fn io_step(step: &'static str) -> impl FnOnce(io::Error) -> Failure {
    move |error| Failure::Io { step, error }
}

/// Waits for `veil-desktop.exe` and `uninstall.exe` to be free, extracts both
/// next to their destinations, swaps them in, then registers. A failure before
/// the swap leaves the previous installation untouched. `ticks: None` waits
/// until the files are free or `cancel` is set.
pub fn install(
    layout: &Layout,
    payload: &dyn Payload,
    opts: &Options,
    ticks: Option<u32>,
    cancel: &AtomicBool,
    on: &mut dyn FnMut(Progress),
) -> Result<(), Failure> {
    let dir = &opts.dir;
    if !layout.accepts_dir(dir) {
        return Err(Failure::NotAllowed);
    }
    std::fs::create_dir_all(dir).map_err(io_step("create the install folder"))?;
    for name in [EXE, UNINSTALLER] {
        let file = dir.join(name);
        if is_locked(&file) {
            on(Progress::Waiting(file.clone()));
            wait_unlocked(&file, ticks, cancel)?;
        }
    }
    let total = payload.app_size();
    on(Progress::Copying { done: 0, total });
    let app = extract(dir, |w| {
        payload.write_app(w, &mut |done| on(Progress::Copying { done, total }))
    })?;
    let uninstaller = extract(dir, |w| payload.write_uninstaller(w))?;
    if cancel.load(Ordering::SeqCst) {
        return Err(Failure::Cancelled);
    }
    // From here on, finish: a half-registered install is worse than a late cancel.
    replace(&app, &dir.join(EXE))?;
    replace(&uninstaller, &dir.join(UNINSTALLER))?;
    on(Progress::Registering);
    let exe = dir.join(EXE);
    let size_kib = total.div_ceil(1024).try_into().unwrap_or(u32::MAX);
    write_identity(layout, dir, VERSION, size_kib).map_err(io_step("register Veil"))?;
    create_shortcut(&layout.start_menu_shortcut(dir), &exe)
        .map_err(io_step("create the Start menu shortcut"))?;
    match opts.desktop {
        Some(true) => create_shortcut(&layout.desktop_shortcut(dir), &exe)
            .map_err(io_step("create the desktop shortcut"))?,
        Some(false) => remove_shortcut_to(&layout.desktop_shortcut(dir), &exe),
        None => {}
    }
    if let Some(on) = opts.startup {
        set_startup(layout, dir, on).map_err(io_step("set Veil to start at sign-in"))?;
    }
    if !layout.is_preview() {
        notify_associations();
    }
    Ok(())
}

/// Writes a payload to a temporary file on the destination volume. The file
/// is deleted when the returned path drops, unless it was moved first.
fn extract(
    dir: &Path,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> Result<tempfile::TempPath, Failure> {
    let step = io_step("extract Veil's files");
    let file = tempfile::Builder::new()
        .prefix(".veil-setup-")
        .tempfile_in(dir)
        .map_err(io_step("extract Veil's files"))?;
    let mut out = BufWriter::new(file);
    let result = write(&mut out).and_then(|()| out.flush());
    let file = match result {
        Ok(()) => out.into_inner().map_err(|e| e.into_error()),
        Err(e) => Err(e),
    };
    let file = file.map_err(io_step("extract Veil's files"))?;
    file.as_file().sync_all().map_err(step)?;
    Ok(file.into_temp_path())
}

/// MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH, as `veil.nsi`.
fn replace(from: &tempfile::TempPath, to: &Path) -> Result<(), Failure> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{
        MoveFileExW, SetFileAttributesW, FILE_ATTRIBUTE_NORMAL, MOVEFILE_REPLACE_EXISTING,
        MOVEFILE_WRITE_THROUGH,
    };
    // tempfile marks its files temporary; a rename would keep that.
    // SAFETY: a valid, NUL-terminated wide string.
    unsafe { SetFileAttributesW(&HSTRING::from(from.as_os_str()), FILE_ATTRIBUTE_NORMAL) }
        .map_err(|e| Failure::Io {
            step: "replace Veil's files",
            error: e.into(),
        })?;
    // SAFETY: both arguments are valid, NUL-terminated wide strings.
    unsafe {
        MoveFileExW(
            &HSTRING::from(from.as_os_str()),
            &HSTRING::from(to.as_os_str()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|e| Failure::Io {
        step: "replace Veil's files",
        error: e.into(),
    })
}

pub(crate) fn notify_associations() {
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    // SAFETY: SHCNE_ASSOCCHANGED takes no item pointers.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// Starts Veil in its own folder, never in setup's (a USB stick, Downloads).
pub fn launch(exe: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(exe);
    if let Some(folder) = exe.parent() {
        command.current_dir(folder);
    }
    command
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::engine::identity::{installed, startup};
    use crate::engine::shortcut::shortcut_target;
    use crate::engine::testing::Sandbox;
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    pub(crate) struct FakePayload(pub &'static [u8]);
    impl Payload for FakePayload {
        fn app_size(&self) -> u64 {
            self.0.len() as u64
        }
        fn write_app(&self, to: &mut dyn Write, on: &mut dyn FnMut(u64)) -> io::Result<()> {
            to.write_all(self.0)?;
            on(self.0.len() as u64);
            Ok(())
        }
        fn write_uninstaller(&self, to: &mut dyn Write) -> io::Result<()> {
            to.write_all(b"uninstaller")
        }
    }

    fn opts(s: &Sandbox) -> Options {
        Options {
            dir: s.layout.default_dir.clone(),
            startup: None,
            desktop: None,
        }
    }

    fn run(
        s: &Sandbox,
        o: &Options,
        ticks: Option<u32>,
        cancel: &AtomicBool,
    ) -> Result<(), Failure> {
        install(
            &s.layout,
            &FakePayload(b"new app"),
            o,
            ticks,
            cancel,
            &mut |_| {},
        )
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn hold(path: PathBuf, for_ms: u64) -> std::thread::JoinHandle<()> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(for_ms));
            drop(file);
        })
    }

    fn old_install(s: &Sandbox) -> PathBuf {
        let dir = s.layout.default_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("veil-desktop.exe"), b"old app").unwrap();
        std::fs::write(dir.join("uninstall.exe"), b"old uninstaller").unwrap();
        dir
    }

    #[test]
    fn fresh_install_writes_files_and_identity() {
        let s = Sandbox::new();
        let mut seen = Vec::new();
        install(
            &s.layout,
            &FakePayload(b"new app"),
            &opts(&s),
            Some(4),
            &AtomicBool::new(false),
            &mut |p| seen.push(matches!(p, Progress::Copying { .. })),
        )
        .unwrap();
        let dir = &s.layout.default_dir;
        assert_eq!(
            std::fs::read(dir.join("veil-desktop.exe")).unwrap(),
            b"new app"
        );
        assert_eq!(
            std::fs::read(dir.join("uninstall.exe")).unwrap(),
            b"uninstaller"
        );
        let target = shortcut_target(&dir.join("Veil.lnk")).unwrap();
        assert!(
            crate::layout::same_file(&target, &dir.join("veil-desktop.exe")),
            "{target:?}"
        );
        assert_eq!(installed(&s.layout).unwrap().dir, *dir);
        assert!(startup(&s.layout).is_none());
        assert!(!dir.join("Veil (desktop).lnk").exists());
        assert!(seen.contains(&true));
        assert_eq!(
            files(dir),
            ["Veil.lnk", "uninstall.exe", "veil-desktop.exe"]
        );
    }

    #[test]
    fn options_add_startup_and_desktop() {
        let s = Sandbox::new();
        let o = Options {
            startup: Some(true),
            desktop: Some(true),
            ..opts(&s)
        };
        run(&s, &o, Some(4), &AtomicBool::new(false)).unwrap();
        let dir = &s.layout.default_dir;
        let exe = dir.join("veil-desktop.exe");
        assert_eq!(
            startup(&s.layout),
            Some(format!("\"{}\" --autostart", exe.display()))
        );
        let target = shortcut_target(&dir.join("Veil (desktop).lnk")).unwrap();
        assert!(crate::layout::same_file(&target, &exe), "{target:?}");
    }

    #[test]
    fn update_keeps_startup_when_none() {
        let s = Sandbox::new();
        run(
            &s,
            &Options {
                startup: Some(true),
                ..opts(&s)
            },
            Some(4),
            &AtomicBool::new(false),
        )
        .unwrap();
        let before = startup(&s.layout);
        run(&s, &opts(&s), Some(4), &AtomicBool::new(false)).unwrap();
        assert!(before.is_some());
        assert_eq!(startup(&s.layout), before);
    }

    #[test]
    fn wait_resumes_when_file_unlocks() {
        let s = Sandbox::new();
        let dir = old_install(&s);
        let holder = hold(dir.join("veil-desktop.exe"), 600);
        let mut waited = false;
        install(
            &s.layout,
            &FakePayload(b"new app"),
            &opts(&s),
            None,
            &AtomicBool::new(false),
            &mut |p| waited |= matches!(p, Progress::Waiting(_)),
        )
        .unwrap();
        holder.join().unwrap();
        assert!(waited);
        assert_eq!(
            std::fs::read(dir.join("veil-desktop.exe")).unwrap(),
            b"new app"
        );
    }

    #[test]
    fn cancel_while_waiting_leaves_old_install() {
        let s = Sandbox::new();
        let dir = old_install(&s);
        let holder = hold(dir.join("veil-desktop.exe"), 1500);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            flag.store(true, Ordering::SeqCst);
        });
        let result = run(&s, &opts(&s), None, &cancel);
        holder.join().unwrap();
        assert!(matches!(result, Err(Failure::Cancelled)));
        assert_eq!(
            std::fs::read(dir.join("veil-desktop.exe")).unwrap(),
            b"old app"
        );
        assert_eq!(files(&dir), ["uninstall.exe", "veil-desktop.exe"]);
        assert!(!s.root_exists());
    }

    #[test]
    fn silent_lock_is_busy() {
        let s = Sandbox::new();
        let dir = old_install(&s);
        let holder = hold(dir.join("uninstall.exe"), 2000);
        let result = run(&s, &opts(&s), Some(4), &AtomicBool::new(false));
        holder.join().unwrap();
        let failure = result.unwrap_err();
        assert!(matches!(failure, Failure::Busy));
        assert_eq!(failure.exit() as i32, 32);
        assert_eq!(
            std::fs::read(dir.join("veil-desktop.exe")).unwrap(),
            b"old app"
        );
    }

    #[test]
    fn install_into_unwritable_dir_fails_cleanly() {
        let s = Sandbox::new();
        let parent = s.layout.default_dir.parent().unwrap();
        std::fs::create_dir_all(parent).unwrap();
        // A file where the folder should be can never become a folder.
        std::fs::write(&s.layout.default_dir, b"not a folder").unwrap();
        let failure = run(&s, &opts(&s), Some(4), &AtomicBool::new(false)).unwrap_err();
        assert!(matches!(failure, Failure::Io { .. }));
        assert_eq!(failure.exit() as i32, 1);
        assert!(!s.root_exists());
    }

    #[test]
    fn preview_rejects_foreign_dir() {
        let s = Sandbox::new();
        let elsewhere = tempfile::tempdir().unwrap();
        let o = Options {
            dir: elsewhere.path().join("Veil"),
            ..opts(&s)
        };
        let failure = run(&s, &o, Some(4), &AtomicBool::new(false)).unwrap_err();
        assert!(matches!(failure, Failure::NotAllowed));
        assert_eq!(failure.exit() as i32, 2);
        assert!(!elsewhere.path().join("Veil").exists());
    }

    #[test]
    fn installed_files_are_not_marked_temporary() {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x100;
        let s = Sandbox::new();
        run(&s, &opts(&s), Some(4), &AtomicBool::new(false)).unwrap();
        for name in ["veil-desktop.exe", "uninstall.exe"] {
            let attributes = std::fs::metadata(s.layout.default_dir.join(name))
                .unwrap()
                .file_attributes();
            assert_eq!(attributes & FILE_ATTRIBUTE_TEMPORARY, 0, "{name}");
        }
    }

    #[test]
    fn veil_starts_in_its_own_folder() {
        let exe = Path::new("C:\\Apps\\Veil\\veil-desktop.exe");
        assert_eq!(
            launch(exe).get_current_dir(),
            Some(Path::new("C:\\Apps\\Veil"))
        );
    }
}
