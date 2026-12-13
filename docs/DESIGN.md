# Multi-Agent Explorer (MAX)

GUI design for PLAN step 1.5. MAX is a compact, dark egui desktop monitor
for one project folder. Use a plain monospace `[MAX]` wordmark beside the full
app name. Keep provider colors on session metadata and use no animations.

## Main window

```text
+------------------------------------------------------------------------------+
| [MAX] Multi-Agent Explorer     Project: Example       LIVE  14:32:05         |
+------------------------------------------------------------------------------+
| Sessions 8    Running 3    Idle 2    Completed 3                             |
+------------------------------------------------------------------------------+
| Sessions  |  Family Tree  |  Overview                                        |
+--------------------------------------+---------------------------------------+
| Search sessions                      | Session details                       |
| Status                               | Provider | Model | Role     |         |
|                                      | Session name   Backend Worker         |
| Claude Code                          | Role           Worker                 |
| | Director             * Running     | Provider       Codex                  |
|   Director / Sonnet     14:32:01     | Model          GPT-6.2-Sol            |
|                                      | Reasoning effort  Medium              |
| Codex                                | Thread ID      2b8a...  [Copy ID]     |
| | Backend Worker       * Running     | Status         * Running              |
|   Worker / GPT-6.2-Sol   14:31:58    | Working directory  D:\Example         |
|                                      | Current task   TASK-008               |
+--------------------------------------+---------------------------------------+
| Local monitoring | Read-only | Refresh 5 s                                   |
+------------------------------------------------------------------------------+
```

- Keep the header, count strip, tabs, and footer visible. In Sessions, give the
  list roughly 45% of the body width and scroll each pane independently.
- Show the last successful refresh in local `HH:mm:ss` beside `LIVE` and
  its green dot. Show
  `Scanning` before the first result and `Refresh error` when a refresh fails.
  Retain the last successful time when available.
- The count strip summarizes the full project across tabs and filters. It
  shows total sessions plus counts for Running, Idle, and Completed. Each
  status count includes its colored dot and label.
- Sessions is the default tab. Family Tree and Overview are Phase 4 views.
  Overview shows project-wide session counts and any available task counts and
  token totals. Show phase and progress only when the plan yields them directly.

## Theme and density

Use opaque sRGB colors. Keep status chips on the underlying panel or row
fill. Use a neutral outline to make the chip shape visible.

| Fill or border | Hex |
| --- | --- |
| Window background | `#101217` |
| Surface | `#191D26` |
| Hovered row or control | `#222936` |
| Selected row or active tab | `#263044` |
| Border and dividers | `#343D4E` |

Contrast ratios below are computed from sRGB relative luminance. All listed
foregrounds meet **4.5:1** against the window background and all three surface
fills. The minimum is **5.24:1**. Use primary text for keyboard focus outlines.

| Foreground or exact status label | Hex | Background | Surface | Hover | Selected |
| --- | --- | ---: | ---: | ---: | ---: |
| Primary text | `#E9EDF5` | 15.97:1 | 14.37:1 | 12.44:1 | 11.27:1 |
| Secondary text | `#ADB8CA` | 9.35:1 | 8.42:1 | 7.29:1 | 6.60:1 |
| Claude accent (purple) | `#C59BFF` | 8.48:1 | 7.64:1 | 6.61:1 | 5.98:1 |
| Codex accent (blue) | `#83B6FF` | 9.01:1 | 8.11:1 | 7.02:1 | 6.36:1 |
| Running | `#70DC91` | 11.00:1 | 9.91:1 | 8.58:1 | 7.76:1 |
| Idle | `#A7B2C4` | 8.75:1 | 7.88:1 | 6.82:1 | 6.17:1 |
| Completed | `#68D5C0` | 10.59:1 | 9.53:1 | 8.25:1 | 7.47:1 |
| Waiting | `#EBC768` | 11.51:1 | 10.36:1 | 8.97:1 | 8.12:1 |
| Question | `#EBC768` | 11.51:1 | 10.36:1 | 8.97:1 | 8.12:1 |
| Blocked | `#EBC768` | 11.51:1 | 10.36:1 | 8.97:1 | 8.12:1 |
| Partial | `#EBC768` | 11.51:1 | 10.36:1 | 8.97:1 | 8.12:1 |
| Rate Limited | `#EBC768` | 11.51:1 | 10.36:1 | 8.97:1 | 8.12:1 |
| Failed | `#FF8B96` | 8.37:1 | 7.54:1 | 6.52:1 | 5.91:1 |
| Interrupted | `#FFA870` | 9.89:1 | 8.90:1 | 7.71:1 | 6.98:1 |
| Unknown | `#98A4B7` | 7.43:1 | 6.69:1 | 5.79:1 | 5.24:1 |

Render every status as a 6 pt colored dot plus the exact text label.
Use the display status from PROPOSAL Q7. Waiting is reserved pending a
reliable signal.

- Use egui default fonts. Set the app title to 18 pt, panel headings to 14 pt,
  body and controls to 13 pt, and secondary metadata and footer to 12 pt.
  Use default monospace for IDs, paths, and commands.
- Use 4, 8, 12, and 16 pt spacing. Use 4 pt for inline gaps, 8 pt for row
  padding, 12 pt for panel padding, and 16 pt between sections.
- Use 4 pt corner radii and 1 pt borders. Aim for 44 pt two-line session rows.
  Allow long details to wrap and keep status labels intact.

## Session list

- Each row has a 2 pt provider accent bar, name and status chip on the first
  line, then role, model, and last activity on the second line. The group
  heading gives the provider in text. Use local time for last activity and
  include the date for activity before today.
- Group by provider in a fixed order, Claude Code then Codex. Within each
  group sort by last activity, newest first, with missing times last. Break
  ties by name and then ID. Include active and historical sessions.
- Use case-insensitive substring search across name, ID, role, model, and
  current task. Show Status, Provider, Model, and Role filters, each defaulting
  to All. Apply search and filters together.
- Clicking a row opens its details. Keep selection by provider and session ID
  across refreshes, even when a row moves. A hidden selection can stay open
  in details while filters are active.

## Session details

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
for use in the user's terminal.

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

## Family Tree

```text
+------------------------------+
| Director                     |
| Sonnet        * Running      |
| Task TASK-004                |
+------------------------------+
   |
   +---+--------------------------+
       | Backend Worker           |
       | GPT-6.2-Sol  * Running    |
       | Task TASK-008             |
       +--------------------------+
```

Use compact surface cards with the same status treatment as the list. Draw
confirmed parent-to-child links as solid 1 pt orthogonal lines in the
secondary text color. Place sessions with no known parent or with a parent
absent from the view at root level. Clicking a node opens the same details
panel within the tab.
