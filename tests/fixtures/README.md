# Test fixtures

All values are synthetic. Recorded `cwd` values point to `C:\proj\demo` (the project) or `C:\proj\demo-x` (a prefix lookalike that must not match).

Claude (`home/.claude`):

- `sessions/1111.json`: live record with status `idle`. It holds fake `peerToken`/`messagingSocketPath` values, which must never be shown.
- `sessions/2222.json`: live record with a busy-like status.
- `projects/C--proj-demo/aaaaaaaa-….jsonl`: finished turn (`end_turn` followed by `turn_duration`). One `message.id` is repeated 3 times with the same usage, to test deduplication.
- `projects/C--proj-demo/aaaaaaaa-…/subagents/agent-abc123.jsonl`: subagent of session `aaaaaaaa`.
- `projects/C--proj-demo/bbbbbbbb-….jsonl`: in-progress turn with a pending `tool_use`.
- `projects/C--proj-demo-x/cccccccc-….jsonl`: prefix lookalike that must not match.

Codex (`home/.codex`):

- `sessions/…/rollout-…-1111….jsonl`: an exec thread with one completed turn.
- `sessions/…/rollout-…-2222….jsonl`: `task_started` with no `task_complete`, so the turn is in progress.
- `sessions/…/rollout-…-3333….jsonl`: ends with `turn_aborted`.
- `sessions/…/rollout-…-4444….jsonl`: a resumed thread with two completions and growing cumulative tokens.
- `sessions/…/rollout-…-5555….jsonl`: a subagent source with `parent_thread_id` set to 1111.
- `sessions/…/rollout-…-6666….jsonl`: an interactive `thread_spawn` subagent of 1111 (Codex 0.175 shape) with a nickname, an `agent_path` and a null `agent_role`.
- `session_index.jsonl`: thread names.

Starter (`proj/demo/.runtime`):

- `sessions.json`: the role registry.
- `workers.md`: one `thread: pending` row and one `workspace root` workdir.
- `tasks/TASK-001`: completed run with `STATUS: COMPLETED`.
- `tasks/TASK-002`: `turn.failed` caused by a rate limit, with a `**PARTIAL** —` report.
- `tasks/TASK-003`: half-written final line.
