#!/usr/bin/env bash
set -euo pipefail

backend=$1
scratch=$(mktemp -d /tmp/max-gui.XXXXXXXX)
export HOME=$scratch/home XDG_CONFIG_HOME=$scratch/config XDG_CACHE_HOME=$scratch/cache
export XDG_DATA_HOME=$scratch/data XDG_STATE_HOME=$scratch/state XDG_RUNTIME_DIR=$scratch/runtime
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe LC_ALL=C.UTF-8
unset DISPLAY WAYLAND_DISPLAY XAUTHORITY DBUS_SESSION_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS
unset CLAUDE_CONFIG_DIR CODEX_HOME USERPROFILE
mkdir -m 700 "$HOME" "$XDG_CONFIG_HOME" "$XDG_RUNTIME_DIR"

# shellcheck source=fixture.sh
source /gui/fixture.sh
if [[ $backend == gnome ]]; then
    exec dbus-run-session -- bash /gui/gnome.sh
fi
exec dbus-run-session -- bash /gui/screens.sh "$backend"
