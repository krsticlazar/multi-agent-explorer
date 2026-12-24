use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Claude,
    Codex,
}

#[derive(Debug, Clone, Default)]
pub struct Tokens {
    // Input includes cached tokens. For Claude, cache reads and cache creations
    // are summed into cached_input and added to the provider's input count.
    pub input: Option<u64>,
    pub cached_input: Option<u64>,
    pub output: Option<u64>,
    pub reasoning: Option<u64>,
}

impl Tokens {
    pub fn has_counts(&self) -> bool {
        [self.input, self.cached_input, self.output, self.reasoning]
            .iter()
            .any(Option::is_some)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProcState {
    /// If the process cwd is unreadable, adapters may use the Q7 fallback when the task's `events.jsonl` grew within the last poll window and its last line is nonterminal.
    Alive,
    Dead,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TurnState {
    InProgress,
    Done,
    Interrupted,
    /// A live Claude process says it waits for the user.
    Waiting,
    Failed {
        rate_limited: bool,
    },
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Completed,
    Partial,
    Blocked,
    Question,
    Failed,
}

#[derive(Debug, Clone)]
pub struct Session {
    pub provider: Provider,
    /// For a Claude subagent, this is its `agentId`.
    /// Empty for a pending starter task.
    pub id: String,
    pub name: Option<String>,
    pub role: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    /// For a Claude subagent, this is the agent that started it, else the enclosing session. For
    /// a Codex session, it is another Codex thread or the Claude session that started it.
    pub parent_id: Option<String>,
    pub task_id: Option<String>,
    pub start: Option<SystemTime>,
    pub last_activity: Option<SystemTime>,
    pub tokens: Tokens,
    pub proc_state: ProcState,
    pub turn_state: TurnState,
    pub task_state: Option<TaskState>,
}

impl Session {
    pub fn provider_id(&self) -> Option<&str> {
        (!self.id.trim().is_empty()).then_some(&self.id)
    }

    /// The first eight characters of the provider ID.
    pub fn short_id(&self) -> &str {
        let end = self
            .id
            .char_indices()
            .nth(8)
            .map_or(self.id.len(), |(end, _)| end);
        &self.id[..end]
    }

    pub fn row_key(&self) -> &str {
        self.provider_id()
            .or(self.task_id.as_deref())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Status {
    Running,
    Idle,
    Completed,
    Waiting,
    Question,
    Blocked,
    Partial,
    RateLimited,
    Failed,
    Interrupted,
    #[default]
    Unknown,
}

impl Status {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Idle => "Idle",
            Self::Completed => "Completed",
            Self::Waiting => "Waiting",
            Self::Question => "Question",
            Self::Blocked => "Blocked",
            Self::Partial => "Partial",
            Self::RateLimited => "Rate Limited",
            Self::Failed => "Failed",
            Self::Interrupted => "Interrupted",
            Self::Unknown => "Unknown",
        }
    }
}

pub fn parse_task_status(report: &str) -> Option<TaskState> {
    let mut lines = report
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(5)
        .map(|line| {
            line.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '>' | '#' | '-'))
        });

    if let Some(value) = lines.clone().find_map(|line| {
        let (label, value) = line.split_once(':')?;
        (label.trim().trim_matches(['*', '_', '`']) == "STATUS").then_some(value)
    }) {
        let word = status_word(value).to_ascii_lowercase();
        return [
            ("complete", TaskState::Completed),
            ("partial", TaskState::Partial),
            ("block", TaskState::Blocked),
            ("question", TaskState::Question),
            ("fail", TaskState::Failed),
        ]
        .into_iter()
        .find_map(|(prefix, state)| word.starts_with(prefix).then_some(state));
    }

    lines.find_map(parse_status_word)
}

fn status_word(line: &str) -> &str {
    line.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '*' | '_' | '`'))
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
        .unwrap_or_default()
        .trim_end_matches('_')
}

fn parse_status_word(line: &str) -> Option<TaskState> {
    match status_word(line) {
        "COMPLETED" => Some(TaskState::Completed),
        "PARTIAL" => Some(TaskState::Partial),
        "BLOCKED" => Some(TaskState::Blocked),
        "QUESTION" => Some(TaskState::Question),
        "FAILED" => Some(TaskState::Failed),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_prefix() {
        assert_eq!(
            parse_task_status("STATUS: COMPLETED"),
            Some(TaskState::Completed)
        );
    }

    #[test]
    fn explicit_status_accepts_case_insensitive_prefixes() {
        for (report, state) in [
            ("**STATUS:** Complete.", Some(TaskState::Completed)),
            ("STATUS: complete on Windows", Some(TaskState::Completed)),
            (
                "__STATUS__: __Partially__ complete",
                Some(TaskState::Partial),
            ),
            ("STATUS: blocking", Some(TaskState::Blocked)),
            ("STATUS: questions", Some(TaskState::Question)),
            ("STATUS: FAILURE", Some(TaskState::Failed)),
            ("STATUS: Završeno.", None),
        ] {
            assert_eq!(parse_task_status(report), state, "{report}");
        }
    }

    #[test]
    fn prefers_explicit_status() {
        assert_eq!(
            parse_task_status("Previous run FAILED\nSTATUS: COMPLETED"),
            Some(TaskState::Completed)
        );
        assert_eq!(
            parse_task_status("**FAILED** — previous run\n> **STATUS:** __COMPLETED__"),
            Some(TaskState::Completed)
        );
    }

    #[test]
    fn parses_markdown_status() {
        assert_eq!(
            parse_task_status("**COMPLETED** — text"),
            Some(TaskState::Completed)
        );
        assert_eq!(
            parse_task_status("> ## __QUESTION__"),
            Some(TaskState::Question)
        );
    }

    #[test]
    fn counts_only_non_empty_lines() {
        let report = "\n \n\t\n\n\n\nDetails\nMore\nNotes\nSummary\nSTATUS: PARTIAL";
        assert_eq!(parse_task_status(report), Some(TaskState::Partial));
    }

    #[test]
    fn ignores_status_on_line_ten() {
        let report = format!("{}STATUS: FAILED", "Details\n".repeat(9));
        assert_eq!(parse_task_status(&report), None);
    }

    #[test]
    fn ignores_empty_report() {
        assert_eq!(parse_task_status(""), None);
    }

    #[test]
    fn accepts_status_keywords_only_at_the_start_of_a_line_without_a_header() {
        assert_eq!(
            parse_task_status(
                "Previous run FAILED\ncompleted\nNOT_FAILED\nFAILED2\n`BLOCKED`, then FAILED"
            ),
            Some(TaskState::Blocked)
        );
        assert_eq!(parse_task_status("Previous run FAILED"), None);
        assert_eq!(parse_task_status("- **FAILED**"), Some(TaskState::Failed));
    }
}
