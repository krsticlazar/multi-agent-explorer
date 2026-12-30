use crate::{
    claude::{self, ClaudeFile, LiveRecord, path_within},
    codex::{self, CodexFile},
    model::{ProcState, Provider, Session, TurnState},
    proc::{Processes, Tracking, worktree_roots},
    starter::{StarterReader, TaskEntry},
    store::{file_metadata, tail_lines},
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

const SILENT_CODEX: Duration = Duration::from_secs(3600);

/// One source per scan. An absent optional store is normal. A failed read
/// must stay visible even if the rest of the directory can be enumerated.
#[derive(Default)]
pub struct Source(std::cell::Cell<bool>);
impl Source {
    pub fn check<T, E>(&self, result: Result<T, E>) -> Option<T> {
        result.map_err(|_| self.0.set(true)).ok()
    }
    pub fn fail(&self) {
        self.0.set(true);
    }
    pub fn failed(&self) -> bool {
        self.0.get()
    }
    pub fn entry(&self, path: &Path) -> Option<fs::Metadata> {
        let meta = crate::store::entry_metadata(path);
        if meta.is_none()
            && !matches!(fs::symlink_metadata(path),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            self.fail();
        }
        meta
    }
    /// Like `entry` for a listed item. Windows delivers its type with the listing, so this
    /// does not open every file; its size and times may lag and must not be used.
    pub fn listed(&self, entry: &fs::DirEntry) -> Option<fs::FileType> {
        let metadata = self.check(entry.metadata())?;
        let kind = crate::store::unlinked(metadata).map(|metadata| metadata.file_type());
        if kind.is_none() {
            self.fail();
        }
        kind
    }
    pub fn directory(&self, path: &Path) -> bool {
        if let Some(meta) = self.entry(path) {
            if meta.is_dir() {
                return true;
            }
            self.fail();
        }
        false
    }
    pub fn entries<'a>(&'a self, path: &Path) -> impl Iterator<Item = fs::DirEntry> + use<'a> {
        self.directory(path)
            .then(|| self.check(fs::read_dir(path)))
            .flatten()
            .into_iter()
            .flatten()
            .filter_map(|entry| self.check(entry))
    }
    pub fn file(&self, root: &Path, path: &Path) -> Option<fs::Metadata> {
        if let Some(meta) = file_metadata(root, path) {
            return Some(meta);
        }
        // Distinguish a removed file from an unreadable one without walking
        // through a rejected link to inspect its descendants.
        let mut current = root.to_owned();
        for part in path.strip_prefix(root).ok()?.components() {
            let std::path::Component::Normal(name) = part else {
                self.fail();
                return None;
            };
            current.push(name);
            self.entry(&current)?;
        }
        self.fail();
        None
    }
}

enum Transcript {
    Claude(ClaudeFile),
    Codex(CodexFile),
}

struct Tail {
    transcript: Transcript,
    first_cwd: Option<String>,
    #[cfg(target_os = "linux")]
    canonical_cwd: Option<PathBuf>,
    continuity: crate::store::Continuity,
    read: Source,
    polled: Option<crate::store::Stamp>,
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
            #[cfg(target_os = "linux")]
            canonical_cwd: None,
            continuity: Default::default(),
            read: Source::default(),
            polled: None,
            offset: 0,
            modified: None,
        }
    }

    fn matches_roots(&self, roots: &HashSet<PathBuf>) -> bool {
        self.first_cwd.as_deref().is_none_or(|cwd| {
            #[cfg(target_os = "linux")]
            if self
                .canonical_cwd
                .as_deref()
                .and_then(Path::to_str)
                .is_some_and(|canonical| matches_root(canonical, roots))
            {
                return true;
            }
            matches_root(cwd, roots)
        })
    }

    #[cfg(target_os = "linux")]
    fn refresh_canonical_cwd(&mut self) {
        self.canonical_cwd = self.first_cwd.as_deref().and_then(canonical_cwd);
    }

    fn update(&mut self, home: &Path, path: &Path, roots: &HashSet<PathBuf>) -> Option<Session> {
        self.read = Source::default();
        let metadata = self.read.file(home, path)?;
        if self.read.check(self.continuity.check(path, &metadata))? {
            let provider = match self.transcript {
                Transcript::Claude(_) => Provider::Claude,
                Transcript::Codex(_) => Provider::Codex,
            };
            let continuity = std::mem::take(&mut self.continuity);
            *self = Self::new(provider, path);
            self.continuity = continuity;
        }
        if !self.matches_roots(roots) {
            return None;
        }
        self.modified = metadata.modified().ok();
        // Retried until it is read: the sidecar can appear after the transcript's last row.
        if let Transcript::Claude(file) = &mut self.transcript {
            file.read_meta(home, path, &self.read);
        }
        if metadata.len() > self.offset && self.polled != self.continuity.stamp {
            let mut offset = self.offset;
            let result = tail_lines(path, &mut offset, |line| {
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
                    #[cfg(target_os = "linux")]
                    self.refresh_canonical_cwd();
                    return self.matches_roots(roots);
                }
                true
            });
            self.offset = offset;
            self.read.check(result)?;
            if self.matches_roots(roots) {
                self.polled = self.continuity.stamp;
            }
        }
        let session = match &self.transcript {
            Transcript::Claude(file) => file.session()?,
            Transcript::Codex(file) => file.session()?,
        };
        match self.first_cwd.as_deref() {
            Some(_) if self.matches_roots(roots) => Some(session),
            None if session.provider == Provider::Claude && session.parent_id.is_some() => {
                Some(session)
            }
            _ => None,
        }
    }
}

pub struct Scanner {
    project_root: PathBuf,
    roots: HashSet<PathBuf>,
    worktrees_checked: Option<Instant>,
    discovered: Option<Instant>,
    others_checked: Option<Instant>,
    claude_home: Option<PathBuf>,
    codex_home: Option<PathBuf>,
    rollouts: codex::Rollouts,
    files: HashMap<PathBuf, Tail>,
    names: codex::Names,
    tracking: Tracking,
    starter: StarterReader,
    claude_read: Source,
    codex_read: Source,
    errors: Vec<&'static str>,
    #[cfg(test)]
    test_inputs: Option<TestInputs>,
}

#[cfg(test)]
struct TestInputs {
    monotonic: Instant,
    wall: SystemTime,
    roots: HashSet<PathBuf>,
    sampled: bool,
    cwds: Vec<(PathBuf, Option<String>)>,
}

impl Scanner {
    pub fn new(project_root: impl AsRef<Path>) -> Self {
        Self::with_homes(project_root, claude::claude_home(), codex::codex_home())
    }

    fn with_homes(
        project_root: impl AsRef<Path>,
        claude_home: Option<PathBuf>,
        codex_home: Option<PathBuf>,
    ) -> Self {
        let project_root = project_root.as_ref();
        Self {
            project_root: std::path::absolute(project_root)
                .unwrap_or_else(|_| project_root.to_owned()),
            roots: HashSet::new(),
            worktrees_checked: None,
            discovered: None,
            others_checked: None,
            claude_home,
            codex_home,
            rollouts: codex::Rollouts::default(),
            files: HashMap::new(),
            names: codex::Names::default(),
            tracking: Tracking::default(),
            starter: StarterReader::default(),
            claude_read: Source::default(),
            codex_read: Source::default(),
            errors: Vec::new(),
            #[cfg(test)]
            test_inputs: None,
        }
    }

    fn wall_now(&self) -> SystemTime {
        #[cfg(test)]
        if let Some(inputs) = &self.test_inputs {
            return inputs.wall;
        }
        SystemTime::now()
    }

    fn monotonic_now(&self) -> Instant {
        #[cfg(test)]
        if let Some(inputs) = &self.test_inputs {
            return inputs.monotonic;
        }
        Instant::now()
    }

    fn refresh_roots(&self) -> HashSet<PathBuf> {
        #[cfg(test)]
        if let Some(inputs) = &self.test_inputs {
            return inputs.roots.clone();
        }
        worktree_roots(&self.project_root)
    }

    fn refresh_processes(&self) -> Processes {
        #[cfg(test)]
        if let Some(inputs) = &self.test_inputs {
            return Processes::synthetic(inputs.sampled, inputs.cwds.clone());
        }
        Processes::refresh(&self.project_root)
    }

    pub fn tick(&mut self) -> Vec<Session> {
        let now = self.monotonic_now();
        if self
            .worktrees_checked
            .is_none_or(|time| now - time >= Duration::from_secs(60))
        {
            self.roots = self.refresh_roots();
            self.worktrees_checked = Some(now);
        }
        let processes = self.refresh_processes();
        self.snapshot(&processes, now)
    }

    fn snapshot(&mut self, processes: &Processes, now: Instant) -> Vec<Session> {
        let wall = self.wall_now();
        self.errors.clear();
        self.claude_read = Source::default();
        self.codex_read = Source::default();
        let starter = self.starter.read(&self.project_root);
        if self
            .discovered
            .is_none_or(|time| now - time >= Duration::from_secs(10))
        {
            self.discover();
            self.discovered = Some(now);
        }

        let live_records = self
            .claude_home
            .as_deref()
            .map(|home| claude::read_live(home, &self.claude_read))
            .unwrap_or_default();
        let mut live: HashMap<&str, Vec<&LiveRecord>> = HashMap::new();
        for record in &live_records {
            live.entry(&record.session_id).or_default().push(record);
        }
        let mut claude = HashMap::new();
        let mut pending = Vec::new();
        let mut codex = HashMap::new();
        let mut cli = HashSet::new();
        let mut exec = HashSet::new();
        let mut labels = HashMap::new();
        let mut attempts = HashMap::new();
        let mut parent_agents = BTreeSet::new();
        // Most files belong to other projects and never change folder, so look at them rarely.
        let others = self
            .others_checked
            .is_none_or(|time| now - time >= Duration::from_secs(60));
        if others {
            self.others_checked = Some(now);
        }
        let updated = update_all(
            &mut self.files,
            others,
            self.claude_home.as_deref(),
            self.codex_home.as_deref(),
            &self.roots,
        );
        for (tail, session) in updated {
            let source = match tail.transcript {
                Transcript::Claude(_) => &self.claude_read,
                Transcript::Codex(_) => &self.codex_read,
            };
            let Some(mut session) = session else {
                if tail.read.failed() {
                    source.fail();
                }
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
                    if session.parent_id.is_none() || !records.is_empty() {
                        session.proc_state =
                            processes.claude_state(records, parent_listed, tail.modified, wall);
                    }
                    if let Transcript::Claude(file) = &tail.transcript
                        && let Some(agent) = file.parent_agent()
                    {
                        // Keyed by the lead too, so only the copy that gets listed is moved.
                        parent_agents.insert((
                            id.clone(),
                            session.parent_id.clone(),
                            agent.to_owned(),
                        ));
                    }
                    if tail.first_cwd.is_none() {
                        pending.push(session);
                        continue;
                    }
                    // A continued session can repeat a subagent; always keep the same copy.
                    let rank = |s: &Session| (s.last_activity, s.parent_id.clone());
                    if claude
                        .get(&id)
                        .is_none_or(|other| rank(other) < rank(&session))
                    {
                        claude.insert(id, session);
                    }
                }
                Provider::Codex => {
                    // Two files can carry one thread; the newer one describes it.
                    if codex
                        .get(&session.id)
                        .is_some_and(|other: &Session| other.last_activity > session.last_activity)
                    {
                        continue;
                    }
                    if let Some(name) = self.names.entries.get(&session.id) {
                        session.name.get_or_insert_with(|| name.clone());
                    }
                    if let Transcript::Codex(file) = &tail.transcript {
                        match file.kind() {
                            Some("cli") => _ = cli.insert(session.id.clone()),
                            Some("exec") => _ = exec.insert(session.id.clone()),
                            _ => {}
                        }
                        if let Some(label) = file.label() {
                            labels.insert(session.id.clone(), label);
                        }
                        attempts.insert(session.id.clone(), &file.attempt);
                    }
                    codex.insert(session.id.clone(), session);
                }
            }
        }

        for (id, records) in live {
            let Some(record) = records.iter().copied().find(|record| {
                record
                    .cwd
                    .as_deref()
                    .is_some_and(|cwd| matches_live_root(cwd, &self.roots))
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
                proc_state: processes.claude_state(&records, false, None, wall),
                turn_state: TurnState::Unknown,
                task_state: None,
            });
            // Claude Code's live name is a /rename or its own current title.
            if record.name.is_some() {
                session.name.clone_from(&record.name);
            }
            // A record left by a dead process must not speak for the session.
            if !matches!(session.turn_state, TurnState::Failed { .. })
                && records.iter().copied().any(|record| {
                    record.status.as_deref() == Some("waiting")
                        && processes.claude_state(&[record], false, None, wall) == ProcState::Alive
                })
            {
                session.turn_state = TurnState::Waiting;
            } else if session.proc_state == ProcState::Alive
                && session.turn_state == TurnState::Unknown
                && record.status.as_deref() == Some("idle")
            {
                session.turn_state = TurnState::Done;
            }
        }
        admit_children(&mut claude, pending);
        for entry in starter.roles {
            if let Some(session) = entry.session_id.and_then(|id| claude.get_mut(&id)) {
                session.name = Some(entry.name);
                session.role = Some(entry.role);
            }
        }
        inherit_parent_process_state(&mut claude);
        // Only now: process checks above find the lead through parent_id.
        nest_agents(&mut claude, parent_agents);

        for task in &starter.tasks {
            let attempt = task
                .thread_id
                .as_ref()
                .and_then(|id| attempts.get(id).copied());
            merge_task(&mut codex, task, attempt);
        }
        for session in codex.values_mut() {
            // `codex exec` runs have no thread name; label them by origin.
            if session.name.is_none() && session.role.is_none() && exec.contains(&session.id) {
                session.name = Some(format!("codex exec {}", session.short_id()));
            }
            let labeled = labels
                .get(&session.id)
                .filter(|_| session.turn_state != TurnState::Done)
                .and_then(|label| processes.labeled(label, session.start));
            session.proc_state = processes.codex_state(
                &mut self.tracking,
                session.row_key(),
                session.task_id.as_deref(),
                labeled,
                session.last_activity,
            );
            // `codex exec` exits after its turn, so a finished run needs no other proof.
            if session.proc_state == ProcState::Unknown
                && session.turn_state == TurnState::Done
                && exec.contains(&session.id)
            {
                session.proc_state = ProcState::Dead;
            }
        }
        for task in &starter.tasks {
            let session = codex
                .get_mut(task.thread_id.as_ref().unwrap_or(&task.task_id))
                .unwrap();
            session.proc_state = worker_state(session.proc_state, task, processes);
        }
        match_terminals(
            &mut codex,
            &cli,
            &processes.interactive_cwds,
            &self.names.entries,
        );
        inherit_parent_process_state(&mut codex);
        expire_silent(&mut codex, processes.sampled(), wall);

        for (name, source) in [
            ("Claude", &self.claude_read),
            ("Codex", &self.codex_read),
            ("Starter", &self.starter.source),
        ] {
            if source.failed() {
                self.errors.push(name);
                self.discovered = None;
            }
        }
        if !processes.sampled() {
            self.errors.push("Processes");
        }
        let mut sessions: Vec<_> = claude.into_values().chain(codex.into_values()).collect();
        sessions.sort_unstable_by(|a, b| {
            (a.provider as u8, a.row_key()).cmp(&(b.provider as u8, b.row_key()))
        });
        sessions
    }

    fn discover(&mut self) {
        // Rebuild from what discovery sees now, so deleted or aged-out files drop out like on a fresh start.
        let mut old = std::mem::take(&mut self.files);
        if let Some(home) = &self.claude_home {
            for path in claude::transcript_files(home, &self.claude_read) {
                let tail = old
                    .remove(&path)
                    .unwrap_or_else(|| Tail::new(Provider::Claude, &path));
                self.files.insert(path, tail);
            }
        }
        if let Some(home) = &self.codex_home {
            self.rollouts.discover(home, &self.codex_read);
            for path in self.rollouts.files() {
                let tail = old
                    .remove(path)
                    .unwrap_or_else(|| Tail::new(Provider::Codex, path));
                self.files.insert(path.clone(), tail);
            }
            self.codex_read
                .check(self.names.refresh(home, &self.codex_read));
            // An incomplete listing is not evidence of deletion. Keep the
            // previous tails until a successful discovery can prune them.
            if self.codex_read.failed() {
                self.files.extend(
                    old.into_iter()
                        .filter(|(_, tail)| matches!(tail.transcript, Transcript::Codex(_))),
                );
            }
        }
    }
}

/// Updates every tail on a few threads: the first look at a big store is mostly decompression.
fn update_all<'a>(
    files: &'a mut HashMap<PathBuf, Tail>,
    others: bool,
    claude_home: Option<&Path>,
    codex_home: Option<&Path>,
    roots: &HashSet<PathBuf>,
) -> Vec<(&'a mut Tail, Option<Session>)> {
    let workers = thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let queue = Mutex::new(
        files
            .iter_mut()
            .filter(|(_, tail)| others || tail.matches_roots(roots)),
    );
    let work = || {
        let mut done = Vec::new();
        loop {
            let Some((path, tail)) = queue.lock().unwrap().next() else {
                return done;
            };
            let home = match tail.transcript {
                Transcript::Claude(_) => claude_home,
                Transcript::Codex(_) => codex_home,
            };
            #[cfg(target_os = "linux")]
            if others {
                tail.refresh_canonical_cwd();
            }
            let session = home.and_then(|home| tail.update(home, path, roots));
            done.push((tail, session));
        }
    };
    thread::scope(|scope| {
        let threads: Vec<_> = (0..workers).map(|_| scope.spawn(work)).collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect()
    })
}

fn admit_children(sessions: &mut HashMap<String, Session>, pending: Vec<Session>) {
    let admitted: Vec<_> = pending
        .into_iter()
        .filter(|s| {
            s.parent_id
                .as_ref()
                .is_some_and(|id| sessions.contains_key(id))
        })
        .collect();
    for child in admitted {
        sessions.entry(child.id.clone()).or_insert(child);
    }
}

fn inherit_parent_process_state(sessions: &mut HashMap<String, Session>) {
    for id in sessions.keys().cloned().collect::<Vec<_>>() {
        let mut at = &sessions[&id];
        let mut seen = HashSet::new();
        while at.proc_state == ProcState::Unknown && seen.insert(&at.id) {
            let Some(parent) = at.parent_id.as_ref().and_then(|p| sessions.get(p)) else {
                break;
            };
            at = parent;
        }
        let state = at.proc_state;
        sessions.get_mut(&id).unwrap().proc_state = state;
    }
}

/// Moves each subagent from its lead to the listed agent of the same lead that started it, never
/// closing a cycle.
fn nest_agents(
    sessions: &mut HashMap<String, Session>,
    parent_agents: BTreeSet<(String, Option<String>, String)>,
) {
    let leads: HashMap<_, _> = sessions
        .iter()
        .map(|(id, session)| (id.clone(), session.parent_id.clone()))
        .collect();
    for (id, lead, agent) in parent_agents {
        let cycle = std::iter::successors(Some(&agent), |at| sessions.get(*at)?.parent_id.as_ref())
            .take(sessions.len() + 1)
            .any(|at| *at == id);
        if !cycle
            && leads.get(&agent) == Some(&lead)
            && let Some(session) = sessions.get_mut(&id)
            && session.parent_id == lead
        {
            session.parent_id = Some(agent);
        }
    }
}

fn matches_root(cwd: &str, roots: &HashSet<PathBuf>) -> bool {
    roots.iter().any(|root| path_within(cwd, root))
}

#[cfg(target_os = "linux")]
fn canonical_cwd(cwd: &str) -> Option<PathBuf> {
    let path = Path::new(cwd);
    if !path.is_absolute() {
        return None;
    }
    path.canonicalize().ok()
}

fn matches_live_root(cwd: &str, roots: &HashSet<PathBuf>) -> bool {
    let matches = matches_root(cwd, roots);
    #[cfg(target_os = "linux")]
    let matches = matches
        || canonical_cwd(cwd)
            .as_deref()
            .and_then(Path::to_str)
            .is_some_and(|canonical| matches_root(canonical, roots));
    matches
}

fn merge_task<'a>(
    sessions: &'a mut HashMap<String, Session>,
    task: &TaskEntry,
    attempt: Option<&codex::Attempt>,
) -> &'a mut Session {
    let fallback = task.session();
    let session = match sessions.entry(fallback.row_key().to_owned()) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(entry) => return entry.insert(fallback),
    };
    session.task_id = fallback.task_id;
    if fallback.role.is_some() {
        session.role = fallback.role;
    }

    if session.model.is_none() {
        session.model = fallback.model;
    }
    if session.effort.is_none() {
        session.effort = fallback.effort;
    }
    let ids = attempt
        .and_then(|a| a.id.as_ref())
        .zip(task.turn_id.as_ref());
    let same = ids.is_some_and(|(a, b)| a == b);
    let different = ids.is_some() && !same;
    let event = task.turn_time.or(task.events_modified);
    let started = attempt.and_then(|a| a.started);
    let updated = attempt.and_then(|a| a.updated).or(session.last_activity);
    // A copied log's mtime alone cannot establish a different attempt as newer.
    let newer = task
        .turn_time
        .or_else(|| (!different).then_some(task.events_modified).flatten())
        .zip(updated)
        .is_some_and(|(t, r)| t > r);
    let stale = !same && (different && !newer || event.zip(started).is_some_and(|(t, r)| t < r));
    if stale {
        session.task_state = None;
        return session;
    }
    session.task_state = fallback.task_state;
    let terminal = matches!(
        fallback.turn_state,
        TurnState::Done | TurnState::Failed { .. }
    );
    let closes = terminal && session.turn_state == TurnState::InProgress && (same || newer);
    let older = task.turn_time.zip(updated).is_some_and(|(t, r)| t < r);
    let same_failure = same
        && matches!(fallback.turn_state, TurnState::Failed { .. })
        && (!older
            || matches!(
                fallback.turn_state,
                TurnState::Failed { rate_limited: true }
            ));
    let keep_limit = same && matches!(session.turn_state, TurnState::Failed { rate_limited: true });
    if !keep_limit
        && (session.turn_state == TurnState::Unknown
            || closes
            || same_failure
            || (newer
                && fallback.turn_state != TurnState::Unknown
                && (!same || terminal)
                && (different || task.turn_time.is_some())))
    {
        session.turn_state = fallback.turn_state;
        session.last_activity = session.last_activity.max(event);
    }
    // Both sources report cumulative totals. Do not mix an earlier rollout
    // snapshot with the current attempt's completion.
    if same
        && terminal
        && attempt.is_some_and(|a| !a.prior_usage && (a.usage_id.is_none() || a.usage_id == a.id))
    {
        let t = &mut session.tokens;
        t.input = t.input.or(fallback.tokens.input);
        t.cached_input = t.cached_input.or(fallback.tokens.cached_input);
        t.output = t.output.or(fallback.tokens.output);
        t.reasoning = t.reasoning.or(fallback.tokens.reasoning);
    }
    session
}

fn match_terminals(
    sessions: &mut HashMap<String, Session>,
    cli: &HashSet<String>,
    cwds: &[(PathBuf, Option<String>)],
    names: &HashMap<String, String>,
) {
    let eligible = |s: &Session, dir: &Path| {
        cli.contains(&s.id)
            && s.parent_id.is_none()
            && s.cwd.as_deref().is_some_and(|cwd| {
                let same = dir
                    .to_str()
                    .is_some_and(|path| path_within(cwd, dir) && path_within(path, Path::new(cwd)));
                #[cfg(target_os = "linux")]
                let same = same || canonical_cwd(cwd).as_deref() == Some(dir);
                same
            })
    };
    let mut terminals: HashMap<&Path, usize> = HashMap::new();
    #[cfg(target_os = "linux")]
    let normalized = cwds
        .iter()
        .map(|(dir, name)| {
            (
                dir.canonicalize().unwrap_or_else(|_| dir.clone()),
                name.clone(),
            )
        })
        .collect::<Vec<_>>();
    #[cfg(target_os = "linux")]
    let cwds = &normalized;
    for (dir, name) in cwds {
        if let Some(name) = name {
            let mut matches = names.iter().filter(|(_, value)| *value == name);
            if let Some((id, _)) = matches.next()
                && matches.next().is_none()
                && let Some(session) = sessions.get_mut(id)
                && eligible(session, dir)
                && session.proc_state != ProcState::Dead
            {
                session.proc_state = ProcState::Alive;
                continue;
            }
        }
        *terminals.entry(dir.as_path()).or_default() += 1;
    }
    // Unresolved terminals claim their folder's newest remaining CLI threads.
    for (dir, open) in terminals {
        let mut candidates: Vec<_> = sessions
            .values_mut()
            .filter(|s| s.proc_state == ProcState::Unknown && eligible(s, dir))
            .collect();
        candidates.sort_unstable_by_key(|s| std::cmp::Reverse(s.last_activity));
        // Leave the entire ambiguous cutoff group unresolved.
        let count = if candidates.len() > open
            && candidates[open - 1].last_activity == candidates[open].last_activity
        {
            candidates.partition_point(|s| s.last_activity > candidates[open].last_activity)
        } else {
            open
        };
        for session in candidates.into_iter().take(count) {
            session.proc_state = ProcState::Alive;
        }
    }
}

/// With a good process snapshot, a Codex thread nothing claims and silent for an hour has ended.
fn expire_silent(sessions: &mut HashMap<String, Session>, sampled: bool, wall: SystemTime) {
    if !sampled {
        return;
    }
    for session in sessions.values_mut() {
        if session.proc_state == ProcState::Unknown
            && session
                .last_activity
                .and_then(|time| wall.duration_since(time).ok())
                .is_some_and(|age| age > SILENT_CODEX)
        {
            session.proc_state = ProcState::Dead;
        }
    }
}

fn worker_state(current: ProcState, task: &TaskEntry, processes: &Processes) -> ProcState {
    if processes.unreadable_exec_cwd && task.events_end_nonterminal && current != ProcState::Alive {
        if task.events_grew {
            ProcState::Alive
        } else {
            ProcState::Unknown
        }
    } else {
        current
    }
}

pub struct Snapshot<T> {
    pub sessions: Vec<Session>,
    pub plan: Option<T>,
    pub finished: Instant,
    pub errors: Vec<&'static str>,
}

pub fn run<T: Send + 'static>(
    root: PathBuf,
    interval: Duration,
    read_plan: fn(&Path) -> Option<T>,
    wake: impl Fn() + Send + 'static,
) -> (Receiver<Option<Snapshot<T>>>, Sender<()>) {
    let (tx, rx) = mpsc::sync_channel(1);
    let (cancel, stop) = mpsc::channel();
    thread::spawn(move || {
        let mut scanner = Scanner::new(&root);
        poll(stop, interval, || {
            let result = fs::read_dir(&root).ok().map(|_| {
                let sessions = scanner.tick();
                let source = Source::default();
                let plan = source
                    .file(&root, &root.join("PLAN.md"))
                    .and_then(|_| read_plan(&root));
                if source.failed() {
                    scanner.errors.push("Plan");
                }
                Snapshot {
                    sessions,
                    plan,
                    finished: Instant::now(),
                    errors: std::mem::take(&mut scanner.errors),
                }
            });
            let sent = tx.send(result).is_ok();
            wake();
            sent
        });
    });
    (rx, cancel)
}

// Dropping the dashboard disconnects both channels. An in-flight OS read
// may finish, but a cancelled scanner must never start another tick.
fn poll(stop: Receiver<()>, interval: Duration, mut tick: impl FnMut() -> bool) {
    while matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
        let start = Instant::now();
        if !tick()
            || !matches!(
                stop.recv_timeout(interval.saturating_sub(start.elapsed())),
                Err(mpsc::RecvTimeoutError::Timeout)
            )
        {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

    fn fixture_roots() -> HashSet<PathBuf> {
        HashSet::from([PathBuf::from(r"C:\proj\demo")])
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn scanning_a_symlinked_project_keeps_logical_cwds_and_deduplicates_threads() {
        use serde_json::json;
        use std::os::unix::fs::symlink;

        let home = std::env::temp_dir().join(format!("max-symlink-scan-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let project = home.canonicalize().unwrap().join("project");
        let alias = home.join("alias");
        let other = home.join("project-other");
        let claude = home.join("claude");
        let codex = home.join("codex");
        let day = codex.join("sessions/2026/01/01");
        for path in [
            project.join("sub"),
            other.clone(),
            claude.join("sessions"),
            day.clone(),
        ] {
            fs::create_dir_all(path).unwrap();
        }
        symlink(&project, &alias).unwrap();
        let logical_cwd = alias.join("sub");
        let physical_cwd = project.join("sub");
        for (pid, id, cwd) in [
            (101, "logical", &logical_cwd),
            (102, "physical", &physical_cwd),
            (103, "outside", &other),
        ] {
            let live = json!({"pid": pid, "sessionId": id, "cwd": cwd, "pidDomain": "linux:machine:pid:[1]", "procStart": "1234"});
            fs::write(
                claude.join(format!("sessions/{pid}.json")),
                live.to_string(),
            )
            .unwrap();
        }
        let records = claude::read_live(&claude, &Source::default());
        assert_eq!(records.len(), 3);
        assert!(
            records
                .iter()
                .all(|record| record.pid_domain.as_deref() == Some("linux:machine:pid:[1]"))
        );
        for (second, cwd) in [("00", &physical_cwd), ("01", &logical_cwd)] {
            let timestamp = format!("2026-01-01T00:00:{second}Z");
            let meta = json!({"type": "session_meta", "timestamp": timestamp,
                "payload": {"id": "thread", "cwd": cwd, "source": "cli"}});
            fs::write(
                day.join(format!("rollout-2026-01-01T00-00-{second}-thread.jsonl")),
                format!("{meta}\n"),
            )
            .unwrap();
        }

        for root in [&alias, &project] {
            let mut scanner = Scanner::with_homes(root, Some(claude.clone()), Some(codex.clone()));
            scanner.roots = scanner.refresh_roots();
            let processes = Processes::synthetic(true, vec![(physical_cwd.clone(), None)]);
            let rows = scanner.snapshot(&processes, Instant::now());
            assert_eq!(&scanner.project_root, root);
            assert_eq!(rows.len(), 3);
            let find = |id| rows.iter().find(|session| session.id == id).unwrap();
            assert_eq!(find("logical").cwd.as_deref(), logical_cwd.to_str());
            assert_eq!(find("physical").cwd.as_deref(), physical_cwd.to_str());
            assert_eq!(find("thread").cwd.as_deref(), logical_cwd.to_str());
            assert_eq!(find("thread").proc_state, ProcState::Alive);
        }
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn tick_names_sessions_from_title_and_agent_metadata() {
        use serde_json::json;

        let home = std::env::temp_dir().join(format!("max-names-{}", std::process::id()));
        let project = home.join("project");
        let sessions = home.join("claude/projects/p");
        let subagents = sessions.join("main/subagents");
        let day = home.join("codex/sessions/2026/01/01");
        for path in [&project, &subagents, &day] {
            fs::create_dir_all(path).unwrap();
        }
        let cwd = project.to_str().unwrap();
        let row = |extra: serde_json::Value| {
            let mut row = json!({"sessionId": "main", "cwd": cwd});
            row.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            row.to_string()
        };
        let lines = [
            row(json!({"type": "ai-title", "aiTitle": "Generated title"})),
            row(json!({"type": "custom-title", "customTitle": " "})),
        ];
        fs::write(sessions.join("main.jsonl"), lines.join("\n") + "\n").unwrap();
        for (id, meta) in [
            (
                "typed",
                Some(json!({"description": "Synthetic task", "agentType": "Explore"})),
            ),
            (
                "default",
                Some(json!({"description": "Other task", "agentType": "general-purpose"})),
            ),
            ("bare", None),
        ] {
            let line = json!({"sessionId": "main", "agentId": id, "cwd": cwd});
            fs::write(
                subagents.join(format!("agent-{id}.jsonl")),
                format!("{line}\n"),
            )
            .unwrap();
            if let Some(meta) = meta {
                fs::write(
                    subagents.join(format!("agent-{id}.meta.json")),
                    meta.to_string(),
                )
                .unwrap();
            }
        }
        for (id, source) in [("exec1234-5678", "exec"), ("cli12345-6789", "cli")] {
            let meta = json!({"timestamp": "2026-01-01T00:00:00Z", "type": "session_meta",
                "payload": {"id": id, "cwd": cwd, "source": source}});
            let done = json!({"timestamp": "2026-01-01T00:01:00Z", "type": "event_msg",
                "payload": {"type": "task_complete"}});
            fs::write(
                day.join(format!("rollout-2026-01-01T00-00-00-{id}.jsonl")),
                format!("{meta}\n{done}\n"),
            )
            .unwrap();
        }
        let mut scanner = Scanner::with_homes(
            &project,
            Some(home.join("claude")),
            Some(home.join("codex")),
        );
        scanner.test_inputs = Some(TestInputs {
            monotonic: Instant::now(),
            wall: crate::localtime::parse_timestamp("2026-01-01T00:02:00Z").unwrap(),
            roots: HashSet::from([project.clone()]),
            sampled: true,
            cwds: Vec::new(),
        });
        let rows = scanner.tick();
        let named = |id: &str| {
            let row = rows.iter().find(|row| row.id == id).unwrap();
            (row.name.as_deref(), row.role.as_deref())
        };
        assert_eq!(named("main"), (Some("Generated title"), None));
        assert_eq!(named("typed"), (Some("Synthetic task"), Some("Explore")));
        assert_eq!(named("default"), (Some("Other task"), None));
        assert_eq!(named("bare"), (None, None));
        assert_eq!(named("exec1234-5678"), (Some("codex exec exec1234"), None));
        assert_eq!(named("cli12345-6789"), (None, None));
        // A finished exec run has exited; an interactive session may still be open.
        let process = |id: &str| rows.iter().find(|row| row.id == id).unwrap().proc_state;
        assert_eq!(process("exec1234-5678"), ProcState::Dead);
        assert_eq!(process("cli12345-6789"), ProcState::Unknown);
        assert!(scanner.errors.is_empty());
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn tick_reconciles_terminal_status_across_refresh_and_restart() {
        use crate::{model::Status, status::display_status};
        use serde_json::json;

        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let home = std::env::temp_dir().join(format!("max-tick-{}-{nonce}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let project = home.join("project");
        let worktree = home.join("worktree");
        let claude = home.join("claude");
        let codex = home.join("codex");
        let day = codex.join("sessions/2026/01/01");
        for path in [&project, &worktree, &claude, &day] {
            fs::create_dir_all(path).unwrap();
        }
        let write = |id: &str, cwd: &Path, timestamp: &str| {
            let meta = json!({"timestamp": timestamp, "type": "session_meta",
                "payload": {"id": id, "cwd": cwd, "source": "cli"}});
            let done = json!({"timestamp": timestamp, "type": "event_msg",
                "payload": {"type": "task_complete"}});
            fs::write(
                day.join(format!("rollout-2026-01-01T00-00-00-{id}.jsonl")),
                format!("{meta}\n{done}\n"),
            )
            .unwrap();
        };
        write("old", &worktree, "2026-01-01T00:00:00Z");
        write("boundary", &worktree, "2026-01-01T00:01:00Z");
        write("new", &worktree, "2026-01-01T00:50:00Z");
        write("outside", &home, "2026-01-01T00:50:00Z");
        let wall = crate::localtime::parse_timestamp("2026-01-01T01:01:00Z").unwrap();
        let monotonic = Instant::now();
        let scanner = || {
            let mut scanner =
                Scanner::with_homes(&project, Some(claude.clone()), Some(codex.clone()));
            scanner.test_inputs = Some(TestInputs {
                monotonic,
                wall,
                roots: HashSet::from([project.clone(), worktree.clone()]),
                sampled: true,
                cwds: vec![(worktree.clone(), None)],
            });
            scanner
        };
        let check = |rows: &[Session], expected: &[(&str, ProcState, Status)]| {
            assert_eq!(rows.len(), expected.len());
            for (id, process, status) in expected {
                let row = rows.iter().find(|row| row.id == *id).unwrap();
                assert_eq!(row.proc_state, *process, "{id}");
                assert_eq!(display_status(row), *status, "{id}");
            }
        };
        let initial = [
            ("old", ProcState::Dead, Status::Completed),
            ("boundary", ProcState::Unknown, Status::Unknown),
            ("new", ProcState::Alive, Status::Idle),
        ];
        let mut running = scanner();
        check(&running.tick(), &initial);
        assert!(running.errors.is_empty());
        let mut restarted = scanner();
        check(&restarted.tick(), &initial);

        write("discovered", &project, "2026-01-01T00:55:00Z");
        let input = running.test_inputs.as_mut().unwrap();
        input.monotonic += Duration::from_secs(9);
        check(&running.tick(), &initial);
        let input = running.test_inputs.as_mut().unwrap();
        input.monotonic += Duration::from_secs(1);
        input.wall += Duration::from_secs(1);
        check(
            &running.tick(),
            &[
                ("old", ProcState::Dead, Status::Completed),
                ("boundary", ProcState::Dead, Status::Completed),
                ("new", ProcState::Alive, Status::Idle),
                ("discovered", ProcState::Unknown, Status::Unknown),
            ],
        );
        let input = restarted.test_inputs.as_mut().unwrap();
        input.monotonic += Duration::from_secs(60);
        input.wall += Duration::from_secs(60);
        input.sampled = false;
        input.cwds.clear();
        check(
            &restarted.tick(),
            &[
                ("old", ProcState::Unknown, Status::Unknown),
                ("boundary", ProcState::Unknown, Status::Unknown),
                ("new", ProcState::Unknown, Status::Unknown),
                ("discovered", ProcState::Unknown, Status::Unknown),
            ],
        );
        assert!(restarted.errors.contains(&"Processes"));
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn rewrites_reset_identity_scope_and_counters() {
        let home = std::env::temp_dir().join(format!("max-replace-{}", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        let path = home.join("test.jsonl");
        let write = |id: &str, cwd: &str| {
            fs::write(&path,format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"{cwd}\"}}}}\n")).unwrap();
        };
        let roots = HashSet::from([PathBuf::from("here")]);
        let mut tail = Tail::new(Provider::Codex, &path);
        write("one", "away");
        assert!(tail.update(&home, &path, &roots).is_none());
        write("two", "here");
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1700000000))
            .unwrap();
        assert_eq!(tail.update(&home, &path, &roots).unwrap().id, "two");
        write("longer", "here");
        assert_eq!(tail.update(&home, &path, &roots).unwrap().id, "longer");
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn discovery_finds_old_and_compressed_rollouts_and_keeps_tails_warm() {
        let home = std::env::temp_dir().join(format!("max-days-{}", std::process::id()));
        let days = home.join("sessions/2026/01");
        for i in 1..=30 {
            fs::create_dir_all(days.join(format!("{i:02}"))).unwrap();
        }
        let old = SystemTime::now() - Duration::from_secs(200 * 86400);
        let write = |path: &Path, bytes: &[u8]| {
            fs::write(path, bytes).unwrap();
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(old).unwrap();
        };
        let rows = |id: &str, cwd: &str| {
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"{cwd}\"}}}}\n\
                 {{\"type\":\"task_complete\",\"payload\":{{}}}}\n"
            )
        };
        let zstd = |text: String| zstd::encode_all(text.as_bytes(), 1).unwrap();
        let plain = days.join("01/rollout-2026-01-01T12-00-00-plain.jsonl");
        write(&plain, rows("plain", "demo").as_bytes());
        let packed = days.join("02/rollout-2026-01-02T12-00-00-packed.jsonl.zst");
        write(&packed, &zstd(rows("packed", "demo")));
        let away = days.join("02/rollout-2026-01-02T12-00-00-away.jsonl.zst");
        write(&away, &zstd(rows("away", "elsewhere")));
        let mut scanner = Scanner::new(&home);
        scanner.claude_home = None;
        scanner.codex_home = Some(home.clone());
        scanner.roots = HashSet::from([PathBuf::from("demo")]);
        let ids = |scanner: &mut Scanner, now| {
            let sessions = scanner.snapshot(&Processes::default(), now);
            assert!(!scanner.errors.contains(&"Codex"));
            assert!(sessions.iter().all(|s| s.turn_state == TurnState::Done));
            sessions.into_iter().map(|s| s.id).collect::<Vec<_>>()
        };
        let now = Instant::now();
        assert_eq!(ids(&mut scanner, now), ["packed", "plain"]);
        assert!(scanner.files[&packed].polled.is_some(), "reads it once");

        // A failed listing must not evict warm tails.
        let length = fs::metadata(&plain).unwrap().len();
        let sessions = home.join("sessions");
        let backup = home.join("backup");
        fs::rename(&sessions, &backup).unwrap();
        fs::write(&sessions, "unreadable listing").unwrap();
        scanner.snapshot(&Processes::default(), now + Duration::from_secs(10));
        fs::remove_file(&sessions).unwrap();
        fs::rename(&backup, &sessions).unwrap();
        assert!(scanner.errors.contains(&"Codex"));
        assert_eq!(scanner.files[&plain].offset, length);
        assert_eq!(
            ids(&mut scanner, now + Duration::from_secs(15)),
            ["packed", "plain"]
        );
        assert_eq!(scanner.files[&plain].offset, length);

        // Codex converts a plain file; both forms may exist for a moment. This uses the newest
        // day, which is always relisted: an older folder's mtime can lag for a moment on NTFS.
        let fresh = days.join("30/rollout-2026-01-30T12-00-00-fresh.jsonl");
        let converted = fresh.with_extension("jsonl.zst");
        write(&fresh, rows("fresh", "demo").as_bytes());
        write(&converted, &zstd(rows("fresh", "demo")));
        let all = ["fresh", "packed", "plain"];
        assert_eq!(ids(&mut scanner, now + Duration::from_secs(25)), all);
        assert!(scanner.files.contains_key(&fresh) && !scanner.files.contains_key(&converted));
        fs::remove_file(&fresh).unwrap();
        assert_eq!(ids(&mut scanner, now + Duration::from_secs(35)), all);
        fs::remove_file(&converted).unwrap();
        assert_eq!(
            ids(&mut scanner, now + Duration::from_secs(45)),
            ["packed", "plain"]
        );

        // A damaged file is reported and does not hide the others.
        write(&converted, b"not zstd");
        let left = scanner.snapshot(&Processes::default(), now + Duration::from_secs(55));
        assert_eq!(left.len(), 2);
        assert!(scanner.errors.contains(&"Codex"));
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn snapshot_joins_only_children_of_in_scope_parents() {
        let mut scanner = Scanner::new(Path::new(FIXTURES).join("proj/demo"));
        scanner.roots = fixture_roots();
        scanner.claude_home = Some(Path::new(FIXTURES).join("home/.claude"));
        scanner.codex_home = None;
        let rows = scanner.snapshot(&Processes::default(), Instant::now());
        let child = rows.iter().find(|s| s.id == "abc123").unwrap();
        assert!(rows.iter().any(|s| Some(&s.id) == child.parent_id.as_ref()));
        let mut empty = HashMap::new();
        admit_children(&mut empty, vec![child.clone()]);
        assert!(empty.is_empty());
        let home = std::env::temp_dir().join(format!("max-child-{}", std::process::id()));
        let path = home.join("parent/subagents/agent-out.jsonl");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{\"agentId\":\"out\",\"cwd\":\"elsewhere\"}\n").unwrap();
        assert!(
            Tail::new(Provider::Claude, &path)
                .update(&home, &path, &scanner.roots)
                .is_none()
        );
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn terminals_claim_the_newest_local_cli_threads() {
        let now = SystemTime::now();
        let mut rows = HashMap::new();
        for (id, cwd, age) in [
            ("desktop", "b", 0),
            ("old", "a", 7200),
            ("new", "a", 60),
            ("tie", "c", 5),
            ("tie2", "c", 5),
        ] {
            rows.insert(
                id.to_string(),
                Session {
                    id: id.into(),
                    cwd: Some(cwd.into()),
                    last_activity: Some(now - Duration::from_secs(age)),
                    ..TaskEntry::default().session()
                },
            );
        }
        let cli = HashSet::from(["old".into(), "new".into(), "tie".into(), "tie2".into()]);
        let pending = TaskEntry {
            task_id: "TASK-042".into(),
            workdir: "a".into(),
            ..Default::default()
        }
        .session();
        rows.insert(pending.row_key().to_owned(), pending);
        let dirs = [
            (PathBuf::from("a"), None),
            (PathBuf::from("b"), None),
            (PathBuf::from("c"), None),
        ];
        match_terminals(&mut rows, &cli, &dirs, &HashMap::new());
        let state = |rows: &HashMap<String, Session>, id: &str| rows[id].proc_state;
        assert_eq!(state(&rows, "new"), ProcState::Alive);
        assert_eq!(state(&rows, "old"), ProcState::Unknown);
        assert_eq!(state(&rows, "desktop"), ProcState::Unknown);
        assert_eq!(state(&rows, "TASK-042"), ProcState::Unknown);
        assert_eq!(state(&rows, "tie"), ProcState::Unknown);

        expire_silent(&mut rows, false, now);
        assert_eq!(state(&rows, "old"), ProcState::Unknown);
        expire_silent(&mut rows, true, now);
        assert_eq!(state(&rows, "old"), ProcState::Dead);
        assert_eq!(state(&rows, "tie"), ProcState::Unknown);
        assert_eq!(state(&rows, "new"), ProcState::Alive);
    }

    #[test]
    fn terminal_resume_name_prefers_eligible_index_entry() {
        let now = SystemTime::now();
        let original: HashMap<_, _> = [("new", 1), ("middle", 2), ("tie", 2), ("old", 3)]
            .into_iter()
            .map(|(id, age)| {
                (
                    id.into(),
                    Session {
                        id: id.into(),
                        cwd: Some("a".into()),
                        last_activity: Some(now - Duration::from_secs(age)),
                        ..TaskEntry::default().session()
                    },
                )
            })
            .collect();
        let cli = original.keys().cloned().collect();
        let mut names = HashMap::from([("old".into(), "My session".into())]);
        let named = [(PathBuf::from("a"), Some("My session".into()))];
        let mut rows = original.clone();
        match_terminals(&mut rows, &cli, &named, &names);
        assert_eq!(rows["old"].proc_state, ProcState::Alive);
        assert_eq!(rows["new"].proc_state, ProcState::Unknown);
        match_terminals(&mut rows, &cli, &named, &names);
        assert_eq!(rows["new"].proc_state, ProcState::Unknown);
        let mut rows = original.clone();
        let dirs = [(PathBuf::from("a"), None), named[0].clone()];
        match_terminals(&mut rows, &cli, &dirs, &names);
        assert_eq!(rows["old"].proc_state, ProcState::Alive);
        assert_eq!(rows["new"].proc_state, ProcState::Alive);
        assert_eq!(rows["middle"].proc_state, ProcState::Unknown);
        let mut rows = original.clone();
        rows.get_mut("old").unwrap().cwd = Some("elsewhere".into());
        match_terminals(&mut rows, &cli, &named, &names);
        assert_eq!(rows["new"].proc_state, ProcState::Alive);
        assert_eq!(rows["old"].proc_state, ProcState::Unknown);
        names.insert("missing".into(), "My session".into());
        let mut rows = original.clone();
        match_terminals(&mut rows, &cli, &named, &names);
        assert_eq!(rows["new"].proc_state, ProcState::Alive);
        assert_eq!(rows["old"].proc_state, ProcState::Unknown);
        let mut rows = original.clone();
        match_terminals(&mut rows, &cli, &named, &HashMap::new());
        assert_eq!(rows["new"].proc_state, ProcState::Alive);
    }

    #[test]
    fn terminal_cutoff_claims_clear_prefix() {
        let now = SystemTime::now();
        let mut rows: HashMap<_, _> = [("new", 1), ("middle", 2), ("tie", 2)]
            .into_iter()
            .map(|(id, age)| {
                (
                    id.into(),
                    Session {
                        id: id.into(),
                        cwd: Some("a".into()),
                        last_activity: Some(now - Duration::from_secs(age)),
                        ..TaskEntry::default().session()
                    },
                )
            })
            .collect();
        let cli = rows.keys().cloned().collect();
        let dirs = [(PathBuf::from("a"), None), (PathBuf::from("a"), None)];
        match_terminals(&mut rows, &cli, &dirs, &HashMap::new());
        assert_eq!(rows["new"].proc_state, ProcState::Alive);
        assert_eq!(rows["middle"].proc_state, ProcState::Unknown);
        assert_eq!(rows["tie"].proc_state, ProcState::Unknown);
        rows.get_mut("new").unwrap().proc_state = ProcState::Unknown;
        rows.get_mut("tie").unwrap().last_activity = Some(now - Duration::from_secs(3));
        match_terminals(&mut rows, &cli, &dirs, &HashMap::new());
        assert_eq!(rows["new"].proc_state, ProcState::Alive);
        assert_eq!(rows["middle"].proc_state, ProcState::Alive);
        assert_eq!(rows["tie"].proc_state, ProcState::Unknown);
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
            worker_state(ProcState::Dead, task, processes)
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
        let path = claude::transcript_files(&home, &Source::default())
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
    fn dropping_dashboard_during_a_slow_tick_stops_polling() {
        let (cancel, stop) = mpsc::channel();
        let (entered, started) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut ticks = 0;
            poll(stop, Duration::ZERO, || {
                ticks += 1;
                if ticks == 1 {
                    entered.send(()).unwrap();
                    wait.recv().unwrap();
                }
                ticks == 1
            });
            ticks
        });
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(cancel);
        release.send(()).unwrap();
        assert_eq!(worker.join().unwrap(), 1);
    }

    #[test]
    fn provider_failure_retries_until_recovery() {
        let root = std::env::temp_dir().join(format!("max-partial-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let mut scanner = Scanner::new(&root);
        scanner.claude_home = Some(root.join("claude"));
        scanner.codex_home = Some(root.join("codex"));
        let now = Instant::now();
        let processes = Processes::default();
        scanner.snapshot(&processes, now);
        assert!(scanner.discovered.is_some());
        assert_eq!(scanner.errors, ["Processes"]);
        let dir = root.join("codex/sessions");
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        fs::write(&dir, "not a directory").unwrap();
        scanner.snapshot(&processes, now + Duration::from_secs(10));
        let retry = scanner.discovered.is_none() && scanner.errors.contains(&"Codex");
        fs::remove_file(&dir).unwrap();
        fs::create_dir(&dir).unwrap();
        scanner.snapshot(&processes, now + Duration::from_secs(15));
        assert!(!scanner.errors.contains(&"Codex"));
        assert!(retry, "failed discovery must retry on the next tick");
        assert_eq!(scanner.discovered, Some(now + Duration::from_secs(15)));
        let live = root.join("claude/sessions");
        fs::create_dir_all(&live).unwrap();
        fs::write(live.join("1.json"), "{").unwrap();
        fs::write(root.join(".runtime"), "not a directory").unwrap();
        scanner.snapshot(&processes, now + Duration::from_secs(20));
        assert_eq!(scanner.errors, ["Claude", "Starter", "Processes"]);
        fs::remove_file(live.join("1.json")).unwrap();
        fs::remove_file(root.join(".runtime")).unwrap();
        scanner.snapshot(&processes, now + Duration::from_secs(25));
        assert_eq!(scanner.errors, ["Processes"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_a_live_record_that_says_waiting_makes_a_session_wait() {
        use serde_json::json;

        let root = std::env::temp_dir().join(format!("max-waiting-{}", std::process::id()));
        let transcripts = root.join("claude/projects/p");
        let live = root.join("claude/sessions");
        let subagents = transcripts.join("waiting-done/subagents");
        for path in [&live, &subagents] {
            fs::create_dir_all(path).unwrap();
        }
        let cwd = root.to_str().unwrap();
        let processes = Processes::refresh(&root);
        // This test process stands in for a live Claude Code process.
        let pid = sysinfo::Pid::from_u32(std::process::id());
        let mut system = sysinfo::System::new().unwrap();
        system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        let started = system.process(pid).unwrap().start_time() * 1000;

        let done = json!({"type": "system", "subtype": "turn_duration"});
        let error = |error| json!({"type": "assistant", "isApiErrorMessage": true, "error": error});
        let turns = [
            ("done", done.clone(), TurnState::Done),
            (
                "open",
                json!({"type": "user", "message": {"content": "synthetic"}}),
                TurnState::InProgress,
            ),
            ("unknown", json!({}), TurnState::Unknown),
            (
                "stopped",
                json!({"type": "user", "message": {"content": "[Request interrupted by user]"}}),
                TurnState::Interrupted,
            ),
            (
                "failed",
                error("server_error"),
                TurnState::Failed {
                    rate_limited: false,
                },
            ),
            (
                "limited",
                error("rate_limit"),
                TurnState::Failed { rate_limited: true },
            ),
        ];
        let write = |path: PathBuf, id: &str, agent: Option<&str>, mut row: serde_json::Value| {
            row["sessionId"] = json!(id);
            row["cwd"] = json!(cwd);
            if let Some(agent) = agent {
                row["agentId"] = json!(agent);
            }
            fs::write(path, format!("{row}\n")).unwrap();
        };
        let record = |file: &str, id: &str, status: Option<&str>, started: u64| {
            let row = json!({"pid": pid.as_u32(), "startedAt": started, "sessionId": id,
                "cwd": cwd, "status": status});
            fs::write(live.join(format!("{file}.json")), row.to_string()).unwrap();
        };
        let mut expected = Vec::new();
        for status in [
            Some("waiting"),
            Some("idle"),
            Some("busy"),
            Some("other"),
            None,
        ] {
            for (name, row, turn) in &turns {
                let id = format!("{}-{name}", status.unwrap_or("missing"));
                write(
                    transcripts.join(format!("{id}.jsonl")),
                    &id,
                    None,
                    row.clone(),
                );
                record(&id, &id, status, started);
                let turn = match (status, *turn) {
                    (_, turn @ TurnState::Failed { .. }) => turn,
                    (Some("waiting"), _) => TurnState::Waiting,
                    (Some("idle"), TurnState::Unknown) => TurnState::Done,
                    (_, turn) => turn,
                };
                expected.push((id, turn));
            }
        }
        // A dead process left "waiting" behind, alone and beside a live record.
        for id in ["dead", "stale"] {
            write(
                transcripts.join(format!("{id}.jsonl")),
                id,
                None,
                done.clone(),
            );
            record(id, id, Some("waiting"), 0);
            expected.push((id.to_owned(), TurnState::Done));
        }
        record("stale-live", "stale", Some("busy"), started);
        write(
            subagents.join("agent-child.jsonl"),
            "waiting-done",
            Some("child"),
            done.clone(),
        );
        expected.push(("child".to_owned(), TurnState::Done));

        let mut scanner = Scanner::new(&root);
        scanner.claude_home = Some(root.join("claude"));
        scanner.codex_home = None;
        scanner.roots = HashSet::from([root.clone()]);
        let sessions = scanner.snapshot(&processes, Instant::now());
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(sessions.len(), expected.len());
        for (id, turn) in expected {
            let session = sessions.iter().find(|s| s.id == id).unwrap();
            assert_eq!(session.turn_state, turn, "{id}");
            let proc_state = if id == "dead" {
                ProcState::Dead
            } else {
                ProcState::Alive
            };
            assert_eq!(session.proc_state, proc_state, "{id}");
        }
    }

    #[test]
    fn subagents_nest_under_the_agent_that_started_them() {
        use crate::{model::Status, status::display_status};
        use serde_json::json;

        let root = std::env::temp_dir().join(format!("max-nest-{}", std::process::id()));
        let transcripts = root.join("claude/projects/p");
        let live = root.join("claude/sessions");
        let subagents = transcripts.join("main/subagents");
        for path in [&live, &subagents] {
            fs::create_dir_all(path).unwrap();
        }
        let processes = Processes::refresh(&root);
        // This test process stands in for a live Claude Code process.
        let pid = sysinfo::Pid::from_u32(std::process::id());
        let mut system = sysinfo::System::new().unwrap();
        system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        let started = system.process(pid).unwrap().start_time() * 1000;
        let record = json!({"pid": pid.as_u32(), "startedAt": started, "sessionId": "main",
            "cwd": root});
        fs::write(live.join("1.json"), record.to_string()).unwrap();

        let done = json!({"type": "system", "subtype": "turn_duration"});
        let open = json!({"type": "user", "message": {"content": "synthetic"}});
        let write = |path: PathBuf, agent: Option<&str>, mut row: serde_json::Value| {
            row["sessionId"] = json!("main");
            row["cwd"] = json!(root);
            if let Some(agent) = agent {
                row["agentId"] = json!(agent);
            }
            fs::write(path, format!("{row}\n")).unwrap();
        };
        write(transcripts.join("main.jsonl"), None, open.clone());
        let agents = [
            ("mid", json!(null), &open, "main"),
            ("finished", json!("mid"), &done, "mid"),
            ("working", json!("mid"), &open, "mid"),
            ("orphan", json!("absent"), &done, "main"),
            ("odd", json!(7), &done, "main"),
            ("self", json!("self"), &done, "main"),
            // "x" is applied first, so "y" is the one that would close the cycle.
            ("x", json!("y"), &done, "y"),
            ("y", json!("x"), &done, "main"),
        ];
        for (id, parent, row, _) in &agents {
            let path = subagents.join(format!("agent-{id}.jsonl"));
            let meta = json!({"parentAgentId": parent});
            fs::write(path.with_extension("meta.json"), meta.to_string()).unwrap();
            write(path, Some(id), (*row).clone());
        }

        let mut scanner = Scanner::new(&root);
        scanner.claude_home = Some(root.join("claude"));
        scanner.codex_home = None;
        scanner.roots = HashSet::from([root.clone()]);
        let now = Instant::now();
        // A half-written sidecar is read again, although its transcript no longer grows.
        let sidecar = subagents.join("agent-finished.meta.json");
        let whole = fs::read(&sidecar).unwrap();
        fs::write(&sidecar, "{").unwrap();
        let early = scanner.snapshot(&processes, now);
        let finished = early.iter().find(|s| s.id == "finished").unwrap();
        assert_eq!(finished.parent_id.as_deref(), Some("main"));
        fs::write(&sidecar, whole).unwrap();
        let first = scanner.snapshot(&processes, now + Duration::from_secs(5));
        // The next pass rebuilds the file map, whose iteration order must not matter.
        let second = scanner.snapshot(&processes, now + Duration::from_secs(20));
        fs::remove_dir_all(&root).unwrap();
        for sessions in [first, second] {
            assert_eq!(sessions.len(), agents.len() + 1);
            let find = |id: &str| sessions.iter().find(|s| s.id == id).unwrap();
            for (id, _, _, parent) in &agents {
                assert_eq!(find(id).parent_id.as_deref(), Some(*parent), "{id}");
            }
            assert_eq!(display_status(find("finished")), Status::Completed);
            assert_eq!(display_status(find("working")), Status::Running);
        }
    }

    #[test]
    fn a_subagent_does_not_follow_its_parent_agent_to_another_lead() {
        let session = |id: &str, lead: Option<&str>| {
            let row = format!(r#"{{"sessionId":"{id}","agentId":"{id}"}}"#);
            let mut file = ClaudeFile::new(Path::new("main.jsonl"));
            file.feed(&row);
            let session = Session {
                parent_id: lead.map(Into::into),
                ..file.session().unwrap()
            };
            (id.to_owned(), session)
        };
        // The continued session "new" repeats "mid", but the listed copy belongs to "old".
        let mut sessions = HashMap::from([
            session("old", None),
            session("new", None),
            session("mid", Some("old")),
            session("kid", Some("new")),
        ]);
        let moves = BTreeSet::from([("kid".into(), Some("new".into()), "mid".into())]);
        nest_agents(&mut sessions, moves);
        assert_eq!(sessions["kid"].parent_id.as_deref(), Some("new"));
    }

    #[test]
    fn pending_worker_becomes_one_thread() {
        let root = std::env::temp_dir().join(format!("max-pending-{}", std::process::id()));
        let runtime = root.join(".runtime");
        fs::create_dir_all(&runtime).unwrap();
        fs::write(
            runtime.join("workers.md"),
            "| TASK-042 | Build | thread: pending | demo |\n",
        )
        .unwrap();
        let mut scanner = Scanner::new(&root);
        scanner.claude_home = None;
        scanner.codex_home = None;
        let now = Instant::now();
        let before = scanner.snapshot(&Processes::default(), now);
        let dir = runtime.join("tasks/TASK-042");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("events.jsonl"),"{\"type\":\"thread.started\",\"thread_id\":\"12345678-1234-4234-8234-123456789012\"}\n").unwrap();
        let after = scanner.snapshot(&Processes::default(), now + Duration::from_secs(5));
        fs::remove_dir_all(root).unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].task_id.as_deref(), Some("TASK-042"));
        assert!(before[0].id.is_empty());
        assert_eq!(after.len(), 1);
        assert_eq!(before[0].task_id, after[0].task_id);
        assert_eq!(after[0].id, "12345678-1234-4234-8234-123456789012");
    }

    #[test]
    fn starter_metadata_joins_the_codex_rollout_by_thread_id() {
        let fixtures = Path::new(FIXTURES);
        let starter = StarterReader::default().read(&fixtures.join("proj/demo"));
        let task = &starter.tasks[0];
        let id = task.thread_id.as_deref().unwrap();
        let home = fixtures.join("home/.codex");
        let mut rollouts = codex::Rollouts::default();
        rollouts.discover(&home, &Source::default());
        let rollout = rollouts
            .files()
            .find(|path| path.to_string_lossy().contains(id))
            .unwrap();
        let session = Tail::new(Provider::Codex, rollout)
            .update(&home, rollout, &fixture_roots())
            .unwrap();
        let mut sessions = HashMap::from([(session.id.clone(), session)]);
        let merged = merge_task(&mut sessions, task, None);
        assert_eq!(merged.id, id);
        assert_eq!(merged.role.as_deref(), Some("Worker A"));
        assert_eq!(merged.task_id.as_deref(), Some("TASK-001"));
        assert_eq!(merged.task_state, task.task_state);
        let fallback = merge_task(&mut sessions, &starter.tasks[1], None);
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
            proc_state: ProcState::Unknown,
            turn_state: TurnState::InProgress,
            ..parent.clone()
        };
        let mut sessions = HashMap::from([(parent.id.clone(), parent), (child.id.clone(), child)]);
        for (id, parent) in [
            ("grandchild", "child"),
            ("a", "b"),
            ("b", "a"),
            ("missing", "absent"),
            ("direct", "parent"),
        ] {
            sessions.insert(
                id.into(),
                Session {
                    id: id.into(),
                    parent_id: Some(parent.into()),
                    proc_state: if id == "direct" {
                        ProcState::Dead
                    } else {
                        ProcState::Unknown
                    },
                    ..TaskEntry::default().session()
                },
            );
        }
        inherit_parent_process_state(&mut sessions);
        assert_eq!(sessions["grandchild"].proc_state, ProcState::Alive);
        assert_eq!(sessions["direct"].proc_state, ProcState::Dead);
        for id in ["a", "b", "missing"] {
            assert_eq!(sessions[id].proc_state, ProcState::Unknown);
        }
        assert_eq!(sessions["child"].proc_state, ProcState::Alive);
        assert_eq!(sessions["child"].turn_state, TurnState::InProgress);
        assert_eq!(sessions["parent"].turn_state, TurnState::Done);
    }

    #[test]
    fn resumed_totals_require_a_current_snapshot() {
        let root = std::env::temp_dir().join(format!("max-usage-{}", std::process::id()));
        let dir = root.join(".runtime/tasks/TASK-001");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("events.jsonl"),concat!(
            "{\"type\":\"thread.started\",\"thread_id\":\"12345678-1234-4234-8234-123456789012\"}\n",
            "{\"type\":\"turn.started\",\"turn_id\":\"second\"}\n",
            "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":8,\"output_tokens\":9}}\n")).unwrap();
        let info = StarterReader::default().read(&root);
        fs::remove_dir_all(root).unwrap();
        let task = &info.tasks[0];
        let mut file = CodexFile::default();
        file.feed(
            r#"{"type":"session_meta","payload":{"id":"12345678-1234-4234-8234-123456789012"}}"#,
        );
        file.feed(r#"{"type":"task_started","payload":{"turn_id":"first"}}"#);
        file.feed(
            r#"{"type":"token_count","payload":{"info":{"total_token_usage":{"input_tokens":2}}}}"#,
        );
        file.feed(r#"{"type":"task_started","payload":{"turn_id":"second"}}"#);
        let counts = |file: &CodexFile| {
            let session = file.session().unwrap();
            let mut rows = HashMap::from([(session.id.clone(), session)]);
            let s = merge_task(&mut rows, task, Some(&file.attempt));
            (s.tokens.input, s.tokens.output)
        };
        assert_eq!(counts(&file), (Some(2), None));
        file.feed(
            r#"{"type":"token_count","payload":{"info":{"total_token_usage":{"input_tokens":7}}}}"#,
        );
        assert_eq!(counts(&file), (Some(7), Some(9)));
        file.feed(r#"{"type":"task_started","payload":{}}"#);
        file.feed(r#"{"type":"token_count","payload":{"turn_id":"first","info":{"total_token_usage":{"input_tokens":2}}}}"#);
        file.feed(r#"{"type":"task_complete","payload":{"turn_id":"second"}}"#);
        assert_eq!(counts(&file), (Some(2), None));
    }

    #[test]
    fn explicit_attempts_require_lifecycle_order() {
        let mut file = CodexFile::default();
        file.feed(r#"{"type":"session_meta","payload":{"id":"s"}}"#);
        file.feed(r#"{"type":"task_started","timestamp":"2026-01-01T10:00:00Z","payload":{"turn_id":"two"}}"#);
        file.feed(r#"{"type":"task_complete","timestamp":"2026-01-01T10:01:00Z","payload":{"turn_id":"two"}}"#);
        let mut rows = HashMap::from([("s".into(), file.session().unwrap())]);
        let mut task = TaskEntry {
            thread_id: Some("s".into()),
            turn_id: Some("one".into()),
            last_line_turn: TurnState::Failed { rate_limited: true },
            events_modified: Some(SystemTime::now()),
            ..Default::default()
        };
        assert_eq!(
            merge_task(&mut rows, &task, Some(&file.attempt)).turn_state,
            TurnState::Done
        );
        task.turn_time = crate::localtime::parse_timestamp("2026-01-01T10:02:00Z");
        assert_eq!(
            merge_task(&mut rows, &task, Some(&file.attempt)).turn_state,
            task.last_line_turn
        );
    }

    #[test]
    fn stale_failure_cannot_override_retry_and_new_completion_closes_turn() {
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let mut task = TaskEntry {
            task_id: "TASK-001".into(),
            thread_id: Some("id".into()),
            events_modified: Some(time),
            last_line_turn: TurnState::Failed { rate_limited: true },
            task_state: Some(crate::model::TaskState::Failed),
            ..Default::default()
        };
        let mut rows = HashMap::from([(
            "id".into(),
            Session {
                turn_state: TurnState::Done,
                last_activity: Some(time + Duration::from_secs(1)),
                proc_state: ProcState::Dead,
                ..task.session()
            },
        )]);
        let attempt = codex::Attempt {
            id: Some("retry".into()),
            started: Some(time + Duration::from_secs(1)),
            ..Default::default()
        };
        let row = merge_task(&mut rows, &task, Some(&attempt));
        assert_eq!(
            crate::status::display_status(row),
            crate::model::Status::Completed
        );
        row.turn_state = TurnState::InProgress;
        task.task_state = None;
        task.last_line_turn = TurnState::Done;
        task.events_modified = Some(time + Duration::from_secs(2));
        assert_eq!(
            merge_task(&mut rows, &task, Some(&attempt)).turn_state,
            TurnState::Done
        );
    }

    #[test]
    fn starter_failure_preserves_rate_limit_precedence_and_fills_only_missing_usage() {
        let fixtures = Path::new(FIXTURES);
        let starter = StarterReader::default().read(&fixtures.join("proj/demo"));
        let mut task = starter.tasks[0].clone();
        task.last_line_turn = starter.tasks[1].last_line_turn;
        task.turn_id = Some("first".into());
        let mut attempt = codex::Attempt {
            id: task.turn_id.clone(),
            ..Default::default()
        };
        let id = task.thread_id.as_ref().unwrap();
        let rollout = Session {
            turn_state: TurnState::Done,
            tokens: Default::default(),
            ..task.session()
        };
        let mut sessions = HashMap::from([(id.clone(), rollout)]);
        let merged = merge_task(&mut sessions, &task, Some(&attempt));
        assert_eq!(merged.turn_state, TurnState::Failed { rate_limited: true });
        assert_eq!(merged.tokens.input, Some(12));

        merged.tokens.input = Some(99);
        task.last_line_turn = TurnState::Failed {
            rate_limited: false,
        };
        let merged = merge_task(&mut sessions, &task, Some(&attempt));
        assert_eq!(merged.turn_state, TurnState::Failed { rate_limited: true });
        assert_eq!(merged.tokens.input, Some(99));
        merged.tokens.input = Some(0);
        merged.tokens.output = None;
        task.tokens.output = Some(8);
        let merged = merge_task(&mut sessions, &task, Some(&attempt));
        assert_eq!(
            (merged.tokens.input, merged.tokens.output),
            (Some(0), Some(8))
        );
        merged.tokens.output = None;
        attempt.prior_usage = true;
        assert_eq!(
            merge_task(&mut sessions, &task, Some(&attempt))
                .tokens
                .output,
            None
        );
        attempt.prior_usage = false;
        task.turn_id = Some("old".into());
        assert_eq!(
            merge_task(&mut sessions, &task, Some(&attempt))
                .tokens
                .output,
            None
        );
    }
}
