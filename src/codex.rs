use crate::{
    model::{ProcState, Provider, Session, Tokens, TurnState},
    store,
};
use serde_json::Value;
use std::{
    collections::HashMap,
    env, fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub fn codex_home() -> Option<PathBuf> {
    env::var_os("CODEX_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|home| home.join(".codex")))
}

#[derive(Default)]
pub struct Rollouts {
    days: Vec<PathBuf>,
    cached: HashMap<PathBuf, RolloutDay>,
    by_thread: HashMap<String, PathBuf>,
}

struct RolloutDay {
    modified: Option<SystemTime>,
    files: Vec<PathBuf>,
}

impl Rollouts {
    pub fn discover(&mut self, home: &Path) {
        let days: Vec<_> = date_folders(home).collect();
        let mut changed = days != self.days;
        let mut previous = std::mem::take(&mut self.cached);
        for (i, day) in days.iter().enumerate() {
            let modified = store::entry_metadata(day).and_then(|metadata| metadata.modified().ok());
            // Directory mtimes can lag on NTFS, so the two newest days are always relisted.
            if let Some(cached) = previous.remove(day)
                && i >= 2
                && modified.is_some()
                && cached.modified == modified
            {
                self.cached.insert(day.clone(), cached);
            } else {
                changed = true;
                if let Some(files) = files_in_day(day) {
                    self.cached
                        .insert(day.clone(), RolloutDay { modified, files });
                }
            }
        }
        self.days = days;

        // The index answers all historical lookups, including misses, until a directory changes.
        if changed {
            let mut by_thread = HashMap::new();
            for path in self.recent(usize::MAX) {
                let Some(id) = path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.strip_prefix("rollout-"))
                    .and_then(|name| name.get("YYYY-MM-DDTHH-MM-SS".len()..))
                    .and_then(|name| name.strip_prefix('-'))
                else {
                    continue;
                };
                by_thread
                    .entry(id.to_owned())
                    .or_insert_with(|| path.clone());
            }
            self.by_thread = by_thread;
        }
    }

    pub fn recent(&self, max_days: usize) -> impl Iterator<Item = &PathBuf> {
        self.days
            .iter()
            .take(max_days)
            .filter_map(|day| self.cached.get(day))
            .flat_map(|day| &day.files)
    }

    pub fn find_rollout(&self, thread_id: &str) -> Option<&PathBuf> {
        self.by_thread.get(thread_id)
    }
}

fn date_folders(home: &Path) -> impl Iterator<Item = PathBuf> {
    store::entry_metadata(home)
        .filter(|metadata| metadata.is_dir())
        .map(|_| date_dirs(&home.join("sessions"), 4, 1..=9999))
        .unwrap_or_default()
        .into_iter()
        .flat_map(|year| date_dirs(&year, 2, 1..=12))
        .flat_map(|month| date_dirs(&month, 2, 1..=31))
}

fn date_dirs(path: &Path, width: usize, range: std::ops::RangeInclusive<u32>) -> Vec<PathBuf> {
    if !store::entry_metadata(path).is_some_and(|metadata| metadata.is_dir()) {
        return Vec::new();
    }
    let mut dirs: Vec<_> = fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                return false;
            };
            name.len() == width
                && number(name).is_some_and(|n| range.contains(&n))
                && store::entry_metadata(&entry.path()).is_some_and(|metadata| metadata.is_dir())
        })
        .map(|entry| entry.path())
        .collect();
    dirs.sort_unstable_by(|a, b| b.cmp(a));
    dirs
}

fn files_in_day(path: &Path) -> Option<Vec<PathBuf>> {
    if !store::entry_metadata(path)?.is_dir() {
        return None;
    }
    let mut files: Vec<_> = fs::read_dir(path)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("rollout-") && name.ends_with(".jsonl"))
                && store::entry_metadata(&entry.path()).is_some_and(|metadata| metadata.is_file())
        })
        .map(|entry| entry.path())
        .collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    Some(files)
}

pub fn thread_names(home: &Path) -> HashMap<String, String> {
    let path = home.join("session_index.jsonl");
    if store::file_metadata(home, &path).is_none() {
        return HashMap::new();
    }
    let Ok(file) = fs::File::open(path) else {
        return HashMap::new();
    };
    let mut names = HashMap::new();
    for line in BufReader::new(file).split(b'\n').map_while(Result::ok) {
        let Ok(row) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let (Some(id), Some(name), Some(updated)) = (
            row["id"].as_str(),
            row["thread_name"].as_str(),
            row["updated_at"].as_str().and_then(timestamp),
        ) else {
            continue;
        };
        let entry = names
            .entry(id.to_owned())
            .or_insert_with(|| (updated, name.to_owned()));
        if updated >= entry.0 {
            *entry = (updated, name.to_owned());
        }
    }
    names
        .into_iter()
        .map(|(id, (_, name))| (id, name))
        .collect()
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
    model: Option<String>,
    effort: Option<String>,
    tokens: Tokens,
    turn_id: Option<String>,
    turn_state: TurnState,
}

impl CodexFile {
    pub fn feed(&mut self, line: &str) {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if let Some(time) = row["timestamp"].as_str().and_then(timestamp) {
            self.last_activity = Some(time);
        }
        let payload = &row["payload"];
        match row["type"].as_str() {
            Some("session_meta") if payload["id"].as_str().is_some() => {
                self.id = string(&payload["id"]);
                self.cwd = string(&payload["cwd"]);
                self.start = payload["timestamp"].as_str().and_then(timestamp);
                self.kind = Some(session_kind(payload));
                let spawn = &payload["source"]["subagent"]["thread_spawn"];
                self.parent_id = string(&payload["parent_thread_id"])
                    .or_else(|| string(&spawn["parent_thread_id"]));
                self.nickname =
                    string(&payload["agent_nickname"]).or_else(|| string(&spawn["agent_nickname"]));
                self.role = string(&payload["agent_role"]).or_else(|| string(&spawn["agent_role"]));
            }
            Some("turn_context") => {
                if let Some(model) = string(&payload["model"]) {
                    self.model = Some(model);
                }
                if let Some(effort) = string(&payload["effort"]) {
                    self.effort = Some(effort);
                }
            }
            Some("event_msg") => self.event(payload["type"].as_str(), payload),
            event => self.event(event, payload),
        }
    }

    fn event(&mut self, event: Option<&str>, payload: &Value) {
        let turn_id = payload["turn_id"].as_str();
        let state = match event {
            Some("token_count") => {
                let usage = &payload["info"]["total_token_usage"];
                let tokens = usage_tokens(usage);
                if tokens.has_counts() {
                    self.tokens = tokens;
                }
                return;
            }
            Some("task_started") => {
                self.turn_id = turn_id.map(str::to_owned);
                self.turn_state = TurnState::InProgress;
                return;
            }
            Some("task_complete") => TurnState::Done,
            Some("turn_aborted") => TurnState::Interrupted,
            Some("error") if mentions_limit(payload) => TurnState::Failed { rate_limited: true },
            Some("failure" | "task_failed" | "turn_failed" | "turn.failed") => TurnState::Failed {
                rate_limited: mentions_limit(payload),
            },
            _ => return,
        };
        // An explicit ID for an older turn cannot close the current one.
        if let (Some(current), Some(event)) = (self.turn_id.as_deref(), turn_id)
            && current != event
        {
            return;
        }
        if let Some(id) = turn_id {
            self.turn_id = Some(id.to_owned());
        }
        self.turn_state = state;
    }

    pub fn kind(&self) -> Option<&str> {
        self.kind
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
            git_branch: None,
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

fn string(value: &Value) -> Option<String> {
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

fn timestamp(value: &str) -> Option<SystemTime> {
    let (date, clock) = value.split_once('T')?;
    let (year, date) = date.split_once('-')?;
    let (month, day) = date.split_once('-')?;
    let (year, month, day) = (number(year)?, number(month)?, number(day)?);
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let month_days = [
        31,
        28 + u32::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let month_index = month.checked_sub(1)? as usize;
    if !(1..=*month_days.get(month_index)?).contains(&day) || year == 0 {
        return None;
    }
    let days_before_year = |year: i64| {
        let previous = year - 1;
        365 * previous + previous / 4 - previous / 100 + previous / 400
    };
    let days = days_before_year(i64::from(year)) - days_before_year(1970)
        + i64::from(month_days[..month_index].iter().sum::<u32>() + day - 1);

    let (clock, offset) = if let Some(utc) = clock.strip_suffix('Z') {
        (utc, 0)
    } else {
        let sign = clock.find(['+', '-'])?;
        let (clock, zone) = clock.split_at(sign);
        let (hours, minutes) = zone[1..].split_once(':')?;
        let offset = hours_minutes(hours, minutes)?;
        (
            clock,
            if zone.starts_with('-') {
                -offset
            } else {
                offset
            },
        )
    };
    let (hours, clock) = clock.split_once(':')?;
    let (minutes, seconds) = clock.split_once(':')?;
    let (seconds, fraction) = seconds.split_once('.').unwrap_or((seconds, "0"));
    let seconds = number(seconds)?;
    if seconds >= 60 || fraction.len() > 9 {
        return None;
    }
    let nanos = number(fraction)? * 10_u32.pow(9 - fraction.len() as u32);
    let seconds = days * 86_400 + hours_minutes(hours, minutes)? + i64::from(seconds) - offset;
    if seconds < 0 {
        UNIX_EPOCH
            .checked_sub(Duration::from_secs(seconds.unsigned_abs()))?
            .checked_add(Duration::from_nanos(u64::from(nanos)))
    } else {
        UNIX_EPOCH.checked_add(Duration::new(seconds as u64, nanos))
    }
}

fn hours_minutes(hours: &str, minutes: &str) -> Option<i64> {
    let (hours, minutes) = (number(hours)?, number(minutes)?);
    (hours < 24 && minutes < 60).then(|| i64::from(hours * 3600 + minutes * 60))
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPLETED: &str = "11111111-1111-4111-8111-111111111111";
    const IN_PROGRESS: &str = "22222222-2222-4222-8222-222222222222";
    const ABORTED: &str = "33333333-3333-4333-8333-333333333333";
    const RESUMED: &str = "44444444-4444-4444-8444-444444444444";
    const CHILD: &str = "55555555-5555-4555-8555-555555555555";

    fn fixture_home() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/home/.codex")
    }

    fn fixture(id: &str) -> CodexFile {
        let mut rollouts = Rollouts::default();
        rollouts.discover(&fixture_home());
        let path = rollouts.find_rollout(id).unwrap();
        let mut file = CodexFile::default();
        for line in fs::read_to_string(path).unwrap().lines() {
            file.feed(line);
        }
        file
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

    #[test]
    fn parses_timestamp_offsets_and_fractional_seconds() {
        assert_eq!(
            timestamp("1969-12-31T18:59:59.9999999-05:00"),
            UNIX_EPOCH.checked_sub(Duration::from_nanos(100))
        );
        assert_eq!(
            timestamp("1970-01-01T01:00:00.02+01:00"),
            UNIX_EPOCH.checked_add(Duration::from_millis(20))
        );
        assert!(timestamp("2026-02-29T12:00:00Z").is_none());
    }

    #[test]
    fn oversized_clock_fields_are_rejected_without_overflow() {
        assert!(timestamp("2026-12-13T4294967295:00:00Z").is_none());
        assert!(timestamp("2026-12-13T00:00:00+00:4294967295").is_none());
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
    fn lists_only_the_newest_date_folders_and_finds_old_rollouts() {
        let home = TempHome::new("rollouts");
        let mut fixtures = Rollouts::default();
        fixtures.discover(&fixture_home());
        let mut expected = Vec::new();
        for (day, id) in [
            ("2025/12/31", ABORTED),
            ("2026/01/01", IN_PROGRESS),
            ("2026/12/13", COMPLETED),
        ] {
            let dir = home.0.join("sessions").join(day);
            fs::create_dir_all(&dir).unwrap();
            let original = fixtures.find_rollout(id).unwrap();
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
        rollouts.discover(&home.0);
        assert_eq!(rollouts.recent(0).count(), 0);
        assert_eq!(rollouts.recent(1).count(), 0);
        assert_eq!(
            rollouts.recent(3).collect::<Vec<_>>(),
            [&expected[2], &expected[1]]
        );
        assert_eq!(rollouts.find_rollout(ABORTED), Some(&expected[0]));
        assert!(rollouts.find_rollout(CHILD).is_none());

        let original = fixtures.find_rollout(CHILD).unwrap();
        let new_rollout = empty.join(original.file_name().unwrap());
        fs::copy(original, &new_rollout).unwrap();
        rollouts.discover(&home.0);
        assert_eq!(rollouts.find_rollout(CHILD), Some(&new_rollout));
    }

    #[test]
    fn takes_thread_names_from_the_newest_index_rows() {
        assert!(thread_names(&fixture_home()).contains_key(COMPLETED));
        let home = TempHome::new("index");
        fs::write(
            home.0.join("session_index.jsonl"),
            concat!(
                "{\"id\":\"test\",\"thread_name\":\"recent\",\"updated_at\":\"2026-12-13T12:00:00.25Z\"}\n",
                "invalid row\n",
                "{\"id\":\"test\",\"thread_name\":\"old\",\"updated_at\":\"2026-12-13T13:00:00+01:00\"}\n",
            ),
        ).unwrap();
        assert_eq!(
            thread_names(&home.0).get("test").map(String::as_str),
            Some("recent")
        );
    }
}
