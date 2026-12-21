# MAX (Multi-Agent Explorer)

MAX is a small read-only desktop app that shows which Claude Code and Codex agents work in a project folder, how they relate, and what state they are in. It runs as a single executable.

MAX is not an AI harness and uses no tokens. It does not run or talk to any model. It sits between you and your agents and lets you watch a multi-session workflow in one place.

![MAX Sessions tab with a session selected](docs/screenshot.png)

## Download

[Release v0.1.4](https://github.com/krsticlazar/multi-agent-explorer/releases/tag/v0.1.4) provides **Windows x86-64 only**. Download `max-0.1.4-windows-x86_64.exe` and `SHA256SUMS.txt`. Compare the PowerShell output of `Get-FileHash .\max-0.1.4-windows-x86_64.exe` with the corresponding SHA-256 value before opening the executable.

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

MAX reads Claude data from `~/.claude`, Codex data from `~/.codex`, and starter metadata from the project's `.runtime/` directory. MAX is read-only: it never writes to the monitored project or agent data, and it never starts, stops, resumes or messages agents. The only request MAX starts on its own is the update check described under [Privacy and network access](#privacy-and-network-access); a download happens only after you approve it. It ignores secrets and does not read credential files or `.env` files.

## Automatic updates

Windows x86-64 only. Other systems never check.

On a normal start MAX checks whether a newer stable release exists. If one has the Windows exe, `SHA256SUMS.txt` and `SHA256SUMS.txt.minisig` as assets, an **Update available** control appears in the menu bar. Pre-releases, drafts, downgrades and releases missing an asset are ignored; MAX jumps straight to the latest release. If the check fails, you are offline, rate limited or already current, nothing is shown and MAX works as before.

The dialog shows the current and latest version, the platform and the download size, with **Later**, **View release notes** and **Update & restart**. Nothing is downloaded before you click **Update & restart**. Then MAX:

1. Downloads the exe to `<exe name>.update-new` next to the running exe (at most 64 MiB).
2. Verifies the minisign (Ed25519) signature of `SHA256SUMS.txt` against a public key compiled into MAX, then the SHA-256 of the exe against the signed sums and, when GitHub provides one, against the asset digest.
3. Only after both pass: closes the other MAX windows of the same exe path (a normal close request, never a kill; 15 seconds, otherwise it stops with an error and replaces nothing).
4. Renames the running exe to `<exe name>.update-old`, moves the new file to the original path and file name (also if you renamed the exe), and starts it with `--updated` and the open workspace folder.
5. Waits up to 30 seconds for the new process to confirm it started. If it does not, MAX stops that new process and restores the old exe. The new version deletes `<exe name>.update-old` once the old process has exited.

A named mutex per exe path blocks a second update of the same exe and new starts while one runs. A read-only folder gives a clear error. There is no admin elevation, installer, service, scheduled task or helper exe, and nothing else is stored. Windows has no atomic replace for a running exe, so the swap is two renames; the rollback covers a failure between them. MAX does not touch `workspaces.txt`, Claude Code, Codex, terminals or any other process.

Release signatures are checked against the public key in `src/update/mod.rs` (`RELEASE_PUBLIC_KEY`, see [docs/RELEASING.md](docs/RELEASING.md)). v0.1.3 and older have no updater, so replace them by hand once. Debug builds read the environment variables `MAX_UPDATE_SERVER` and `MAX_UPDATE_KEY` for local testing; release builds contain no such override.

## Privacy and network access

- On every normal GUI start, except `--dump` and the start right after an update, MAX makes one HTTPS GET to `https://api.github.com/repos/krsticlazar/multi-agent-explorer/releases/latest` on a background thread, which then ends.
- There is no token, no polling and no telemetry. No data about agents, workspaces, sessions or files is sent. The headers are `User-Agent: max/<version>` and the usual Accept and API-version headers.
- GitHub sees your IP address and normal request metadata.
- A download starts only after you click **Update & restart**.
- Everything else works offline. The monitoring itself uses no network.
- HTTPS goes through the Windows certificate store (ureq with native-tls and SChannel). Other libraries used for updates: sha2, minisign-verify and windows-sys.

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
