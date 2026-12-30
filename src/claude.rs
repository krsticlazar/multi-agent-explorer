use crate::{
    codex::string,
    localtime::parse_timestamp,
    model::{ProcState, Provider, Session, Tokens, TurnState},
    scan::Source,
};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{env, fs};

pub fn claude_home() -> Option<PathBuf> {
    let var = |name| env::var_os(name).filter(|value| !value.is_empty());
    if let Some(config) = var("CLAUDE_CONFIG_DIR") {
        return Some(config.into());
    }
    let (native, fallback) = crate::platform::HOME_VARS;
    Some(PathBuf::from(var(native).or_else(|| var(fallback))?).join(".claude"))
}

#[derive(Debug)]
pub struct LiveRecord {
    pub pid: u32,
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    pub proc_start: Option<String>,
    #[cfg(target_os = "linux")]
    pub pid_domain: Option<String>,
    pub session_id: String,
    pub cwd: Option<String>,
    pub status: Option<String>,
    pub name: Option<String>,
    pub started_at: Option<SystemTime>,
}

pub fn read_live(home: &Path, source: &Source) -> Vec<LiveRecord> {
    // The store root itself may be a link; only entries below it must not be.
    entries(source, &home.join("sessions"), false)
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| {
            source.file(home, &path)?;
            let value: Value =
                source.check(serde_json::from_slice(&source.check(fs::read(path))?))?;
            // Only these allowlisted fields leave the parser.
            Some(LiveRecord {
                pid: value["pid"].as_u64()?.try_into().ok()?,
                proc_start: string(&value["procStart"]),
                // Only an absent field identifies a legacy record. A malformed domain cannot match.
                #[cfg(target_os = "linux")]
                pid_domain: value
                    .get("pidDomain")
                    .map(|domain| domain.as_str().unwrap_or_default().to_owned()),
                session_id: string(&value["sessionId"])?,
                cwd: string(&value["cwd"]),
                status: string(&value["status"]),
                name: string(&value["name"]),
                started_at: live_timestamp(&value["startedAt"]),
            })
        })
        .collect()
}

pub fn transcript_files(home: &Path, source: &Source) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for project in entries(source, &home.join("projects"), true) {
        files.extend(entries(source, &project, false).filter(|path| is_jsonl(path)));
        for session in entries(source, &project, true) {
            files.extend(
                entries(source, &session.join("subagents"), false).filter(|path| {
                    is_jsonl(path)
                        && path
                            .file_stem()
                            .and_then(|stem| stem.to_str())
                            .is_some_and(|stem| stem.starts_with("agent-"))
                }),
            );
        }
    }
    files
}

fn entries<'a>(
    source: &'a Source,
    dir: &Path,
    directories: bool,
) -> impl Iterator<Item = PathBuf> + use<'a> {
    source.entries(dir).filter_map(move |entry| {
        let kind = source.listed(&entry)?;
        (if directories {
            kind.is_dir()
        } else {
            kind.is_file()
        })
        .then(|| entry.path())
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
    effort: Option<String>,
    first_timestamp: Option<SystemTime>,
    last_timestamp: Option<SystemTime>,
    tokens: Tokens,
    counted_messages: HashMap<String, [Option<u64>; 5]>,
    turn_state: TurnState,
    handed_back: bool,
    custom_title: Option<String>,
    ai_title: Option<String>,
    meta_read: bool,
    description: Option<String>,
    agent_type: Option<String>,
    parent_agent: Option<String>,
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
                // API error rows carry a placeholder instead of a model.
                if let Some(model) = string(&message["model"]).filter(|m| m != "<synthetic>") {
                    self.model = Some(model);
                }
                if let Some(effort) = string(&row["effort"]) {
                    self.effort = Some(effort);
                }
                self.add_usage(message);
                // The latest assistant row says it: the lead can continue a subagent after its hand-back.
                self.handed_back = content_blocks(message).any(|block| {
                    block["type"].as_str() == Some("tool_use")
                        && block["name"].as_str() == Some("SubagentHandback")
                });
                self.turn_state = if self.handed_back {
                    TurnState::Done
                } else if row["isApiErrorMessage"].as_bool() == Some(true) {
                    TurnState::Failed {
                        rate_limited: row["error"].as_str() == Some("rate_limit"),
                    }
                } else {
                    match message["stop_reason"].as_str() {
                        Some("end_turn") => TurnState::Done,
                        Some("tool_use") => TurnState::InProgress,
                        _ if content_blocks(message)
                            .any(|block| block["type"].as_str() == Some("tool_use")) =>
                        {
                            TurnState::InProgress
                        }
                        _ => TurnState::Unknown,
                    }
                };
            }
            // Compaction summaries and local slash commands are bookkeeping, even though they use user rows.
            Some("user")
                if (!self.handed_back || message["content"].is_string())
                    && row["isCompactSummary"].as_bool() != Some(true)
                    && !message["content"].as_str().is_some_and(|text| {
                        text.starts_with("<command-name>") || text.starts_with("<local-command-")
                    }) =>
            {
                // A new prompt ends the hand-back, so an interruption right after it counts.
                self.handed_back = false;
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
            // The duration row also follows a failed turn.
            Some("system")
                if row["subtype"].as_str() == Some("turn_duration")
                    && !matches!(self.turn_state, TurnState::Failed { .. }) =>
            {
                self.turn_state = TurnState::Done;
            }
            // `/rename` writes custom-title; Claude Code writes its generated title as ai-title.
            Some("custom-title") if text(&row["customTitle"]).is_some() => {
                self.custom_title = text(&row["customTitle"]);
            }
            Some("ai-title") if text(&row["aiTitle"]).is_some() => {
                self.ai_title = text(&row["aiTitle"]);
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
        // Thinking is already part of output, so it only feeds the reasoning total.
        let thinking = usage["output_tokens_details"]["thinking_tokens"].as_u64();
        let counts = [input, read, creation, output, thinking];
        if counts.iter().all(Option::is_none) {
            return;
        }
        let previous = self.counted_messages.entry(id.to_owned()).or_default();
        for (i, value) in counts.into_iter().enumerate() {
            if let Some(value) = value {
                let old = previous[i].replace(value).unwrap_or(0);
                match i {
                    3 => adjust(&mut self.tokens.output, old, value),
                    4 => adjust(&mut self.tokens.reasoning, old, value),
                    _ => {
                        adjust(&mut self.tokens.input, old, value);
                        if i != 0 {
                            adjust(&mut self.tokens.cached_input, old, value);
                        }
                    }
                }
            }
        }
    }

    /// Reads a subagent's `agent-<id>.meta.json` sidecar once it exists.
    pub fn read_meta(&mut self, home: &Path, path: &Path, source: &Source) {
        if self.parent_id.is_none() || self.meta_read {
            return;
        }
        let meta = path.with_extension("meta.json");
        let Some(value) = source
            .file(home, &meta)
            .and_then(|_| source.check(fs::read(&meta)))
            .and_then(|bytes| source.check(serde_json::from_slice::<Value>(&bytes)))
        else {
            return;
        };
        self.meta_read = true;
        // Only these allowlisted fields leave the parser.
        self.description = text(&value["description"]);
        // The default agent type adds nothing to the name.
        self.agent_type = text(&value["agentType"]).filter(|kind| kind != "general-purpose");
        self.parent_agent = text(&value["parentAgentId"]);
    }

    /// The agent that started this subagent; `None` when the lead did.
    pub fn parent_agent(&self) -> Option<&str> {
        self.parent_agent.as_deref()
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
            name: self
                .custom_title
                .as_ref()
                .or(self.ai_title.as_ref())
                .or(self.description.as_ref())
                .cloned(),
            role: self.agent_type.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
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

fn text(value: &Value) -> Option<String> {
    string(value).filter(|text| !text.trim().is_empty())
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

fn adjust(total: &mut Option<u64>, old: u64, new: u64) {
    *total = Some(total.unwrap_or(0).saturating_sub(old).saturating_add(new));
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

pub fn path_components(path: &Path) -> Vec<Component<'_>> {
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
    fn partial_usage_is_corrected_per_message() {
        let mut file = ClaudeFile::default();
        for row in [
            r#"{"id":"a","usage":{"input_tokens":3,"cache_read_input_tokens":2}}"#,
            r#"{"id":"b","usage":{"input_tokens":1,"output_tokens":5}}"#,
            r#"{"id":"a","usage":{"output_tokens":9}}"#,
            r#"{"id":"a","usage":{"output_tokens":9}}"#,
            r#"{"id":"a","usage":{"output_tokens":4,"cache_read_input_tokens":0,"cache_creation_input_tokens":1}}"#,
        ] {
            file.add_usage(&serde_json::from_str(row).unwrap());
        }
        assert_eq!(file.tokens.output, Some(9));
        assert_eq!(file.tokens.input, Some(5));
        assert_eq!(file.tokens.cached_input, Some(1));
        assert_eq!(file.tokens.reasoning, None);
        for _ in 0..2 {
            let row = r#"{"id":"a","usage":{"output_tokens":4,"output_tokens_details":{"thinking_tokens":3}}}"#;
            file.add_usage(&serde_json::from_str(row).unwrap());
        }
        assert_eq!(file.tokens.reasoning, Some(3));
        assert_eq!(file.tokens.output, Some(9));
    }

    #[test]
    fn compaction_summary_does_not_open_a_turn() {
        let mut file = ClaudeFile::default();
        file.feed(r#"{"type":"system","subtype":"turn_duration","sessionId":"session"}"#);
        file.feed(r#"{"type":"user","isCompactSummary":true,"isVisibleInTranscriptOnly":true}"#);
        assert_eq!(file.session().unwrap().turn_state, TurnState::Done);
    }

    #[test]
    fn local_slash_commands_do_not_open_a_turn() {
        let mut file = ClaudeFile::default();
        file.feed(r#"{"type":"system","subtype":"turn_duration","sessionId":"session"}"#);
        file.feed(r#"{"type":"user","message":{"content":"<command-name>/exit</command-name>"}}"#);
        file.feed(r#"{"type":"user","message":{"content":"<local-command-stdout>x</local-command-stdout>"}}"#);
        assert_eq!(file.session().unwrap().turn_state, TurnState::Done);
    }

    fn fixture_home() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/home/.claude")
    }

    fn fixture_file(prefix: &str) -> ClaudeFile {
        let path = transcript_files(&fixture_home(), &Source::default())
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
        let root = Path::new("proj/demo");
        assert!(path_within("proj/demo/child", root));
        assert!(!path_within("proj/demo-x", root));
        assert!(!path_within("proj/demo/../demo-x", root));
    }

    #[cfg(windows)]
    #[test]
    fn windows_accepts_mixed_separators_and_case() {
        let root = Path::new(r"C:\proj\demo");
        let lookalike = fixture_file("cccccccc").session().unwrap();
        assert!(!path_within(lookalike.cwd.as_deref().unwrap(), root));
        assert!(path_within("C:/proj/demo", root));
        assert!(path_within(r"c:/PROJ\demo/child", root));
    }

    #[cfg(unix)]
    #[test]
    fn unix_treats_backslashes_literally() {
        let root = Path::new(r"C:\proj\demo");
        assert!(!path_within("C:/proj/demo", root));
        assert!(path_within(r"C:\proj\demo/child", root));
    }

    #[test]
    fn live_records_exclude_secret_fields() {
        let fixture = fs::read_to_string(fixture_home().join("sessions/1111.json")).unwrap();
        assert!(fixture.contains("SECRET-DO-NOT-SHOW"));
        let records = read_live(&fixture_home(), &Source::default());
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
    fn explicit_rename_beats_generated_title() {
        let mut file = ClaudeFile::new(Path::new("main.jsonl"));
        file.feed(r#"{"sessionId":"main","type":"ai-title","aiTitle":"Generated"}"#);
        assert_eq!(file.session().unwrap().name.as_deref(), Some("Generated"));
        file.feed(r#"{"type":"custom-title","customTitle":"Renamed"}"#);
        file.feed(r#"{"type":"ai-title","aiTitle":"Regenerated"}"#);
        file.feed(r#"{"type":"custom-title","customTitle":""}"#);
        assert_eq!(file.session().unwrap().name.as_deref(), Some("Renamed"));
    }

    #[test]
    fn subagent_meta_is_read_only_for_subagents_and_only_allowlisted_fields() {
        let home = env::temp_dir().join(format!("max-meta-{}", std::process::id()));
        let path = home.join("p/subagents/agent-a.jsonl");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            path.with_extension("meta.json"),
            r#"{"description":"Synthetic task","agentType":"Plan","toolUseId":"SECRET-DO-NOT-SHOW"}"#,
        )
        .unwrap();
        let source = Source::default();
        let mut main = ClaudeFile::new(&home.join("p.jsonl"));
        main.read_meta(&home, &path, &source);
        main.feed(r#"{"sessionId":"p"}"#);
        assert_eq!(main.session().unwrap().name, None);

        let mut file = ClaudeFile::new(&path);
        file.read_meta(&home, &path, &source);
        file.feed(r#"{"sessionId":"p","agentId":"a"}"#);
        let session = file.session().unwrap();
        assert_eq!(session.name.as_deref(), Some("Synthetic task"));
        assert_eq!(session.role.as_deref(), Some("Plan"));
        assert!(!format!("{session:?}").contains("SECRET-DO-NOT-SHOW"));
        assert!(!source.failed());
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn subagent_hand_back_ends_the_turn() {
        let mut file = ClaudeFile::new(Path::new("p/subagents/agent-a.jsonl"));
        file.feed(r#"{"sessionId":"p","agentId":"a","type":"assistant","message":{"stop_reason":"tool_use","content":[{"type":"tool_use","name":"SubagentHandback"}]}}"#);
        file.feed(r#"{"type":"user","message":{"content":[{"type":"tool_result"}]}}"#);
        assert_eq!(file.session().unwrap().turn_state, TurnState::Done);
        // The lead continues the same subagent.
        file.feed(r#"{"type":"user","message":{"content":"synthetic prompt"}}"#);
        assert_eq!(file.session().unwrap().turn_state, TurnState::InProgress);
        file.feed(r#"{"type":"user","message":{"content":[{"type":"tool_result"}]}}"#);
        assert_eq!(file.session().unwrap().turn_state, TurnState::InProgress);
        file.feed(r#"{"type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user]"}]}}"#);
        assert_eq!(file.session().unwrap().turn_state, TurnState::Interrupted);
        file.feed(r#"{"type":"assistant","message":{"stop_reason":"tool_use"}}"#);
        assert_eq!(file.session().unwrap().turn_state, TurnState::InProgress);
        file.feed(r#"{"type":"assistant","isApiErrorMessage":true,"message":{}}"#);
        let failed = TurnState::Failed {
            rate_limited: false,
        };
        assert_eq!(file.session().unwrap().turn_state, failed);
    }

    #[test]
    fn api_error_fails_the_turn_until_the_next_prompt() {
        for (error, rate_limited) in [("rate_limit", true), ("server_error", false)] {
            let mut file = ClaudeFile::new(Path::new("main.jsonl"));
            file.feed(r#"{"sessionId":"main","type":"assistant","message":{"model":"real"}}"#);
            assert_eq!(file.session().unwrap().effort, None);
            file.feed(r#"{"type":"assistant","effort":"high","message":{"model":"real"}}"#);
            file.feed(&format!(
                r#"{{"sessionId":"main","type":"assistant","isApiErrorMessage":true,"error":"{error}","message":{{"model":"<synthetic>","stop_reason":"stop_sequence"}}}}"#
            ));
            assert_eq!(file.session().unwrap().model.as_deref(), Some("real"));
            assert_eq!(file.session().unwrap().effort.as_deref(), Some("high"));
            let failed = TurnState::Failed { rate_limited };
            assert_eq!(file.session().unwrap().turn_state, failed);
            file.feed(r#"{"type":"system","subtype":"turn_duration"}"#);
            assert_eq!(file.session().unwrap().turn_state, failed);
            file.feed(r#"{"type":"user","message":{"content":"synthetic prompt"}}"#);
            assert_eq!(file.session().unwrap().turn_state, TurnState::InProgress);
        }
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
