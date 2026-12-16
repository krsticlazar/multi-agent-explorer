# MAX plan (approved by the owner 2026-12-13)

Rules:
- Stack: Rust + egui/eframe, one exe per OS.
- Read-only. Polls every 5 s. Reads Codex rollouts only. No `notify`, no `rusqlite`.
- Workers: Sol for judgment, Luna for mechanical work. At most 3 run in parallel, each in its own worktree.
- One review per phase.
- Fixtures are synthetic and live in `tests/fixtures`.
- **[CRITICAL]** marks steps that touch security, a public contract or deployment.
- **[GATE]** marks steps that wait for the owner.
- License: MIT, the same as the starter.

Source layout:

```
src/main.rs
src/model.rs
src/status.rs
src/scan.rs
src/claude.rs
src/codex.rs
src/starter.rs
src/proc.rs
src/ui/{mod,theme,explorer,overview,tree}.rs
```

## Phase 0: Owner gates

- **0.1 Plan approval.** The owner approves this plan.
- **0.2 Repository.** Already decided: a standalone repository in a sibling folder. Creating the GitHub repo and making the first commit or push wait for the owner. **[GATE]**
- **0.3 Names.** Confirm the repo `krsticlazar/multi-agent-explorer`, the exe `max` (`max.exe` on Windows) and the one-line description.

## Phase 1: Skeleton, spikes and GUI design

- **1.1 Cargo skeleton (Luna).**
  - eframe with glow, plus serde, serde_json, sysinfo and rfd.
  - Release profile with lto and strip, and `+crt-static` on Windows.
  - Folder resolution: CLI argument first, then the current folder, then an rfd dialog.
  - Check: no `VCRUNTIME140.dll` import.
- **1.2 Spike: reading another process's cwd with sysinfo on Windows (Sol).**
  - Resolve a relative `-o` path against that cwd.
  - Measure the refresh cost.
  - Check: a findings note, or the fallback (`events.jsonl` growth).
- **1.3 Spike: glow vs wgpu (Luna).**
  - Both builds with a static CRT: compare size and startup.
  - Test under RDP, in a VM or with software GL.
  - Check: a comparison table and a decision rule.
- **1.4 Data model and status rules (Sol, [CRITICAL]).**
  - `model.rs` and `status.rs`, using the status order from PROPOSAL Q7.
  - Check: unit tests cover every branch, including Unknown.
- **1.5 GUI design (Sol).**
  - Write `docs/DESIGN.md` with a wireframe, theme tokens and status colors.
  - Status is always shown as color plus text.
  - Check: the owner approves the design. **[GATE]**
- **1.6 Review.** Run 1.1 first, then 1.2–1.5 in parallel.

## Phase 2: Providers and detection

- **2.1 Fixtures (Luna).**
  - Synthetic data with fake secret fields and no real prompt text.
- **2.2 `claude.rs` (Sol, [CRITICAL] secrets).**
  - Read session files through a key whitelist; check `pid` against `procStart`.
  - Dedupe usage by message ID, link subagents, match by `cwd` prefix.
  - Check: `peerToken` and `messagingSocketPath` never reach `Session` or its `Debug` output.
- **2.3 `codex.rs` (Sol).**
  - Read `session_meta`, `turn_context`, the lifecycle tail and cumulative tokens.
  - List date folders newest first, cached by mtime.
- **2.4 `starter.rs` (Luna).**
  - Read `sessions.json`, the first line of `events.jsonl`, `workers.md` (including `thread: pending` rows) and the report keyword with a lenient parse.
  - Must work when the project has no `.runtime/`.
- **2.5 `proc.rs` and worktrees (Sol).**
  - Join processes to sessions; run `git worktree list` read-only.
  - Check: a path-prefix lookalike must not match.
- **2.6 `scan.rs` (Sol).**
  - Tick every 5 s, tail files incrementally, retry a half-written last line, run discovery every 10 s, send results over a channel.
- **2.7 Smoke test on KryptStream.**
  - Check: all 23 exec threads are found, no session from another project appears, and CPU stays under about 1%.
- **2.8 Review**, focused on the secrets whitelist and on making no writes.

## Phase 3: Session Explorer MVP

- **3.1 Theme and shell (Sol).**
- **3.2 List, search and filters (Luna).**
- **3.3 Details panel, Copy ID, and a resume hint for Claude (Luna).** MAX only shows the hint; it never runs it.
- **3.4 Connect polling to the UI (Sol).**
  - Selection stays stable across refreshes.
  - Check: a killed worker shows Interrupted.
- **3.5 Status correctness on real sessions (Sol, [CRITICAL]).**
  - Check: a table of expected vs shown status, with 0 unexplained mismatches.
- **3.6 Review.**

## Phase 4: Overview and Family Tree

- **4.1 Overview counts (Luna).** Shows phase and progress only when `PLAN.md` parses trivially.
- **4.2 Family Tree (Sol).**
  - Draws only certain edges. Sessions without a known parent are roots.
  - Clicking a node shows its details.
- **4.3 Review.**

## Phase 5: Open in Codex

- **5.1 Controlled `codex://threads/<id>` test (Sol, [CRITICAL]).**
  - Run it by hand on two throwaway sessions: one idle, one with an active turn.
- **5.2 The owner decides whether the button ships. [GATE]**
- **5.3 The button (Luna)**, only for the cases that passed 5.1.
- 2026-12-15 result: the owner tested `codex://threads/<id>` by hand; it opens the thread in the ChatGPT desktop app. The owner typed the URL by hand; the "Open in Codex" button (Codex sessions with a safe id only) was added the same day.

## Phase 6: Release

- **6.1 GitHub Actions (Luna, [CRITICAL]).**
  - A Windows, Linux and macOS matrix on each tag, with `cargo test` and a release build.
  - Uploads the exes and their SHA256 checksums.
- **6.2 README and LICENSE (Luna).**
- **6.3 Repository, commit, push and first release, after confirmation. [GATE]**
- **6.4 Final review.**

## Scope

**MVP:** phases 1–3 and 6.
**Next:** phases 4 and 5.
**Later:**
- the Codex SQLite catalog;
- a last-activity line;
- a Waiting status;
- downloading MAX from the starter.

## Risks

- sysinfo may not read another process's cwd.
- glow may fail over RDP.
- Claude and Codex file formats may change.
- `codex://` links are not yet verified.
- The Claude busy status value is only inferred.
- SmartScreen and Gatekeeper warnings on unsigned exes.
- Linux and macOS builds are tested only in CI.

## After v1 (owner requests 2026-12-13 to 2026-12-15)

Done (2026-12-15, all on main):
- Workspace launcher: the app opens on a workspace list (click to open, Remove, Open folder..., Add folder...). File menu: New window, Open folder..., Open recent, Refresh workspace (F5), Close workspace, Exit. The list is `workspaces.txt` in the OS config dir (`%APPDATA%\max` on Windows), never in a project. One workspace per window; closing it drops `App`, which stops its scanner.
- Header and window title show the open project's name and path (the old "[MAX]" title made every folder look like MAX).
- Open in Codex button for Codex sessions with a safe id (`codex://threads/<id>`, tested by the owner by hand).
- Ponytail audit (ultra, Opus 5.5 medium) and its 12 findings fixed and reviewed: worktree scoping, slash-command rows, safer git spawn (PATH lookup, CREATE_NO_WINDOW), linked store roots, one timestamp parser, dead code removed, file list rebuilt on each discovery.
- Codex subagents (Codex 0.175 `thread_spawn`): parent link, nickname as name and `agent_path` leaf as role; they inherit the parent's process state. Terminal `codex` processes (no thread id on the command line) in the project mark the N most recently active top-level interactive threads as alive.
- Claude subagents that end with a SubagentHandback call count as Done.
- UI redesign with the unslop skill (graphite theme, status lamps, see docs/DESIGN.md). Sessions and Family Tree merged into one Sessions tab: a filtered list that is already a tree.
- Smaller default window and File > New window (a second independent process, for two monitors).

Done 2026-12-16 (reviewed, PASS): a parent sorts by the newest activity in its subtree; terminal `codex resume <id>` marks that exact thread alive; worker state decision extracted and tested; header clock ticks every second with "Last refresh" on hover.

Open:
- Two id-less terminal `codex` sessions (or `resume --last` / by name) in one folder can still be matched to the wrong thread.
- `Scanner::tick` has no end-to-end test (it needs a live process scan).
- v0.1.1 released 2026-12-16 (app icon embedded via build.rs + winresource, window icon, OpenGL failure message box). v0.1.0 released the same day, also Windows-only (exe built locally, uploaded with gh, SHA256SUMS.txt). Linux and macOS assets wait for GitHub billing; Actions stays disabled until then (re-enable, then rerun the Release workflow for v0.1.0 or tag v0.1.1).

## Decisions
- 2026-12-15: Workspace launcher shipped early at owner request: the app opens on the workspace list, File menu (Open folder, Open recent, Close workspace, Exit), list kept in the OS config dir as workspaces.txt.
- 2026-12-15: Owner GUI check passed except the 5 s clock jumps (low priority). Billing, Linux and macOS checks are postponed.
- 2026-12-15: Coworkers are now Claude Opus 5.5 (medium) subagents. They may commit each small piece themselves (owner identity, no AI trailers); the lead reviews and pushes. OWNER-TODO.md was deleted; audit-report.md and audit_tut.txt stay local (git-excluded).
- 2026-12-13: Plan approved. Unsigned exe is fine (Windows "Run anyway"). The owner will keep MAX updated as Claude/Codex formats change.
- 2026-12-13: Repo made PUBLIC by owner decision. Codex is out of quota, so coworkers are Claude Sonnet 5.5 (medium) subagents until further notice. GitHub Actions is blocked: "account is locked due to a billing issue" (owner must fix on github.com/settings/billing).
- 2026-12-13: Owner wants frequent commits and pushes (owner identity, no AI trailers). Repo github.com/krsticlazar/multi-agent-explorer (made public the same day). From now on parallel code tasks use worktrees.

## Task status
| Step | Task | Status |
| --- | --- | --- |
| 1.1 | TASK-003 | done (5.8 MB exe, no VCRUNTIME; deps pinned by lead) |
| 1.2 | TASK-004 | done: cwd readable (partial, 27/28); refresh ~25-33 ms; fallback per Q7 |
| 1.5 | TASK-005 | done, awaiting owner design approval |
| 1.3 | TASK-006 | done: keep glow (5.5 MiB, works on llvmpipe software GL); wgpu 11.3 MiB |
| 1.4 | TASK-007 | done (14 tests; lead fix: Interrupted needs a known-dead process) |
| 1.6 | TASK-008 | done; fixes applied in TASK-007 (16 tests) |
| 2.1 | TASK-009 | done |
| 2.2 | TASK-010 | done (8 tests) |
| 2.3 | TASK-011 | done (7 tests) |
| 2.4 | TASK-012 | done |
| 2.5+2.6+2.7 | TASK-013 | done (42 tests; KryptStream 28/28 Completed; tick 440 ms cold, 37-42 ms warm) |
| 2.8 | TASK-014 | review done; fixes in TASK-013 |
| 2.8 fixes | TASK-013 | done (47 tests) |
| 3.1+3.4 | TASK-015 | done (UTC time for now) |
| 3.2+3.3 | TASK-016 | built; row click verified in TASK-017; lead fixed flaky rollout cache test |
| 3.5 (GUI) | TASK-017 | done: 5/6 pass via computer use; Clear filters hidden when results exist; Copy command clipped |
| 3.5 polish | TASK-018 | done (finished by Sonnet subagent; 53 tests) |
| 6.1+6.2 | TASK-019 | merged; first CI run = startup_failure (likely private-repo Actions billing); owner to decide public vs billing |
| 3.6 | TASK-020 | review PASS, 0 blocking; nits 1,3,4,5,7 queued after Phase 4 merge |
| 4.1+4.2 | TASK-021 | done (Sonnet; 58 tests; screenshots checked) |
| 4.3 | TASK-022 | review PASS; fixed misleading plan progress and out-of-view parent edge |
