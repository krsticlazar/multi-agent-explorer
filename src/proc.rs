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
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&targets),
            false,
            basic
                .with_cmd(UpdateKind::Always)
                .with_cwd(UpdateKind::Always),
        );

        let mut snapshot = Self::default();
        let tasks_root = normalize(&project_root.join(".runtime/tasks"));
        for process in targets.into_iter().filter_map(|pid| system.process(pid)) {
            if agent_process(process.name()) {
                if interactive_codex(process.name(), process.cmd()) {
                    // `codex resume <id>` names its thread; only id-less terminals need cwd matching.
                    if let Some(id) = resume_id(process.cmd()) {
                        snapshot.pids.insert(id, process.pid().as_u32());
                    } else if let Some(cwd) = process.cwd() {
                        snapshot
                            .interactive_cwds
                            .push((cwd.to_path_buf(), resume_name(process.cmd())));
                    }
                } else {
                    snapshot.add_label(process.cmd(), process.start_time(), process.pid().as_u32());
                    snapshot.add_exec(
                        process.pid().as_u32(),
                        process.cmd(),
                        process.cwd(),
                        &tasks_root,
                    );
                }
            }
        }
        snapshot.system = Some(system);
        snapshot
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
        let args = &args[exec + 2..];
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

fn older_than_one_minute(modified: Option<SystemTime>, wall: SystemTime) -> bool {
    modified
        .and_then(|time| wall.duration_since(time).ok())
        .is_some_and(|age| age > Duration::from_secs(60))
}

#[cfg(windows)]
fn filetime_seconds(filetime: Option<&str>) -> Option<u64> {
    const UNIX_EPOCH_IN_FILETIME_TICKS: u64 = 116_444_736_000_000_000;
    let ticks: u64 = filetime?.parse().ok()?;
    Some(ticks.checked_sub(UNIX_EPOCH_IN_FILETIME_TICKS)? / 10_000_000)
}

/// The native `codex` binary running the terminal UI. The npm `node` wrapper is skipped so one
/// session counts once, and server or exec subcommands are not terminal sessions.
fn interactive_codex(name: &OsStr, args: &[OsString]) -> bool {
    !args.is_empty()
        && name
            .to_str()
            .is_some_and(|name| matches!(name.to_ascii_lowercase().as_str(), "codex" | "codex.exe"))
        // The first command word decides; a word after `resume` or `fork` is a name or a prompt.
        && !args
            .windows(2)
            .filter(|pair| !pair[0].to_str().is_some_and(|flag| VALUE_FLAGS.contains(&flag)))
            .filter_map(|pair| pair[1].to_str())
            .find(|arg| matches!(*arg, "resume" | "fork") || NONINTERACTIVE.contains(arg))
            .is_some_and(|arg| NONINTERACTIVE.contains(&arg))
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
        return HashSet::from([project_root.to_path_buf()]);
    };
    let mut command = Command::new(git);
    command
        .args(["worktree", "list", "--porcelain", "-z"])
        .current_dir(project_root);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: the release exe has no console, so git would flash one.
        command.creation_flags(0x0800_0000);
    }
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
    let same = |path: &Path| {
        path.to_str()
            .is_some_and(|path| path_within(path, project_root))
            && project_root
                .to_str()
                .is_some_and(|root| path_within(root, path))
    };
    let mut roots = HashSet::from([project_root.to_path_buf()]);
    if worktrees.iter().any(|path| same(path)) {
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
        let mut record = LiveRecord {
            pid: 123,
            proc_start: None,
            session_id: "synthetic".into(),
            cwd: None,
            status: None,
            name: None,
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
}
