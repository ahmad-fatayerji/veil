//! Waiting for a file another process holds open.

use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::engine::install::Failure;

const TICK: Duration = Duration::from_millis(250);

/// True when the file exists and can't be opened for exclusive writing, as
/// when Veil is running from it.
pub fn is_locked(path: &Path) -> bool {
    path.exists()
        && std::fs::OpenOptions::new()
            .write(true)
            .share_mode(0)
            .open(path)
            .is_err()
}

/// Retries every 250 ms. `Some(n)` gives up after `n` tries with `Busy`;
/// `None` waits until the file is free. `cancel` ends the wait either way.
pub fn wait_unlocked(path: &Path, ticks: Option<u32>, cancel: &AtomicBool) -> Result<(), Failure> {
    let mut left = ticks;
    loop {
        if !is_locked(path) {
            return Ok(());
        }
        if cancel.load(Ordering::SeqCst) {
            return Err(Failure::Cancelled);
        }
        if let Some(n) = left.as_mut() {
            if *n == 0 {
                return Err(Failure::Busy);
            }
            *n -= 1;
        }
        std::thread::sleep(TICK);
    }
}
