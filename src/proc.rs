use crate::{
    claude::{LiveRecord, path_within},
    model::ProcState,
};
use std::{
    collections::HashSet,
    ffi::OsStr,
    path::{Component, Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

// Leave recently active interactive threads unresolved when no process can be matched.
const CODEX_INTERACTIVE_TIMEOUT: Duration = Duration::from_secs(3600);

#[derive(Default)]
pub struct Processes {
    system: Option<System>,
    pub resume_ids: HashSet<String>,
    pub task_ids: HashSet<String>,
    pub unreadable_exec_cwd: bool,
}

impl Processes {
    pub fn refresh(project_root: &Path) -> Self {
        let Ok(mut system) = System::new() else {
            return Self::default();
        };
        // sysinfo exposes name, start time and parent in its basic enumeration.
        // Command lines and cwd require a separate, PID-filtered refresh.
        let basic = ProcessRefreshKind::nothing().without_tasks();
        system.refresh_processes_specifics(ProcessesToUpdate::All, true, basic);
        let targets: Vec<_> = system
            .processes()
            .values()
            .filter(|process| agent_process(process.name()))
            .map(|process| process.pid())
            .collect();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&targets),
            true,
            basic
                .with_cmd(UpdateKind::Always)
                .with_cwd(UpdateKind::Always),
        );

        let mut snapshot = Self::default();
        let tasks_root = normalize(&project_root.join(".runtime/tasks"));
        for process in targets.into_iter().filter_map(|pid| system.process(pid)) {
            if !agent_process(process.name()) {
                continue;
            }
            let args = process.cmd();
            let Some(exec) = args.iter().skip(1).position(|arg| arg == "exec") else {
                continue;
            };
            let args = &args[exec + 2..];
            if let Some(id) = args
                .iter()
                .skip_while(|arg| *arg != "resume")
                .skip(1)
                .filter_map(|arg| arg.to_str())
                .find(|arg| thread_id(arg))
            {
                snapshot.resume_ids.insert(id.to_ascii_lowercase());
            }
            let Some(cwd) = process.cwd() else {
                snapshot.unreadable_exec_cwd = true;
                continue;
            };
            for pair in args.windows(2).take_while(|pair| pair[0] != "--") {
                if pair[0] == "-o"
                    && let Some(id) = output_task(cwd, Path::new(&pair[1]), &tasks_root)
                {
                    snapshot.task_ids.insert(id);
                }
            }
        }
        snapshot.system = Some(system);
        snapshot
    }

    pub fn claude_state(
        &self,
        records: &[&LiveRecord],
        parent_listed: bool,
        transcript_modified: Option<SystemTime>,
    ) -> ProcState {
        // Without a PID record, only a transcript older than a minute and absent
        // from the live registry (including its parent) is evidence of death.
        if records.is_empty() {
            return if !parent_listed && older_than_one_minute(transcript_modified) {
                ProcState::Dead
            } else {
                ProcState::Unknown
            };
        }

        let Some(system) = &self.system else {
            return ProcState::Unknown;
        };
        let mut state = ProcState::Dead;
        for record in records {
            if let Some(process) = system.process(Pid::from_u32(record.pid)) {
                match claude_start_state(record, process.start_time()) {
                    ProcState::Alive => return ProcState::Alive,
                    ProcState::Unknown => state = ProcState::Unknown,
                    ProcState::Dead => {}
                }
            }
        }
        state
    }

    pub fn codex_state(
        &self,
        id: &str,
        is_exec: bool,
        last_activity: Option<SystemTime>,
    ) -> ProcState {
        if self.resume_ids.contains(id) {
            ProcState::Alive
        } else if is_exec
            || last_activity
                .and_then(|time| time.elapsed().ok())
                .is_some_and(|age| age > CODEX_INTERACTIVE_TIMEOUT)
        {
            ProcState::Dead
        } else {
            ProcState::Unknown
        }
    }
}

fn claude_start_state(record: &LiveRecord, process_seconds: u64) -> ProcState {
    if process_seconds == 0 {
        return ProcState::Unknown;
    }
    #[cfg(windows)]
    if let Some(start) = filetime_seconds(record.proc_start.as_deref()) {
        return if start.abs_diff(process_seconds) <= 2 {
            ProcState::Alive
        } else {
            ProcState::Dead
        };
    }
    let Some(start) = record
        .started_at
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
    else {
        return ProcState::Unknown;
    };
    if start.abs_diff(Duration::from_secs(process_seconds)) <= Duration::from_secs(5) {
        ProcState::Alive
    } else {
        ProcState::Dead
    }
}

fn older_than_one_minute(modified: Option<SystemTime>) -> bool {
    modified
        .and_then(|time| time.elapsed().ok())
        .is_some_and(|age| age > Duration::from_secs(60))
}

#[cfg(windows)]
fn filetime_seconds(filetime: Option<&str>) -> Option<u64> {
    const UNIX_EPOCH_IN_FILETIME_TICKS: u64 = 116_444_736_000_000_000;
    let ticks: u64 = filetime?.parse().ok()?;
    Some(ticks.checked_sub(UNIX_EPOCH_IN_FILETIME_TICKS)? / 10_000_000)
}

fn agent_process(name: &OsStr) -> bool {
    name.to_str().is_some_and(|name| {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "claude" | "codex" | "node" | "claude.exe" | "codex.exe" | "node.exe"
        )
    })
}

fn thread_id(arg: &str) -> bool {
    arg.len() == 36
        && arg.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn output_task(cwd: &Path, output: &Path, tasks_root: &Path) -> Option<String> {
    if output.as_os_str().is_empty() {
        return None;
    }
    let path = normalize(&cwd.join(output));
    if !path_within(path.to_str()?, tasks_root) {
        return None;
    }
    let mut parts = path.components().skip(tasks_root.components().count());
    let id = parts.next()?.as_os_str().to_str()?;
    let number = id.strip_prefix("TASK-")?;
    (number.len() == 3
        && number.bytes().all(|byte| byte.is_ascii_digit())
        && parts.next().is_some())
    .then(|| id.to_owned())
}

fn normalize(joined: &Path) -> PathBuf {
    let mut path = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::ParentDir => {
                path.pop();
            }
            Component::CurDir => {}
            _ => path.push(part),
        }
    }
    path
}

pub fn worktree_roots(project_root: &Path) -> HashSet<PathBuf> {
    let mut roots = HashSet::from([project_root.to_path_buf()]);
    if let Ok(output) = Command::new("git")
        .args(["worktree", "list", "--porcelain", "-z"])
        .current_dir(project_root)
        .output()
        && output.status.success()
        && let Ok(list) = std::str::from_utf8(&output.stdout)
    {
        roots.extend(list.split('\0').filter_map(|field| {
            let path = Path::new(field.strip_prefix("worktree ")?);
            path.is_absolute().then(|| path.to_path_buf())
        }));
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_unlisted_claude_transcripts_count_as_dead() {
        let processes = Processes::default();
        let now = SystemTime::now();
        let old = Some(now - Duration::from_secs(61));
        assert_eq!(processes.claude_state(&[], false, old), ProcState::Dead);
        assert_eq!(processes.claude_state(&[], true, old), ProcState::Unknown);
        assert_eq!(
            processes.claude_state(&[], false, Some(now)),
            ProcState::Unknown
        );
        assert_eq!(processes.claude_state(&[], false, None), ProcState::Unknown);
    }

    #[test]
    fn unmatched_codex_execs_and_interactive_threads_inactive_over_an_hour_count_as_dead() {
        let mut processes = Processes::default();
        let now = SystemTime::now();
        let recent = Some(now - Duration::from_secs(3590));
        let old = Some(now - Duration::from_secs(3601));
        assert_eq!(processes.codex_state("id", true, None), ProcState::Dead);
        assert_eq!(processes.codex_state("id", true, recent), ProcState::Dead);
        assert_eq!(processes.codex_state("id", false, old), ProcState::Dead);
        assert_eq!(
            processes.codex_state("id", false, recent),
            ProcState::Unknown
        );
        processes.resume_ids.insert("id".into());
        assert_eq!(processes.codex_state("id", true, old), ProcState::Alive);
        assert_eq!(processes.codex_state("id", false, old), ProcState::Alive);
    }

    #[test]
    fn claude_pid_requires_a_comparable_start_time() {
        let mut record = LiveRecord {
            pid: 123,
            proc_start: None,
            session_id: "synthetic".into(),
            cwd: None,
            status: None,
            name: None,
            entrypoint: None,
            started_at: None,
        };
        assert_eq!(claude_start_state(&record, 1000), ProcState::Unknown);
        record.started_at = Some(UNIX_EPOCH + Duration::from_millis(1_001_400));
        assert_eq!(claude_start_state(&record, 1000), ProcState::Alive);
        assert_eq!(claude_start_state(&record, 1020), ProcState::Dead);
    }

    #[test]
    fn task_output_must_be_inside_the_project_task_directory() {
        let tasks = Path::new("/demo/.runtime/tasks");
        let output = Path::new(".runtime/tasks/TASK-001/report.md");
        assert_eq!(
            output_task(Path::new("/demo"), output, tasks).as_deref(),
            Some("TASK-001")
        );
        assert_eq!(output_task(Path::new("/demo-x"), output, tasks), None);
        assert_eq!(
            output_task(Path::new("/demo"), &output.join("../../away"), tasks),
            None
        );
    }
}
