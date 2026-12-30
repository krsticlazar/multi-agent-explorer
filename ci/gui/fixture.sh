# Sourced by session.sh after creating the synthetic home and XDG directories.
export PROJECT="$HOME/Atlas Workshop" EMPTY_PROJECT="$HOME/Empty Workshop"
export CODEX_ID=bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb
claude_id=aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa
claude=$HOME/.claude/projects/${PROJECT//\//-}
codex=$HOME/.codex
rollouts=$codex/sessions/$(date -u +%Y/%m/%d)
stamp=$(date -u +%FT%TZ)
mkdir -p "$PROJECT" "$EMPTY_PROJECT" "$claude/$claude_id/subagents" "$rollouts"
cat > "$PROJECT/PLAN.md" <<'PLAN'
# GUI fixture

| Task | Status |
| --- | --- |
| Draw a map | Done |
| Review the map | In progress |
PLAN
cat > "$claude/$claude_id.jsonl" <<JSONL
{"type":"custom-title","sessionId":"$claude_id","cwd":"$PROJECT","customTitle":"Cartography","timestamp":"$stamp"}
{"type":"assistant","timestamp":"$stamp","message":{"id":"map-1","model":"claude-sonnet-demo","stop_reason":"end_turn","usage":{"input_tokens":400,"cache_read_input_tokens":100,"output_tokens":70}}}
JSONL
cat > "$claude/$claude_id/subagents/agent-survey.jsonl" <<JSONL
{"type":"custom-title","sessionId":"$claude_id","agentId":"survey","cwd":"$PROJECT","customTitle":"Surveyor","timestamp":"$stamp"}
{"type":"assistant","timestamp":"$stamp","message":{"id":"map-2","model":"claude-haiku-demo","stop_reason":"end_turn","usage":{"input_tokens":200,"output_tokens":30}}}
JSONL
cat > "$rollouts/rollout-${stamp//:/-}-$CODEX_ID.jsonl" <<JSONL
{"type":"session_meta","timestamp":"$stamp","payload":{"id":"$CODEX_ID","timestamp":"$stamp","cwd":"$PROJECT","source":"cli","agent_role":"reviewer","git":{"branch":"main"}}}
{"type":"turn_context","timestamp":"$stamp","payload":{"model":"gpt-demo","effort":"medium"}}
{"type":"event_msg","timestamp":"$stamp","payload":{"type":"task_started","turn_id":"review-1"}}
{"type":"event_msg","timestamp":"$stamp","payload":{"type":"token_count","turn_id":"review-1","info":{"total_token_usage":{"input_tokens":320,"cached_input_tokens":100,"output_tokens":120,"reasoning_output_tokens":20}}}}
{"type":"event_msg","timestamp":"$stamp","payload":{"type":"turn_aborted","turn_id":"review-1"}}
JSONL
printf '{"id":"%s","thread_name":"Atlas Review","updated_at":"%s"}\n' "$CODEX_ID" "$stamp" > "$codex/session_index.jsonl"
