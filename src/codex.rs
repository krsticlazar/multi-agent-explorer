use crate::{
    localtime::parse_timestamp,
    model::{ProcState, Provider, Session, Tokens, TurnState},
    scan::Source,
    store,
};
use serde_json::Value;
use std::{
    collections::HashMap,
    env, fs,
    io::BufReader,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub fn codex_home() -> Option<PathBuf> {
    env::var_os("CODEX_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|home| home.join(".codex")))
}

/// Every rollout file, listed per day folder.
#[derive(Default)]
pub struct Rollouts(HashMap<PathBuf, RolloutDay>);

struct RolloutDay {
    modified: Option<SystemTime>,
    files: Vec<PathBuf>,
}

impl Rollouts {
    pub fn discover(&mut self, home: &Path, source: &Source) {
        let mut previous = std::mem::take(&mut self.0);
        for (i, day) in date_folders(home, source).enumerate() {
            let modified = source
                .entry(&day)
                .and_then(|metadata| metadata.modified().ok());
            // Directory mtimes can lag on NTFS, so the two newest days are always relisted.
            if let Some(cached) = previous.remove(&day)
                && i >= 2
                && modified.is_some()
                && cached.modified == modified
            {
                self.0.insert(day, cached);
            } else if let Some(files) = files_in_day(&day, source) {
                self.0.insert(day, RolloutDay { modified, files });
            }
        }
    }

    pub fn files(&self) -> impl Iterator<Item = &PathBuf> {
        self.0.values().flat_map(|day| &day.files)
    }
}

fn date_folders(home: &Path, source: &Source) -> impl Iterator<Item = PathBuf> {
    // The store root itself may be a link; only entries below it must not be.
    date_dirs(source, &home.join("sessions"), 4, 1..=9999)
        .into_iter()
        .flat_map(|year| date_dirs(source, &year, 2, 1..=12))
        .flat_map(|month| date_dirs(source, &month, 2, 1..=31))
}

fn date_dirs(
    source: &Source,
    path: &Path,
    width: usize,
    range: std::ops::RangeInclusive<u32>,
) -> Vec<PathBuf> {
    let mut dirs: Vec<_> = source
        .entries(path)
        .filter(|entry| {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                return false;
            };
            name.len() == width
                && number(name).is_some_and(|n| range.contains(&n))
                && source.listed(entry).is_some_and(|kind| kind.is_dir())
        })
        .map(|entry| entry.path())
        .collect();
    dirs.sort_unstable_by(|a, b| b.cmp(a));
    dirs
}

fn files_in_day(path: &Path, source: &Source) -> Option<Vec<PathBuf>> {
    let local = Source::default();
    let mut files: Vec<_> = local
        .entries(path)
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|name| {
                name.starts_with("rollout-")
                    && (name.ends_with(".jsonl") || name.ends_with(".jsonl.zst"))
            }) && local.listed(entry).is_some_and(|kind| kind.is_file())
        })
        .map(|entry| entry.path())
        .collect();
    // While Codex converts a file both forms exist; the plain one sorts first and is the live one.
    files.sort_unstable();
    files.dedup_by(|file, plain| store::is_compressed(file) && file.with_extension("") == *plain);
    if local.failed() {
        source.fail();
        None
    } else {
        Some(files)
    }
}

#[derive(Default)]
pub struct Names {
    stamp: Option<store::Stamp>,
    pub entries: HashMap<String, String>,
}

impl Names {
    pub fn refresh(&mut self, home: &Path, source: &Source) -> std::io::Result<()> {
        let path = home.join("session_index.jsonl");
        let Some(meta) = source.file(home, &path) else {
            *self = Self::default();
            return Ok(());
        };
        let stamp = store::Stamp::new(&meta);
        if self.stamp == Some(stamp) && meta.modified().is_ok() {
            return Ok(());
        }
        let mut reader = BufReader::new(fs::File::open(path)?);
        let mut line = Vec::new();
        let mut names = HashMap::new();
        while store::read_line(&mut reader, &mut line)? != 0 {
            let Ok(row) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            if let (Some(id), Some(name)) = (row["id"].as_str(), row["thread_name"].as_str())
                && !id.trim().is_empty()
                && !name.trim().is_empty()
            {
                names.insert(id.to_owned(), name.to_owned());
            }
        }
        self.entries = names;
        self.stamp = Some(stamp);
        Ok(())
    }
}

#[derive(Default)]
pub struct Attempt {
    pub id: Option<String>,
    pub started: Option<SystemTime>,
    pub updated: Option<SystemTime>,
    pub prior_usage: bool,
    pub usage_id: Option<String>,
}

#[derive(Default)]
pub struct CodexFile {
    id: Option<String>,
    cwd: Option<String>,
    start: Option<SystemTime>,
    last_activity: Option<SystemTime>,
    parent_id: Option<String>,
    nickname: Option<String>,
    role: Option<String>,
    kind: Option<&'static str>,
    label: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    git_branch: Option<String>,
    tokens: Tokens,
    pub attempt: Attempt,
    turn_state: TurnState,
}

impl CodexFile {
    pub fn feed(&mut self, line: &str) {
        if let Some(timestamp) = bulk_row(line) {
            self.last_activity = parse_timestamp(timestamp).or(self.last_activity);
            return;
        }
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let timestamp = row["timestamp"].as_str().and_then(parse_timestamp);
        if let Some(time) = timestamp {
            self.last_activity = Some(time);
        }
        let payload = &row["payload"];
        match row["type"].as_str() {
            // A forked thread's file repeats the header of its source; the first header is its own.
            Some("session_meta")
                if self.id.is_some() && payload["id"].as_str() != self.id.as_deref() => {}
            Some("session_meta") if payload["id"].as_str().is_some() => {
                self.id = string(&payload["id"]);
                self.git_branch = string(&payload["git"]["branch"]);
                self.cwd = string(&payload["cwd"]);
                self.start = payload["timestamp"].as_str().and_then(parse_timestamp);
                self.kind = Some(session_kind(payload));
                let spawn = &payload["source"]["subagent"]["thread_spawn"];
                self.parent_id = string(&payload["parent_thread_id"])
                    .or_else(|| string(&spawn["parent_thread_id"]))
                    .or_else(|| Some(claude_label(payload)?.0));
                self.label = claude_label(payload).and(string(&payload["thread_source"]));
                self.nickname = string(&payload["agent_nickname"])
                    .or_else(|| string(&spawn["agent_nickname"]))
                    .or_else(|| claude_label(payload)?.1);
                // Newer Codex leaves agent_role null; the spawn label is the agent_path tail.
                let path = payload["agent_path"]
                    .as_str()
                    .or(spawn["agent_path"].as_str());
                self.role = string(&payload["agent_role"])
                    .or_else(|| string(&spawn["agent_role"]))
                    .or_else(|| {
                        let label = path?.rsplit('/').next()?;
                        (!label.is_empty()).then(|| label.to_owned())
                    });
            }
            Some("turn_context") => {
                if let Some(model) = string(&payload["model"]) {
                    self.model = Some(model);
                    self.effort = string(&payload["effort"]);
                }
            }
            Some("event_msg") => self.event(payload["type"].as_str(), payload, timestamp),
            event => self.event(event, payload, timestamp),
        }
    }

    fn event(&mut self, event: Option<&str>, payload: &Value, timestamp: Option<SystemTime>) {
        let turn_id = payload["turn_id"].as_str();
        let state = match event {
            Some("thread_settings_applied") => {
                let settings = &payload["thread_settings"];
                if self.id.is_some()
                    && payload["thread_id"].as_str() == self.id.as_deref()
                    && let Some(model) = string(&settings["model"])
                {
                    self.model = Some(model);
                    self.effort = string(&settings["reasoning_effort"]);
                }
                return;
            }
            Some("token_count") => {
                if turn_id
                    .zip(self.attempt.id.as_deref())
                    .is_some_and(|(a, b)| a != b)
                {
                    return;
                }
                let usage = &payload["info"]["total_token_usage"];
                let tokens = usage_tokens(usage);
                if tokens.has_counts() {
                    self.tokens = tokens;
                    self.attempt.prior_usage = false;
                    self.attempt.usage_id = turn_id.map(str::to_owned);
                }
                return;
            }
            Some("task_started") => {
                self.attempt.started = timestamp;
                self.attempt.updated = timestamp;
                self.attempt.prior_usage = self.tokens.has_counts();
                self.attempt.id = turn_id.map(str::to_owned);
                self.turn_state = TurnState::InProgress;
                return;
            }
            Some("task_complete") if !payload["error"].is_null() => TurnState::Failed {
                rate_limited: mentions_limit(&payload["error"]),
            },
            Some("task_complete") => TurnState::Done,
            Some("turn_aborted") => TurnState::Interrupted,
            Some("error") if mentions_limit(payload) => TurnState::Failed { rate_limited: true },
            Some("failure" | "task_failed" | "turn_failed" | "turn.failed") => TurnState::Failed {
                rate_limited: mentions_limit(payload),
            },
            _ => return,
        };
        // An explicit ID for an older turn cannot close the current one.
        if let (Some(current), Some(event)) = (self.attempt.id.as_deref(), turn_id)
            && current != event
        {
            return;
        }
        if let Some(id) = turn_id {
            self.attempt.id = Some(id.to_owned());
        }
        self.attempt.updated = timestamp.or(self.attempt.updated);
        self.turn_state = state;
    }

    pub fn kind(&self) -> Option<&str> {
        self.kind
    }

    /// The whole `--thread-source` value of a run that a Claude session started.
    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }

    pub fn cwd(&self) -> Option<&str> {
        self.cwd.as_deref()
    }

    pub fn session(&self) -> Option<Session> {
        Some(Session {
            provider: Provider::Codex,
            id: self.id.clone()?,
            name: self.nickname.clone(),
            role: self.role.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            cwd: self.cwd.clone(),
            git_branch: self.git_branch.clone(),
            parent_id: self.parent_id.clone(),
            task_id: None,
            start: self.start,
            last_activity: self.last_activity,
            tokens: self.tokens.clone(),
            proc_state: ProcState::Unknown,
            turn_state: self.turn_state,
            task_state: None,
        })
    }
}

/// The Claude session that started a `codex exec` run, and the run's name, from
/// `--thread-source "claude:<session-id>[:<name>]"`. Codex itself records neither.
fn claude_label(payload: &Value) -> Option<(String, Option<String>)> {
    let label = payload["thread_source"].as_str()?.strip_prefix("claude:")?;
    let (id, name) = label.split_once(':').unwrap_or((label, ""));
    let name = Some(name.trim()).filter(|name| !name.is_empty());
    crate::proc::thread_id(id).then(|| (id.to_owned(), name.map(str::to_owned)))
}

/// The timestamp of a row that carries only conversation content. Such rows are most of a
/// rollout, so recognizing them by prefix avoids parsing them. Any other layout is parsed.
fn bulk_row(line: &str) -> Option<&str> {
    let (timestamp, rest) = line.strip_prefix(r#"{"timestamp":""#)?.split_once('"')?;
    let rest = rest.strip_prefix(r#","ordinal":"#).map_or(rest, |rest| {
        rest.trim_start_matches(|c: char| c.is_ascii_digit())
    });
    let kind = rest.strip_prefix(r#","type":""#)?;
    [
        r#"response_item""#,
        r#"world_state""#,
        r#"token_usage_record""#,
        r#"event_msg","payload":{"type":"item_completed""#,
    ]
    .iter()
    .any(|bulk| kind.starts_with(bulk))
    .then_some(timestamp)
}

pub fn string(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn session_kind(payload: &Value) -> &'static str {
    let source = &payload["source"];
    let originator = payload["originator"].as_str();
    if source.get("subagent").is_some()
        || source["type"].as_str() == Some("subagent")
        || source.as_str() == Some("subagent")
    {
        "subagent"
    } else if originator == Some("Codex Desktop") || source.as_str() == Some("vscode") {
        "desktop"
    } else if originator == Some("codex_exec") || source.as_str() == Some("exec") {
        "exec"
    } else {
        "cli"
    }
}

pub fn usage_tokens(usage: &Value) -> Tokens {
    Tokens {
        input: usage["input_tokens"].as_u64(),
        cached_input: usage["cached_input_tokens"].as_u64(),
        output: usage["output_tokens"].as_u64(),
        reasoning: usage["reasoning_output_tokens"].as_u64(),
    }
}

pub fn mentions_limit(payload: &Value) -> bool {
    if let Some(code) = payload["codex_error_info"].as_str() {
        match code {
            "usage_limit_exceeded" | "rate_limit_exceeded" => return true,
            "other" => {}
            _ => return false,
        }
    }
    let error = &payload["error"];
    [
        &payload["message"],
        &payload["code"],
        &payload["codex_error_info"],
        error,
        &error["message"],
        &error["code"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    .any(|message| {
        let normalized = message.to_ascii_lowercase().replace(['_', '-'], " ");
        normalized.contains("rate limit") || normalized.contains("usage limit")
    })
}

fn number(value: &str) -> Option<u32> {
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| value.parse().ok())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    const COMPLETED: &str = "11111111-1111-4111-8111-111111111111";
    const IN_PROGRESS: &str = "22222222-2222-4222-8222-222222222222";
    const ABORTED: &str = "33333333-3333-4333-8333-333333333333";
    const RESUMED: &str = "44444444-4444-4444-8444-444444444444";
    const CHILD: &str = "55555555-5555-4555-8555-555555555555";

    fn fixture_home() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/home/.codex")
    }

    fn rollout<'a>(rollouts: &'a Rollouts, id: &str) -> &'a PathBuf {
        let name = format!("{id}.jsonl");
        rollouts
            .files()
            .find(|path| path.to_string_lossy().ends_with(&name))
            .unwrap()
    }

    fn fixture(id: &str) -> CodexFile {
        let mut rollouts = Rollouts::default();
        rollouts.discover(&fixture_home(), &Source::default());
        let path = rollout(&rollouts, id);
        let mut file = CodexFile::default();
        for line in fs::read_to_string(path).unwrap().lines() {
            file.feed(line);
        }
        file
    }

    #[test]
    fn metadata_and_settings_follow_file_order() {
        let mut file = CodexFile::default();
        file.feed(r#"{"type":"session_meta","payload":{"id":"a","git":{"branch":"demo"}}}"#);
        file.feed(r#"{"type":"turn_context","payload":{"model":"one","effort":"high"}}"#);
        file.feed(r#"{"type":"turn_context","payload":{"model":"two"}}"#);
        assert_eq!(file.session().unwrap().git_branch.as_deref(), Some("demo"));
        assert_eq!(file.effort, None);
        for id in ["a", "b"] {
            file.feed(&format!(r#"{{"type":"event_msg","payload":{{"type":"thread_settings_applied","thread_id":"{id}","thread_settings":{{"model":"{id}","reasoning_effort":"low"}}}}}}"#));
        }
        assert_eq!(file.model.as_deref(), Some("a"));
        assert_eq!(file.effort.as_deref(), Some("low"));
    }

    #[test]
    fn terminal_error_belongs_to_its_turn() {
        let mut file = CodexFile::default();
        file.feed(r#"{"type":"task_started","payload":{"turn_id":"now"}}"#);
        file.feed(
            r#"{"type":"task_complete","payload":{"turn_id":"old","error":{"message":"failed"}}}"#,
        );
        assert_eq!(file.turn_state, TurnState::InProgress);
        for (error, expected) in [
            ("null", TurnState::Done),
            (
                r#"{"message":"failed"}"#,
                TurnState::Failed {
                    rate_limited: false,
                },
            ),
            (
                r#"{"codex_error_info":"usage_limit_exceeded"}"#,
                TurnState::Failed { rate_limited: true },
            ),
            (
                r#"{"codex_error_info":"rate_limit_exceeded"}"#,
                TurnState::Failed { rate_limited: true },
            ),
        ] {
            file.feed(&format!(r#"{{"type":"event_msg","payload":{{"type":"task_complete","turn_id":"now","error":{error}}}}}"#));
            assert_eq!(file.turn_state, expected);
        }
    }

    #[test]
    fn reads_turn_outcomes_and_exec_metadata() {
        for (id, expected) in [
            (COMPLETED, TurnState::Done),
            (IN_PROGRESS, TurnState::InProgress),
            (ABORTED, TurnState::Interrupted),
        ] {
            let file = fixture(id);
            let session = file.session().unwrap();
            assert_eq!(session.id, id);
            assert_eq!(session.provider, Provider::Codex);
            assert_eq!(session.turn_state, expected);
            assert_eq!(session.proc_state, ProcState::Unknown);
            assert_eq!(session.cwd.as_deref(), Some(r"C:\proj\demo"));
            assert_eq!(session.model.as_deref(), Some("synthetic-model"));
            assert_eq!(session.effort.as_deref(), Some("medium"));
            assert_eq!(file.kind(), Some("exec"));
            let expected_time = UNIX_EPOCH.checked_add(Duration::from_secs(1_797_163_200));
            assert_eq!(session.start, expected_time);
            assert_eq!(session.last_activity, expected_time);
        }
    }

    #[test]
    fn keeps_the_last_cumulative_snapshot_on_resume() {
        let mut file = fixture(RESUMED);
        file.feed(r#"{"timestamp":"2026-12-13T12:00:01Z","type":"event_msg","payload":{"type":"token_count","info":null}}"#);
        file.feed(r#"{"timestamp":"2026-12-13T12:00:02Z""#);
        let session = file.session().unwrap();
        assert_eq!(session.turn_state, TurnState::Done);
        assert_eq!(
            session.last_activity,
            session
                .start
                .and_then(|start| start.checked_add(Duration::from_secs(1)))
        );
        assert_eq!(session.tokens.input, Some(20));
        assert_eq!(session.tokens.cached_input, Some(0));
        assert_eq!(session.tokens.output, Some(2));
        assert_eq!(session.tokens.reasoning, Some(0));
    }

    #[test]
    fn links_a_subagent_to_its_parent() {
        let child = fixture(CHILD);
        assert_eq!(child.kind(), Some("subagent"));
        assert_eq!(
            child.session().unwrap().parent_id.as_deref(),
            Some(COMPLETED)
        );

        // Interactive spawn (Codex 0.175 shape): null agent_role, label in agent_path.
        let spawned = fixture("66666666-6666-4666-8666-666666666666");
        assert_eq!(spawned.kind(), Some("subagent"));
        let session = spawned.session().unwrap();
        assert_eq!(session.parent_id.as_deref(), Some(COMPLETED));
        assert_eq!(session.name.as_deref(), Some("Sample"));
        assert_eq!(session.role.as_deref(), Some("sample-reader"));
    }

    #[test]
    fn ignores_invalid_lines_and_old_turn_completions() {
        let mut file = CodexFile::default();
        file.feed(r#"{"type":"session_meta","payload":{"id":"#);
        assert!(file.session().is_none());
        file.feed(r#"{"type":"session_meta","payload":{"id":"test","source":"cli","originator":"Codex Desktop","agent_role":"reviewer","agent_nickname":"sample"}}"#);
        assert_eq!(file.kind(), Some("desktop"));
        let session = file.session().unwrap();
        assert_eq!(session.role.as_deref(), Some("reviewer"));
        assert_eq!(session.name.as_deref(), Some("sample"));
        file.feed(r#"{"type":"event_msg","payload":{"type":"task_started","turn_id":"current"}}"#);
        file.feed(r#"{"type":"event_msg","payload":{"type":"task_complete","turn_id":"older"}}"#);
        assert_eq!(file.session().unwrap().turn_state, TurnState::InProgress);
        file.feed(
            r#"{"type":"event_msg","payload":{"type":"error","message":"Usage limit reached"}}"#,
        );
        assert_eq!(
            file.session().unwrap().turn_state,
            TurnState::Failed { rate_limited: true }
        );
        file.feed(r#"{"type":"event_msg","payload":{"type":"task_started","turn_id":"next"}}"#);
        file.feed(r#"{"type":"event_msg","payload":{"type":"task_failed","turn_id":"next"}}"#);
        assert_eq!(
            file.session().unwrap().turn_state,
            TurnState::Failed {
                rate_limited: false
            }
        );
    }

    struct TempHome(PathBuf);

    impl TempHome {
        fn new(label: &str) -> Self {
            let path = env::temp_dir().join(format!(
                "max-codex-{label}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempHome {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn lists_every_date_folder_and_new_files() {
        let home = TempHome::new("rollouts");
        let mut fixtures = Rollouts::default();
        fixtures.discover(&fixture_home(), &Source::default());
        let mut expected = Vec::new();
        for (day, id) in [
            ("2025/12/31", ABORTED),
            ("2026/01/01", IN_PROGRESS),
            ("2026/12/13", COMPLETED),
        ] {
            let dir = home.0.join("sessions").join(day);
            fs::create_dir_all(&dir).unwrap();
            let original = rollout(&fixtures, id);
            let copy = dir.join(original.file_name().unwrap());
            fs::copy(original, &copy).unwrap();
            expected.push(copy);
        }
        let junk = home.0.join("sessions/2026/12/99");
        fs::create_dir(&junk).unwrap();
        fs::write(junk.join("rollout-junk.jsonl"), "").unwrap();
        let empty = home.0.join("sessions/2026/12/14");
        fs::create_dir(&empty).unwrap();

        let mut rollouts = Rollouts::default();
        rollouts.discover(&home.0, &Source::default());
        let listed = |rollouts: &Rollouts| {
            let mut files: Vec<_> = rollouts.files().cloned().collect();
            files.sort_unstable();
            files
        };
        assert_eq!(listed(&rollouts), expected);

        let original = rollout(&fixtures, CHILD);
        let new_rollout = empty.join(original.file_name().unwrap());
        fs::copy(original, &new_rollout).unwrap();
        rollouts.discover(&home.0, &Source::default());
        expected.push(new_rollout);
        assert_eq!(listed(&rollouts), expected);
    }

    #[test]
    fn content_rows_only_move_the_last_activity() {
        let mut file = CodexFile::default();
        for kind in [
            r#""ordinal":7,"type":"response_item","payload":{"type":"task_complete"}"#,
            r#""type":"world_state","payload":{}"#,
            r#""type":"event_msg","payload":{"type":"item_completed"}"#,
        ] {
            let line = format!(r#"{{"timestamp":"2026-12-13T12:00:00Z",{kind}}}"#);
            assert_eq!(bulk_row(&line), Some("2026-12-13T12:00:00Z"), "{kind}");
            file.feed(&line);
        }
        assert_eq!(file.last_activity, parse_timestamp("2026-12-13T12:00:00Z"));
        assert_eq!(file.turn_state, TurnState::Unknown);
        for line in [
            r#"{"timestamp":"T","type":"event_msg","payload":{"type":"task_complete"}}"#,
            r#"{"timestamp":"T","type":"session_meta","payload":{"x":"response_item"}}"#,
            r#"{"type":"response_item"}"#,
        ] {
            assert_eq!(bulk_row(line), None, "{line}");
        }
    }

    #[test]
    fn a_label_names_the_claude_parent_and_the_run() {
        const CLAUDE: &str = "0f0e0d0c-1111-4222-8333-444455556666";
        let read = |label: &str, more: &str| {
            let mut file = CodexFile::default();
            file.feed(&format!(
                r#"{{"type":"session_meta","payload":{{"id":"run","thread_source":"{label}"{more}}}}}"#
            ));
            let session = file.session().unwrap();
            (session.parent_id, session.name, file.label.is_some())
        };
        let parent = Some(CLAUDE.to_owned());
        let label = format!("claude:{CLAUDE}");
        assert_eq!(read(&label, ""), (parent.clone(), None, true));
        assert_eq!(
            read(&format!("{label}:TASK-021 reviewer: scanner"), ""),
            (parent, Some("TASK-021 reviewer: scanner".into()), true)
        );
        // Codex's own parent wins, and an ordinary or unexpanded label names nobody.
        assert_eq!(
            read(&label, r#","parent_thread_id":"boss""#).0.as_deref(),
            Some("boss")
        );
        for other in ["user", "claude:", "claude:$CLAUDE_CODE_SESSION_ID:name"] {
            assert_eq!(read(other, ""), (None, None, false));
        }
    }

    #[test]
    fn a_fork_keeps_its_own_identity() {
        let mut file = CodexFile::default();
        file.feed(
            r#"{"type":"session_meta","payload":{"id":"fork","cwd":"new","git":{"branch":"a"}}}"#,
        );
        file.feed(r#"{"type":"session_meta","payload":{"id":"source","cwd":"old"}}"#);
        file.feed(
            r#"{"type":"session_meta","payload":{"id":"fork","cwd":"new","git":{"branch":"b"}}}"#,
        );
        let session = file.session().unwrap();
        assert_eq!(
            (session.id.as_str(), session.cwd.as_deref()),
            ("fork", Some("new"))
        );
        assert_eq!(session.git_branch.as_deref(), Some("b"));
    }

    #[test]
    fn takes_the_last_usable_thread_name() {
        let mut names = Names::default();
        names.refresh(&fixture_home(), &Source::default()).unwrap();
        assert!(names.entries.contains_key(COMPLETED));
        let address = names.entries[COMPLETED].as_ptr();
        names.refresh(&fixture_home(), &Source::default()).unwrap();
        assert_eq!(address, names.entries[COMPLETED].as_ptr());
        let home = TempHome::new("index");
        fs::write(
            home.0.join("session_index.jsonl"),
            concat!(
                "{\"id\":\"test\",\"thread_name\":\"recent\",\"updated_at\":\"2026-12-13T12:00:00.25Z\"}\n",
                "{\"id\":\"other\",\"thread_name\":\"final\"}\n",
                "{\"id\":\"other\",\"thread_name\":\" \"}\n",
                "{\"id\":\"test\",\"thread_name\":\"old\",\"updated_at\":\"2026-12-13T13:00:00+01:00\"}\n",
                "invalid row\n",
            ),
        ).unwrap();
        names.refresh(&home.0, &Source::default()).unwrap();
        assert_eq!(names.entries.get("test").map(String::as_str), Some("old"));
        assert_eq!(names.entries["other"], "final");
    }
}
