use crate::{claude::LiveRecord, model::ProcState};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

mod drag;

pub const HOME_VARS: (&str, &str) = ("USERPROFILE", "HOME");
pub const TRANSPARENT: bool = true;

pub fn config_dir() -> Option<PathBuf> {
    env::var_os("APPDATA").map(PathBuf::from)
}

pub fn open_url(url: &str) {
    let _ = Command::new(opener()).arg(url).spawn();
}

/// A full path on Windows: by bare name it looks next to max.exe first (`proc.rs` does it for git).
fn opener() -> PathBuf {
    let root = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    Path::new(&root).join("explorer.exe")
}

pub fn configure_git(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    // CREATE_NO_WINDOW: the release exe has no console, so git would flash one.
    command.creation_flags(0x0800_0000);
}

pub fn setup_window(cc: &eframe::CreationContext<'_>, transparent: bool) -> bool {
    drag::install(cc);
    // Windows 11 Mica; any error (older Windows) leaves glass off.
    transparent && window_vibrancy::apply_mica(cc, Some(true)).is_ok()
}

pub fn process_start(record: &LiveRecord, process_seconds: u64) -> Option<ProcState> {
    let start = filetime_seconds(record.proc_start.as_deref())?;
    Some(if start.abs_diff(process_seconds) <= 2 {
        ProcState::Alive
    } else {
        ProcState::Dead
    })
}

fn filetime_seconds(filetime: Option<&str>) -> Option<u64> {
    const UNIX_EPOCH_IN_FILETIME_TICKS: u64 = 116_444_736_000_000_000;
    let ticks: u64 = filetime?.parse().ok()?;
    Some(ticks.checked_sub(UNIX_EPOCH_IN_FILETIME_TICKS)? / 10_000_000)
}

#[test]
fn links_open_with_the_system_explorer_by_full_path() {
    let program = opener();
    assert!(program.is_absolute() && program.is_file(), "{program:?}");
}
