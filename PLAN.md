# MAX plan (approved by the owner 2026-12-13)

Rules:
- Stack: Rust + egui/eframe, one exe per OS.
- Read-only. Polls every 5 s. Reads Claude Code transcripts and Codex rollouts. No `notify`, no `rusqlite`.
- Workers: Claude subagents on 5.6 models (an Opus orchestrator, Sonnet workers) for bigger tasks; the lead does small fixes itself (see the 2026-12-21 decision). At most 3 run in parallel, each in its own worktree. The Sol (judgment) and Luna (mechanical) labels below are the original assignment.
- One review per phase.
- Fixtures are synthetic and live in `tests/fixtures`.
- **[CRITICAL]** marks steps that touch security, a public contract or deployment.
- **[GATE]** marks steps that wait for the owner.
- License: MIT, the same as the starter.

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
- **2.7 Smoke test on a starter project.**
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
**Later:** the last-activity line and the Waiting status are done. The Codex SQLite catalog and downloading MAX from the starter are not planned.

## Risks

- sysinfo cannot read every process's cwd (it read 27 of 28 agent processes).
- glow may fail over RDP.
- Claude and Codex file formats may change.
- `codex://` links were tested by hand on 2026-12-15.
- Live Claude files show `busy` as well as `idle`; MAX reads `idle` and `waiting` and does not map `busy`.
- SmartScreen and Gatekeeper warnings on unsigned exes.
- Linux and macOS builds are not tested at all while GitHub Actions is locked.

## After v1 (owner requests 2026-12-13 to 2026-12-15)

Done (2026-12-15, all on main):
- Workspace launcher: the app opens on a workspace list (click to open, Remove, Open folder..., Add folder...). File menu: New window, Open folder..., Open recent, Refresh workspace (F5), Close workspace, Exit. The list is `workspaces.txt` in the OS config dir (`%APPDATA%\max` on Windows), never in a project. One workspace per window; closing it drops `App`, which stops its scanner.
- Header and window title show the open project's name and path (the old "[MAX]" title made every folder look like MAX).
- Open in Codex button for Codex sessions with a safe id (`codex://threads/<id>`, tested by the owner by hand).
- Ponytail audit (ultra, Opus 5.5 medium) and its 12 findings fixed and reviewed: worktree scoping, slash-command rows, safer git spawn (PATH lookup, CREATE_NO_WINDOW), linked store roots, one timestamp parser, dead code removed, file list rebuilt on each discovery.
- Codex subagents (Codex 0.175 `thread_spawn`) have a parent link, nickname as name and `agent_path` leaf as role. They inherit the parent's process state.
- Claude subagents that end with a SubagentHandback call count as Done.
- UI redesign with the unslop skill (graphite theme, status lamps, see docs/DESIGN.md). Sessions and Family Tree merged into one Sessions tab: a filtered list that is already a tree.
- Smaller default window and File > New window (a second independent process, for two monitors).

Done 2026-12-16 (reviewed, PASS): a parent sorts by the newest activity in its subtree; terminal `codex resume <id>` marks that exact thread alive; worker state decision extracted and tested; header clock ticks every second with "Last refresh" on hover.

Done on `astra-fixes` (MAX audit, 2026-12-20)
- Workspace saves check destination paths before writing, lock and reload the latest list, then replace it atomically. Failed edits show an error and can be retried (H1, M7).
- Codex distinguishes successful, failed and rate-limited turns, keeps branch and thread settings current, and applies renames in append order (H2, M9, L1).
- Process tracking distinguishes a verified exit from a missing sample. After exact matches, N anonymous terminals in a folder claim its N newest eligible CLI threads. A tie at the cutoff leaves the tied matches unresolved. With a good process sample, an unclaimed thread silent for over an hour is treated as dead so finished turns show Completed after restart (H3, H4, reviewer commit `241c819`).
- Claude children without a working directory join through an in-scope parent. Process evidence passes down the family tree without replacing a child's turn state (M1, M2).
- Discovery reuses transcript offsets, checks older rollouts for activity and resets state on file replacement. Index and report caches skip unchanged inputs. JSONL reads skip records over 8 MiB and resume at the next newline (M3, M4, M5, M11).
- Starter retries and usage totals follow attempt and message evidence. Pending workers keep their selection and gain thread actions when an ID arrives (H5, M10, M8).
- Both tabs show partial and stale scans. The dashboard keeps the last complete view during read errors and cancels further polling on close or refresh (M6).
- Sessions reuses tree order and renders visible rows. Local dates use each event's time zone offset. Overview counts plan status rows independently of step numbers (M12, M13, L2).
- Path tests follow native separator rules. CI includes Apple silicon and Intel macOS. Release workflows package Unix binaries in tar archives, and the README identifies v0.1.1 as Windows x86-64 only (H6, M14).

Done on `astra-fixes` (2026-12-21)
- `887bf1b` makes plain, uniquely indexed named resumes prefer eligible visible CLI threads in the same working directory. UUID matches retain priority. Two anonymous terminals retain clear matches above a tied cutoff.
- `9041c7b` tests `Scanner::tick` end to end with synthetic process facts, roots and clocks across restart, including the one-hour boundary, a failed sample and discovery refresh. Live session count comparisons are separate checks.
- `8c2b147` tests concurrent workspace additions and removals with 24 threads synchronized by a barrier, using an isolated temporary config directory.

Done on `gui-redesign` (2026-12-21, shipped in v0.1.2)
- Visual redesign to docs/DESIGN.md: a design system in `src/ui/` (theme tokens, fonts, Lucide icons, motion, widgets) used by every screen. Graphite backdrop with glass panels, one periwinkle accent, Inter and JetBrains Mono (OFL) and a Lucide subset (ISC) bundled in `assets/fonts/`.
- Session rows show tree rails with elbows for subagents, status pills, animated hover and selection; details are grouped into sections; the overview uses glass cards; the launcher has the app icon, a scrollable workspace card and an empty state. Behavior, wording, filters, tree order and virtualization are unchanged; `--dump` output matches main.
- Motion: hover, press, selection, tab slide and panel fades through `motion.rs`, repainting only while they move. Running lamps breathe at 10 fps only while one is on screen (release build: 4.06% of one core idle without a Running lamp vs 4.01% on main; 7.19% vs 4.22% with one).
- Windows 11 Mica behind a translucent backdrop (`window-vibrancy`), with an opaque fallback and an opaque-window retry at startup.
- Project skills vendored for Claude Code and Codex: frontend-design (Apache-2.0) and egui, egui-ui-design, egui-review, egui-kittest (MIT AND BSD-3-Clause) in `.claude/skills/` and `.agents/skills/`. Since 2026-12-31 they are local only: `.claude/` and `.agents/` are untracked and ignored (owner request).

Done on `collapse-subagents` (2026-12-21, shipped in v0.1.3)
- Subagent groups in the Sessions list collapse behind a chevron, collapsed by default. A collapsed parent shows the count of hidden sessions and, if any is Running, a Running lamp with the running count. Expand all / Collapse all sits next to the search field.
- Search and filters force every group open, so matches always show; the user's own collapse state returns when they are cleared. Collapse state is memory-only. The pure `shown_rows` in `src/ui/explorer.rs` computes the shown rows and counts and is unit tested.
- Meaningful session names: Claude subagents use `description` and a non-default `agentType` from `agent-<id>.meta.json`; main Claude sessions use the live name, then the transcript's `custom-title`, then `ai-title`; unnamed role-less `codex exec` threads read "codex exec <short id>". Short-id fallbacks stay.

Self-update (merged 2026-12-21, first released in v0.1.4)
- Windows x86-64 self-update: one startup check of the GitHub latest release, an "Update available" menu bar control and a dialog, and a download only after "Update & restart". The exe is verified (minisign signature of `SHA256SUMS.txt`, SHA-256 of the exe, size cap 64 MiB) and swapped by two renames with rollback; the new process confirms its start within 30 s. Details: README.md, docs/RELEASING.md.
- The production minisign public key is in `RELEASE_PUBLIC_KEY` (`src/update/mod.rs`) from v0.1.4. The owner keeps the private key and signs each release (docs/RELEASING.md).
- `release.yml` now checks the tag against the Cargo.toml version, signs `SHA256SUMS.txt` and publishes the release only after all assets are uploaded. It cannot run while Actions is billing-locked, so releases are made locally.

Done in v0.1.5 (branch `fixes-0.1.5`, merged 2026-12-22)
- Codex sessions were missing for three reasons, all fixed: Codex now compresses older rollouts to `.jsonl.zst` (674 of 809 files on the owner's PC), MAX looked only at the newest 14 days, and a forked thread took the ID of its source because its file repeats that header. One project went from 0 to 214 sessions.
- Compressed files are read once with `zstd` (the pure Rust `ruzstd` took 3x as long) on up to four threads. Conversation rows are recognized by prefix and not parsed.
- Idle CPU with a project open fell from 4-7% to about 2% of one core: files of other projects are rechecked once a minute, folder listings no longer open every file, and the window repaints after a scan instead of every second.
- Removed the clock, the Live pill and the Running lamp pulse. `Refresh error` and `Stale` still show.
- Workspace rows no longer overlap; their chevron is gone.

Done in v0.1.6 (branch `nested-0.1.6`, 2026-12-22)
- A `codex exec` run nests under the Claude session that started it when it carries the label `--thread-source "claude:<session-id>[:<name>]"`. Codex stores the label in the first row of the rollout and keeps it on resume. Codex records no parent of its own for such a run, and guessing one from start times was rejected.
- Its own subagents nest below it, so the tree now has grandchildren across providers.
- The label also gives the run its name and links it to its live process (same label, start within 30 s), so it reads Running. A finished `codex exec` run reads Completed at once instead of Unknown for an hour.
- `workers.md` rows that start with the worker's name, as newer starters write them, are read correctly.
- After an update, an exe that still has a release file name is renamed to the new version, and the footer shows the version. Before, `max-0.1.4-windows-x86_64.exe` kept that name with 0.1.5 inside, which looked like a failed update. A name the user chose is kept. The new version renames itself once the old process is gone, so rollback is unchanged.
- A Claude subagent copied into a continued session no longer jumps between the two parents.

Done on `launcher-scroll-0.1.7` (2026-12-22, tested by the owner; released in v0.1.7)
- On the start page only the workspace rows scroll. The title, the buttons and the list path stay in the window, and the scroll bar shows without hovering. Before, the whole page scrolled without a visible bar, so a long list hid **Open folder...** and **Add folder...**. Tab brings a hidden row into view.

Done on `launcher-scroll-0.1.7` (2026-12-24, fixes and small features; released in v0.1.7)
- A lasting read error no longer freezes the rows. After 10 seconds without a complete scan MAX shows what it could read, with the `Incomplete scan` line (`c93dff5`).
- Self-update: a start confirms itself and removes `<exe>.update-old` only after its first painted frame, so a new version that crashes before that no longer costs the last working exe (`d49754f`, `41036d7`). A test covers the rollback of an unconfirmed update (`278b325`).
- A Claude turn that ends in an API error reads Failed, or Rate Limited for a usage limit, until the next prompt (`1ed3003`).
- Waiting is in use: a live Claude process whose own record says `waiting` (`2de0ddf`). `busy` is not mapped to Running.
- Non-interactive Codex subcommands, confirmed in `codex --help`, no longer count as open terminals (`57e9e82`); `codex e` is read like `codex exec` (`29dd426`).
- A finished child session reads Completed while its lead is alive; its report still wins, and top-level sessions keep Idle (`9b77fa6`, one commit, can be reverted alone).
- "N need attention" in the header filters the list; collapsed parents show the same count (`6d58f30`, `88a4d55`, design text `c9ff9dc`). It covers Waiting, Question, Blocked, Partial, Rate Limited, Failed and Interrupted with activity in the last 24 hours; `needs_attention` in `src/ui/explorer.rs` holds both rules.
- Start page: a long error wraps, a very low window scrolls as a whole, File > Open recent scrolls, and folders are checked in the background, because an unreachable network path blocked the window for 21 seconds (`8f7ee29`, `edd77d8`, `31204d3`, `bb52fdd`, `b9ca01a`).

Done on `next-0.1.8` (2026-12-24; released in v0.1.7 with the rest, by the owner's choice after testing the build)
- A window dragged to a monitor with another scale stays there. With "Show window contents while dragging" off, Windows reports the new scale before it moves the window, and winit 0.30 then pushed it back. `src/drag.rs` keeps the position Windows suggests (`22f8978`). Checked with a real mouse drag in both directions between 150% and 100%; not checked with that Windows setting on.
- A Claude subagent nests under the agent that started it, also when its sidecar appears late (`563059e`, `1b176af`), and child rows sort by the newest activity in their subtree (`3183898`).
- Claude sessions show effort and reasoning tokens, and an API error no longer changes the model to `<synthetic>` (`a695396`).
- A Claude worker in `workers.md` with no thread ID is no longer listed as a Codex session (`2f42a9b`, `5153227`).
- Attention: a stopped Claude subagent is left out (`92876fe`), a click on the count clears the search and other filters (`60b2125`), and the window title carries the count (`dc6b7f3`).
- A silent Running session reads "quiet N min" (`03df653`, `bcaeb1b`).
- The parent session in the details is a link (`a462db7`).
- A saved folder opens without being checked on the UI thread; the scan reports an unreadable one (`b83ae7b`).
- Cleanup: windows-sys for the local time offset (`5f0ddb8`), one path normalization (`ee775b0`), stale comments (`584c1bd`).
- Third-party GitHub Actions are pinned to commit IDs (`61b229c`). The pinned workflows have not run, because Actions is locked.
- Audit of the whole project, fixes: a subagent that its lead continues after a hand-back reads Running again instead of Completed (`ccb177c`, `e81c680`); links start Explorer by its full path, so an `explorer.exe` next to MAX cannot run (`3f7401f`); a held F5 or Ctrl+Shift+N acts once (`b836fdd`); tests no longer read the real workspace list (`a830db0`); 16 unused icon names are gone (`aedd842`).
- F5 and File > Refresh workspace keep the selected session, the search, the filters, the open groups and the Sessions/Overview tab; the scan, the data and the errors still start fresh, and another workspace starts clean (`075de46`).

Planner choices, the owner has not been asked (how to undo each):
- Which statuses need attention, and the 24 hours, from 0.1.7 (edit `needs_attention` in `src/ui/explorer.rs`).
- Subagents stopped on purpose leave the attention count, Claude only (remove the first `if` in `needs_attention`, its test cases and the sentence in docs/DESIGN.md).
- "quiet" appears after 10 minutes (revert `bcaeb1b`, then `03df653`).
- Children sort by subtree activity (revert `3183898`).
- Clicking "N need attention" clears the search and other filters (revert `60b2125`).
- The window title carries the count (revert `dc6b7f3`).
- An opened saved folder that is gone shows its error in the dashboard (revert `b83ae7b`).
- Real project names were replaced in the public documents; git history keeps them (`4b20685` shows the old text).

Considered and rejected for now: a `codex resume` command, a faster first scan, `accesskit`, the chevron as a Tab stop, the `report.md` path in details, a non-optional download total, marking an unfinished subagent Interrupted by age, tests as a separate task, rechecking `(missing)` folders on a timer, arrow keys in the list, cost estimates, history charts and notifications.

Done on `documentation` (2026-12-26, for v0.1.8, not released)
- Menu bar: a Documentation menu with short built-in pages about MAX, and `Want to delete sessions?`, which links to MASKL. No new dependency or network request.

v0.1.6 after its release
- Tested live with ten parallel labeled runs (all nested, each status matched the end time Codex recorded) and earlier with a run that had its own subagent.
- The bootstrap templates in multi-agent-project-starter do not add the label yet. That repository's own agents do it from a local brief; MAX does not depend on it.
- The update from the published 0.1.5 to 0.1.6: the 0.1.5 updater code found, downloaded and verified the live release, and debug builds passed the swap and the rename.

Open after v0.1.7
- A real Claude `waiting` record is untested.
- The click-through update from a published exe is untested.
- A full Orchestrator run in a real project is untested.
- How Codex Desktop lists a labeled run is not checked.
- Windows screen readers see no controls: eframe is built without its `accesskit` feature.
- A `(missing)` folder that comes back is noticed only when the list changes, a workspace is closed or MAX restarts. File > Open recent opens it at once.
- Opening a folder that is not listed while a project is open saves the list, which still resolves the open project's path on the UI thread, so it can block when that is an unreachable network folder.

Accepted limitations
- A labeled run is listed only if its working folder is inside the open project, like every other session.
- `resume --last`, unresolved named resumes and ID-less same-folder recency matches may assign the wrong thread because they lack a stable ID.
- With a good process sample, the one-hour rule for unclaimed threads restores Completed after restart even without evidence of exit.
- Files of other projects are rechecked once a minute, so a file that moves into the open project can take that long to appear.
- Threads archived in Codex (`archived_sessions`) are left out on purpose.
- The first scan of a project with hundreds of compressed Codex sessions takes 4 to 7.5 s cold.
- Middle-only rewrites preserving sampled regions may escape detection because rereading the full prefix would defeat incremental tailing.
- An in-flight OS read can finish after close or refresh because blocking I/O cannot be portably cancelled. No subsequent poll is made.

Manual reviewer checks
- Verify native scrolling and the folder picker by hand, without GUI automation.

Platform
- Linux and macOS testing postponed.

Release history
- Both v0.1.0 and v0.1.1 shipped for Windows only on 2026-12-16. The v0.1.1 release added the executable and window icons and an OpenGL startup error dialog.
- v0.1.2 shipped for Windows only on 2026-12-21. It brings the GUI redesign: graphite theme, Inter and JetBrains Mono fonts, Lucide icons, motion, and Windows 11 Mica.
- v0.1.3 shipped for Windows only on 2026-12-21. It adds collapsible subagent groups, a session list sized to its widest row, and meaningful session names from Claude titles and subagent metadata.
- v0.1.4 shipped for Windows only on 2026-12-22. It adds the self-update: a startup check, signed releases, and an in-place update from the menu bar. It is the first release with an updater, so older versions must be replaced by hand once.
- v0.1.5 is for Windows only, 2026-12-22. It shows the Codex sessions that earlier versions missed, uses less CPU, and fixes the workspace list. It is the first release that v0.1.4 can install by itself.
- v0.1.6 is for Windows only, 2026-12-22. It nests labeled Codex runs under the Claude session that started them, names the exe after its version when an update installs it, and shows the version in the footer.
- v0.1.7 is for Windows only, 2026-12-24. It shows what needs attention, reads Waiting and Claude limits and errors, nests subagents under the agent that started them, makes the update safer, and fixes a window that could not be dragged between monitors with different scales.

## Decisions
- 2026-12-30: Codex workers do the execution. This replaces the 2026-12-21 decision to use Claude subagents for bigger tasks. Linux support is planned and tracked in the workspace `PLAN.md`, on branch `linux-support`; Windows and Linux get separate releases from one source tree.
- 2026-12-26: The owner rejected notes and a project document viewer in MAX. The menu beside File is documentation about MAX itself.
- 2026-12-22: Codex nesting uses an explicit label only; MAX never guesses a parent from start times. The older rule stays: a Codex worker listed with a task in the starter's `workers.md` appears under the project's single Orchestrator session. An exe with a release name follows the version after an update; a name the user chose stays.
- 2026-12-22: No clock, no Live sign and no Running lamp pulse. This replaces the pulse in the 2026-12-21 entry. README pictures are illustrations without real project names.
- 2026-12-21: For bigger tasks, Claude subagents (an Opus orchestrator, Sonnet workers) are the default instead of the 2026-12-20 Codex Astra/Sol workflow. Small fixes are done by the lead directly.
- 2026-12-21: The owner approved one network exception: a startup update check against the GitHub releases API and downloads only after explicit approval. Libraries: `ureq` with native-tls (SChannel, OS trust store), `sha2`, `minisign-verify`, `windows-sys`; releases are signed with minisign (Ed25519). The `self_update` crate is not used: it cannot verify a signature on a raw exe and pulls in more crates. The owner created the production key on 2026-12-22; the public key is compiled in from v0.1.4.
- 2026-12-21: GUI redesign keeps egui 0.38 and glow. Glass level 1 (simulated, app-painted) everywhere plus level 3 Windows 11 Mica via `window-vibrancy` 0.8; level 2 in-app blur rejected because `egui_bg_layer` needs egui 0.37. Popups stay opaque. The Running lamp pulse is the only continuous animation.
- 2026-12-20 (replaced by the 2026-12-21 decision): Codex `gpt-6.3-astra` only orchestrated and reviewed, and `gpt-6.2-sol` coworkers implemented, because letting Astra write everything had cost most of the Codex quota.
- 2026-12-20: Linux and macOS testing is postponed; Windows is the only verified platform.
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
| 1.5 | TASK-005 | done; the design was later replaced by the redesign |
| 1.3 | TASK-006 | done: keep glow (5.5 MiB, works on llvmpipe software GL); wgpu 11.3 MiB |
| 1.4 | TASK-007 | done (14 tests; lead fix: Interrupted needs a known-dead process) |
| 1.6 | TASK-008 | done; fixes applied in TASK-007 (16 tests) |
| 2.1 | TASK-009 | done |
| 2.2 | TASK-010 | done (8 tests) |
| 2.3 | TASK-011 | done (7 tests) |
| 2.4 | TASK-012 | done |
| 2.5+2.6+2.7 | TASK-013 | done (42 tests; a starter project 28/28 Completed; tick 440 ms cold, 37-42 ms warm) |
| 2.8 | TASK-014 | review done; fixes in TASK-013 |
| 2.8 fixes | TASK-013 | done (47 tests) |
| 3.1+3.4 | TASK-015 | done (UTC time for now) |
| 3.2+3.3 | TASK-016 | built; row click verified in TASK-017; lead fixed flaky rollout cache test |
| 3.5 (GUI) | TASK-017 | done: 5/6 pass via computer use; Clear filters hidden when results exist; Copy command clipped |
| 3.5 polish | TASK-018 | done (finished by Sonnet subagent; 53 tests) |
| 6.1+6.2 | TASK-019 | merged; first CI run = startup_failure (likely Actions billing); the repository is public since 2026-12-13, Actions is still locked |
| 3.6 | TASK-020 | review PASS, 0 blocking; nits 1,3,4,5,7 queued after Phase 4 merge |
| 4.1+4.2 | TASK-021 | done (Sonnet; 58 tests; screenshots checked) |
| 4.3 | TASK-022 | review PASS; fixed misleading plan progress and out-of-view parent edge |
