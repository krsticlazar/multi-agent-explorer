#!/usr/bin/env bash
set -euo pipefail

export XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_DESKTOP=gnome XDG_SESSION_ID=maxgui
export WAYLAND_DISPLAY=wayland-max
pids=()
trap 'if (( ${#pids[@]} )); then kill "${pids[@]}" 2>/dev/null || true; fi' EXIT

wait_for() {
    local label=$1
    shift
    for ((i = 0; i < 100; i++)); do
        if "$@"; then return; fi
        sleep 0.2
    done
    echo "Timed out waiting for $label. See the logs in the output directory." >&2
    return 1
}

# GNOME Shell expects logind even with a virtual monitor. Supply it on a second private bus.
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/system-bus
dbus-daemon --session --nofork --address="$DBUS_SYSTEM_BUS_ADDRESS" > /out/system-bus.log 2>&1 &
pids+=("$!")
wait_for 'private system bus' test -S "$XDG_RUNTIME_DIR/system-bus"
python3 -m dbusmock --system -t logind > /out/logind.log 2>&1 &
pids+=("$!")
wait_for logind gdbus wait --system --timeout 1 org.freedesktop.login1
gdbus call --system --dest org.freedesktop.login1 --object-path /org/freedesktop/login1 \
    --method org.freedesktop.DBus.Mock.AddSession "$XDG_SESSION_ID" seat0 "$(id -u)" "$(id -un)" true \
    > /dev/null

# Portal services are D-Bus activated and need the compositor's private socket.
mkdir "$XDG_CONFIG_HOME/xdg-desktop-portal"
printf '[preferred]\ndefault=gnome\n' > "$XDG_CONFIG_HOME/xdg-desktop-portal/gnome-portals.conf"
dbus-update-activation-environment WAYLAND_DISPLAY XDG_RUNTIME_DIR XDG_CURRENT_DESKTOP XDG_SESSION_TYPE DBUS_SYSTEM_BUS_ADDRESS
pipewire > /out/pipewire.log 2>&1 &
pids+=("$!")
wait_for pipewire test -S "$XDG_RUNTIME_DIR/pipewire-0"
wireplumber > /out/wireplumber.log 2>&1 &
pids+=("$!")
gnome-shell --headless --wayland --no-x11 --virtual-monitor=1440x1000 \
    --wayland-display="$WAYLAND_DISPLAY" > /out/gnome-shell.log 2>&1 &
shell_pid=$!
pids+=("$shell_pid")
wait_for gnome-shell test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"

display_state() {
    kill -0 "$shell_pid" 2>/dev/null && gdbus call --session --timeout 1 \
        --dest org.gnome.Mutter.DisplayConfig --object-path /org/gnome/Mutter/DisplayConfig \
        --method org.gnome.Mutter.DisplayConfig.GetCurrentState > /out/monitors.txt 2>/dev/null &&
        grep -q 1440x1000 /out/monitors.txt
}
wait_for 'Mutter virtual monitor' display_state
gdbus wait --session --timeout 10 org.gnome.Shell
printf '%s presents a 1440x1000 virtual monitor on the private session bus.\n' "$(gnome-shell --version)"

gdbus introspect --session --dest org.gnome.Mutter.RemoteDesktop \
    --object-path /org/gnome/Mutter/RemoteDesktop > /out/remote-desktop.txt
gdbus introspect --session --dest org.gnome.Mutter.ScreenCast \
    --object-path /org/gnome/Mutter/ScreenCast > /out/screen-cast.txt
gdbus call --session --timeout 10 --dest org.freedesktop.portal.Desktop \
    --object-path /org/freedesktop/portal/desktop --method org.freedesktop.DBus.Properties.Get \
    org.freedesktop.portal.FileChooser version > /out/file-chooser.txt

WAYLAND_DEBUG=client /max "$PROJECT" > /out/max.log 2>&1 &
max_pid=$!
pids+=("$max_pid")
frame_presented() {
    kill -0 "$max_pid" && grep -q 'wl_callback.*\.done(' /out/max.log &&
        grep -q 'wl_surface.*\.attach(wl_buffer' /out/max.log
}
wait_for MAX frame_presented
echo 'MAX received a Wayland callback and submitted a buffer to GNOME Shell.'
