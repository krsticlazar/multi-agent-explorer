//! Linux updates keep the running inode alive and leave other windows alone.
use super::{Endpoints, Http, Progress, Release, Version, fetch_verified, open, validate_assets};
use serde_json::Value;
use std::{
    env,
    fs::{self, File, Metadata, OpenOptions, Permissions},
    io::{self, Read, Write},
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

static EXE: OnceLock<PathBuf> = OnceLock::new();
const STARTED: &[u8] = b"max-update-started\n";

pub fn startup(_: bool) -> Result<(), String> {
    // /proc/self/exe can later acquire a " (deleted)" suffix. Never clean up
    // rollback files on startup: another window may still need them.
    if let Ok(path) = env::current_exe() {
        let _ = EXE.set(path);
    }
    Ok(())
}

pub fn current_exe() -> io::Result<PathBuf> {
    EXE.get()
        .cloned()
        .ok_or_else(|| io::Error::other("unknown executable path"))
}

pub fn after_first_frame(updated: bool) -> Option<fn()> {
    updated.then_some(|| {
        let mut out = io::stdout().lock();
        let _ = out.write_all(STARTED).and_then(|()| out.flush());
    })
}

pub(super) fn check_pages(
    endpoints: &Endpoints,
    mut http: Http,
    headers: &[(&str, &str)],
) -> Option<Release> {
    let deadline = Instant::now() + http.global;
    let mut best = Version::current();
    let mut release = None;
    // Never follow a Link URL supplied by the server. Fail closed on an
    // incomplete traversal, including exhaustion of the page/time budget.
    for page in 1..=20 {
        http.global = deadline.checked_duration_since(Instant::now())?;
        let url = format!("{}?per_page=30&page={page}", endpoints.api);
        let mut response = open(&url, &http, headers).ok()?;
        let next = response
            .headers()
            .get_all("link")
            .iter()
            .any(|h| h.to_str().is_ok_and(|s| s.contains("rel=\"next\"")));
        let bytes = response
            .body_mut()
            .with_config()
            .limit(2 << 20)
            .read_to_vec()
            .ok()?;
        let entries: Vec<Value> = serde_json::from_slice(&bytes).ok()?;
        for entry in &entries {
            if entry["draft"] != false || entry["prerelease"] != false {
                continue;
            }
            let Some(tag) = entry["tag_name"].as_str() else {
                continue;
            };
            let Some(version) = tag.strip_prefix("linux-v").and_then(Version::parse) else {
                continue;
            };
            if version <= best || tag != format!("linux-v{version}") {
                continue;
            }
            let name = format!("max-{version}-linux-x86_64");
            if let Ok(Some(candidate)) = validate_assets(entry, &endpoints.base, tag, version, name)
            {
                best = version;
                release = Some(candidate);
            }
        }
        if !next && entries.len() < 30 {
            return release;
        }
    }
    None
}

fn protected_roots(reopen: Option<&Path>) -> io::Result<Vec<PathBuf>> {
    let home = env::home_dir().ok_or_else(|| io::Error::other("unknown home directory"))?;
    let mut roots = vec![home.join(".claude"), home.join(".codex")];
    roots.extend(crate::claude::claude_home());
    roots.extend(crate::codex::codex_home());
    if let Some(root) = reopen {
        roots.extend(crate::proc::worktree_roots(root));
    }

    // The launcher can update from the workspace list with no dashboard open.
    let list = crate::platform::config_dir()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("unknown config directory"))?
        .join("max/workspaces.txt");
    match fs::symlink_metadata(&list) {
        Ok(m) if m.is_file() => {
            let text = fs::read_to_string(list)?;
            roots.extend(
                text.lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .flat_map(|s| crate::proc::worktree_roots(Path::new(s))),
            );
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        _ => return Err(io::Error::other("cannot safely read the workspace list")),
    }
    Ok(roots)
}

fn check_location(dir: &Path, roots: &[PathBuf]) -> io::Result<()> {
    let real = dir.canonicalize()?;
    for root in roots {
        let logical = std::path::absolute(root)?;
        let resolved = match logical.canonicalize() {
            Ok(path) => path,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // Missing workspaces are allowed, but a dangling link is ambiguous.
                if logical.is_symlink() {
                    return Err(e);
                }
                logical.clone()
            }
            Err(e) => return Err(e),
        };
        if [dir, &real]
            .iter()
            .any(|p| p.starts_with(&logical) || p.starts_with(&resolved))
        {
            return Err(io::Error::other(
                "move MAX outside the workspace or agent folder before updating",
            ));
        }
    }
    Ok(())
}

fn same(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

fn require_current(exe: &Path, running: &Metadata) -> io::Result<()> {
    let installed = fs::symlink_metadata(exe)?;
    if !installed.is_file() || !same(&installed, running) {
        return Err(io::Error::other(
            "the installed MAX has changed. Restart this window",
        ));
    }
    Ok(())
}

fn lock(exe: &Path) -> io::Result<File> {
    // Linux x86-64 O_NOFOLLOW | O_NONBLOCK. Never truncate or unlink this file.
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(0o400000 | 0o4000)
        .open(exe.with_added_extension("update-lock"))?;
    let m = file.metadata()?;
    if !m.is_file() || m.mode() & 0o077 != 0 || m.nlink() != 1 {
        return Err(io::Error::other("unsafe update lock"));
    }
    file.try_lock()
        .map_err(|_| io::Error::other("another MAX update is in progress"))?;
    Ok(file)
}

fn remove_regular(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(io::Error::other("unsafe update file")),
    }
}

fn safe_directory_mode(mode: u32) -> bool {
    mode & 0o022 == 0
}

pub(super) fn install_at(
    endpoints: &Endpoints,
    release: &Release,
    reopen: Option<&Path>,
    progress: &dyn Fn(Progress),
) -> Result<(), String> {
    if endpoints.key.is_empty() || release.version <= Version::current() {
        return Err("MAX cannot verify a newer release.".into());
    }
    let install = || -> io::Result<()> {
        let path = current_exe()?;
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("unknown installation directory"))?;
        let roots = protected_roots(reopen)?;
        check_location(parent, &roots)?;
        // Pin the directory across the download. All siblings and both renames
        // use this descriptor even if an ancestor is replaced by a symlink.
        let dir = File::open(parent)?;
        let metadata = dir.metadata()?;
        let process = fs::metadata("/proc/self")?;
        if metadata.uid() != process.uid() || !safe_directory_mode(metadata.mode()) {
            return Err(io::Error::other(
                "move MAX to a directory you own with permissions 0755 or 0700",
            ));
        }
        let pinned = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
        check_location(&pinned, &roots)?;
        let exe = pinned.join(path.file_name().expect("path has a parent"));
        let running = fs::metadata("/proc/self/exe")?;
        require_current(&exe, &running)?;
        let _lock = lock(&exe)?;
        require_current(&exe, &running)?;
        let stage = exe.with_added_extension("update-new");
        let staged = stage_verified(&stage, |file| {
            fetch_verified(endpoints, release, file, progress).map_err(io::Error::other)?;
            progress(Progress::PreparingRestart);
            Ok(())
        })?;
        let result = (|| {
            check_location(&pinned, &protected_roots(reopen)?)?;
            progress(Progress::Updating);
            swap(&exe, &running, &staged, reopen)
        })();
        if result.is_err() {
            remove_stage(&stage, &staged);
        }
        result
    };
    install().map_err(|e| format!("MAX could not install the update: {e}"))
}

pub(super) fn stage_verified(
    stage: &Path,
    download: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<Metadata> {
    remove_regular(stage)?;
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(stage)?;
    let staged = file.metadata()?;
    let result = (|| {
        download(file.try_clone()?)?;
        file.set_permissions(Permissions::from_mode(0o755))?;
        file.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        remove_stage(stage, &staged);
    }
    result.map(|()| staged)
}

fn remove_stage(stage: &Path, staged: &Metadata) {
    if fs::symlink_metadata(stage).is_ok_and(|m| same(&m, staged)) {
        let _ = fs::remove_file(stage);
    }
}

fn swap(
    exe: &Path,
    running: &Metadata,
    staged: &Metadata,
    reopen: Option<&Path>,
) -> io::Result<()> {
    let stage = exe.with_added_extension("update-new");
    let old = exe.with_added_extension("update-old");
    require_current(exe, running)?;
    if !staged.is_file() || !same(&fs::symlink_metadata(&stage)?, staged) {
        return Err(io::Error::other("the verified download was replaced"));
    }
    remove_regular(&old)?;
    fs::hard_link(exe, &old)?;
    fs::rename(stage, exe)?;
    if let Err(error) = restart(exe, reopen) {
        require_current(&old, running)?;
        require_current(exe, staged)?;
        fs::rename(&old, exe).map_err(|e| {
            io::Error::other(format!(
                "rollback failed ({e}). Restore the .update-old file"
            ))
        })?;
        return Err(io::Error::other(format!(
            "the new version failed to start ({error}). The previous version was restored"
        )));
    }
    let _ = fs::remove_file(old);
    Ok(())
}

fn restart(exe: &Path, reopen: Option<&Path>) -> io::Result<()> {
    let mut child = Command::new(exe)
        .arg("--updated")
        .args(reopen)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut pipe = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = [0; STARTED.len()];
        if pipe.read_exact(&mut buf).is_ok() && buf == STARTED {
            let _ = tx.send(());
        }
    });
    if rx.recv_timeout(Duration::from_secs(30)).is_ok() {
        return Ok(());
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(io::Error::other("no first-frame confirmation"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn with_install(test: impl FnOnce(&Path)) {
        let dir = env::temp_dir().join(format!(
            "max-swap-{}-{}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let exe = dir.join("max");
        fs::write(&exe, b"original").unwrap();
        test(&exe);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn directory_write_permissions() {
        assert!(safe_directory_mode(0o755));
        assert!(safe_directory_mode(0o700));
        assert!(!safe_directory_mode(0o775));
        assert!(!safe_directory_mode(0o757));
        assert!(!safe_directory_mode(0o777));
    }

    #[test]
    fn linked_worktree_outside_reopened_project_is_protected() {
        // Isolate PATH and the workspace list from the other tests.
        if let Some(dir) = env::var_os("MAX_TEST_WORKTREES").map(PathBuf::from) {
            let main = dir.join("main");
            let linked = dir.join("linked");
            let roots = protected_roots(Some(&main)).unwrap();
            assert!(check_location(&linked, &roots).is_err());
            assert!(check_location(&dir, &roots).is_ok());
            let list = dir.join("config/max/workspaces.txt");
            File::create_new(list)
                .unwrap()
                .write_all(main.as_os_str().as_encoded_bytes())
                .unwrap();
            assert!(check_location(&linked, &protected_roots(None).unwrap()).is_err());
            return;
        }
        with_install(|exe| {
            let dir = exe.parent().unwrap();
            for name in ["main", "linked", "config", "config/max"] {
                fs::create_dir(dir.join(name)).unwrap();
            }
            let git = dir.join("git");
            fs::write(
                &git,
                r#"#!/bin/sh
printf 'worktree %s\0worktree %s/linked\0' "$PWD" "$MAX_TEST_WORKTREES"
"#,
            )
            .unwrap();
            fs::set_permissions(git, Permissions::from_mode(0o700)).unwrap();
            let status = Command::new(env::current_exe().unwrap())
                .arg("--exact")
                .arg(std::thread::current().name().unwrap())
                .env("MAX_TEST_WORKTREES", dir)
                .env("PATH", dir)
                .env("XDG_CONFIG_HOME", dir.join("config"))
                .status()
                .unwrap();
            assert!(status.success());
        });
    }

    #[test]
    fn staging_only_makes_verified_downloads_executable() {
        with_install(|exe| {
            let stage = exe.with_added_extension("update-new");
            let failed = stage_verified(&stage, |mut file| {
                file.write_all(b"partial")?;
                Err(io::Error::other("download interrupted"))
            });
            assert!(failed.is_err());
            assert!(!stage.exists());

            let staged = stage_verified(&stage, |mut file| {
                assert_eq!(file.metadata()?.mode() & 0o777, 0o600);
                file.write_all(b"verified")
            })
            .unwrap();
            let ready = stage.metadata().unwrap();
            assert!(same(&staged, &ready));
            assert_eq!(ready.mode() & 0o777, 0o755);
            assert_eq!(fs::read(stage).unwrap(), b"verified");
            assert_eq!(fs::read(exe).unwrap(), b"original");
        });
    }

    #[test]
    fn lock_is_exclusive_persistent_and_rejects_links() {
        with_install(|exe| {
            let held = lock(exe).unwrap();
            let first = held.metadata().unwrap();
            assert_eq!(first.mode() & 0o777, 0o600);
            assert!(lock(exe).is_err());
            drop(held);
            // A fork in another test can briefly retain the lock descriptor.
            let mut reacquired = lock(exe);
            for _ in 0..3 {
                if reacquired.is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
                reacquired = lock(exe);
            }
            assert!(same(&first, &reacquired.unwrap().metadata().unwrap()));
            let other = exe.with_file_name("other");
            symlink(exe, other.with_added_extension("update-lock")).unwrap();
            assert!(lock(&other).is_err());
        });
    }

    #[test]
    fn stale_window_cannot_replace_or_remove_rollback() {
        with_install(|exe| {
            let old = exe.with_added_extension("update-old");
            fs::rename(exe, &old).unwrap();
            let stale = old.metadata().unwrap();
            fs::write(exe, b"newer").unwrap();
            let stage = exe.with_added_extension("update-new");
            fs::write(&stage, b"downgrade").unwrap();
            let _held = lock(exe).unwrap();
            assert!(swap(exe, &stale, &stage.metadata().unwrap(), None).is_err());
            assert_eq!(fs::read(exe).unwrap(), b"newer");
            assert_eq!(fs::read(old).unwrap(), b"original");
        });
    }

    #[test]
    fn swap_keeps_old_inode_until_confirmation() {
        with_install(|exe| {
            let stage = exe.with_added_extension("update-new");
            fs::write(&stage, b"#!/bin/sh\n[ \"$1\" = --updated ] && [ \"$2\" = /test ] && [ \"$(cat \"$0.update-old\")\" = original ] && echo max-update-started\n").unwrap();
            fs::set_permissions(&stage, Permissions::from_mode(0o700)).unwrap();
            let original = exe.metadata().unwrap();
            let staged = stage.metadata().unwrap();
            // A concurrent fork can briefly inherit the script's writable descriptor.
            // Rollback consumes the stage, so keep a link for a bounded retry.
            let script = exe.with_file_name("script");
            fs::hard_link(&stage, &script).unwrap();
            for attempt in 0..3 {
                match swap(exe, &original, &staged, Some(Path::new("/test"))) {
                    Ok(()) => break,
                    Err(e) if attempt < 2 && e.to_string().contains("(os error 26)") => {
                        assert!(same(&exe.metadata().unwrap(), &original));
                        thread::sleep(Duration::from_millis(20));
                        fs::hard_link(&script, &stage).unwrap();
                    }
                    Err(e) => panic!("swap failed: {e}"),
                }
            }
            assert!(same(&exe.metadata().unwrap(), &staged));
            assert!(!exe.with_added_extension("update-old").exists());
        });
    }

    #[test]
    fn rollback_restores_inode_on_failed_spawn_or_missing_confirmation() {
        with_install(|exe| {
            let original = exe.metadata().unwrap();
            let stage = exe.with_added_extension("update-new");
            for script in ["#!/missing/interpreter\n", "#!/bin/sh\nexit 1\n"] {
                fs::write(&stage, script).unwrap();
                fs::set_permissions(&stage, Permissions::from_mode(0o700)).unwrap();
                assert!(swap(exe, &original, &stage.metadata().unwrap(), None).is_err());
                assert!(same(&original, &exe.metadata().unwrap()));
                assert!(!stage.exists());
            }
        });
    }

    #[test]
    fn reject_redirected_update_files_and_protected_paths() {
        with_install(|exe| {
            let dir = exe.parent().unwrap();
            let alias = dir.join("alias");
            symlink(dir, &alias).unwrap();
            assert!(check_location(&alias, &[dir.to_owned()]).is_err());
            assert!(check_location(dir, &[alias]).is_err());
            assert!(check_location(dir, &[dir.to_owned()]).is_err());
            assert!(check_location(dir, &[dir.join("missing")]).is_ok());
            for suffix in ["update-new", "update-old"] {
                let link = exe.with_added_extension(suffix);
                symlink(exe, &link).unwrap();
                assert!(remove_regular(&link).is_err());
                assert!(link.is_symlink());
            }
            assert_eq!(fs::read(exe).unwrap(), b"original");
        });
    }
}
