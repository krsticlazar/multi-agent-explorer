use crate::{
    model::{ProcState, Provider, Session, Tokens, TurnState},
    store,
};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{env, fs};

pub fn claude_home() -> Option<PathBuf> {
    let var = |name| env::var_os(name).filter(|value| !value.is_empty());
    if let Some(config) = var("CLAUDE_CONFIG_DIR") {
        return Some(config.into());
    }
    let (native, fallback) = if cfg!(windows) {
        ("USERPROFILE", "HOME")
    } else {
        ("HOME", "USERPROFILE")
    };
    Some(PathBuf::from(var(native).or_else(|| var(fallback))?).join(".claude"))
}

#[derive(Debug)]
pub struct LiveRecord {
    pub pid: u32,
    pub proc_start: Option<String>,
    pub session_id: String,
    pub cwd: Option<String>,
    pub status: Option<String>,
    pub name: Option<String>,
    pub entrypoint: Option<String>,
    pub started_at: Option<SystemTime>,
}

pub fn read_live(home: &Path) -> Vec<LiveRecord> {
    if !store::entry_metadata(home).is_some_and(|metadata| metadata.is_dir()) {
        return Vec::new();
    }
    entries(&home.join("sessions"), false)
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| {
            store::file_metadata(home, &path)?;
            let value: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
            // Only these allowlisted fields leave the parser.
            Some(LiveRecord {
                pid: value["pid"].as_u64()?.try_into().ok()?,
                proc_start: string(&value["procStart"]),
                session_id: string(&value["sessionId"])?,
                cwd: string(&value["cwd"]),
                status: string(&value["status"]),
                name: string(&value["name"]),
                entrypoint: string(&value["entrypoint"]),
                started_at: live_timestamp(&value["startedAt"]),
            })
        })
        .collect()
}

pub fn transcript_files(home: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if !store::entry_metadata(home).is_some_and(|metadata| metadata.is_dir()) {
        return files;
    }
    for project in entries(&home.join("projects"), true) {
        files.extend(entries(&project, false).filter(|path| is_jsonl(path)));
        for session in entries(&project, true) {
            files.extend(entries(&session.join("subagents"), false).filter(|path| {
                is_jsonl(path)
                    && path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .is_some_and(|stem| stem.starts_with("agent-"))
            }));
        }
    }
    files
}

fn entries(dir: &Path, directories: bool) -> impl Iterator<Item = PathBuf> + use<> {
    store::entry_metadata(dir)
        .filter(|metadata| metadata.is_dir())
        .and_then(|_| fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(move |entry| {
            let path = entry.path();
            let kind = store::entry_metadata(&path)?.file_type();
            (if directories {
                kind.is_dir()
            } else {
                kind.is_file()
            })
            .then_some(path)
        })
}

fn is_jsonl(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "jsonl")
}

#[derive(Default)]
pub struct ClaudeFile {
    session_id: Option<String>,
    agent_id: Option<String>,
    parent_id: Option<String>,
    cwd: Option<String>,
    git_branch: Option<String>,
    model: Option<String>,
    first_timestamp: Option<SystemTime>,
    last_timestamp: Option<SystemTime>,
    tokens: Tokens,
    counted_messages: HashSet<String>,
    turn_state: TurnState,
}

impl ClaudeFile {
    pub fn new(path: &Path) -> Self {
        let parent_id = path
            .parent()
            .filter(|folder| folder.file_name().is_some_and(|name| name == "subagents"))
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .map(str::to_owned);
        Self {
            parent_id,
            ..Self::default()
        }
    }

    pub fn feed(&mut self, line: &str) {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            return;
        };

        for (field, value) in [
            (&mut self.session_id, &row["sessionId"]),
            (&mut self.agent_id, &row["agentId"]),
            (&mut self.cwd, &row["cwd"]),
            (&mut self.git_branch, &row["gitBranch"]),
        ] {
            if let Some(value) = value.as_str() {
                *field = Some(value.to_owned());
            }
        }
        if let Some(timestamp) = row["timestamp"].as_str().and_then(parse_timestamp) {
            self.first_timestamp.get_or_insert(timestamp);
            self.last_timestamp = Some(timestamp);
        }

        let message = &row["message"];
        match row["type"].as_str() {
            Some("assistant") => {
                if let Some(model) = string(&message["model"]) {
                    self.model = Some(model);
                }
                self.add_usage(message);
                self.turn_state = match message["stop_reason"].as_str() {
                    Some("end_turn") => TurnState::Done,
                    Some("tool_use") => TurnState::InProgress,
                    _ if content_blocks(message)
                        .any(|block| block["type"].as_str() == Some("tool_use")) =>
                    {
                        TurnState::InProgress
                    }
                    _ => TurnState::Unknown,
                };
            }
            // A compaction summary is bookkeeping, even though it uses a user row.
            Some("user") if row["isCompactSummary"].as_bool() != Some(true) => {
                let interrupted = is_interruption(&message["content"])
                    || content_blocks(message).any(|block| {
                        block["type"].as_str() == Some("text") && is_interruption(&block["text"])
                    });
                self.turn_state = if interrupted {
                    TurnState::Interrupted
                } else {
                    TurnState::InProgress
                };
            }
            Some("system") if row["subtype"].as_str() == Some("turn_duration") => {
                self.turn_state = TurnState::Done;
            }
            _ => {}
        }
    }

    fn add_usage(&mut self, message: &Value) {
        let Some(id) = message["id"].as_str() else {
            return;
        };
        let usage = &message["usage"];
        let input = usage["input_tokens"].as_u64();
        let read = usage["cache_read_input_tokens"].as_u64();
        let creation = usage["cache_creation_input_tokens"].as_u64();
        let output = usage["output_tokens"].as_u64();
        if [input, read, creation, output].iter().all(Option::is_none)
            || !self.counted_messages.insert(id.to_owned())
        {
            return;
        }
        for cached in [read, creation] {
            add_tokens(&mut self.tokens.cached_input, cached);
            add_tokens(&mut self.tokens.input, cached);
        }
        add_tokens(&mut self.tokens.input, input);
        add_tokens(&mut self.tokens.output, output);
    }

    pub fn cwd(&self) -> Option<&str> {
        self.cwd.as_deref()
    }

    pub fn session(&self) -> Option<Session> {
        let id = if self.parent_id.is_some() {
            self.agent_id.as_ref()?
        } else {
            self.session_id.as_ref()?
        };
        Some(Session {
            provider: Provider::Claude,
            id: id.clone(),
            name: None,
            role: None,
            model: self.model.clone(),
            effort: None,
            cwd: self.cwd.clone(),
            git_branch: self.git_branch.clone(),
            parent_id: self.parent_id.clone(),
            task_id: None,
            start: self.first_timestamp,
            last_activity: self.last_timestamp,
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

fn content_blocks(message: &Value) -> impl Iterator<Item = &Value> {
    message["content"].as_array().into_iter().flatten()
}

fn is_interruption(value: &Value) -> bool {
    matches!(
        value.as_str(),
        Some("[Request interrupted by user]" | "[Request interrupted by user for tool use]")
    )
}

fn add_tokens(total: &mut Option<u64>, amount: Option<u64>) {
    if let Some(amount) = amount {
        *total = Some(total.unwrap_or(0).saturating_add(amount));
    }
}

fn live_timestamp(value: &Value) -> Option<SystemTime> {
    if let Some(millis) = value.as_i64() {
        let duration = Duration::from_millis(millis.unsigned_abs());
        return if millis < 0 {
            UNIX_EPOCH.checked_sub(duration)
        } else {
            UNIX_EPOCH.checked_add(duration)
        };
    }
    parse_timestamp(value.as_str()?)
}

fn parse_timestamp(value: &str) -> Option<SystemTime> {
    let (date, time) = value.split_once('T')?;
    let (year, date) = date.split_once('-')?;
    let (month, day) = date.split_once('-')?;
    let year = decimal(year, 4)?;
    let month = decimal(month, 2)?;
    let day = decimal(day, 2)?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let months = [
        31,
        28 + i64::from(leap),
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
    let month_index = usize::try_from(month - 1).ok()?;
    if !(1..=*months.get(month_index)?).contains(&day) {
        return None;
    }

    let (clock, zone) = time.split_at(time.find(['Z', '+', '-'])?);
    let offset = match zone {
        "Z" => 0,
        _ if zone.starts_with('+') => clock_seconds(&zone[1..], false)?,
        _ if zone.starts_with('-') => -clock_seconds(&zone[1..], false)?,
        _ => return None,
    };
    let (clock, nanos) = if let Some((clock, fraction)) = clock.split_once('.') {
        if !(1..=9).contains(&fraction.len()) {
            return None;
        }
        let nanos = u32::try_from(decimal(fraction, fraction.len())?).ok()?
            * 10_u32.pow(9 - u32::try_from(fraction.len()).ok()?);
        (clock, nanos)
    } else {
        (clock, 0)
    };

    // Count days before this date in the Gregorian calendar.
    let days_before_year = |year: i64| {
        let prior = year - 1;
        365 * prior + prior.div_euclid(4) - prior.div_euclid(100) + prior.div_euclid(400)
    };
    let days = days_before_year(year) - days_before_year(1970)
        + months[..month_index].iter().sum::<i64>()
        + day
        - 1;
    let seconds = days * 86_400 + clock_seconds(clock, true)? - offset;
    let instant = if seconds < 0 {
        UNIX_EPOCH.checked_sub(Duration::from_secs(seconds.unsigned_abs()))?
    } else {
        UNIX_EPOCH.checked_add(Duration::from_secs(seconds.unsigned_abs()))?
    };
    instant.checked_add(Duration::from_nanos(u64::from(nanos)))
}

fn decimal(value: &str, digits: usize) -> Option<i64> {
    if value.len() == digits && value.bytes().all(|byte| byte.is_ascii_digit()) {
        value.parse().ok()
    } else {
        None
    }
}

fn clock_seconds(value: &str, has_seconds: bool) -> Option<i64> {
    let (hour, rest) = value.split_once(':')?;
    let (minute, second) = if has_seconds {
        let (minute, second) = rest.split_once(':')?;
        (minute, decimal(second, 2)?)
    } else {
        (rest, 0)
    };
    let hour = decimal(hour, 2)?;
    let minute = decimal(minute, 2)?;
    (hour < 24 && minute < 60 && second < 60).then(|| hour * 3_600 + minute * 60 + second)
}

pub fn path_within(cwd: &str, root: &Path) -> bool {
    let Some(root) = root.to_str() else {
        return false;
    };
    if cwd.is_empty() || root.is_empty() {
        return false;
    }
    #[cfg(windows)]
    let normalized = (cwd.to_lowercase(), root.to_lowercase());
    #[cfg(windows)]
    let (cwd, root) = (normalized.0.as_str(), normalized.1.as_str());
    let root = path_components(Path::new(root));
    !root.is_empty() && path_components(Path::new(cwd)).starts_with(&root)
}

fn path_components(path: &Path) -> Vec<Component<'_>> {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir if matches!(components.last(), Some(Component::Normal(_))) => {
                components.pop();
            }
            Component::ParentDir if path.has_root() => {}
            _ => components.push(component),
        }
    }
    components
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compaction_summary_does_not_open_a_turn() {
        let mut file = ClaudeFile::default();
        file.feed(r#"{"type":"system","subtype":"turn_duration","sessionId":"session"}"#);
        file.feed(r#"{"type":"user","isCompactSummary":true,"isVisibleInTranscriptOnly":true}"#);
        assert_eq!(file.session().unwrap().turn_state, TurnState::Done);
    }

    fn fixture_home() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/home/.claude")
    }

    fn fixture_file(prefix: &str) -> ClaudeFile {
        let path = transcript_files(&fixture_home())
            .into_iter()
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with(prefix)
            })
            .unwrap();
        let mut file = ClaudeFile::new(&path);
        for line in fs::read_to_string(path).unwrap().lines() {
            file.feed(line);
        }
        file
    }

    #[test]
    fn repeated_message_usage_is_counted_once() {
        let session = fixture_file("aaaaaaaa").session().unwrap();
        assert_eq!(session.tokens.input, Some(10));
        assert_eq!(session.tokens.cached_input, Some(0));
        assert_eq!(session.tokens.output, Some(2));
    }

    #[test]
    fn finished_and_pending_transcripts_have_distinct_turn_states() {
        let finished = fixture_file("aaaaaaaa").session().unwrap();
        let pending = fixture_file("bbbbbbbb").session().unwrap();
        assert_eq!(finished.turn_state, TurnState::Done);
        assert_eq!(pending.turn_state, TurnState::InProgress);
        assert_eq!(pending.proc_state, ProcState::Unknown);
    }

    #[test]
    fn subagent_uses_agent_id_and_enclosing_session() {
        let session = fixture_file("agent-abc123").session().unwrap();
        assert_eq!(session.id, "abc123");
        assert_eq!(
            session.parent_id.as_deref(),
            Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa")
        );
    }

    #[test]
    fn path_matching_requires_a_component_boundary() {
        let root = Path::new(r"C:\proj\demo");
        let lookalike = fixture_file("cccccccc").session().unwrap();
        assert!(!path_within(lookalike.cwd.as_deref().unwrap(), root));
        assert!(path_within("C:/proj/demo", root));
        assert_eq!(path_within(r"C:/proj\demo/child", root), cfg!(windows));
        assert!(!path_within("C:/proj/demo/../demo-x", root));
        assert_eq!(path_within("c:/PROJ/DEMO", root), cfg!(windows));
    }

    #[test]
    fn live_records_exclude_secret_fields() {
        let fixture = fs::read_to_string(fixture_home().join("sessions/1111.json")).unwrap();
        assert!(fixture.contains("SECRET-DO-NOT-SHOW"));
        let records = read_live(&fixture_home());
        assert_eq!(records.len(), 2);
        assert!(!format!("{records:?}").contains("SECRET-DO-NOT-SHOW"));
    }

    #[test]
    fn live_started_at_accepts_unix_milliseconds() {
        assert_eq!(
            live_timestamp(&Value::from(1_234)),
            Some(UNIX_EPOCH + Duration::from_millis(1_234))
        );
        assert_eq!(live_timestamp(&Value::Null), None);
    }

    #[test]
    fn incremental_feed_preserves_metadata_and_ignores_bad_lines() {
        let mut file = ClaudeFile::new(Path::new("main.jsonl"));
        file.feed(r#"{"type":"user","sessionId":"main","cwd":"old","version":"1","timestamp":"2024-02-29T01:00:00.125+01:00"}"#);
        file.feed(r#"{"type":"assistant","cwd":"new","gitBranch":"branch","timestamp":"2024-02-29T00:00:01Z","message":{"id":"m","model":"synthetic","stop_reason":"end_turn","usage":{"input_tokens":5,"cache_read_input_tokens":2,"cache_creation_input_tokens":3,"output_tokens":1}}}"#);
        file.feed(r#"{"type":"user", "#);
        file.feed(
            r#"{"type":"system","subtype":"stop_hook_summary","timestamp":"2024-02-30T00:00:00Z"}"#,
        );
        let session = file.session().unwrap();
        assert_eq!(session.cwd.as_deref(), Some("new"));
        assert_eq!(session.git_branch.as_deref(), Some("branch"));
        assert_eq!(session.model.as_deref(), Some("synthetic"));
        assert_eq!(session.turn_state, TurnState::Done);
        assert_eq!(session.tokens.input, Some(10));
        assert_eq!(session.tokens.cached_input, Some(5));
        assert_eq!(session.tokens.output, Some(1));
        assert_eq!(
            session.start,
            Some(UNIX_EPOCH + Duration::from_millis(1_709_164_800_125))
        );
        assert_eq!(
            session.last_activity,
            Some(UNIX_EPOCH + Duration::from_secs(1_709_164_801))
        );
    }

    #[test]
    fn user_interruption_survives_auxiliary_rows_until_next_user_turn() {
        let mut file = ClaudeFile::new(Path::new("main.jsonl"));
        file.feed(r#"{"sessionId":"main","type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#);
        file.feed(r#"{"type":"system","subtype":"stop_hook_summary"}"#);
        assert_eq!(file.session().unwrap().turn_state, TurnState::Interrupted);
        file.feed(r#"{"type":"user","message":{"content":[]}}"#);
        assert_eq!(file.session().unwrap().turn_state, TurnState::InProgress);
    }
}
