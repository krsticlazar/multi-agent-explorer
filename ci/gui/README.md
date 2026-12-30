# MAX GUI harness

Run both screenshot suites from the repository with rootless Podman.

```sh
ci/gui/run.sh
```

The command builds the current checkout with `cargo build --locked` in the
Ubuntu 22.04 Linux image. Pass an existing Ubuntu 22.04 build as a positional
argument to test that executable. It will be mounted read-only.

```sh
ci/gui/run.sh /path/to/max
ci/gui/run.sh --gnome /path/to/max
```

Each invocation creates `target/gui/run.*` with screenshots, per-backend logs,
and `screenshots.txt`. A failed run exits nonzero and saves `failure.png` if the
display is still available. X11 uses Xvfb, Openbox, xdotool and scrot. Wayland
uses headless Sway, swaymsg, wtype and grim with Xwayland disabled. The walkthrough
locates controls by rendered text and verifies the copied synthetic thread ID.
A small Wayland client supplies Sway's pointer capability on the headless seat.
The folder picker in these images comes from Zenity.

The default walkthrough covers the launcher and workspace operations, the
folder picker, the populated and empty dashboards, search, a provider filter,
tree and details views, Overview, F5, the New window shortcut, a small window,
and the File and Documentation menus and help dialogs. The baseline uses a
1440×1000 display and 100% scale.

`--gnome` runs the Phase 2.2 startup probe in a separate Debian container.
It starts GNOME Shell and Mutter on a virtual monitor with software rendering,
PipeWire, a private session bus and a private system bus with a logind stub.
The probe records the active monitor, Mutter RemoteDesktop and ScreenCast
interfaces, the FileChooser portal version and a native Wayland frame from MAX.
Phase 2.2 can extend `gnome.sh` before teardown to drive Mutter RemoteDesktop
and capture a PipeWire stream, and verify a complete folder picker request.

Each runtime container gets a synthetic project and Claude/Codex stores, a
fresh HOME and XDG directories, its own display and D-Bus sockets, and no
network. The runner mounts only the executable, harness scripts and an output
directory when running a GUI session.
