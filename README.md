# MAX (Multi-Agent Explorer)

See every Claude Code and Codex session in a project folder: what is running, what is done, and which agent started which.

![Illustration of the MAX session tree with one session selected](docs/images/sessions.png)

MAX is a small desktop app in a single file. It only reads: it never starts, stops or messages an agent, never changes your project, and uses no AI tokens.

MAX writes its own data only to its configuration directory and update files. Graphics drivers may independently write shader caches to user-configured cache locations. Keep those locations outside monitored projects, `~/.claude` and `~/.codex`.

## Download

**[Get MAX for Windows](https://github.com/krsticlazar/multi-agent-explorer/releases/latest)** (x86-64)

Download `max-<ver>-windows-x86_64.exe`, `SHA256SUMS.txt` and `SHA256SUMS.txt.minisig` from the same release into an empty folder. To verify v0.1.8 or later, use [minisign 2.x](https://github.com/jedisct1/minisign/releases/tag/2.0.1) on your PATH and run PowerShell in that folder, replacing `<ver>` with the downloaded version.

```powershell
& {
    $ErrorActionPreference = 'Stop'
    $exe = 'max-<ver>-windows-x86_64.exe'
    minisign -Vm SHA256SUMS.txt -H -P 'U0yps5VpKMpy4Q7ORbuYcZoEHFGBeyCGQaPc0qo84Sm5Q6e4buJeRed5' -x SHA256SUMS.txt.minisig
    if ($LASTEXITCODE -ne 0) { throw 'Invalid manifest signature' }
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash
    if ((Get-Content -Raw SHA256SUMS.txt).TrimEnd() -ne "$hash *$exe") { throw 'Checksum mismatch' }
}
```

Open the exe only after both checks pass. There is no installer. Windows may show a SmartScreen warning because the file has no paid Windows certificate.

### Linux (x86-64)

Linux support starts with `linux-v0.1.8`. Use the `.tar.gz` from a `linux-v<ver>` release for a first install. MAX needs a Wayland or X11 session with a working OpenGL driver. The release build uses Ubuntu 22.04 (glibc 2.35). [MAX releases](https://github.com/krsticlazar/multi-agent-explorer/releases)

MAX loads the display libraries at runtime. Use the packages for your session. XWayland uses the X11 packages.

| Runtime | Debian / Ubuntu | Fedora | Arch | openSUSE |
| --- | --- | --- | --- | --- |
| Base (glibc and `libgcc_s.so.1`) | `libc6`, `libgcc-s1` | `glibc`, `libgcc` | `glibc`, `libgcc` | `glibc`, `libgcc_s1` |
| X11 (`libX11.so.6`, `libX11-xcb.so.1`, `libXcursor.so.1`, `libXi.so.6`, `libxkbcommon-x11.so.0`) | `libx11-6`, `libx11-xcb1`, `libxcursor1`, `libxi6`, `libxkbcommon-x11-0` | `libX11`, `libX11-xcb`, `libXcursor`, `libXi`, `libxkbcommon-x11` | `libx11`, `libxcursor`, `libxi`, `libxkbcommon-x11` | `libX11-6`, `libX11-xcb1`, `libXcursor1`, `libXi6`, `libxkbcommon-x11-0` |
| X11 OpenGL (`libGL.so.1` for GLX or `libEGL.so.1` for EGL) | `libgl1` or `libegl1` | `libglvnd-glx` or `libglvnd-egl` | `libglvnd` | `libglvnd` |
| Wayland (`libwayland-client.so.0`, `libwayland-egl.so.1`, `libEGL.so.1`, `libxkbcommon.so.0`) | `libwayland-client0`, `libwayland-egl1`, `libegl1`, `libxkbcommon0` | `libwayland-client`, `libwayland-egl`, `libglvnd-egl`, `libxkbcommon` | `wayland`, `libglvnd`, `libxkbcommon` | `libwayland-client0`, `libwayland-egl1`, `libglvnd`, `libxkbcommon0` |
| Portal file chooser (`libdbus-1.so.3`) | `libdbus-1-3` | `dbus-libs` | `dbus` | `libdbus-1-3` |

On Debian and Ubuntu, install `libgl1-mesa-dri` if you use Mesa software rendering on X11 or Wayland.

For the file chooser, use `xdg-desktop-portal` with a backend that provides the file chooser for your desktop, or use `zenity`. Opening links requires `xdg-utils` for `xdg-open`.

Install [minisign 2.x](https://github.com/jedisct1/minisign/releases/tag/2.0.1) and check with `minisign -v`. Download `max-<ver>-linux-x86_64.tar.gz`, `SHA256SUMS.txt` and `SHA256SUMS.txt.minisig` from the same Linux release into a new empty directory. In that directory, replace `<ver>` below with the version you downloaded. The commands verify the manifest with MAX's trusted public key and require exactly one checksum for your archive before extracting it.

```sh
ver='<ver>'
archive="max-$ver-linux-x86_64.tar.gz"
minisign -Vm SHA256SUMS.txt -H -P 'U0yps5VpKMpy4Q7ORbuYcZoEHFGBeyCGQaPc0qo84Sm5Q6e4buJeRed5' -x SHA256SUMS.txt.minisig &&
entry=$(awk -v file="$archive" '
    substr($0, 65) == " *" file || substr($0, 65) == "  " file { print; count++ }
    END { if (count != 1) exit 1 }
' SHA256SUMS.txt) &&
printf '%s\n' "$entry" | sha256sum --check --strict - &&
tar -xzf "$archive" &&
cd "max-$ver-linux-x86_64" &&
./install.sh
```

Open **Multi-Agent Explorer** from your applications menu or run `~/.local/bin/max`. The installer creates a private `~/.local/lib/io.github.krsticlazar.MultiAgentExplorer` directory and links the command, desktop entry and icon under `~/.local`. It refuses existing paths and warns if it cannot resolve runtime libraries for your session. Run `./install.sh --uninstall` from the extracted folder to remove the binary, launcher, icon and any leftover updater files (`max.update-lock`, `max.update-old` and `max.update-new`). Your saved workspace list stays in place.

## What you see

- **One session tree.** Claude Code and Codex together, newest first, with subagents under the session that started them, at any depth.
- **Search and filters** by status, provider, model and role.
- **Attention:** the header and the window title count the sessions that need a look (waiting, failed, interrupted and the like) and were active in the last 24 hours. Click the count in the header to list only those.
- **Quiet:** a Running session with no activity for 10 minutes or more reads `quiet N min` (or `quiet N h`), unless a session below it is Running or a search or filter is on.
- **Session details:** model, status, times, token usage, a link to the parent session and the Git branch, plus a copyable resume command for Claude Code.
- **Open in Codex** opens a Codex thread in the Codex desktop app.
- **Overview:** status mix, token totals and progress from the project's `PLAN.md`.
- **Roles and tasks** for projects that use the [multi-agent-project-starter](https://github.com/krsticlazar/multi-agent-project-starter).

The view refreshes every 5 seconds.

### Codex runs started by Claude Code

Codex does not record which Claude Code session started a `codex exec` run, so MAX lists such a run on its own. To show it under that session, add a label when you start it:

```sh
codex exec --thread-source "claude:$CLAUDE_CODE_SESSION_ID:TASK-001 worker: login form" "<prompt>"
```

Claude Code sets `CLAUDE_CODE_SESSION_ID` for the commands it runs. The text after the ID is the name MAX shows, and you can leave it out. Subagents that the run starts appear one level deeper. A run without a label stays at the top level, unless the project uses the [starter](https://github.com/krsticlazar/multi-agent-project-starter) and lists the run as a task worker: then it appears under the project's Orchestrator session.

## Your workspaces

MAX opens on a list of your project folders. Click one to open it, or choose **Open folder...**.

![Illustration of the MAX workspace list](docs/images/workspaces.png)

- **File > New window** (Ctrl+Shift+N) opens a second window, for example to watch two projects side by side.
- **F5** refreshes the open workspace and keeps your selection, search, filters, open groups and tab.
- `max <folder>` opens a folder straight from a terminal.

The list is a plain text file outside your projects. On Windows it is `%APPDATA%\max\workspaces.txt`. On Linux it is `$XDG_CONFIG_HOME/max/workspaces.txt`, defaulting to `~/.config/max/workspaces.txt`.

## Statuses

| Status | Meaning |
| --- | --- |
| Running | The process is alive and working on a turn. |
| Waiting | Claude Code reports that the session is waiting for you. |
| Idle | The process is alive and its last turn is done. Top-level sessions only. |
| Completed | The last turn finished and the process has ended. A subagent or other child session is Completed as soon as its turn finishes. |
| Interrupted | The turn was aborted, or the process ended in the middle of it. |
| Rate Limited | The last turn ended with a usage or rate limit error. |
| Failed | The last turn failed, for example with an API error. |
| Unknown | There is no reliable signal. |

For starter projects, MAX also shows the status a worker wrote in its `report.md`: Completed, Partial, Blocked, Question or Failed.

## Help in the app

The **Documentation** menu explains how MAX works, the statuses, the keyboard shortcuts, privacy and licenses, and links to GitHub Issues.

MAX deletes nothing. **Want to delete sessions?** links to [MASKL](https://github.com/krsticlazar/multi-agent-session-kleaner/releases), a separate app that archives or permanently deletes Codex and Claude Code sessions.

## Privacy

- MAX reads `~/.claude`, `~/.codex` and the project's `.runtime/` folder and `PLAN.md`. It does not read credential files or `.env` files.
- Nothing about your sessions, projects or files leaves your computer. There is no telemetry and no account.
- MAX checks GitHub for updates at startup. Without a connection, MAX works the same.

## Updates

When a newer version exists, **Update available** appears in the menu bar. Nothing is downloaded until you click **Update & restart**. MAX then checks the release signature and the file's checksum, replaces itself and starts again. If the new version does not start, the old one is restored.

**Windows v0.1.4 through v0.1.7 cannot verify signatures made with the new key.** Close MAX and replace the exe manually once with v0.1.8 or later. You can then use **Update & restart** again. Windows v0.1.3 and older also require manual replacement.

<details>
<summary>How Windows updates work</summary>

**The check.** On a normal start, MAX makes one HTTPS GET to `https://api.github.com/repos/krsticlazar/multi-agent-explorer/releases/latest`. It sends no token and no data about you, only `User-Agent: max/<version>` and the usual Accept and API-version headers. GitHub sees your IP address, as with any request. Drafts, pre-releases, older versions and incomplete releases are ignored, and a failed check shows nothing. There is no check with `--dump` or on the start right after an update.

**The installation**, only after you click **Update & restart**:

1. MAX downloads the new exe next to the running one as `<exe name>.update-new` (at most 64 MiB).
2. It verifies the minisign (SLH-DSA-SHA2-128s) signature of `SHA256SUMS.txt` with a public key built into MAX, then the SHA-256 of the exe.
3. It asks other MAX windows of the same exe to close. It never kills them; if one stays open for 15 seconds, the update stops and nothing is replaced.
4. It renames the running exe to `<exe name>.update-old`, puts the new one in its place and starts it with the same folder open.
5. If the new version does not confirm its start within 30 seconds, MAX stops it and restores the old exe. Otherwise the new version deletes the old file.
6. From v0.1.6, a file that still has its download name, such as `max-0.1.5-windows-x86_64.exe`, gets the name of the new version. A shortcut or taskbar pin to the old name then stops working. To avoid that, give the file your own name, such as `MAX.exe`: MAX never changes it.

Windows cannot swap a running exe in one step, so step 4 is two renames. A power cut exactly between them can leave the exe under its `.update-old` name. MAX deletes that file only after a new version has opened its window, so if an update ever leaves you with a MAX that does not start, rename `<exe name>.update-old` back to `<exe name>`.

There is no administrator prompt, service, scheduled task or helper program.

</details>

<details>
<summary>How Linux updates work</summary>

At startup, MAX lists GitHub releases and selects the highest valid stable `linux-v` version. When you choose **Update & restart**, MAX verifies the manifest signature and the raw binary checksum, then gives the new binary executable permissions. It keeps the old binary as `.update-old` and replaces the executable in one atomic rename. MAX restores the old binary if the new one fails to confirm startup.

If MAX was killed during an update and the `.update-old` file is still present, quit any remaining MAX windows. Run the following with `exe` set to the original executable path. If prompted, confirm that you want to replace the interrupted update. Then start MAX again.

```sh
exe="$HOME/.local/lib/io.github.krsticlazar.MultiAgentExplorer/max"
mv -iT -- "$exe.update-old" "$exe"
```

Other MAX windows stay open on the old version. MAX remembers the executable path from startup so **New window** can still open the installed binary after a replacement.

</details>

Both platforms use the public key in `RELEASE_PUBLIC_KEY` in `src/update/mod.rs`. The release guide describes how the owner signs each platform's manifest. [Release guide](docs/RELEASING.md)

## Build from source

Install stable Rust, then run this in the repository root:

```sh
cargo build --release
```

<details>
<summary>Ubuntu build dependencies</summary>

```sh
sudo apt-get install build-essential cmake pkg-config libdbus-1-dev libx11-dev libxrandr-dev libxi-dev libxcursor-dev libxinerama-dev libxcb-randr0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev
```

</details>

Run `ci/check.sh` on Linux with rootless Podman to test and lint both platform targets. See the release guide for building the packaged candidates. [Release guide](docs/RELEASING.md)

## License

MIT. See [LICENSE](LICENSE).
