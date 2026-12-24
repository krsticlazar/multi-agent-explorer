use crate::{
    codex::{mentions_limit, string, usage_tokens},
    model::{Provider, Session, TaskState, Tokens, TurnState},
    store,
};
use serde_json::Value;
use std::{collections::HashMap, fs, path::Path, time::SystemTime};

#[derive(Debug, Clone, Default)]
pub struct StarterInfo {
    pub roles: Vec<RoleEntry>,
    pub tasks: Vec<TaskEntry>,
}

#[derive(Debug, Clone, Default)]
pub struct RoleEntry {
    pub role: String,
    pub name: String,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TaskEntry {
    pub task_id: String,
    pub area: String,
    pub model: String,
    pub effort: String,
    pub workdir: String,
    pub thread_id: Option<String>,
    pub task_state: Option<TaskState>,
    pub turn_id: Option<String>,
    pub turn_time: Option<SystemTime>,
    pub last_line_turn: TurnState,
    pub tokens: Tokens,
    pub events_grew: bool,
    pub events_modified: Option<SystemTime>,
    pub events_end_nonterminal: bool,
}

#[derive(Debug, Default)]
struct EventAccumulator {
    thread_id: Option<String>,
    turn: TurnState,
    turn_id: Option<String>,
    turn_time: Option<SystemTime>,
    tokens: Tokens,
    ends_nonterminal: bool,
}

impl EventAccumulator {
    fn feed(&mut self, line: &str) {
        self.ends_nonterminal = false;
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let Some(event) = value["type"].as_str() else {
            return;
        };
        let id = string(&value["turn_id"]).or_else(|| string(&value["turn"]["id"]));
        let time = value["timestamp"]
            .as_str()
            .and_then(crate::localtime::parse_timestamp);
        self.ends_nonterminal = !matches!(event, "turn.completed" | "turn.failed");
        match event {
            "thread.started" => {
                if self.thread_id.is_none() {
                    self.thread_id =
                        string(&value["thread_id"]).filter(|id| crate::proc::thread_id(id));
                }
            }
            "turn.started" => {
                self.turn_id = id;
                self.turn_time = time;
                self.turn = TurnState::InProgress;
                self.tokens = Tokens::default();
            }
            "turn.completed" | "turn.failed" => {
                if let Some(id) = id {
                    if self.turn == TurnState::InProgress
                        && self.turn_id.as_ref().is_some_and(|current| current != &id)
                    {
                        self.ends_nonterminal = true;
                        return;
                    }
                    self.turn_id = Some(id);
                }
                self.turn_time = time;
                self.turn = if event == "turn.completed" {
                    TurnState::Done
                } else {
                    TurnState::Failed {
                        rate_limited: mentions_limit(&value),
                    }
                };
                self.tokens = usage_tokens(&value["usage"]);
            }
            _ => {}
        }
    }
}

impl TaskEntry {
    pub fn session(&self) -> Session {
        Session {
            provider: Provider::Codex,
            id: self.thread_id.clone().unwrap_or_default(),
            name: None,
            role: nonempty(&self.area),
            model: nonempty(&self.model),
            effort: nonempty(&self.effort),
            cwd: nonempty(&self.workdir),
            git_branch: None,
            parent_id: None,
            task_id: Some(self.task_id.clone()),
            start: None,
            last_activity: self.events_modified,
            tokens: self.tokens.clone(),
            proc_state: crate::model::ProcState::Unknown,
            turn_state: self.last_line_turn,
            task_state: self.task_state,
        }
    }
}

#[derive(Default)]
pub struct StarterReader {
    pub source: crate::scan::Source,
    events: HashMap<String, TaskEvents>,
    reports: HashMap<String, (store::Stamp, Option<TaskState>)>,
}

#[derive(Default)]
struct TaskEvents {
    accumulator: EventAccumulator,
    offset: u64,
    continuity: store::Continuity,
}

fn report_status(path: &Path) -> std::io::Result<Option<TaskState>> {
    let mut reader = std::io::BufReader::new(fs::File::open(path)?);
    let mut line = Vec::new();
    let mut text = String::new();
    let mut count = 0;
    while count < 5 {
        let bytes = store::read_line(&mut reader, &mut line)?;
        if bytes == 0 {
            break;
        }
        if bytes > line.len() {
            // Discarded records still consume a slot in the report header.
            count += 1;
            continue;
        }
        let value = std::str::from_utf8(&line).map_err(std::io::Error::other)?;
        if !value.trim().is_empty() {
            text.push_str(value);
            count += 1;
        }
    }
    Ok(crate::model::parse_task_status(&text))
}

impl StarterReader {
    pub fn read(&mut self, project_root: &Path) -> StarterInfo {
        let runtime = project_root.join(".runtime");
        self.source = Default::default();
        let source = &self.source;
        if !source.directory(&runtime) {
            self.events.clear();
            self.reports.clear();
            return StarterInfo::default();
        }

        let roles_path = runtime.join("sessions.json");
        let roles = source
            .file(&runtime, &roles_path)
            .and_then(|_| source.check(fs::read(roles_path)))
            .and_then(|bytes| source.check(serde_json::from_slice::<Value>(&bytes)))
            .and_then(|value| value.get("sessions").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|item| {
                Some(RoleEntry {
                    role: string(&item["role"])?,
                    name: string(&item["name"])?,
                    session_id: string(&item["id"]),
                })
            })
            .collect();

        let workers_path = runtime.join("workers.md");
        let mut workers = source
            .file(&runtime, &workers_path)
            .and_then(|_| source.check(fs::read_to_string(workers_path)))
            .map(|contents| parse_workers(&contents))
            .unwrap_or_default();
        let tasks_root = runtime.join("tasks");
        let mut tasks = Vec::new();
        let mut reports = std::mem::take(&mut self.reports);
        let mut previous = std::mem::take(&mut self.events);
        for entry in source.entries(&tasks_root) {
            let task_dir = entry.path();
            let task_id = entry.file_name().to_string_lossy().into_owned();
            if !task_id.starts_with("TASK-") || !source.directory(&task_dir) {
                continue;
            }
            let mut task = workers.remove(&task_id).unwrap_or_else(|| TaskEntry {
                task_id: task_id.clone(),
                ..TaskEntry::default()
            });
            let report_path = task_dir.join("report.md");
            if let Some(meta) = source.file(&runtime, &report_path) {
                let stamp = store::Stamp::new(&meta);
                let status = reports
                    .remove(&task_id)
                    .filter(|(old, _)| *old == stamp && meta.modified().is_ok())
                    .map(|(_, s)| s)
                    .or_else(|| source.check(report_status(&report_path)));
                if let Some(status) = status {
                    task.task_state = status;
                    self.reports.insert(task_id.clone(), (stamp, status));
                }
            }
            let events_path = task_dir.join("events.jsonl");
            if let Some(metadata) = source.file(&runtime, &events_path) {
                let mut events = previous.remove(&task_id).unwrap_or_default();
                let prior = events.continuity.stamp;
                let Ok(replaced) = events.continuity.check(&events_path, &metadata) else {
                    source.fail();
                    tasks.push(task);
                    continue;
                };
                if replaced {
                    events.accumulator = EventAccumulator::default();
                    events.offset = 0;
                }
                if replaced || prior != events.continuity.stamp {
                    if store::tail_lines(&events_path, &mut events.offset, |line| {
                        events.accumulator.feed(line);
                        true
                    })
                    .is_err()
                    {
                        source.fail();
                        // Drop the cursor and retry from the beginning on recovery.
                        tasks.push(task);
                        continue;
                    }
                    task.events_grew =
                        !replaced && prior.is_some_and(|old| metadata.len() > old.len);
                }
                task.events_modified = metadata.modified().ok();
                let accumulator = &events.accumulator;
                if let Some(thread_id) = &accumulator.thread_id {
                    task.thread_id = Some(thread_id.clone());
                }
                task.turn_id.clone_from(&accumulator.turn_id);
                task.turn_time = accumulator.turn_time;
                task.last_line_turn = accumulator.turn;
                task.tokens = accumulator.tokens.clone();
                task.events_end_nonterminal = accumulator.ends_nonterminal;
                self.events.insert(task_id, events);
            }
            tasks.push(task);
        }
        tasks.extend(workers.into_values());
        // Claude workers in the table are not Codex sessions unless a thread says otherwise.
        tasks.retain(|task| {
            task.thread_id.is_some()
                || !task
                    .model
                    .get(..6)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("claude"))
        });
        tasks.sort_unstable_by(|a, b| a.task_id.cmp(&b.task_id));
        StarterInfo { roles, tasks }
    }
}

fn parse_workers(contents: &str) -> HashMap<String, TaskEntry> {
    let mut workers = HashMap::new();
    for line in contents.lines() {
        let fields: Vec<_> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        // Newer starters put the worker's name first, such as "TASK-021 reviewer: scanner tick".
        let fields = match fields.as_slice() {
            [name, rest @ ..] if !name.starts_with("TASK-") || name.contains(' ') => rest,
            all => all,
        };
        let (task_id, area, model, effort, workdir, thread) = match fields {
            [id, area, model, effort, workdir, thread, ..] => {
                (*id, *area, *model, *effort, *workdir, *thread)
            }
            [id, area, thread, workdir] => (*id, *area, "", "", *workdir, *thread),
            _ => continue,
        };
        if !task_id.starts_with("TASK-") {
            continue;
        }
        let thread = thread
            .strip_prefix("thread:")
            .map(str::trim)
            .unwrap_or(thread);
        workers.insert(
            task_id.to_owned(),
            TaskEntry {
                task_id: task_id.to_owned(),
                area: area.to_owned(),
                model: model.to_owned(),
                effort: effort.to_owned(),
                workdir: workdir.to_owned(),
                thread_id: nonempty(thread).filter(|id| crate::proc::thread_id(id)),
                ..TaskEntry::default()
            },
        );
    }
    workers
}

fn nonempty(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn demo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/proj/demo")
    }

    #[test]
    fn discarded_report_lines_still_count() {
        let path = std::env::temp_dir().join(format!("max-report-{}", std::process::id()));
        fs::write(
            &path,
            format!(
                "{}\na\nb\nc\nd\nSTATUS: FAILED\n",
                "x".repeat(8 * 1024 * 1024)
            ),
        )
        .unwrap();
        assert_eq!(report_status(&path).unwrap(), None);
        fs::write(&path, b"\xff\nSTATUS: FAILED\n").unwrap();
        assert!(report_status(&path).is_err());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn warm_reports_reuse_the_cached_status() {
        let mut reader = StarterReader::default();
        let _ = reader.read(&demo());
        reader.reports.get_mut("TASK-001").unwrap().1 = Some(TaskState::Question);
        assert_eq!(
            reader.read(&demo()).tasks[0].task_state,
            Some(TaskState::Question)
        );
    }

    #[test]
    fn replacement_drops_old_worker_evidence() {
        let root = std::env::temp_dir().join(format!("max-starter-{}", std::process::id()));
        let dir = root.join(".runtime/tasks/TASK-001");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("events.jsonl");
        let mut reader = StarterReader::default();
        fs::write(&path, "{\"type\":\"turn.failed\"}\n").unwrap();
        assert!(matches!(
            reader.read(&root).tasks[0].last_line_turn,
            TurnState::Failed { .. }
        ));
        fs::write(&path, "{\"type\":\"turn.completed\"}\n").unwrap();
        assert_eq!(reader.read(&root).tasks[0].last_line_turn, TurnState::Done);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reads_demo_runtime_metadata_and_events() {
        let info = StarterReader::default().read(&demo());
        assert_eq!(info.roles.len(), 4);
        assert_eq!(info.roles[0].role, "Director");
        assert_eq!(info.roles[0].session_id, None);
        let one = info
            .tasks
            .iter()
            .find(|task| task.task_id == "TASK-001")
            .unwrap();
        assert_eq!(one.task_state, Some(TaskState::Completed));
        assert_eq!(one.last_line_turn, TurnState::Done);
        assert_eq!(
            one.thread_id.as_deref(),
            Some("11111111-1111-4111-8111-111111111111")
        );
        assert_eq!(one.workdir, "workspace root");
        assert_eq!(one.tokens.input, Some(12));
        let two = info
            .tasks
            .iter()
            .find(|task| task.task_id == "TASK-002")
            .unwrap();
        assert_eq!(two.task_state, Some(TaskState::Partial));
        assert_eq!(two.last_line_turn, TurnState::Failed { rate_limited: true });
        let three = info
            .tasks
            .iter()
            .find(|task| task.task_id == "TASK-003")
            .unwrap();
        assert_eq!(three.last_line_turn, TurnState::Unknown);
    }

    #[test]
    fn missing_runtime_is_empty_and_malformed_lines_are_ignored() {
        assert!(
            StarterReader::default()
                .read(&demo().join("absent"))
                .tasks
                .is_empty()
        );
        let mut accumulator = EventAccumulator::default();
        accumulator.feed("not json");
        accumulator.feed(r#"{"type":"turn.started"}"#);
        assert_eq!(accumulator.turn, TurnState::InProgress);
    }

    #[test]
    fn worker_rows_may_start_with_a_name() {
        const THREAD: &str = "22222222-2222-4222-8222-222222222222";
        let row = format!("TASK-021 | scanner | gpt | low | . | thread: {THREAD}");
        for name in [
            "",
            "TASK-021 reviewer: scanner tick | ",
            "reviewer: scanner | ",
        ] {
            let workers = parse_workers(&format!("{name}{row}"));
            let task = &workers["TASK-021"];
            assert_eq!(task.area, "scanner");
            assert_eq!(task.thread_id.as_deref(), Some(THREAD));
        }
        // An area may itself mention a task.
        let workers = parse_workers(&row.replace("scanner", "TASK-020 follow-up"));
        assert_eq!(workers["TASK-021"].area, "TASK-020 follow-up");
    }

    #[test]
    fn claude_workers_without_a_thread_are_left_out() {
        const THREAD: &str = "22222222-2222-4222-8222-222222222222";
        let root = std::env::temp_dir().join(format!("max-claude-rows-{}", std::process::id()));
        let dir = root.join(".runtime/tasks/TASK-005");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            root.join(".runtime/workers.md"),
            format!(
                "TASK-001 | review | claude sonnet | medium | . | subagent\n\
                 TASK-002 | review | Claude Opus | medium | . | subagent\n\
                 TASK-003 | code | gpt | low | . | thread: pending\n\
                 TASK-004 | code | CLAUDE | low | . | thread: {THREAD}\n\
                 TASK-005 | code | claude | low | . | subagent\n\
                 TASK-006 | code | abcdeé | low | . | subagent\n"
            ),
        )
        .unwrap();
        fs::write(
            dir.join("events.jsonl"),
            format!("{{\"type\":\"thread.started\",\"thread_id\":\"{THREAD}\"}}\n"),
        )
        .unwrap();
        let ids: Vec<_> = StarterReader::default()
            .read(&root)
            .tasks
            .into_iter()
            .map(|task| task.task_id)
            .collect();
        assert_eq!(ids, ["TASK-003", "TASK-004", "TASK-005", "TASK-006"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn worker_rows_match_task_ids_and_events_override_the_worker_thread() {
        let info = StarterReader::default().read(&demo());
        let [one, two, three] = info.tasks.as_slice() else {
            panic!("expected three fixture tasks");
        };
        assert_eq!(one.area, "Worker A");
        assert_eq!(two.area, "Worker B");
        assert_eq!(two.effort, "high");
        assert_eq!(
            two.thread_id.as_deref(),
            Some("22222222-2222-4222-8222-222222222222")
        );
        assert!(three.area.is_empty());
    }
}
