# Multi-Agent Explorer (MAX)

GUI design for MAX, a compact, dark egui desktop monitor for one project
folder.

## Direction

- Product: a read-only desk monitor that shows which Claude Code and Codex
  agents work in one project folder, for the developer who runs them.
- Character: quiet, exact, watchful.
- World: an instrument panel on a night shift. Graphite surfaces, small
  indicator lamps, tabular readouts.
- Moment: the Overview status bar, the one place where several status hues
  sit side by side.
- Signature: the status lamp, a 6 pt colored dot before the exact status
  label. Status hues appear only on lamps, status labels and the status bar.
  The chrome stays neutral: no provider colors, no gradients, no animations.

## Main window

```text
+------------------------------------------------------------------------------+
| File                                                                         |
+------------------------------------------------------------------------------+
| example-project                                          * Live  14:32:05    |
| D:\Example\example-project                                                   |
|                                                                              |
| Sessions  Overview    Sessions 8  * Running 3  * Idle 2  * Completed 3       |
| ========                                                                     |
+--------------------------------------+---------------------------------------+
| Search sessions                      | Backend Worker                        |
| [Status v] [Provider v] [Model] [Role]| * Running  Codex                     |
|                                      |                                       |
| Director                 * Running   | Role              Worker              |
| Claude Code · sonnet · 14:32:01      | ...                                   |
|   | Kuhn · reader        * Idle      |                                       |
|   | Claude Code · sonnet · 14:30:12  |                                       |
|   | TASK-008 Backend     * Running   | [Open in Codex]                       |
+--------------------------------------+---------------------------------------+
| Local monitoring · Read-only · Refresh 5 s                                   |
+------------------------------------------------------------------------------+
```

- The File menu holds Open folder..., Open recent, Refresh workspace (F5),
  Close workspace and Exit. Refresh workspace restarts the scan of the open
  folder from scratch.
- One header strip holds the project name (20 pt), its full path (12 pt
  monospace, secondary), `Live` with a green lamp and the last refresh time in
  local `HH:mm:ss`, then the tabs on the left and the count strip on the right.
  Show `Scanning` before the first result and `Refresh error` when a refresh
  fails. Retain the last successful time when available.
- Tabs are plain text. The open tab is primary text with a 2 pt off-white
  underline on the header's bottom hairline; the others are secondary text.
- The count strip summarizes the full project across tabs and filters: total
  sessions plus Running, Idle and Completed, each with its lamp and label.
- Sessions has the session tree on the left (45% of the body width, background
  fill) and details on the right (surface fill). Each pane scrolls on its own.
  Overview uses the whole body.

## Theme and density

Use opaque sRGB colors from one graphite ramp. Depth comes from surface steps
and 1 pt hairlines, not shadows; only popups keep a soft neutral shadow.

| Fill or border | Hex |
| --- | --- |
| Window background, list pane | `#141518` |
| Surface: details pane, cards, inactive controls | `#1A1B1F` |
| Hovered row or control | `#222328` |
| Selected row or card | `#2A2B31` |
| Hairlines and control borders | `#2F3036` |
| Hovered and open control border | `#4A4C53` |

There is no extra accent hue. Off-white primary text marks the selection (a
2 pt bar on the left edge of the selected row or card), the open tab, keyboard
focus outlines, and fills the one primary button per screen (Open folder... in
the workspace list, Open in Codex in details) with background-colored text
(14.93:1).

Contrast ratios below are computed from sRGB relative luminance. All listed
foregrounds meet **4.5:1** against the background and all three surface
fills. The minimum is **5.27:1**.

| Foreground or exact status label | Hex | Background | Surface | Hover | Selected |
| --- | --- | ---: | ---: | ---: | ---: |
| Primary text | `#E8E8EB` | 14.93:1 | 14.07:1 | 12.82:1 | 11.54:1 |
| Secondary text | `#A4A6AD` | 7.51:1 | 7.08:1 | 6.45:1 | 5.80:1 |
| Running | `#6FD08C` | 9.63:1 | 9.08:1 | 8.27:1 | 7.44:1 |
| Idle | `#A4A6AD` | 7.51:1 | 7.08:1 | 6.45:1 | 5.80:1 |
| Completed | `#6CC9B9` | 9.30:1 | 8.76:1 | 7.99:1 | 7.18:1 |
| Waiting, Question, Blocked, Partial, Rate Limited | `#E3C26D` | 10.61:1 | 10.00:1 | 9.11:1 | 8.20:1 |
| Failed | `#F2878F` | 7.51:1 | 7.08:1 | 6.45:1 | 5.80:1 |
| Interrupted | `#F0A174` | 8.74:1 | 8.24:1 | 7.51:1 | 6.76:1 |
| Unknown | `#9C9EA5` | 6.82:1 | 6.43:1 | 5.86:1 | 5.27:1 |

Render every status as a 6 pt colored dot plus the exact text label in the
status color, with no frame. Use the display status from PROPOSAL Q7. Waiting
is reserved pending a reliable signal.

- Use egui default fonts (Ubuntu Light, Hack). egui has one weight, so build
  hierarchy from size and text role: 20 pt for the project and session title,
  15 pt for section headings, 14 pt for body and controls, 12 pt for metadata
  and the footer. Use monospace for IDs, paths, counts, clock and token totals.
- Spacing sits on a 4 pt grid: 4 pt inline gaps, 8 pt between related items,
  16 pt panel padding, 24 pt between sections. Controls are 28 pt tall.
- Radii: 6 pt for controls, rows and tree cards, 8 pt for cards and popups.

## Session list

The list is one tree of all sessions; there is no separate tree tab.

- Each row is 48 pt tall with 12 pt side padding: name and status on the first
  line, then provider, role, model and last activity in 12 pt secondary text.
  Use local time for last activity and include the date for activity before
  today.
- Top-level sessions sort by last activity, newest first, with missing times
  last; ties break by name and then ID. Children follow the same order under
  their parent. Include active and historical sessions.
- Parent edges come from `parent_id`, plus the starter edge: Codex workers
  with a task and no parent go under the single Claude session whose role is
  Orchestrator. Children are indented 16 pt per level (up to four levels)
  beside a 1 pt hairline. The tree is built from the rows that pass search and
  filters, so a child whose parent is filtered out or missing is a top-level
  row, and a parent cycle cannot hide a session.
- A named subagent reads `Name · role`, for example `Kuhn · reader`.
- Use case-insensitive substring search across name, ID, role, model, and
  current task. Status, Provider, Model and Role filters sit in one row; an
  unset filter shows its name in secondary text and means All. Apply search
  and filters together.
- Clicking a row opens its details. Keep selection by provider and session ID
  across refreshes, even when a row moves. A hidden selection can stay open
  in details while filters are active.

## Session details

The pane opens with the session's display name at 20 pt, then its status and
provider. Fields follow as a two-column list: 144 pt secondary labels, primary
values. Groups (identity, place, time, tokens, lineage) are separated by 12 pt.
Use the BRIEF 6.1 field order. Show `n/a` for each missing value, including
unavailable token fields. Render an actual zero as `0`.

1. Session name
2. Role
3. Provider
4. Model
5. Reasoning effort
6. Session ID / Thread ID, with **Copy ID** alongside when available
7. Status, with the colored dot and text label
8. Working directory
9. Current task, from available task metadata
10. Start time, with local date and time
11. Last activity, with local date and time
12. Duration, as elapsed time such as `08m 42s`
13. Token usage
    - **Input** with cached input as a count and share, for example
      `20,000 (5,000 cached · 25%)`. The denominator is total input,
      including cached input. Calculate the share when both counts are known
      and input is positive. Keep unavailable cached counts or shares as `n/a`.
    - **Output**
    - **Reasoning**, when available
14. Parent session
15. Git branch / worktree

Copy ID puts the full ID on the clipboard and displays a brief `Copied`
confirmation. For a Claude session with an ID, show `claude --resume <id>`
below the fields with a **Copy command** button. The button copies the command
for use in the user's terminal. For a Codex thread, **Open in Codex** opens
`codex://threads/<id>` in the Codex desktop app; MAX sends nothing to it.

## Empty and error states

- Successful scan with zero sessions shows `No sessions found` and the
  monitored folder in the list. The count strip shows zeros.
- Active search or filters with zero matches show `No matching sessions`
  and a **Clear filters** button that resets the query and filters.
- An unreadable project folder shows `Folder not readable` with its path,
  `Refresh error` in the header, and `n/a` in the count strip. Polling
  continues on the regular cadence.
- With sessions available and no selection, show `Select a session to view
  details` in the right pane.

## Overview

The total session count at 32 pt opens the page. Below it one 8 pt stacked bar
shows the status mix, one segment per status in its status color with 2 pt
gaps, followed by a legend of all eleven statuses with their counts (zero
counts in secondary text). Under that three cards hold Providers, Tasks and
Tokens (known values only), plus the PLAN.md status table rows marked done
when the plan yields them. The content is capped at 960 pt wide.

## Workspace list

With no folder open, MAX shows the saved workspaces in a centered 640 pt
column: a 20 pt title and one line of secondary text, then one surface card
with a 52 pt row per folder (folder name over its full path in 12 pt
monospace). Clicking a row opens it; a quiet Remove sits on the right. A
missing folder reads `(missing)` and cannot be opened. Below the card sit the
primary **Open folder...** button and a secondary **Add folder...** button,
then the list file path in 12 pt secondary text.
