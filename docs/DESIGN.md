# Multi-Agent Explorer (MAX)

GUI design for MAX, a compact, dark egui desktop monitor for one project
folder. This is the single visual specification: every screen takes its
colors, type, spacing, radii, shadows, icons and motion from the design
system in `src/ui/` described here.

## Direction

- Product: a read-only desk monitor that shows which Claude Code and Codex
  agents work in one project folder, for the developer who runs them.
- Character: quiet, exact, watchful. A premium desktop tool in the family of
  Linear and Raycast, not a web dashboard and not a default egui demo.
- World: an instrument panel at night. A graphite backdrop with a faint cool
  light from above, translucent glass panels resting on it, small indicator
  lamps and tabular readouts.
- Signature: the status lamp. Status hues appear only on lamps, status pills,
  the status bar and counts. The chrome stays neutral graphite with one
  restrained periwinkle accent for selection, focus, the open tab and the
  primary action.
- Restraint: no gradient washes on content, no glow halos, no decorative
  motion. Only the backdrop carries a gradient, and nothing moves without user
  input.

## Layers

From back to front:

1. Backdrop: the window background. `CANVAS` with a soft vertical light: the
   top 40% blends from `BACKDROP_TOP` down into `CANVAS` (one painted mesh,
   drawn once per frame behind all panels).
2. Glass: panels and cards. A translucent white fill over the backdrop, a
   1 pt white hairline, a 1 pt brighter top highlight, 12 pt radius and a
   soft medium shadow. Text never sits directly on a gradient without a
   glass layer or an opaque control behind it.
3. Controls: inputs, dropdowns and buttons on glass. A slightly stronger
   translucent fill and hairline, 8 pt radius.
4. Raised: menus, dropdown lists and tooltips. Opaque `RAISED`, a hairline
   and a large shadow, so they read over any content (without a real blur,
   text under a translucent popup bleeds through).

On Windows 11 the backdrop itself is translucent over the OS Mica material;
everywhere else it is opaque. There is no in-app backdrop blur (see "Glass
levels").

## Tokens

All tokens live in `src/ui/theme.rs`. Colors are sRGB; `wa(n)` means
`Color32::from_white_alpha(n)` (premultiplied white at alpha n of 255).

| Token | Value | Use |
| --- | --- | --- |
| `CANVAS` | `#0F1013` | window background |
| `BACKDROP_TOP` | `#181A20` | top of the backdrop light |
| `GLASS` | `wa(9)` (3.5%) | panels, cards |
| `GLASS_STROKE` | `wa(18)` (7%) | panel and card hairline |
| `GLASS_HIGHLIGHT` | `wa(14)` | 1 pt top edge of glass |
| `CONTROL` | `wa(10)` | text fields, dropdowns, secondary buttons |
| `CONTROL_HOVER` | `wa(18)` | hovered control |
| `CONTROL_ACTIVE` | `wa(26)` | pressed or open control |
| `CONTROL_STROKE` | `wa(20)` | control hairline |
| `CONTROL_STROKE_HOVER` | `wa(40)` | hovered control hairline |
| `ROW_HOVER` | `wa(11)` | hovered list row |
| `RAISED` | `#1B1C21` | menus, popups, tooltips |
| `TEXT_PRIMARY` | `#EDEDF0` | names, values, titles |
| `TEXT_SECONDARY` | `#A3A5AD` | labels, metadata |
| `TEXT_TERTIARY` | `#868892` | hints, footer, placeholders |
| `ACCENT` | `#8E9BFF` | selection bar, tab indicator, focus ring, primary fill |
| `ACCENT_SOFT` | `ACCENT` at 14% | selected row and active filter fill |
| `ON_ACCENT` | `#0F1013` | text on an `ACCENT` fill |

Status colors are unchanged from v1, because they were already tuned for
contrast: Running `#6FD08C`, Idle = `TEXT_SECONDARY`, Completed `#6CC9B9`,
Waiting/Question/Blocked/Partial/Rate Limited `#E3C26D`, Failed `#F2878F`,
Interrupted `#F0A174`, Unknown `#9C9EA5`. A status pill fills with its color
at 12% alpha.

Contrast: every text token and status color must reach 4.5:1 against the
effective glass color (`GLASS` over `CANVAS`) and against `RAISED`. A unit
test in `theme.rs` computes these ratios from sRGB relative luminance.

### Type

Inter for interface text, JetBrains Mono for IDs, paths, clocks, counts and
token totals. Both are bundled from `assets/fonts/` under the SIL Open Font
License 1.1; egui's default fonts stay as a fallback for other scripts.

| Role | Font | Size (pt) |
| --- | --- | --- |
| Display (Overview total) | Inter SemiBold | 28 |
| Title (project, session) | Inter SemiBold | 18 |
| Heading (section, card title) | Inter SemiBold | 13 |
| Body, Button | Inter Regular | 13 |
| Strong body (top-level row name) | Inter SemiBold | 13 |
| Small (metadata, footer) | Inter Regular | 11.5 |
| Monospace | JetBrains Mono | 12 |

Ratio about 1.125 for a dense tool. Sentence case everywhere; no all-caps
labels.

### Spacing, radii, shadows

- 4 pt grid: `S1` 4, `S2` 8, `S3` 12, `S4` 16, `S6` 24.
- Controls are 30 pt tall. List rows are 44 pt tall (fixed, so the list stays
  virtualized with `ScrollArea::show_rows`).
- Radii: `R_SM` 6 (rows, small buttons),
  `R_MD` 8 (controls, menus, tooltips), `R_LG` 12 (panels, cards),
  `R_PILL` (status pills, tab indicator).
- Shadows: `SHADOW_PANEL` offset (0, 6), blur 20, black 30%;
  `SHADOW_POPUP` offset (0, 10), blur 28, black 50%. Only glass panels,
  cards and raised layers cast shadows.

### Icons

Lucide (ISC license), bundled as an icon font subset in `assets/fonts/` (its
`README.md` lists the glyphs; `icons.rs` names those in use). It has its own
font family, because Inter already uses some of the same codepoints: an icon is
a `&str` constant from `src/ui/icons.rs` drawn with `fonts::icon(size)`. Icons are 14 pt in controls and rows,
16 pt in headers. Icons always sit next to text or carry a tooltip and an
accessible name; they never replace a label that a test or screen reader
needs.

### Motion

All durations and easing live in `src/ui/motion.rs` and use egui's
`animate_bool_with_time_and_easing` and `animate_value_with_time`, which
repaint only while a value moves. An idle window repaints only when a scan
finishes, every 5 seconds.

| Motion | Duration | Easing |
| --- | --- | --- |
| Hover fill and border | 140 ms | cubic out |
| Press feedback (fill steps up) | 80 ms | linear |
| Row selection fill and accent bar | 180 ms | cubic out |
| Tab indicator slide | 220 ms | cubic in-out |
| Panel content fade on tab or selection change | 240 ms | cubic out |
| Group expand (chevron rotation, child row fade-in) | 180 ms | cubic out |
| Popups and collapsing (`style.animation_time`) | 160 ms | egui default |

Lamps are static, also for Running: a pulsing lamp cost about 3% of a core.

Animations never delay an action: clicks act on the frame they arrive.

## Components (`src/ui/widgets.rs`)

- `glass_frame` / `card`: glass panel with stroke, top highlight, shadow.
- `button` (secondary), `primary_button`, `ghost_button`:
  animated hover fill and border, press step, optional leading icon.
- `search_field`: text field with a leading search icon.
- `filter_combo`: dropdown chip; an active filter shows its value on
  `ACCENT_SOFT`.
- `lamp`, `status_pill`: lamp plus exact status label in the status color;
  the pill adds a 12% tint.
- `tabs`: segmented control with a sliding indicator.
- `stat`: a count with its label for the header strip.
- `section_heading`, `property_row`: details layout.
- `empty_state`: icon, one line, optional action.
- `copy_button`: icon button that shows `Copied` for 1.5 s.

## Main window

```text
+------------------------------------------------------------------------------+
| File   Documentation   Want to delete sessions?                              |
+------------------------------------------------------------------------------+
| example-project                                                              |
| D:\Example\example-project                                                   |
| [ Sessions | Overview ]        11 sessions  * 3 running  * 2 idle  * 6 done  |
+--------------------------------------+---------------------------------------+
| .------------------------------------.  .------------------------------------.|
| | (Q Search sessions) [v Expand all] |  | Backend Worker                     ||
| | [Status v][Provider v][Model v][Role v] | (* Running) Codex                ||
| |                                    |  |                                    ||
| | > Director  2 subagents (* Running)|  | Session                            ||
| |   Claude Code · sonnet · 14:32:01  |  |   Role            Worker           ||
| |   '- Kuhn · reader      (* Idle)   |  |   ...                              ||
| |   '- TASK-008 Backend   (* Running)|  | [Open in Codex]                    ||
| '------------------------------------'  '------------------------------------'|
| Local monitoring · Read-only · Refresh 5 s · v0.1.7                          |
+------------------------------------------------------------------------------+
```

- The File menu holds New window, Open folder..., Open recent, Refresh
  workspace (F5), Close workspace and Exit, on a slim bar over the backdrop.
  Open recent scrolls when it is taller than the window. A refresh keeps the
  selected session, search, filters, open groups and tab; another workspace
  starts clean.
- The Documentation menu holds short built-in pages about MAX: How MAX works,
  Session statuses, Keyboard shortcuts, Privacy and permissions, Licenses and
  About MAX. Report a problem... opens GitHub Issues. `Want to delete
  sessions?` points to MASKL, a separate app: MAX itself deletes nothing. Every
  page is the same modal (`src/ui/docs.rs`), which scrolls when it is taller
  than the window. Links open only on click. Licenses has sections for
  MAX, the fonts, the icons and every Rust library in the exe, with links;
  `assets/make_licenses.py` writes that list.
- The header sits on the backdrop: the project name (Title), its full path
  (Monospace, tertiary). There is no clock and no "live" sign: the header
  speaks only when the data cannot be trusted, with `Refresh error` or `Stale`
  on the right and `Incomplete scan` with the source under the path. An
  incomplete scan keeps the last full view for 10 seconds, then shows what
  could be read.
- Below it the tabs (segmented control, sliding indicator) and the count
  strip: total sessions plus Running, Idle and Completed with lamps. When any
  session needs attention, a small button with an amber lamp follows:
  `N need attention` (`1 needs attention`), hidden at zero. It counts sessions
  that are Waiting, Question, Blocked, Partial, Rate Limited, Failed or
  Interrupted and were active in the last 24 hours. A Claude subagent that
  was stopped on purpose (status Interrupted) is left out. A click opens Sessions,
  clears the search and the other filters and shows just those sessions; the
  button then tints like an active filter, and a second click or `Clear
  filters` shows everything again. In a narrow window the strip first drops
  the status names, then the attention words.
- The window title carries the count too, as
  `(2) example-project - Multi-Agent Explorer`, without a number at zero,
  before the first scan or on a scan error.
- Sessions: two glass panels with an 12 pt gap, the list at 676 pt, its
  widest realistic row, giving way down to 456 pt so that details keep at least
  280 pt. Overview: one scrolling column of glass cards
  over the backdrop. Panel content fades in over 240 ms on tab change.
- The footer is a quiet status line in tertiary Small text with icons.

## Session list

Behavior is unchanged from v1 (see PLAN.md and the tests in
`src/ui/explorer.rs`): one tree of all sessions, newest activity first, search
across name, ID, role, model and task, four filters applied together, the
tree built from visible rows, selection kept by provider and ID.

- Rows are 44 pt: the name (top-level sessions in Inter SemiBold primary,
  subagents in Regular primary) and the status pill on the first line, then
  provider, role, model and last activity in Small secondary text.
- A Running row silent for 10 minutes or more, with no Running session below
  it, reads `quiet 23 min` (from 60 minutes `quiet 3 h`) in place of the time,
  except under a search or filter. It is a hint, not a status.
- Hierarchy: rows start 4 pt from the row edge and children indent 16 pt per
  level (up to four levels). Each child draws a tree guide: a 1 pt vertical
  hairline descending from its parent's chevron and a rounded elbow into its
  own row, through the empty slot of a leaf, so parent and subagents read as
  one group at a glance.
- Disclosure: every row reserves a 16 pt slot left of its name. A row with
  children shows the `chevron-right` icon there, rotated 90 degrees when open.
  Clicking the chevron toggles the group; clicking the rest of the row selects
  the session. The chevron is not a Tab stop. On a focused parent row, Left
  collapses and Right expands.
- A collapsed parent shows a Small tertiary count of everything hidden below
  it ("10 subagents", "1 subagent") just left of its status pill. If any
  hidden session is Running it also shows a static Running lamp and
  "1 running" in the Running color. If any needs attention it shows an amber
  lamp and "N need attention" too, or only the number with the words as a
  tooltip when the words would cut the provider, role, model and time line.
- All groups start collapsed, so the list shows only top-level sessions. A
  secondary button right of the search field reads `Expand all` (chevron-down
  icon) or `Collapse all` (chevron-right icon), depending on whether any group
  is open, and has a tooltip; it is disabled when no session has subagents.
  Groups that appear later follow the last choice.
- While a search or any filter is active, every group is treated as open so
  every match shows. Chevrons are drawn open in tertiary and do nothing, and
  the button is disabled with a tooltip. Clearing them restores the user's
  collapse state.
- Collapse state lives in memory only, keyed by provider and session ID, and
  is not saved. A selected session inside a collapsed group stays in the
  details pane. Rows stay 44 pt and the list stays virtualized.
- Hover fades in `ROW_HOVER`. Selection fades in `ACCENT_SOFT` and grows a
  2 pt accent bar on the left edge. Keyboard focus draws a 1.5 pt accent ring.
- Search field and filters sit above the list inside the list panel. Active
  filters tint with `ACCENT_SOFT`; `Clear filters` appears as a ghost button
  with an x icon when search or filters are active.

## Session details

The field order, labels and values are unchanged from v1 (BRIEF 6.1). The
pane opens with the display name (Title), then the status pill and a provider
chip. Fields are grouped under quiet section headings: Session (name, role,
provider, model, effort, ID, status), Place (working directory, current
task), Time (start, last activity, duration), Token usage (input, output,
reasoning) and Lineage (parent session, git branch / worktree). Labels are
144 pt secondary; values primary, IDs and paths monospace.

- Under Lineage, a listed parent is shown as its display name, a link in
  `ACCENT` that selects it; an unlisted parent shows its plain ID. Selecting it
  does not scroll the list, expand groups or change filters.
- `Copy ID` and `Copy command` are small buttons with a copy icon that switch
  to a check icon and `Copied` for 1.5 s.
- `claude --resume <id>` sits in a monospace code box.
- `Open in Codex` is the one primary button, with an external-link icon.
- With no selection: an empty state with an icon and `Select a session to
  view details`.

## Empty and error states

Wording is unchanged from v1: `No sessions found` with the folder path,
`No matching sessions` with `Clear filters`, `Folder not readable` with its
path, `Scanning`, `Refresh error`, `Select a session to view details`. Each
is an empty state with an icon in tertiary color; errors use `FAILED`.

## Overview

The total count (Display, monospace digits) opens the page with
`Total sessions`, inside a glass card that also holds the 10 pt stacked
status bar (rounded ends, 2 pt gaps) and the legend of all eleven statuses
with their counts (zero counts tertiary). Below, three glass cards in a row:
Providers (with the PLAN.md status table card under it when present), Tasks,
and Tokens (known values only). Each card title has an icon. Content is
capped at 960 pt.

## Workspace list

With no folder open, MAX shows a centered 600 pt column: the app icon, the
title `Workspaces` and one line of secondary text, then a glass card with a
52 pt row per folder: folder icon, name (Inter SemiBold) over its full path
(Monospace, tertiary), and a quiet `Remove` ghost button on the right. A
missing folder reads `(missing)` and cannot be opened; folders are checked in
the background, and a row looks normal until its answer. Hovered rows fade in
`ROW_HOVER`; the whole row opens the folder, at once and without checking it
first: if it cannot be read, the dashboard shows `Folder not readable`. Below
sit the primary **Open folder...** and the secondary **Add folder...**, then
the list file path in Small tertiary text. When the list is longer than the
window, only the rows inside the card scroll: the title, the buttons and the
path stay in place, and a thin scroll bar shows without hovering. A window too
low to give the rows 80 pt scrolls the whole page instead. A long error above
the card wraps. With no workspaces, the card is replaced by an empty state.

## Glass levels

- Level 1, the base on every platform: translucent glass panels over an
  app-painted backdrop, with hairlines, a top highlight and soft shadows.
  It is simulated translucency, not blur, works on every OpenGL 2 driver
  and costs a few extra triangles per frame.
- Level 2, real in-app backdrop blur: not adopted. `egui_bg_layer` 0.37
  requires egui 0.37, and it only blurs what egui itself painted.
- Level 3, Windows 11 Mica: on. The window is created transparent and
  `window-vibrancy::apply_mica` puts the dark Mica material behind it; the
  backdrop is then painted at alpha 110 so Mica shows through while the
  glass panels and text keep their contrast. Acrylic and blur are not used
  because they lag on resize on current Windows builds.
- Fallbacks: if Mica fails (Windows 10, other platforms) the backdrop and
  clear color are opaque, the level 1 look. If the transparent window cannot
  be created (an OpenGL driver without an alpha surface), MAX retries once
  with an opaque window before showing the OpenGL error dialog.
