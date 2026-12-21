//! Windows side of the update: the per-exe update lock, closing the other MAX processes of this
//! exact exe path, the rename swap with rollback, the relaunch handshake and cleanup.
//!
//! Contract (keep signatures stable):
//! - File names next to the exe: `<file name>.update-new` (staging) and `<file name>.update-old`.
//! - The relaunched process gets `--updated` (plus the workspace folder, if any) and writes one
//!   line `max-update-started` to stdout once its window exists.

use std::path::{Path, PathBuf};

use super::Progress;

pub fn staging_path(exe: &Path) -> PathBuf {
    sibling(exe, "update-new")
}

pub fn old_path(exe: &Path) -> PathBuf {
    sibling(exe, "update-old")
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_owned();
    name.push(".");
    name.push(suffix);
    exe.with_file_name(name)
}

/// Held for the whole update; dropping it releases the per-exe lock.
pub struct Lock(());

/// Takes the per-exe update lock. Err with a readable sentence if another update of this exe runs.
pub fn lock(exe: &Path) -> Result<Lock, String> {
    let _ = exe;
    Ok(Lock(()))
}

/// After `staging` is verified: closes the other MAX processes of `exe`, swaps `staging` into
/// place, relaunches with `--updated [reopen]`, waits for the start line and rolls back on failure.
pub fn apply(
    exe: &Path,
    staging: &Path,
    reopen: Option<&Path>,
    progress: &dyn Fn(Progress),
) -> Result<(), String> {
    let _ = (exe, staging, reopen, progress);
    Err("not implemented".to_owned())
}

/// Called first in `main` for a GUI start. Err(message) when an update of this exe is in progress
/// and this new instance must not start. Otherwise removes leftover update files of this exe.
pub fn startup(updated: bool) -> Result<(), String> {
    let _ = updated;
    Ok(())
}

/// Called once the window exists, only in a process started with `--updated`: confirms the start
/// to the old process, then removes the old exe on a short-lived thread once it can.
pub fn confirm_started() {}
