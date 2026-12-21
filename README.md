# MAX (Multi-Agent Explorer)

MAX is a small read-only desktop app that shows which Claude Code and Codex agents work in a project folder, how they relate, and what state they are in. It runs as a single executable.

MAX is not an AI harness and uses no tokens. It does not run or talk to any model. It sits between you and your agents and lets you watch a multi-session workflow in one place.

![MAX Sessions tab with a session selected](docs/screenshot.png)

## Download

[Release v0.1.3](https://github.com/krsticlazar/multi-agent-explorer/releases/tag/v0.1.3) provides **Windows x86-64 only**. Download `max-0.1.3-windows-x86_64.exe` and `SHA256SUMS.txt`. Compare the PowerShell output of `Get-FileHash .\max-0.1.3-windows-x86_64.exe` with the corresponding SHA-256 value before opening the executable.

Linux and macOS builds remain unverified. For future releases that include Unix archives, download `max-<version>-<platform>.tar.gz` and its `.sha256` file. The platform names are `linux-x86_64`, `macos-aarch64` and `macos-x86_64`. Run `shasum -a 256 -c <archive>.sha256` from the download directory, then extract with `tar -xzf <archive>` in an empty directory and run `./max`.

## Run

Start MAX and it opens on your workspace list.

- Click a saved folder to open its dashboard, or choose **Open folder...**.
- The **File** menu has New window (Ctrl+Shift+N), Open folder..., Open recent, Refresh workspace (F5), Close workspace and Exit.
- **New window** starts a second, independent MAX window, so you can watch two workspaces side by side or on two monitors.
- `max <folder>` opens that folder directly.
- The list is a plain text file in the OS config folder (`%APPDATA%\max\workspaces.txt` on Windows), never inside a project.

![Workspace list](docs/screenshot-launcher.png)

An open folder has two tabs:

- **Sessions**: one tree of Claude Code and Codex sessions, newest first, with subagents and workers nested under their parent, plus search and filters. Selecting a session shows its details: model, IDs, status, times, token usage, parent and branch. Codex threads get an **Open in Codex** button that opens the thread in the Codex desktop app.
- **Overview**: the status mix of all sessions, provider and task counts, token totals and PLAN.md progress.

## What MAX reads

MAX reads Claude data from `~/.claude`, Codex data from `~/.codex`, and starter metadata from the project's `.runtime/` directory. MAX is read-only: it never writes to the monitored project or agent data, starts, stops, resumes, or messages agents, or makes network requests. It ignores secrets and does not read credential files or `.env` files.

## Statuses

| Status | Meaning |
| --- | --- |
| Rate Limited | The latest event reports a usage or rate limit. |
| Failed | The latest event failed. |
| Running | The process is alive and a turn is in progress. |
| Idle | The process is alive and its last turn is done. |
| Completed, Partial, Blocked, Question, Failed | Status reported in `report.md`. |
| Completed | The last turn finished and the process is known to be dead. |
| Interrupted | The turn was explicitly aborted, or unfinished when its process is known dead. |
| Unknown | No reliable status signal is available. |

## Build from source

Install stable Rust. Linux needs a graphical session with OpenGL and a working XDG Desktop Portal file chooser (or Zenity). On Ubuntu, install the development packages used in CI before building.

```sh
sudo apt-get install libdbus-1-dev libx11-dev libxrandr-dev libxi-dev libxcursor-dev libxinerama-dev libxcb-randr0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev
```

Build from the repository root.

```sh
cargo build --release
```

See the [multi-agent-project-starter](https://github.com/krsticlazar/multi-agent-project-starter).

## License

MIT. See [LICENSE](LICENSE).
