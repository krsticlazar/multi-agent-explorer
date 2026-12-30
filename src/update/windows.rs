//! Windows side of the update: the per-exe update lock, closing the other MAX processes of this
//! exact exe path, the rename swap with rollback, the relaunch handshake and cleanup.
//!
//! Contract (keep signatures stable):
//! - File names next to the exe: `<file name>.update-new` (staging) and `<file name>.update-old`.
//! - The relaunched process gets `--updated` (plus the workspace folder, if any) and writes one
//!   line `max-update-started` to stdout once it has painted its first frame.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use sha2::{Digest, Sha256};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_INVALID_PARAMETER, GetLastError, HANDLE, HWND,
        LPARAM, WAIT_OBJECT_0,
    },
    System::Threading::{
        CreateMutexW, OpenMutexW, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    },
    UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
    },
};

use super::{CURRENT, Endpoints, Progress, Release, Version, current_exe, download};

pub(super) fn install_at(
    endpoints: &Endpoints,
    release: &Release,
    reopen: Option<&Path>,
    progress: &dyn Fn(Progress),
) -> Result<(), String> {
    if endpoints.key.is_empty() {
        return Err("This build has no update key, so it cannot verify an update.".to_owned());
    }
    let exe = current_exe().map_err(|e| format!("MAX cannot find its own file: {e}"))?;
    let _lock = lock(&exe)?;
    let staging = staging_path(&exe);
    download(endpoints, release, &staging, progress)?;
    apply(&exe, &staging, reopen, progress).inspect_err(|_| {
        let _ = fs::remove_file(&staging);
    })
}

pub fn after_first_frame(updated: bool) -> Option<fn()> {
    Some(if updated {
        confirm_started
    } else {
        remove_old_exe
    })
}

/// Standard access right (winnt.h); the Storage_FileSystem feature that exports it is not enabled.
const SYNCHRONIZE: u32 = 0x0010_0000;
const STARTED_LINE: &str = "max-update-started";
const CLOSE_WAIT: Duration = Duration::from_secs(15);
const START_WAIT: Duration = Duration::from_secs(30);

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

/// `max-<other version>-windows-x86_64.exe` renamed to this version; `None` for any other name,
/// because a name the user chose stays.
fn versioned(exe: &Path) -> Option<PathBuf> {
    let name = exe.file_name()?.to_str()?;
    let version = name
        .strip_prefix("max-")?
        .strip_suffix("-windows-x86_64.exe")?;
    (Version::parse(version)? != Version::current())
        .then(|| exe.with_file_name(format!("max-{CURRENT}-windows-x86_64.exe")))
}

/// Where `exe` is now: Windows keeps reporting the path a process was started from, also after
/// `confirm_started` renamed the file.
pub fn renamed(exe: PathBuf) -> PathBuf {
    match versioned(&exe) {
        Some(new) if !exe.exists() && new.exists() => new,
        _ => exe,
    }
}

/// A Win32 handle closed on drop. Mutex and process handles may be closed from any thread.
struct Handle(HANDLE);

unsafe impl Send for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Held for the whole update; dropping it releases the per-exe lock.
pub struct Lock(#[allow(dead_code)] Handle);

fn mutex_name(exe: &Path) -> Vec<u16> {
    let digest = Sha256::digest(exe.to_string_lossy().to_lowercase().as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("Local\\max-update-{hex}")
        .encode_utf16()
        .chain([0])
        .collect()
}

/// Takes the per-exe update lock. Err with a readable sentence if another update of this exe runs.
pub fn lock(exe: &Path) -> Result<Lock, String> {
    let name = mutex_name(exe);
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if handle.is_null() {
        return Err("Could not take the update lock.".to_owned());
    }
    let handle = Handle(handle);
    if exists {
        return Err("Another MAX window is already updating this copy of MAX.".to_owned());
    }
    Ok(Lock(handle))
}

/// After `staging` is verified: closes the other MAX processes of `exe`, swaps `staging` into
/// place, relaunches with `--updated [reopen]`, waits for the start line and rolls back on failure.
pub fn apply(
    exe: &Path,
    staging: &Path,
    reopen: Option<&Path>,
    progress: &dyn Fn(Progress),
) -> Result<(), String> {
    progress(Progress::PreparingRestart);
    close_others(exe)?;

    progress(Progress::Updating);
    let old = old_path(exe);
    swap(exe, staging, &old)?;

    let mut command = Command::new(exe);
    command
        .arg("--updated")
        .args(reopen)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return Err(rolled_back(
                exe,
                staging,
                &old,
                &format!("The new version could not be started ({error})"),
            ));
        }
    };

    let (sender, receiver) = mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
        thread::spawn(move || {
            let started = BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
                .any(|line| line.trim() == STARTED_LINE);
            if started {
                let _ = sender.send(());
            }
        });
    }
    // Err is a timeout, or EOF because the child exited without confirming.
    if receiver.recv_timeout(START_WAIT).is_ok() {
        return Ok(());
    }
    // Only this child, which this process started.
    let _ = child.kill();
    let _ = child.wait();
    Err(rolled_back(
        exe,
        staging,
        &old,
        "The new version did not start",
    ))
}

fn rolled_back(exe: &Path, staging: &Path, old: &Path, reason: &str) -> String {
    match rollback(exe, staging, old) {
        Ok(()) => format!("{reason}, so MAX kept version {CURRENT}."),
        Err(error) => format!(
            "{reason}, and the previous version could not be restored ({error}). \
             It is saved as {}.",
            old.display()
        ),
    }
}

/// Swaps `staging` into place at `exe`, keeping the running exe as `old`. The two renames are not
/// atomic: between them no file exists at `exe`. The update mutex keeps other MAX copies from
/// starting meanwhile, and a failure of the second rename puts the old exe back.
fn swap(exe: &Path, staging: &Path, old: &Path) -> Result<(), String> {
    if old.exists() {
        fs::remove_file(old).map_err(|error| {
            format!(
                "Could not remove the previous update file {} ({error}).",
                old.display()
            )
        })?;
    }
    fs::rename(exe, old)
        .map_err(|error| format!("Could not move the running MAX aside ({error})."))?;
    if let Err(error) = fs::rename(staging, exe) {
        let restored = fs::rename(old, exe);
        return Err(match restored {
            Ok(()) => format!("Could not put the new version in place ({error})."),
            Err(back) => format!(
                "Could not put the new version in place ({error}), and the previous version \
                 could not be restored ({back}). It is saved as {}.",
                old.display()
            ),
        });
    }
    Ok(())
}

/// Undoes `swap` after the new exe was stopped: new exe back to staging (then deleted), old exe
/// back in place.
fn rollback(exe: &Path, staging: &Path, old: &Path) -> std::io::Result<()> {
    fs::rename(exe, staging)?;
    let _ = fs::remove_file(staging);
    fs::rename(old, exe)
}

/// Asks the other processes running this exact exe to close their windows and waits for them.
fn close_others(exe: &Path) -> Result<(), String> {
    let mut pids = Vec::new();
    let mut handles = Vec::new();
    for pid in other_pids(exe)? {
        // Opened before any message is sent: the handle pins this process against PID reuse.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            if unsafe { GetLastError() } == ERROR_INVALID_PARAMETER {
                continue; // exited since the scan
            }
            return Err("Could not check the other MAX windows.".to_owned());
        }
        pids.push(pid);
        handles.push(Handle(handle));
    }
    if handles.is_empty() {
        return Ok(());
    }
    unsafe { EnumWindows(Some(close_window), &raw const pids as LPARAM) };
    let deadline = Instant::now() + CLOSE_WAIT;
    for handle in &handles {
        let left = deadline.saturating_duration_since(Instant::now());
        if unsafe { WaitForSingleObject(handle.0, left.as_millis() as u32) } != WAIT_OBJECT_0 {
            return Err(
                "Another MAX window did not close. Close it and choose Update & restart again."
                    .to_owned(),
            );
        }
    }
    Ok(())
}

unsafe extern "system" fn close_window(window: HWND, pids: LPARAM) -> i32 {
    let pids = unsafe { &*(pids as *const Vec<u32>) };
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    if pids.contains(&pid) && unsafe { IsWindowVisible(window) } != 0 {
        unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
    }
    1
}

/// PIDs of the other processes whose image is exactly `exe`; never matched by process name.
fn other_pids(exe: &Path) -> Result<Vec<u32>, String> {
    let scan_failed = || "Could not check the other MAX windows.".to_owned();
    let mut system = System::new().map_err(|_| scan_failed())?;
    let kind = ProcessRefreshKind::nothing()
        .without_tasks()
        .with_exe(UpdateKind::OnlyIfNotSet);
    if system.refresh_processes_specifics(ProcessesToUpdate::All, true, kind) == 0 {
        return Err(scan_failed());
    }
    let wanted = path_key(exe);
    let me = std::process::id();
    Ok(system
        .processes()
        .values()
        .filter(|process| process.pid().as_u32() != me)
        .filter(|process| {
            process
                .exe()
                .is_some_and(|path| path_key(&renamed(path.to_path_buf())) == wanted)
        })
        .map(|process| process.pid().as_u32())
        .collect())
}

/// Case-insensitive comparison key; resolves short names and links when the file exists.
fn path_key(path: &Path) -> String {
    let path = fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    let text = path.to_string_lossy().to_lowercase();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

/// Called first in `main` for a GUI start. Err(message) when an update of this exe is in progress
/// and this new instance must not start. Otherwise removes a leftover download of this exe, but not
/// `<exe>.update-old`: until a window has painted, it may be the only version that works.
pub fn startup(updated: bool) -> Result<(), String> {
    if updated {
        return Ok(()); // the old process still holds the lock; it is waiting for this start
    }
    match super::current_exe() {
        Ok(exe) => startup_at(&exe),
        Err(_) => Ok(()),
    }
}

fn startup_at(exe: &Path) -> Result<(), String> {
    let name = mutex_name(exe);
    let handle = unsafe { OpenMutexW(SYNCHRONIZE, 0, name.as_ptr()) };
    if !handle.is_null() {
        drop(Handle(handle));
        return Err("MAX is being updated. Start it again in a few seconds.".to_owned());
    }
    let _ = fs::remove_file(staging_path(exe));
    Ok(())
}

/// Called after the first painted frame, only in a normal start: this version works, so a
/// `.update-old` left by an earlier update can go. One attempt; the next start tries again.
pub fn remove_old_exe() {
    if let Ok(exe) = super::current_exe() {
        remove_old(&exe);
    }
}

fn remove_old(exe: &Path) {
    let old = old_path(exe);
    // Held while deleting, because a running update rolls back to this file. Only taken when there
    // is one, since a MAX starting meanwhile refuses to start.
    if old.exists()
        && let Ok(_held) = lock(exe)
    {
        let _ = fs::remove_file(old);
    }
}

/// Removes `<exe>.update-new` and `<exe>.update-old`, one attempt each. True if one is left.
fn remove_leftovers(exe: &Path) -> bool {
    [staging_path(exe), old_path(exe)]
        .iter()
        .fold(false, |left, path| {
            let _ = fs::remove_file(path);
            left || path.exists()
        })
}

/// Called after the first painted frame, only in a process started with `--updated`: confirms the
/// start to the old process, then, on a short-lived thread and once it can, removes the old exe and
/// gives an exe with a release file name the name of this version.
pub fn confirm_started() {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{STARTED_LINE}");
    let _ = out.flush();
    let Ok(exe) = super::current_exe() else {
        return;
    };
    // The old process keeps its image locked until it exits.
    thread::spawn(move || {
        for _ in 0..240 {
            if !remove_leftovers(&exe) {
                // The old process is gone, so nothing can roll back to the old name any more.
                if let Some(new) = versioned(&exe).filter(|new| !new.exists()) {
                    let _ = fs::rename(&exe, new);
                }
                break;
            }
            thread::sleep(Duration::from_millis(250));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh temp folder whose name has spaces and non-ASCII characters; removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "max update test {tag} {} Ağent Монитор",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, name: &str, content: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, content).unwrap();
            path
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sibling_names_keep_the_exe_file_name() {
        for name in ["max.exe", "Agent Monitor.exe", "Ağent Монитор.exe"] {
            let exe = Path::new(r"C:\Program Files\Ağent Монитор dir").join(name);
            let dir = exe.parent().unwrap();
            assert_eq!(staging_path(&exe), dir.join(format!("{name}.update-new")));
            assert_eq!(old_path(&exe), dir.join(format!("{name}.update-old")));
        }
    }

    #[test]
    fn only_a_release_file_name_follows_the_version() {
        let dir = Dir::new("versioned");
        let current = dir.file(&format!("max-{CURRENT}-windows-x86_64.exe"), "new");
        let old = current.with_file_name("max-0.0.1-windows-x86_64.exe");
        assert_eq!(versioned(&old).as_ref(), Some(&current));
        for name in [
            "max.exe",
            "Agent Monitor.exe",
            "max-0.0.1-windows-x86_64 (1).exe",
        ] {
            assert_eq!(versioned(&current.with_file_name(name)), None);
        }
        assert_eq!(versioned(&current), None);
        // A process started under the old name finds the renamed file.
        assert_eq!(renamed(old.clone()), current);
        fs::write(&old, "old").unwrap();
        assert_eq!(renamed(old.clone()), old);
    }

    #[test]
    fn swap_replaces_the_exe_and_keeps_the_old_one() {
        let dir = Dir::new("swap");
        let exe = dir.file("Ağent Монитор.exe", "old");
        let staging = dir.file("Ağent Монитор.exe.update-new", "new");
        let old = old_path(&exe);
        fs::write(&old, "stale").unwrap();
        swap(&exe, &staging, &old).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "new");
        assert_eq!(fs::read_to_string(&old).unwrap(), "old");
        assert!(!staging.exists());

        rollback(&exe, &staging, &old).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
        assert!(!staging.exists() && !old.exists());
    }

    #[test]
    fn swap_without_staging_leaves_the_exe_unchanged() {
        let dir = Dir::new("missing");
        let exe = dir.file("max.exe", "old");
        let old = old_path(&exe);
        let error = swap(&exe, &staging_path(&exe), &old).unwrap_err();
        assert!(error.contains("new version"), "{error}");
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
        assert!(!old.exists());
    }

    #[test]
    fn apply_restores_the_old_exe_when_the_new_one_exits_unconfirmed() {
        let dir = Dir::new("rollback");
        let exe = dir.file("max.exe", "old");
        let staging = staging_path(&exe);
        // whoami exits at once on the unknown argument `--updated`.
        let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap();
        fs::copy(system.join("System32").join("whoami.exe"), &staging).unwrap();
        let start = Instant::now();
        let error = apply(&exe, &staging, None, &|_| {}).unwrap_err();
        assert!(start.elapsed() < START_WAIT / 2, "{:?}", start.elapsed());
        // Started and unconfirmed; an exe that could not be started at all has its own wording.
        assert!(error.contains("The new version did not start"), "{error}");
        assert!(error.contains("so MAX kept version"), "{error}");
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
        assert!(!staging.exists() && !old_path(&exe).exists());
    }

    #[test]
    fn the_update_lock_is_exclusive_per_exe() {
        let exe = std::env::temp_dir().join(format!("max-lock-test-{}.exe", std::process::id()));
        let other = exe.with_file_name("max-lock-test-other.exe");
        let first = lock(&exe).unwrap();
        assert!(lock(&exe).err().unwrap().contains("already updating"));
        // Case does not matter, another exe is independent.
        assert!(lock(Path::new(&exe.to_string_lossy().to_uppercase())).is_err());
        drop(lock(&other).unwrap());
        drop(first);
        drop(lock(&exe).unwrap());
    }

    #[test]
    fn startup_removes_the_download_and_keeps_the_old_exe() {
        let dir = Dir::new("startup");
        let exe = dir.file("max.exe", "keep");
        dir.file("max.exe.update-new", "x");
        dir.file("max.exe.update-old", "old");
        startup_at(&exe).unwrap();
        assert!(!staging_path(&exe).exists());
        assert_eq!(fs::read_to_string(old_path(&exe)).unwrap(), "old");
        assert_eq!(fs::read_to_string(&exe).unwrap(), "keep");
    }

    #[test]
    fn a_window_removes_the_old_exe() {
        let dir = Dir::new("opened");
        let exe = dir.file("max.exe", "keep");
        dir.file("max.exe.update-old", "old");
        remove_old(&exe);
        assert!(!old_path(&exe).exists());
        assert_eq!(fs::read_to_string(&exe).unwrap(), "keep");
        // The lock is released again.
        drop(lock(&exe).unwrap());
    }

    #[test]
    fn the_old_exe_stays_while_an_update_holds_the_lock() {
        let dir = Dir::new("updating");
        let exe = dir.file("max.exe", "new");
        dir.file("max.exe.update-old", "old");
        dir.file("max.exe.update-new", "x");
        let held = lock(&exe).unwrap();
        remove_old(&exe);
        assert!(startup_at(&exe).is_err());
        assert!(old_path(&exe).exists() && staging_path(&exe).exists());
        drop(held);
    }

    #[test]
    fn only_processes_of_the_exact_exe_path_match() {
        let dir = Dir::new("pids");
        let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap();
        let ping = system.join("System32").join("PING.EXE");
        let running = dir.0.join("copy a.exe");
        let other = dir.0.join("copy b.exe");
        fs::copy(&ping, &running).unwrap();
        fs::copy(&ping, &other).unwrap();
        let mut child = Command::new(&running)
            .args(["-n", "30", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let found = other_pids(&running);
        let found_other = other_pids(&other);
        let upper = other_pids(Path::new(&running.to_string_lossy().to_uppercase()));
        let _ = child.kill();
        let _ = child.wait();
        assert!(found.unwrap().contains(&child.id()));
        assert!(!found_other.unwrap().contains(&child.id()));
        assert!(upper.unwrap().contains(&child.id()));
    }
}
