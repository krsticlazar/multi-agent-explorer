use crate::{
    claude::{self, ClaudeFile, LiveRecord, path_within},
    codex::{self, CodexFile},
    model::{ProcState, Provider, Session, TurnState},
    proc::{Processes, worktree_roots},
    starter::{StarterReader, TaskEntry},
    store::{file_metadata, tail_lines},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    thread,
    time::{Duration, Instant, SystemTime},
};

enum Transcript {
    Claude(ClaudeFile),
    Codex(CodexFile),
}

struct Tail {
    transcript: Transcript,
    first_cwd: Option<String>,
    offset: u64,
    modified: Option<SystemTime>,
}

impl Tail {
    fn new(provider: Provider, path: &Path) -> Self {
        let transcript = match provider {
            Provider::Claude => Transcript::Claude(ClaudeFile::new(path)),
            Provider::Codex => Transcript::Codex(CodexFile::default()),
        };
        Self {
            transcript,
            first_cwd: None,
            offset: 0,
            modified: None,
        }
    }

    fn update(&mut self, home: &Path, path: &Path, roots: &HashSet<PathBuf>) -> Option<Session> {
        if self
            .first_cwd
            .as_deref()
            .is_some_and(|cwd| !matches_root(cwd, roots))
        {
            return None;
        }
        let metadata = file_metadata(home, path)?;
        if metadata.len() < self.offset {
            let provider = match self.transcript {
                Transcript::Claude(_) => Provider::Claude,
                Transcript::Codex(_) => Provider::Codex,
            };
            *self = Self::new(provider, path);
        }
        self.modified = metadata.modified().ok();
        if metadata.len() > self.offset {
            let _ = tail_lines(path, &mut self.offset, |line| {
                let cwd = match &mut self.transcript {
                    Transcript::Claude(file) => {
                        file.feed(line);
                        file.cwd()
                    }
                    Transcript::Codex(file) => {
                        file.feed(line);
                        file.cwd()
                    }
                };
                if self.first_cwd.is_none() {
                    self.first_cwd = cwd.filter(|cwd| !cwd.is_empty()).map(str::to_owned);
                    return self
                        .first_cwd
                        .as_deref()
                        .is_none_or(|cwd| matches_root(cwd, roots));
                }
                true
            });
        }
        self.first_cwd
            .as_deref()
            .filter(|cwd| matches_root(cwd, roots))?;
        match &self.transcript {
            Transcript::Claude(file) => file.session(),
            Transcript::Codex(file) => file.session(),
        }
    }
}

pub struct Scanner {
    project_root: PathBuf,
    roots: HashSet<PathBuf>,
    worktrees_checked: Option<Instant>,
    discovered: Option<Instant>,
    claude_home: Option<PathBuf>,
    codex_home: Option<PathBuf>,
    rollouts: codex::Rollouts,
    files: HashMap<PathBuf, Tail>,
    names: HashMap<String, String>,
    starter: StarterReader,
}

impl Scanner {
    pub fn new(project_root: impl AsRef<Path>) -> Self {
        let project_root = project_root.as_ref();
        Self {
            project_root: std::path::absolute(project_root)
                .unwrap_or_else(|_| project_root.to_owned()),
            roots: HashSet::new(),
            worktrees_checked: None,
            discovered: None,
            claude_home: claude::claude_home(),
            codex_home: codex::codex_home(),
            rollouts: codex::Rollouts::default(),
            files: HashMap::new(),
            names: HashMap::new(),
            starter: StarterReader::default(),
        }
    }

    pub fn tick(&mut self) -> Vec<Session> {
        let now = Instant::now();
        if self
            .worktrees_checked
            .is_none_or(|time| now - time >= Duration::from_secs(60))
        {
            self.roots = worktree_roots(&self.project_root);
            self.worktrees_checked = Some(now);
        }
        let processes = Processes::refresh(&self.project_root);
        let starter = self.starter.read(&self.project_root);
        if self
            .discovered
            .is_none_or(|time| now - time >= Duration::from_secs(10))
        {
            self.discover(&starter.tasks, &processes.resume_ids);
            self.discovered = Some(now);
        }

        let live_records = self
            .claude_home
            .as_deref()
            .map(claude::read_live)
            .unwrap_or_default();
        let mut live: HashMap<&str, Vec<&LiveRecord>> = HashMap::new();
        for record in &live_records {
            live.entry(&record.session_id).or_default().push(record);
        }
        let mut claude = HashMap::new();
        let mut codex = HashMap::new();
        for (path, tail) in &mut self.files {
            let home = match tail.transcript {
                Transcript::Claude(_) => self.claude_home.as_deref(),
                Transcript::Codex(_) => self.codex_home.as_deref(),
            };
            let Some(mut session) = home.and_then(|home| tail.update(home, path, &self.roots))
            else {
                continue;
            };
            session.last_activity = session.last_activity.or(tail.modified);
            match session.provider {
                Provider::Claude => {
                    let id = session.id.clone();
                    let parent_listed = session
                        .parent_id
                        .as_deref()
                        .is_some_and(|id| live.contains_key(id));
                    let records = live.get(id.as_str()).map(Vec::as_slice).unwrap_or_default();
                    session.proc_state =
                        processes.claude_state(records, parent_listed, tail.modified);
                    claude.insert(id, session);
                }
                Provider::Codex => {
                    if let Some(name) = self.names.get(&session.id) {
                        session.name.get_or_insert_with(|| name.clone());
                    }
                    let is_exec = matches!(&tail.transcript, Transcript::Codex(file) if file.kind() == Some("exec"));
                    session.proc_state =
                        processes.codex_state(&session.id, is_exec, session.last_activity);
                    codex.insert(session.id.clone(), session);
                }
            }
        }

        for (id, records) in live {
            let Some(record) = records.iter().copied().find(|record| {
                record
                    .cwd
                    .as_deref()
                    .is_some_and(|cwd| matches_root(cwd, &self.roots))
            }) else {
                continue;
            };
            let session = claude.entry(id.to_owned()).or_insert_with(|| Session {
                provider: Provider::Claude,
                id: id.to_owned(),
                name: None,
                role: None,
                model: None,
                effort: None,
                cwd: record.cwd.clone(),
                git_branch: None,
                parent_id: None,
                task_id: None,
                start: record.started_at,
                last_activity: None,
                tokens: Default::default(),
                proc_state: processes.claude_state(&records, false, None),
                turn_state: TurnState::Unknown,
                task_state: None,
            });
            session.name.clone_from(&record.name);
            if session.proc_state == ProcState::Alive
                && session.turn_state == TurnState::Unknown
                && record.status.as_deref() == Some("idle")
            {
                session.turn_state = TurnState::Done;
            }
        }
        for entry in starter.roles {
            if let Some(session) = entry.session_id.and_then(|id| claude.get_mut(&id)) {
                session.name = Some(entry.name);
                session.role = Some(entry.role);
            }
        }
        inherit_parent_process_state(&mut claude);

        // A terminal `codex` without `resume <id>` shows no thread id, so N such processes in this
        // project mark the N most recently active top-level interactive threads as alive.
        // shortcut: assumes the busiest threads are the open ones; read the thread from the process if that proves wrong
        let open = processes
            .interactive_cwds
            .iter()
            .filter(|cwd| {
                cwd.to_str()
                    .is_some_and(|cwd| matches_root(cwd, &self.roots))
            })
            .count();
        let mut candidates: Vec<_> = codex
            .values_mut()
            .filter(|session| {
                session.parent_id.is_none() && session.proc_state == ProcState::Unknown
            })
            .collect();
        candidates.sort_unstable_by_key(|session| std::cmp::Reverse(session.last_activity));
        for session in candidates.into_iter().take(open) {
            session.proc_state = ProcState::Alive;
        }

        for task in &starter.tasks {
            let session = merge_task(&mut codex, task);
            session.proc_state = worker_state(session.proc_state, &session.id, task, &processes);
        }
        inherit_parent_process_state(&mut codex);

        let mut sessions: Vec<_> = claude.into_values().chain(codex.into_values()).collect();
        sessions.sort_unstable_by(|a, b| (a.provider as u8, &a.id).cmp(&(b.provider as u8, &b.id)));
        sessions
    }

    fn discover(&mut self, tasks: &[TaskEntry], resume_ids: &HashSet<String>) {
        // Rebuild from what discovery sees now, so deleted or aged-out files drop out like on a fresh start.
        let mut old = std::mem::take(&mut self.files);
        if let Some(home) = &self.claude_home {
            for path in claude::transcript_files(home) {
                let tail = old
                    .remove(&path)
                    .unwrap_or_else(|| Tail::new(Provider::Claude, &path));
                self.files.insert(path, tail);
            }
        }
        if let Some(home) = &self.codex_home {
            self.rollouts.discover(home);
            let ids = tasks
                .iter()
                .filter_map(|task| task.thread_id.as_deref())
                .chain(resume_ids.iter().map(String::as_str));
            let historical = ids.filter_map(|id| self.rollouts.find_rollout(id));
            for path in self.rollouts.recent(14).chain(historical) {
                let tail = old
                    .remove(path)
                    .unwrap_or_else(|| Tail::new(Provider::Codex, path));
                self.files.insert(path.clone(), tail);
            }
            self.names = codex::thread_names(home);
        }
    }
}

fn inherit_parent_process_state(sessions: &mut HashMap<String, Session>) {
    let inherited: Vec<_> = sessions
        .values()
        .filter_map(|child| {
            let parent = sessions.get(child.parent_id.as_deref()?)?;
            Some((child.id.clone(), parent.proc_state))
        })
        .collect();
    for (id, state) in inherited {
        sessions
            .get_mut(&id)
            .expect("existing child session")
            .proc_state = state;
    }
}

fn matches_root(cwd: &str, roots: &HashSet<PathBuf>) -> bool {
    roots.iter().any(|root| path_within(cwd, root))
}

fn merge_task<'a>(sessions: &'a mut HashMap<String, Session>, task: &TaskEntry) -> &'a mut Session {
    let fallback = task.session();
    let session = match sessions.entry(fallback.id.clone()) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(entry) => return entry.insert(fallback),
    };
    session.task_id = fallback.task_id;
    if fallback.role.is_some() {
        session.role = fallback.role;
    }
    session.task_state = fallback.task_state;
    if session.model.is_none() {
        session.model = fallback.model;
    }
    if session.effort.is_none() {
        session.effort = fallback.effort;
    }
    if matches!(fallback.turn_state, TurnState::Failed { .. })
        && !matches!(session.turn_state, TurnState::Failed { rate_limited: true })
    {
        session.turn_state = fallback.turn_state;
    }
    if !session.tokens.has_counts() {
        session.tokens = fallback.tokens;
    }
    session
}

fn worker_state(
    current: ProcState,
    id: &str,
    task: &TaskEntry,
    processes: &Processes,
) -> ProcState {
    if current == ProcState::Alive
        || processes.task_ids.contains(&task.task_id)
        || (processes.unreadable_exec_cwd && task.events_grew && task.events_end_nonterminal)
    {
        ProcState::Alive
    } else {
        match processes.codex_state(id, true, None) {
            // An exec whose cwd could not be read may be this worker, still thinking.
            ProcState::Dead if processes.unreadable_exec_cwd && task.events_end_nonterminal => {
                ProcState::Unknown
            }
            state => state,
        }
    }
}

pub fn run(project_root: PathBuf, tx: Sender<Vec<Session>>, interval: Duration) {
    thread::spawn(move || {
        let mut scanner = Scanner::new(project_root);
        loop {
            let start = Instant::now();
            if tx.send(scanner.tick()).is_err() {
                break;
            }
            thread::sleep(interval.saturating_sub(start.elapsed()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

    fn fixture_roots() -> HashSet<PathBuf> {
        HashSet::from([PathBuf::from(r"C:\proj\demo")])
    }

    #[test]
    fn unreadable_exec_cwd_turns_dead_worker_into_unknown() {
        let task = TaskEntry {
            task_id: "TASK-001".into(),
            events_end_nonterminal: true,
            ..Default::default()
        };
        let mut processes = Processes::default();
        let state = |processes: &Processes, task: &TaskEntry| {
            worker_state(ProcState::Unknown, "id", task, processes)
        };
        assert_eq!(state(&processes, &task), ProcState::Dead);
        processes.unreadable_exec_cwd = true;
        assert_eq!(state(&processes, &task), ProcState::Unknown);
        let grew = TaskEntry {
            events_grew: true,
            ..task.clone()
        };
        assert_eq!(state(&processes, &grew), ProcState::Alive);
        let ended = TaskEntry {
            events_end_nonterminal: false,
            ..task
        };
        assert_eq!(state(&processes, &ended), ProcState::Dead);
    }

    #[test]
    fn offset_tailer_resumes_at_the_last_complete_line() {
        let fixture = Path::new(FIXTURES).join("proj/demo/.runtime/tasks/TASK-003/events.jsonl");
        let path = std::env::temp_dir().join(format!("max-tail-{}.jsonl", std::process::id()));
        fs::copy(fixture, &path).unwrap();
        let mut offset = 0;
        let mut rows = Vec::new();
        let mut poll = |rows: &mut Vec<String>| {
            tail_lines(&path, &mut offset, |row| {
                rows.push(row.to_owned());
                true
            })
            .unwrap();
        };
        poll(&mut rows);
        assert_eq!(rows.len(), 1);
        poll(&mut rows);
        assert_eq!(rows.len(), 1);
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"\"}}\n{\"type\":\"turn.completed\"}\n")
            .unwrap();
        drop(file);
        poll(&mut rows);
        fs::remove_file(path).unwrap();
        assert_eq!(rows.len(), 3);
        let completed_half: serde_json::Value = serde_json::from_str(&rows[1]).unwrap();
        assert_eq!(completed_half["type"], "turn.started");
        assert_eq!(rows[2], r#"{"type":"turn.completed"}"#);
    }

    #[test]
    fn discovery_does_not_include_a_lookalike_root() {
        let home = Path::new(FIXTURES).join("home/.claude");
        let path = claude::transcript_files(&home)
            .into_iter()
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("cccccccc")
            })
            .unwrap();
        let roots = fixture_roots();
        let mut tail = Tail::new(Provider::Claude, &path);
        assert!(tail.update(&home, &path, &roots).is_none());
        assert!(tail.first_cwd.is_some());
        let offset = tail.offset;
        assert!(tail.update(&home, &path, &roots).is_none());
        assert_eq!(tail.offset, offset);
    }

    #[test]
    fn starter_metadata_joins_the_codex_rollout_by_thread_id() {
        let fixtures = Path::new(FIXTURES);
        let starter = StarterReader::default().read(&fixtures.join("proj/demo"));
        let task = &starter.tasks[0];
        let id = task.thread_id.as_deref().unwrap();
        let home = fixtures.join("home/.codex");
        let mut rollouts = codex::Rollouts::default();
        rollouts.discover(&home);
        let rollout = rollouts.find_rollout(id).unwrap();
        let session = Tail::new(Provider::Codex, rollout)
            .update(&home, rollout, &fixture_roots())
            .unwrap();
        let mut sessions = HashMap::from([(session.id.clone(), session)]);
        let merged = merge_task(&mut sessions, task);
        assert_eq!(merged.id, id);
        assert_eq!(merged.role.as_deref(), Some("Worker A"));
        assert_eq!(merged.task_id.as_deref(), Some("TASK-001"));
        assert_eq!(merged.task_state, task.task_state);
        let fallback = merge_task(&mut sessions, &starter.tasks[1]);
        assert_eq!(fallback.turn_state, starter.tasks[1].last_line_turn);
    }

    #[test]
    fn subagent_inherits_parent_process_but_retains_its_turn() {
        let parent = Session {
            provider: Provider::Claude,
            id: "parent".into(),
            proc_state: ProcState::Alive,
            turn_state: TurnState::Done,
            ..TaskEntry::default().session()
        };
        let child = Session {
            id: "child".into(),
            parent_id: Some(parent.id.clone()),
            proc_state: ProcState::Dead,
            turn_state: TurnState::InProgress,
            ..parent.clone()
        };
        let mut sessions = HashMap::from([(parent.id.clone(), parent), (child.id.clone(), child)]);
        inherit_parent_process_state(&mut sessions);
        assert_eq!(sessions["child"].proc_state, ProcState::Alive);
        assert_eq!(sessions["child"].turn_state, TurnState::InProgress);
        assert_eq!(sessions["parent"].turn_state, TurnState::Done);
    }

    #[test]
    fn starter_failure_preserves_rate_limit_precedence_and_fills_only_missing_usage() {
        let fixtures = Path::new(FIXTURES);
        let starter = StarterReader::default().read(&fixtures.join("proj/demo"));
        let mut task = starter.tasks[0].clone();
        task.last_line_turn = starter.tasks[1].last_line_turn;
        let id = task.thread_id.as_ref().unwrap();
        let rollout = Session {
            turn_state: TurnState::Done,
            tokens: Default::default(),
            ..task.session()
        };
        let mut sessions = HashMap::from([(id.clone(), rollout)]);
        let merged = merge_task(&mut sessions, &task);
        assert_eq!(merged.turn_state, TurnState::Failed { rate_limited: true });
        assert_eq!(merged.tokens.input, Some(12));

        merged.tokens.input = Some(99);
        task.last_line_turn = TurnState::Failed {
            rate_limited: false,
        };
        let merged = merge_task(&mut sessions, &task);
        assert_eq!(merged.turn_state, TurnState::Failed { rate_limited: true });
        assert_eq!(merged.tokens.input, Some(99));
    }
}
