//! The setup log: `%TEMP%\Veil-setup-YYYYMMDD-HHMMSS.log`, written by every
//! run, silent or not. Logging never fails a run. It never records secrets.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct Log {
    path: PathBuf,
    file: Mutex<Option<std::fs::File>>,
}

fn now() -> windows::Win32::Foundation::SYSTEMTIME {
    // SAFETY: GetLocalTime only writes the returned struct.
    unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }
}

impl Log {
    pub fn open() -> Log {
        let t = now();
        let name = format!(
            "Veil-setup-{:04}{:02}{:02}-{:02}{:02}{:02}.log",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        );
        let path = std::env::temp_dir().join(name);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        Log {
            path,
            file: Mutex::new(file),
        }
    }

    pub fn line(&self, text: &str) {
        let t = now();
        if let Ok(mut guard) = self.file.lock() {
            if let Some(file) = guard.as_mut() {
                let _ = writeln!(
                    file,
                    "{:02}:{:02}:{:02}.{:03} {text}",
                    t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
                );
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}
