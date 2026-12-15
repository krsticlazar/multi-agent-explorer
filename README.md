# MAX (Multi-Agent Explorer)

MAX is a read-only desktop monitor for Claude Code and Codex sessions associated with one project folder. It shows session and task status in a Rust and egui application.

![MAX screenshot](docs/screenshot.png)

## Download

Download the binary for your operating system from [GitHub Releases](https://github.com/krsticlazar/multi-agent-explorer/releases). On Windows, if SmartScreen appears, select **More info > Run anyway**. On macOS, right-click the app and choose **Open**. On Linux, make the downloaded binary executable with `chmod +x`.

## Run

Start it to get the workspace list: open a folder with File > Open folder..., or reopen one from the list. `max <folder>` opens that dashboard directly. The list is a plain text file in the OS config folder (`%APPDATA%\max\workspaces.txt` on Windows).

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

Install Rust, then run:

```sh
cargo build --release
```

See the [multi-agent-project-starter](https://github.com/krsticlazar/multi-agent-project-starter).

## License

MIT. See [LICENSE](LICENSE).
