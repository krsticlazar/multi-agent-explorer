use crate::{
    claude::{LiveRecord, path_components, path_within},
    model::ProcState,
};
use std::{
    collections::{HashMap, HashSet},
    env,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Default)]
pub struct Tracking {
    // Exact matches only. A later activity change invalidates an old exit.
    matched: HashMap<String, (u32, Option<SystemTime>)>,
}

#[derive(Default)]
pub struct Processes {
    system: Option<System>,
    #[cfg(target_os = "linux")]
    pid_domain: Option<String>,
    #[cfg(test)]
    synthetic_sampled: bool,
    pids: HashMap<String, u32>,
    /// `--thread-source` values of `codex exec` runs with their start in Unix seconds and PID.
    labels: Vec<(String, u64, u32)>,
    pub unreadable_exec_cwd: bool,
    /// Working folders and plain resume names of terminals without an exact thread id.
    pub interactive_cwds: Vec<(PathBuf, Option<String>)>,
}

impl Processes {
    #[cfg(test)]
    pub(crate) fn synthetic(
        sampled: bool,
        interactive_cwds: Vec<(PathBuf, Option<String>)>,
    ) -> Self {
        Self {
            synthetic_sampled: sampled,
            interactive_cwds,
            ..Self::default()
        }
    }

    pub fn refresh(project_root: &Path) -> Self {
        let Ok(mut system) = System::new() else {
            return Self::default();
        };
        // sysinfo exposes name, start time and parent in its basic enumeration.
        // Command lines and cwd require a separate, PID-filtered refresh.
        let basic = ProcessRefreshKind::nothing().without_tasks();
        if system.refresh_processes_specifics(ProcessesToUpdate::All, true, basic) == 0 {
            return Self::default();
        }
        let targets: Vec<_> = system
            .processes()
            .values()
            .filter(|process| agent_process(process.name()))
            .map(|process| process.pid())
            .collect();
        let details = basic
            .with_cmd(UpdateKind::Always)
            .with_cwd(UpdateKind::Always);
        #[cfg(target_os = "linux")]
        let details = details.with_exe(UpdateKind::Always);
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&targets), false, details);

        let mut snapshot = Self::default();
        #[cfg(target_os = "linux")]
        {
            snapshot.pid_domain = crate::platform::pid_domain();
        }
        let tasks_root = project_root.join(".runtime/tasks");
        #[cfg(not(target_os = "linux"))]
        let tasks_root = normalize(&tasks_root);
        for process in targets.into_iter().filter_map(|pid| system.process(pid)) {
            let pid = process.pid().as_u32();
            let args = process.cmd();
            let cwd = process.cwd();
            #[cfg(target_os = "linux")]
            match linux_codex_run(process.name(), process.exe(), args) {
                Some(CodexRun::Exec(at)) => {
                    snapshot.add_label(args, process.start_time(), pid);
                    snapshot.record_exec(pid, &args[at + 1..], cwd, &tasks_root);
                }
                Some(CodexRun::Terminal) => snapshot.add_terminal(pid, args, cwd),
                None => {}
            }
            #[cfg(not(target_os = "linux"))]
            if agent_process(process.name()) {
                if interactive_codex(process.name(), args) {
                    snapshot.add_terminal(pid, args, cwd);
                } else {
                    snapshot.add_label(args, process.start_time(), pid);
                    snapshot.add_exec(pid, args, cwd, &tasks_root);
                }
            }
        }
        snapshot.system = Some(system);
        snapshot
    }

    fn add_terminal(&mut self, pid: u32, args: &[OsString], cwd: Option<&Path>) {
        // `codex resume <id>` names its thread; only id-less terminals need cwd matching.
        if let Some(id) = resume_id(args) {
            self.pids.insert(id, pid);
        } else if let Some(cwd) = cwd {
            self.interactive_cwds
                .push((cwd.to_path_buf(), resume_name(args)));
        }
    }

    fn add_label(&mut self, args: &[OsString], start: u64, pid: u32) {
        let mut args = args.iter().filter_map(|arg| arg.to_str());
        while let Some(arg) = args.next().filter(|arg| *arg != "--") {
            let value = match arg.strip_prefix("--thread-source") {
                Some("") => args.next(),
                Some(value) => value.strip_prefix('='),
                None => continue,
            };
            self.labels
                .extend(value.map(|value| (value.to_owned(), start, pid)));
        }
    }

    /// The process of a labeled run. Codex writes the session start just after the process
    /// starts, which tells a retry with the same label from the earlier run.
    pub fn labeled(&self, label: &str, start: Option<SystemTime>) -> Option<u32> {
        let start = start?.duration_since(UNIX_EPOCH).ok()?.as_secs();
        self.labels
            .iter()
            .find(|(value, at, _)| value == label && at.abs_diff(start) <= 30)
            .map(|&(.., pid)| pid)
    }

    #[cfg(any(test, not(target_os = "linux")))]
    fn add_exec(&mut self, pid: u32, args: &[OsString], cwd: Option<&Path>, tasks_root: &Path) {
        // Skip the program itself; the arguments of interest follow `exec` or its alias `e`.
        let Some(exec) = args.iter().enumerate().skip(1).position(|(at, arg)| {
            arg == "exec"
                // A lone `e` counts only after `codex`: `node` and `claude` arguments come here too.
                || arg == "e"
                    && args[..at].iter().any(|arg| {
                        let stem = Path::new(arg).file_stem();
                        stem.is_some_and(|stem| stem.eq_ignore_ascii_case("codex"))
                    })
        }) else {
            return;
        };
        self.record_exec(pid, &args[exec + 2..], cwd, tasks_root);
    }

    fn record_exec(&mut self, pid: u32, args: &[OsString], cwd: Option<&Path>, tasks_root: &Path) {
        if let Some(id) = resume_id(args) {
            self.pids.insert(id, pid);
        }
        let Some(cwd) = cwd else {
            self.unreadable_exec_cwd = true;
            return;
        };
        for pair in args.windows(2).take_while(|pair| pair[0] != "--") {
            if pair[0] == "-o"
                && let Some(id) = output_task(cwd, Path::new(&pair[1]), tasks_root)
            {
                self.pids.insert(id, pid);
            }
        }
    }

    pub fn claude_state(
        &self,
        records: &[&LiveRecord],
        parent_listed: bool,
        transcript_modified: Option<SystemTime>,
        wall: SystemTime,
    ) -> ProcState {
        // Without a PID record, only a transcript older than a minute and absent
        // from the live registry (including its parent) is evidence of death.
        if records.is_empty() {
            return if !parent_listed && older_than_one_minute(transcript_modified, wall) {
                ProcState::Dead
            } else {
                ProcState::Unknown
            };
        }

        let Some(system) = &self.system else {
            return ProcState::Unknown;
        };
        claude_records_state(
            records,
            #[cfg(target_os = "linux")]
            self.pid_domain.as_deref(),
            |record| {
                let process = system.process(Pid::from_u32(record.pid))?;
                #[cfg(target_os = "linux")]
                if process.status() == sysinfo::ProcessStatus::Zombie {
                    return Some(ProcState::Dead);
                }
                #[cfg(target_os = "linux")]
                let ticks = match record
                    .pid_domain
                    .as_ref()
                    .zip(record.proc_start.as_ref())
                    .and_then(|_| crate::platform::start_ticks(record.pid))
                {
                    Some(crate::platform::ProcessStart::Zombie) => return Some(ProcState::Dead),
                    Some(crate::platform::ProcessStart::Ticks(ticks)) => Some(ticks),
                    None => None,
                };
                Some(claude_start_state(
                    record,
                    process.start_time(),
                    #[cfg(target_os = "linux")]
                    ticks,
                ))
            },
        )
    }

    /// True when the process list was read, so a missing process means something.
    pub fn sampled(&self) -> bool {
        #[cfg(test)]
        if self.synthetic_sampled {
            return true;
        }
        self.system.is_some()
    }

    pub fn codex_state(
        &self,
        tracking: &mut Tracking,
        id: &str,
        task: Option<&str>,
        labeled: Option<u32>,
        activity: Option<SystemTime>,
    ) -> ProcState {
        if let Some(pid) = self
            .pids
            .get(id)
            .or_else(|| task.and_then(|key| self.pids.get(key)))
            .copied()
            .or(labeled)
        {
            tracking.matched.insert(id.to_owned(), (pid, activity));
            return ProcState::Alive;
        }
        let (Some(system), Some(&(pid, previous))) = (&self.system, tracking.matched.get(id))
        else {
            return ProcState::Unknown;
        };
        if system.process(Pid::from_u32(pid)).is_some() {
            return ProcState::Unknown;
        }
        if previous != activity {
            tracking.matched.remove(id);
            return ProcState::Unknown;
        }
        ProcState::Dead
    }
}

fn claude_records_state(
    records: &[&LiveRecord],
    #[cfg(target_os = "linux")] pid_domain: Option<&str>,
    mut find: impl FnMut(&LiveRecord) -> Option<ProcState>,
) -> ProcState {
    let mut state = ProcState::Dead;
    for record in records {
        #[cfg(target_os = "linux")]
        if record.pid_domain.is_some() && record.pid_domain.as_deref() != pid_domain {
            state = ProcState::Unknown;
            continue;
        }
        match find(record) {
            Some(ProcState::Alive) => return ProcState::Alive,
            Some(ProcState::Unknown) => state = ProcState::Unknown,
            Some(ProcState::Dead) | None => {}
        }
    }
    state
}

fn claude_start_state(
    record: &LiveRecord,
    process_seconds: u64,
    #[cfg(target_os = "linux")] ticks: Option<u64>,
) -> ProcState {
    #[cfg(target_os = "linux")]
    if let Some(state) = crate::platform::process_start(record, ticks) {
        return state;
    }
    if process_seconds == 0 {
        return ProcState::Unknown;
    }
    #[cfg(not(target_os = "linux"))]
    if let Some(state) = crate::platform::process_start(record, process_seconds) {
        return state;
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

fn older_than_one_minute(modified: Option<SystemTime>, wall: SystemTime) -> bool {
    modified
        .and_then(|time| wall.duration_since(time).ok())
        .is_some_and(|age| age > Duration::from_secs(60))
}

#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
enum CodexRun {
    Terminal,
    Exec(usize),
}

#[cfg(target_os = "linux")]
fn linux_codex_run(name: &OsStr, exe: Option<&Path>, args: &[OsString]) -> Option<CodexRun> {
    if !agent_process(name) || !crate::platform::codex_cli(exe, args) {
        return None;
    }
    match codex_command(args.split(|arg| arg == "--").next().unwrap_or_default()) {
        Some((at, "exec" | "e")) => Some(CodexRun::Exec(at)),
        Some((_, command)) if NONINTERACTIVE.contains(&command) => None,
        _ => Some(CodexRun::Terminal),
    }
}

/// The native `codex` binary running the terminal UI. The npm `node` wrapper is skipped so one
/// session counts once, and server or exec subcommands are not terminal sessions.
#[cfg(any(test, not(target_os = "linux")))]
fn interactive_codex(name: &OsStr, args: &[OsString]) -> bool {
    !args.is_empty()
        && name
            .to_str()
            .is_some_and(|name| matches!(name.to_ascii_lowercase().as_str(), "codex" | "codex.exe"))
        && !codex_command(args).is_some_and(|(_, arg)| NONINTERACTIVE.contains(&arg))
}

fn codex_command(args: &[OsString]) -> Option<(usize, &str)> {
    // A command word after `resume` or `fork` is a name or a prompt.
    args.windows(2)
        .enumerate()
        .filter(|(_, pair)| {
            !pair[0]
                .to_str()
                .is_some_and(|flag| VALUE_FLAGS.contains(&flag))
        })
        .filter_map(|(at, pair)| Some((at + 1, pair[1].to_str()?)))
        .find(|(_, arg)| matches!(*arg, "resume" | "fork") || NONINTERACTIVE.contains(arg))
}

/// `codex --help` 0.179.0; `mcp-server` is from older releases.
const NONINTERACTIVE: &[&str] = &[
    "exec",
    "e",
    "review",
    "login",
    "logout",
    "mcp",
    "mcp-server",
    "plugin",
    "app-server",
    "remote-control",
    "app",
    "completion",
    "update",
    "doctor",
    "sandbox",
    "debug",
    "queue",
    "archive",
    "delete",
    "migrate-rollouts",
    "migrate-nfs-db",
    "unarchive",
    "exec-server",
    "features",
    "help",
];

/// Options whose next argument is a value, so it is never a command word.
const VALUE_FLAGS: &[&str] = &[
    "-c",
    "--config",
    "--enable",
    "--disable",
    "--remote",
    "--remote-auth-token-env",
    "--env",
    "-i",
    "--image",
    "-m",
    "--model",
    "--local-provider",
    "-p",
    "--profile",
    "-s",
    "--sandbox",
    "-C",
    "--cd",
    "--add-dir",
    "-a",
    "--ask-for-approval",
];

/// The thread id after a `resume` argument, lowercased. `codex fork <id>` is left out on purpose:
/// it starts a new thread, so the id names only the source.
fn resume_id(args: &[OsString]) -> Option<String> {
    args.iter()
        .skip_while(|arg| *arg != "resume")
        .skip(1)
        .filter_map(|arg| arg.to_str())
        .find(|arg| thread_id(arg))
        .map(str::to_ascii_lowercase)
}

fn resume_name(args: &[OsString]) -> Option<String> {
    let [_, resume, name] = args else { return None };
    let name = name.to_str()?;
    (resume == "resume" && !name.trim().is_empty() && !name.starts_with('-') && !thread_id(name))
        .then(|| name.to_owned())
}

fn agent_process(name: &OsStr) -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::platform::codex_name(name)
    }
    #[cfg(not(target_os = "linux"))]
    name.to_str().is_some_and(|name| {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "claude" | "codex" | "node" | "claude.exe" | "codex.exe" | "node.exe"
        )
    })
}

pub fn thread_id(arg: &str) -> bool {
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
    #[cfg(target_os = "linux")]
    let logical_tasks = normalize(tasks_root);
    #[cfg(target_os = "linux")]
    let canonical_tasks;
    #[cfg(target_os = "linux")]
    let tasks_root = if path_within(path.to_str()?, &logical_tasks) {
        &logical_tasks
    } else {
        canonical_tasks = tasks_root
            .parent()?
            .parent()?
            .canonicalize()
            .ok()?
            .join(".runtime/tasks");
        &canonical_tasks
    };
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
    path_components(joined).into_iter().collect()
}

pub fn worktree_roots(project_root: &Path) -> HashSet<PathBuf> {
    // Resolve git from PATH ourselves: Windows would otherwise look next to max.exe first.
    let git = env::var_os("PATH").and_then(|paths| {
        env::split_paths(&paths)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(format!("git{}", env::consts::EXE_SUFFIX)))
            .find(|path| path.is_file())
    });
    let Some(git) = git else {
        return worktree_list(project_root, "");
    };
    let mut command = Command::new(git);
    command
        .args(["worktree", "list", "--porcelain", "-z"])
        .current_dir(project_root);
    crate::platform::configure_git(&mut command);
    let list = command
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok());
    worktree_list(project_root, list.as_deref().unwrap_or_default())
}

/// Trusts git's worktree list only when the project folder is one of its worktrees,
/// so a subfolder of a larger repo never pulls in the rest of that repo.
fn worktree_list(project_root: &Path, list: &str) -> HashSet<PathBuf> {
    let worktrees: HashSet<PathBuf> = list
        .split('\0')
        .filter_map(|field| Some(PathBuf::from(field.strip_prefix("worktree ")?)))
        .filter(|path| path.is_absolute())
        .collect();
    #[cfg(target_os = "linux")]
    let worktrees: HashSet<_> = worktrees
        .iter()
        .filter_map(|path| path.canonicalize().ok())
        .chain(worktrees.iter().cloned())
        .collect();
    let same = |path: &Path, root: &Path| {
        path.to_str().is_some_and(|path| path_within(path, root))
            && root.to_str().is_some_and(|root| path_within(root, path))
    };
    let mut roots = HashSet::from([project_root.to_path_buf()]);
    #[cfg(target_os = "linux")]
    roots.extend(project_root.canonicalize());
    if worktrees
        .iter()
        .any(|path| roots.iter().any(|root| same(path, root)))
    {
        roots.extend(worktrees);
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_terminal_codex_counts_as_interactive() {
        assert!(!interactive_codex(OsStr::new("codex"), &[]));
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(interactive_codex(
            OsStr::new("codex.exe"),
            &args(&["codex.exe"])
        ));
        assert!(interactive_codex(
            OsStr::new("codex"),
            &args(&["codex", "resume"])
        ));
        for name in ["exec", "app-server", "exec-server", "mcp-server", "mcp"] {
            assert!(interactive_codex(
                OsStr::new("codex"),
                &args(&["codex", "resume", name])
            ));
            assert!(!interactive_codex(
                OsStr::new("codex"),
                &args(&["codex", name, "other"])
            ));
            assert!(!interactive_codex(
                OsStr::new("node"),
                &args(&["codex", "resume", name])
            ));
        }
        assert!(!interactive_codex(
            OsStr::new("node.exe"),
            &args(&["node", "codex.js"])
        ));
        assert!(!interactive_codex(
            OsStr::new("codex.exe"),
            &args(&["codex", "exec", "-"])
        ));
        assert!(!interactive_codex(
            OsStr::new("codex.exe"),
            &args(&["codex", "-c", "x", "app-server"])
        ));
        let codex = |list: &[&str]| interactive_codex(OsStr::new("codex"), &args(list));
        for name in NONINTERACTIVE {
            assert!(!codex(&["codex", name]), "{name}");
            assert!(!codex(&["codex", "-m", "synthetic", name]), "{name}");
            // The same word as an option value or after `resume` or `fork` is not a command.
            assert!(codex(&["codex", "-p", name]), "{name}");
            assert!(codex(&["codex", "resume", "--last", name]), "{name}");
            assert!(codex(&["codex", "fork", "--last", name]), "{name}");
        }
        assert!(!codex(&["codex", "review"]));
        assert!(!codex(&["codex", "e", "-"]));
        assert!(codex(&["codex", "agents"]));
        assert!(codex(&["codex", "please review this"]));
    }

    #[test]
    fn terminal_resume_args_yield_thread_id() {
        let args = |line: &str| line.split(' ').map(OsString::from).collect::<Vec<_>>();
        let id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        assert_eq!(
            resume_id(&args("resume -c x=1 AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA")).as_deref(),
            Some(id)
        );
        assert_eq!(resume_id(&args("resume --last")), None);
        assert_eq!(
            resume_id(&args(&format!("codex resume {id}"))).as_deref(),
            Some(id)
        );
        assert_eq!(resume_id(&args("resume my-session-name")), None);
        assert_eq!(resume_id(&args(&format!("fork {id}"))), None);
        assert_eq!(resume_id(&args(id)), None);
    }

    #[test]
    fn plain_terminal_resume_name_only() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(
            resume_name(&args(&["codex", "resume", "My session"])).as_deref(),
            Some("My session")
        );
        for list in [
            vec!["codex", "resume", "--last"],
            vec!["codex", "resume", "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"],
            vec!["codex", "resume", "name", "--flag"],
            vec!["codex", "-c", "x", "resume", "name"],
            vec!["codex", "fork", "name"],
        ] {
            assert_eq!(resume_name(&args(&list)), None);
        }
    }

    #[test]
    fn only_old_unlisted_claude_transcripts_count_as_dead() {
        let processes = Processes::default();
        let now = SystemTime::now();
        let old = Some(now - Duration::from_secs(61));
        assert_eq!(
            processes.claude_state(&[], false, old, now),
            ProcState::Dead
        );
        assert_eq!(
            processes.claude_state(&[], true, old, now),
            ProcState::Unknown
        );
        assert_eq!(
            processes.claude_state(&[], false, Some(now), now),
            ProcState::Unknown
        );
        assert_eq!(
            processes.claude_state(&[], false, None, now),
            ProcState::Unknown
        );
    }

    #[test]
    fn only_a_tracked_exit_proves_death() {
        let mut p = Processes::default();
        let mut tracking = Tracking::default();
        let old = Some(UNIX_EPOCH);
        let mut state =
            |p: &Processes, time| p.codex_state(&mut tracking, "id", Some("TASK-001"), None, time);
        assert_eq!(state(&p, old), ProcState::Unknown);
        p.pids.insert("TASK-001".into(), 123);
        assert_eq!(state(&p, old), ProcState::Alive);
        p.pids.clear();
        assert_eq!(state(&p, old), ProcState::Unknown);
        p.system = Some(System::new().unwrap());
        let mut session = crate::starter::TaskEntry::default().session();
        session.turn_state = crate::model::TurnState::InProgress;
        session.proc_state = state(&p, old);
        assert_eq!(
            crate::status::display_status(&session),
            crate::model::Status::Interrupted
        );
        assert_eq!(state(&p, Some(SystemTime::now())), ProcState::Unknown);
    }

    #[test]
    fn claude_pid_requires_a_comparable_start_time() {
        let state = |record: &LiveRecord, seconds| {
            claude_start_state(
                record,
                seconds,
                #[cfg(target_os = "linux")]
                None,
            )
        };
        let mut record = synthetic_claude_record();
        assert_eq!(state(&record, 1000), ProcState::Unknown);
        record.started_at = Some(UNIX_EPOCH + Duration::from_millis(1_001_400));
        assert_eq!(state(&record, 1000), ProcState::Alive);
        assert_eq!(state(&record, 1020), ProcState::Dead);
    }

    fn synthetic_claude_record() -> LiveRecord {
        LiveRecord {
            pid: 123,
            proc_start: None,
            #[cfg(target_os = "linux")]
            pid_domain: None,
            session_id: "synthetic".into(),
            cwd: None,
            status: None,
            name: None,
            started_at: None,
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_start_ticks_take_precedence_over_wall_time() {
        let mut record = synthetic_claude_record();
        record.pid_domain = Some("linux:machine:pid:[1]".into());
        record.proc_start = Some("842091".into());
        record.started_at = Some(UNIX_EPOCH + Duration::from_secs(1005));
        let state =
            |record: &LiveRecord, seconds, ticks| claude_start_state(record, seconds, ticks);
        assert_eq!(state(&record, 1020, Some(842091)), ProcState::Alive);
        assert_eq!(state(&record, 0, Some(842091)), ProcState::Alive);
        assert_eq!(state(&record, 1005, Some(842092)), ProcState::Dead);
        assert_eq!(state(&record, 1000, None), ProcState::Alive);
        assert_eq!(state(&record, 999, None), ProcState::Dead);
        record.proc_start = Some("unrecognized".into());
        assert_eq!(state(&record, 1000, Some(842091)), ProcState::Alive);
        record.started_at = None;
        assert_eq!(state(&record, 1000, Some(842091)), ProcState::Unknown);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_local_and_legacy_records_can_consult_the_pid_table() {
        let local_domain = "linux:machine:pid:[1]";
        let mut foreign = synthetic_claude_record();
        foreign.pid_domain = Some("linux:machine:pid:[2]".into());
        let mut local = synthetic_claude_record();
        local.pid_domain = Some(local_domain.into());
        let legacy = synthetic_claude_record();
        for domain in [Some(local_domain), None] {
            assert_eq!(
                claude_records_state(&[&foreign], domain, |_| panic!("foreign PID lookup")),
                ProcState::Unknown
            );
        }
        assert_eq!(
            claude_records_state(&[&local], Some(local_domain), |_| None),
            ProcState::Dead
        );
        assert_eq!(
            claude_records_state(&[&local, &foreign], Some(local_domain), |_| None),
            ProcState::Unknown
        );
        assert_eq!(
            claude_records_state(&[&foreign, &legacy], Some(local_domain), |_| Some(
                ProcState::Alive
            )),
            ProcState::Alive
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_native_linux_cli_and_exec_runs_are_candidates() {
        let classify = |name: &str, exe: Option<&str>, args: &[&str]| {
            let args: Vec<OsString> = args.iter().map(Into::into).collect();
            linux_codex_run(OsStr::new(name), exe.map(Path::new), &args)
        };
        assert_eq!(
            classify("codex", None, &["/vendor/bin/codex", "-p", "exec", "e"]),
            Some(CodexRun::Exec(3))
        );
        assert_eq!(
            classify("codex", None, &["codex", "resume", "exec"]),
            Some(CodexRun::Terminal)
        );
        assert_eq!(
            classify("node", None, &["node", "/npm/bin/codex.js", "exec"]),
            None
        );
        for name in [
            "node",
            "npm exec codex",
            "codex-code-mode",
            "codex-code-mode-host",
            "codex-linux-san",
            "bwrap",
        ] {
            assert_eq!(classify(name, None, &["codex", "exec"]), None, "{name}");
        }
        let bundled = "/usr/lib/chatgpt/resources/codex";
        assert_eq!(classify("codex", Some(bundled), &["codex", "exec"]), None);
        assert_eq!(classify("codex", None, &[bundled, "app-server"]), None);
        for helper in ["codex-linux-sandbox", "codex-code-mode-host"] {
            assert_eq!(classify("codex", None, &[helper, "exec"]), None);
        }
        for server in ["app-server", "exec-server"] {
            assert_eq!(classify("codex", None, &["codex", server, "exec"]), None);
        }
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
        let through = Path::new(".runtime/tasks/TASK-002/../TASK-001/report.md");
        assert_eq!(
            output_task(Path::new("/demo"), through, tasks).as_deref(),
            Some("TASK-001")
        );
        let out = Path::new(".runtime/tasks/TASK-001/../../report.md");
        assert_eq!(output_task(Path::new("/demo"), out, tasks), None);
    }

    #[test]
    fn a_label_finds_the_process_of_its_own_attempt() {
        let args = |list: &[&str]| -> Vec<OsString> { list.iter().map(Into::into).collect() };
        let mut processes = Processes::default();
        processes.add_label(
            &args(&["codex", "exec", "--thread-source", "claude:a:one"]),
            1000,
            1,
        );
        processes.add_label(
            &args(&["codex", "exec", "--thread-source=claude:a:two"]),
            1000,
            2,
        );
        processes.add_label(
            &args(&["codex", "exec", "--thread-source", "claude:a:one"]),
            5000,
            3,
        );
        // Prompt text after `--` is not an option.
        processes.add_label(
            &args(&["codex", "exec", "--", "--thread-source", "x"]),
            1000,
            4,
        );
        let find = |label: &str, start: u64| {
            processes.labeled(label, Some(UNIX_EPOCH + Duration::from_secs(start)))
        };
        assert_eq!(find("claude:a:one", 1002), Some(1));
        assert_eq!(find("claude:a:two", 1002), Some(2));
        assert_eq!(find("claude:a:one", 5003), Some(3));
        assert_eq!(find("claude:a:one", 3000), None);
        assert_eq!(find("x", 1000), None);
        assert_eq!(processes.labeled("claude:a:one", None), None);
    }

    #[test]
    fn exec_arguments_yield_task_and_resume_ids() {
        let tasks = Path::new("/demo/.runtime/tasks");
        let args = |line: &str| line.split(' ').map(OsString::from).collect::<Vec<_>>();
        let mut processes = Processes::default();
        processes.add_exec(
            123,
            &args("node codex.js exec -o .runtime/tasks/TASK-001/report.md -- -o x/TASK-002/r"),
            Some(Path::new("/demo")),
            tasks,
        );
        assert_eq!(
            processes.pids,
            HashMap::from([("TASK-001".to_owned(), 123)])
        );
        assert!(!processes.unreadable_exec_cwd);
        processes.add_exec(
            123,
            &args("codex exec resume AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA"),
            None,
            tasks,
        );
        assert!(
            processes
                .pids
                .contains_key("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa")
        );
        assert!(processes.unreadable_exec_cwd);
        let mut processes = Processes::default();
        processes.add_exec(123, &args("exec -o .runtime/tasks/TASK-001/r"), None, tasks);
        assert!(!processes.unreadable_exec_cwd);
        for line in [
            "codex e resume aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "node npm/codex.js -c x=1 e resume aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        ] {
            let mut processes = Processes::default();
            processes.add_exec(123, &args(line), Some(Path::new("/demo")), tasks);
            assert_eq!(processes.pids.len(), 1, "{line}");
        }
        processes.add_exec(123, &args("node tool.js e"), None, tasks);
        assert!(!processes.unreadable_exec_cwd);
    }

    #[test]
    fn worktrees_count_only_when_the_project_is_one_of_them() {
        let root = std::path::absolute("repo").unwrap();
        let linked = std::path::absolute("repo-linked").unwrap();
        let list = format!(
            "worktree {}\0HEAD x\0\0worktree {}\0HEAD y\0\0",
            root.display(),
            linked.display()
        );
        let both = HashSet::from([root.clone(), linked.clone()]);
        assert_eq!(worktree_list(&root, &list), both);
        assert_eq!(worktree_list(&linked, &list), both);
        // git prints forward slashes on Windows.
        assert!(worktree_list(&root, &list.replace('\\', "/")).len() > 1);
        let child = root.join("app");
        assert_eq!(worktree_list(&child, &list), HashSet::from([child.clone()]));
        assert_eq!(worktree_list(&child, ""), HashSet::from([child]));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn symlinked_project_resolves_for_worktrees_and_worker_output() {
        use std::{fs, os::unix::fs::symlink};

        let dir = env::temp_dir().join(format!("max-worktree-links-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let physical = dir.canonicalize().unwrap().join("project");
        let alias = dir.join("alias");
        let linked = dir.join("worktree");
        fs::create_dir_all(physical.join("sub")).unwrap();
        symlink(&physical, &alias).unwrap();
        let list = format!(
            "worktree {}\0worktree {}\0",
            physical.display(),
            linked.display()
        );
        assert_eq!(
            worktree_list(&alias, &list),
            HashSet::from([alias.clone(), physical.clone(), linked])
        );
        let child = alias.join("sub");
        assert_eq!(
            worktree_list(&child, &list),
            HashSet::from([child, physical.join("sub")])
        );
        let tasks = alias.join(".runtime/tasks");
        let output = Path::new(".runtime/tasks/TASK-001/report.md");
        assert_eq!(
            output_task(&physical, output, &tasks).as_deref(),
            Some("TASK-001")
        );
        assert_eq!(
            output_task(&alias, output, &tasks).as_deref(),
            Some("TASK-001")
        );
        let missing = dir.join("missing");
        symlink(dir.join("absent"), &missing).unwrap();
        assert_eq!(worktree_list(&missing, ""), HashSet::from([missing]));
        fs::remove_dir_all(dir).unwrap();
    }
}
