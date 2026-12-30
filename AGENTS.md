# MAX worker rules

MAX (Multi-Agent Explorer) is a read-only Rust + egui/eframe desktop monitor for Claude Code and Codex sessions of one project folder. See docs/PROPOSAL.md and PLAN.md.

- Write code, comments and docs in English.
- Change only the files your brief allows. Never edit other repositories, such as the sibling starter checkout `../multi-agent-project-starter` or any project MAX monitors.
- MAX must never write to the project it monitors or to ~/.claude or ~/.codex. It must never start, stop, resume or message an agent.
- Never read ~/.codex/auth.json, ~/.codex/secrets/, ~/.claude/.credentials.json or .env files. Never copy transcript message text into code, fixtures or reports.
- Keep it small: no dependency, abstraction or option the brief does not ask for.
- Keep platform-specific code in the platform modules. Run `ci/check.sh` for both targets and require it to pass for every change.
- Do not commit, push or create branches.
- If scope or a needed decision is unclear, change nothing and ask.
- Your final message is the report (it is saved as report.md). Do not write report.md yourself. Write it in English:
  STATUS: COMPLETED | PARTIAL | BLOCKED | QUESTION | FAILED
  SUMMARY:
  CHANGED: files
  CHECKS: each command and its result
  QUESTION: (only if needed)
