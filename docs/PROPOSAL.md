# MAX: technology proposal and first findings

Status: approved 2026-12-13 and implemented. This is the original proposal, kept for its reasoning; the current state is in PLAN.md ("After v1") and docs/DESIGN.md. The separate Family Tree view it describes was later merged into the Sessions list. It also predates the self-update branch: the proposal's read-only, local-only stance still holds for monitoring, but MAX now makes one startup update request and downloads only after approval (see README.md, "Privacy").

Evidence comes from two read-only research tasks run on this machine (Windows 11, Claude Code 2.1.346, codex-cli 0.175.0). Their full reports are in `.runtime/tasks/TASK-001/report.md` (session stores) and `.runtime/tasks/TASK-002/report.md` (deep links, tech facts). **Observed** means we saw it on this machine. **Inferred** means it comes from docs or reasoning and still needs a test.

## 1. Technology

### Comparison

| | Rust + egui/eframe | Rust + Tauri | C++ + Qt 6 Widgets | Python |
| --- | --- | --- | --- | --- |
| Single portable exe | Yes. One static exe | Yes on Windows, but the UI runs in the system WebView | Needs a static Qt build; the default is an exe plus about 20 MB of DLLs | Only through PyInstaller/Nuitka bundles (tens of MB, unpacks to temp, AV false positives) |
| Windows 11 | **Observed:** 5.7 MiB exe (glow + static CRT), no `VCRUNTIME140.dll`, window in 0.4–0.5 s warm, 0.95 s cold | WebView2 is present on Win 11 | Works, but static Qt must be built per OS | Works if bundled |
| Linux / macOS | Linux: glibc, X11 or Wayland, GL driver. macOS: nothing extra | Linux needs WebKitGTK 4.1 at runtime, which a "portable" binary can't guarantee | Ships Qt libs or a static build per OS | Bundle per OS |
| Read-only file and process polling | `serde_json` plus `sysinfo` (**observed:** reads other same-user processes' command lines without admin) | Same Rust backend, plus an IPC layer to the web UI | Qt has file APIs; process command lines need per-OS code | Easy (`psutil`) |
| Tree view | egui has collapsing headers. A family tree is a custom painter, about 200 lines | Any HTML/JS tree library, but that pulls in JS tooling | `QTreeView` is the best native tree | Tk/Qt bindings |
| Exe size / startup | 5.7 MiB / under 1 s (**observed**) | 1–5 MB / fast (**inferred**) | Static: tens of MB (**inferred**) | 15–40 MB / 1–3 s (**inferred**) |
| Build complexity | `cargo build --release`. Rust 1.100 and MSVC are already installed | Cargo plus the Tauri CLI, and frontend files in a second language | CMake and Qt are **not installed**; static Qt builds are slow; LGPL relink duties for static linking | Simplest code, but the worst packaging |
| GitHub Actions release | One matrix job (win/linux/mac) running `cargo build` and uploading the exes | `tauri-action`, plus Linux apt deps | `install-qt-action` (dynamic) or cached static Qt builds | PyInstaller matrix |

macOS code signing and Gatekeeper cost the same for every option. The first macOS release can ship unsigned, with a one-line "right-click, Open" note.

### Recommendation: Rust + egui/eframe

- It is the only option that gives a true single exe on all three OSes with no runtime install. We measured it on this machine at 5.7 MiB with sub-second startup.
- It is the owner's first preference, and the toolchain is already here.
- One language, one build command, one simple CI matrix.
- Its weak spot is the family tree, which is custom drawing. It is second priority, and egui's painter handles boxes and lines well.
- Qt loses on build friction (no CMake or Qt here, static builds, LGPL). Tauri adds a second UI language and a WebKitGTK dependency on Linux. Python is not clearly better on any criterion that matters here.

Proposed crates: `eframe` (features `glow`, `default_fonts`, plus `x11`/`wayland` on Linux), `serde`/`serde_json`, `sysinfo`, `rfd` for the folder picker. Each of the following waits until it is needed:

- `notify`: polling is enough (Q14).
- `rusqlite`: Codex's SQLite catalog is optional (Q5).
- `git2`: we call `git worktree list --porcelain` only when a worktree exists.

Release profile: `lto`, `strip`, and `+crt-static` on Windows.

**Phase 1 results.** We kept `glow`. The release executable was 5.5 MiB, and MAX rendered on llvmpipe software GL. On Windows without elevation, the process scan read the working directory for 27 of 28 agent processes. A refresh took about 25–33 ms.

## 2. Answers to the brief's questions

### Q5. How do we detect every session of a project folder?

Match on the **recorded working directory**, never on folder names.

- **Claude Code transcripts** live in `~/.claude/projects/<encoded>/<sessionId>.jsonl` (honor `CLAUDE_CONFIG_DIR`). The folder name encoding is lossy: dashes are ambiguous. Transcript rows carry `cwd`, `gitBranch`, `sessionId` and `version`. Include a session when its `cwd` equals the project root or sits below it at a path-component boundary. (Observed)
- **Claude subagents** live in `<project>/<parentSessionId>/subagents/agent-<agentId>.jsonl`. The parent edge comes from the folder, which gives a reliable family-tree link for free. (Observed)
- **Claude live processes** each have a file in `~/.claude/sessions/<pid>.json` holding `pid`, `procStart`, `sessionId`, `cwd`, `status`, `kind`, `entrypoint` and `name`. Matching `pid` plus `procStart` against the OS process creation time guards against PID reuse. (Observed: the times matched exactly.) Sessions from Claude Desktop appear here too (`entrypoint: claude-desktop`).
- **Codex sessions** are rollout files in `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl` (honor `CODEX_HOME`). Their first line, `session_meta`, has `id`, `cwd`, `originator`/`source` (which separate exec, CLI, Desktop and subagent), `parent_thread_id` and `agent_role`. Model and effort are in `turn_context`. (Observed)
- **Codex SQLite catalog:** `~/.codex/state_5.sqlite` has a `threads` table (`cwd`, `model`, `reasoning_effort`, `tokens_used`, `archived`, a spawn-edges table) and covers more threads than the rollout files on disk: 659 catalog rows against 104 rollout files. All 23 exec threads of a starter project had rollouts, so a rollouts-only MVP covers the starter case and needs no `rusqlite`. (Observed)
- **Starter records:** `.runtime/sessions.json` gives role names for Claude session IDs, and `workers.md` plus `tasks/TASK-NNN/events.jsonl` (first line = `thread_id`) give each Codex worker its task and role. `workers.md` can say `thread: pending`, and its workdir column mixes relative paths with free text such as "workspace root". So the `events.jsonl` first line wins over `workers.md`. (Observed)
- **Worktrees:** we add the roots from `git worktree list --porcelain` to the set of matched paths. Removed worktrees can be matched at lower confidence through `codex/task-*` branch names. (Observed in another project)
- **Starting the scan** means listing the Codex date folders and the Claude project folders, then reading only first lines. The Codex date folders are listed newest first, back to a cutoff. We cache each file's result by path and modification time.

### Q7. How do we tell active, idle, finished and interrupted sessions apart?

We keep three separate facts and never merge them silently:

1. **Process status:** is a matching process alive?
   - **Claude:** the PID file plus `procStart` answers this. (Observed)
   - **Codex exec:** the command line contains the task folder path (`-o .runtime/tasks/TASK-NNN/report.md`) or, on resume, the thread ID. (Observed)
   - Resolve the relative task path against the process cwd because task IDs repeat across starter projects.
   - If the cwd can't be read, adapters may treat the process as alive when the task's `events.jsonl` grew within the last poll window and ends with a nonterminal event.
   - A resume of an old thread grows its rollout in an old date folder. The thread ID in the resume command line lets MAX look that rollout up directly.
2. **Turn status**, read from the log tail:
   - **Claude:** an assistant `end_turn` followed by `system/turn_duration` means the turn finished. A pending `tool_use` or new user input while the process is alive means running. An interruption marker means interrupted. The live file's `status` gives `idle` and `shell`; we observed only these two values, and `busy`-like values are inferred.
   - **Codex:** `task_started` with no matching `task_complete` (same `turn_id`) means a turn is in progress. `turn_aborted` explicitly marks an interruption. For exec workers, `turn.completed` and `turn.failed` are terminal events in `events.jsonl`. A nonterminal tail can indicate an unfinished turn.
3. **Task status:** the status keyword in `report.md` (COMPLETED, PARTIAL, BLOCKED, QUESTION, FAILED).
   - `report.md` is the worker's final chat message, so the format is loose. Our own workers wrote `**COMPLETED** —` instead of `STATUS: COMPLETED`.
   - The parser prefers an explicit `STATUS:` line within the first five non-empty lines. Otherwise it accepts a status keyword at the start of one of those lines, including Markdown emphasis.

Display status, in this order:
- **Rate Limited** if the last event is a failure or error that mentions a usage or rate limit.
- **Failed** if the last event is `turn.failed`, or a Claude API error.
- **Waiting** if the process is alive and its Claude live file says `waiting`.
- **Running** if the process is alive and a turn is in progress.
- **Idle** if the process is alive and its last turn is done, for a top-level session.
- **Completed, Partial, Blocked, Question, or Failed** from `report.md`.
- **Completed** if the last turn finished and the process is known dead, or it is a child session and the process is alive.
- **Interrupted** for an explicit abort, or for an unfinished turn when the process is known dead.
- **Unknown** otherwise.

Codex has no signal for "Waiting", so only Claude Code sessions show it.

### Q9. Can we open a session in the official desktop app?

**Partly.** Everything below is from documentation and has not been tested yet. Nothing was invoked.

- **Codex:** `codex://threads/<thread-id>` is documented as navigation to an existing local thread in the ChatGPT/Codex app (installed here, `OpenAI.Codex` 26.1209). It is not expected to start a turn. It is not guaranteed for `exec` threads, threads with an active turn, or another `CODEX_HOME`. One public issue reports a stale view when another client owns the active turn.
- **Claude:** no URI opens an existing local Code session by ID. The documented route is `claude --desktop --resume <id>`, a handoff that excludes sessions already open elsewhere. Because that is a **resume**, the brief rules it out for MAX. `bridgeSessionId` (Remote Control) is a candidate only.
- **Proposal:** MVP gets **Copy ID** plus an "Open in Codex" button for Codex threads, enabled only after we test it in a later phase on controlled sessions (one idle and one with an active turn). For Claude, we show a copyable `claude --resume <id>` hint and never run it.

### Q12. What token and time data really exists?

- **Claude:** `message.usage` per assistant message has `input_tokens`, `output_tokens`, `cache_read_input_tokens` and `cache_creation_input_tokens` (and thinking tokens when present). The same `message.id` repeats in the transcript, so we sum once per message ID. (Observed: 3,876 of 5,687 IDs repeated.)
- **Codex:** `token_count` events and exec `turn.completed` carry **cumulative** thread totals, verified on two resumed tasks of a starter project. `input_tokens` already **includes** `cached_input_tokens`. MAX keeps the latest snapshot and shows input (with cached as a share), output and reasoning. (Observed)
- **Time:** we observed all of these:
  - start time from the Claude `startedAt` and `procStart` and the Codex `session_meta.timestamp`;
  - last activity from the file modification time or the last row timestamp;
  - turn durations from Claude `turn_duration`.

  Duration is computed from those.

### Q14. Polling or file watching?

**Polling every 5 s is enough (owner decision).** No `notify`.

- Each tick checks only file size and modification time for the known files.
- For files that grew, it reads only the new bytes from the last offset. A half-written final line is retried on the next tick.
- Process enumeration (`sysinfo`, command lines only for `claude`/`codex`/`node`) runs every tick.
- Directory discovery (new rollout or transcript files) runs every 10 s and only in today's and recently changed folders.

This keeps the load on running agents negligible. File watching would add cross-platform edge cases (missed events and network drives) without a visible gain at a 5 s refresh.

## 3. Safety notes found during research

- `~/.claude/sessions/*.json` contains IPC fields (`messagingSocketPath`, sometimes `peerToken`). MAX reads a **whitelist** of keys and never shows or logs anything else.
- Transcripts hold full prompts and tool output. MAX parses only metadata keys (`cwd`, ids, model, usage, event types, timestamps) and never renders message text in the MVP.
- MAX never reads `~/.codex/auth.json`, `~/.codex/secrets/`, `~/.claude/.credentials.json` or `.env` files.
- SQLite, if added later, opens with `mode=ro`.

## 4. Git and repository

Proposed `.gitignore`:

```gitignore
/target
/.runtime/
/.worktrees/
```

- `KICKOFF.md`: do not commit. It only bootstraps this session.
- `BRIEF.md`: owner's call. It is in Serbian and holds the original requirements. I suggest keeping it out of the public repo and moving its decisions into English docs instead.

## 5. Owner decisions (2026-12-13)

1. Stack: Rust + egui/eframe, shipped as one portable exe per OS. End users install nothing (no Rust, no runtime). You drop the exe into a project folder, or point it at one, and it shows the dashboard. It never writes into the project.
2. Refresh: polling every **5 s**, with no file watching. Directory discovery runs on a slower cadence.
3. Codex may be used for testing, including controlled test sessions and threads for the `codex://threads/<id>` check.
4. Left to the lead: the MVP reads rollouts only, and the Codex SQLite catalog is deferred.
5. Git: `.gitignore` as above, with `BRIEF.md` and `KICKOFF.md` kept out of the repo.
6. Next: the Planner drafts the phased plan. The owner approves it in chat before any implementation.
