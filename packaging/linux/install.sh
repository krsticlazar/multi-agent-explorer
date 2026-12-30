#!/bin/sh
set -eu

app_id=io.github.krsticlazar.MultiAgentExplorer
prefix="${HOME:?Set HOME to your user home}/.local"
binary="$prefix/bin/max"
desktop="$prefix/share/applications/$app_id.desktop"
icon="$prefix/share/icons/hicolor/256x256/apps/$app_id.png"

# The x86-64 glibc loader can resolve SONAMEs and their dependencies without starting MAX.
loader=/lib64/ld-linux-x86-64.so.2
package_help=https://github.com/krsticlazar/multi-agent-explorer#linux-x86-64

check_libraries() {
    feature=$1
    shift
    for library do
        if ! "$loader" --list "$library" >/dev/null 2>&1; then
            printf 'Warning: MAX could not load %s for %s. See %s\n' \
                "$library" "$feature" "$package_help" >&2
        fi
    done
}

check_x11() {
    check_libraries X11 libX11.so.6 libX11-xcb.so.1 libXcursor.so.1 libXi.so.6 libxkbcommon-x11.so.0
    if ! "$loader" --list libGL.so.1 >/dev/null 2>&1 &&
       ! "$loader" --list libEGL.so.1 >/dev/null 2>&1; then
        printf 'Warning: MAX could not load libGL.so.1 or libEGL.so.1 for X11. See %s\n' \
            "$package_help" >&2
    fi
}

check_wayland() {
    check_libraries Wayland libwayland-client.so.0 libwayland-egl.so.1 libEGL.so.1 libxkbcommon.so.0
}

check_runtime() {
    if [ ! -x "$loader" ]; then
        printf 'Warning: MAX requires the x86-64 glibc loader (%s). See %s\n' \
            "$loader" "$package_help" >&2
        return
    fi

    if ! diagnostic=$("$loader" --list "$1" 2>&1); then
        printf 'Warning: MAX could not resolve its linked libraries. See %s\n%s\n' \
            "$package_help" "$diagnostic" >&2
    fi

    if [ -n "${WAYLAND_DISPLAY:-}${WAYLAND_SOCKET:-}" ]; then
        check_wayland
    elif [ -n "${DISPLAY:-}" ]; then
        check_x11
    else
        case ${XDG_SESSION_TYPE:-} in
            wayland) check_wayland ;;
            x11) check_x11 ;;
            *) check_wayland; check_x11 ;;
        esac
    fi

    if ! command -v zenity >/dev/null 2>&1; then
        check_libraries 'the XDG Desktop Portal file chooser (Zenity fallback unavailable)' libdbus-1.so.3
    fi
}

case $#:$* in
    0:)
        source_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
        install -D -m 755 -- "$source_dir/max" "$binary"
        install -D -m 644 -- "$source_dir/$app_id.desktop" "$desktop"
        install -D -m 644 -- "$source_dir/$app_id.png" "$icon"
        check_runtime "$binary"
        printf 'Installed Multi-Agent Explorer in %s\n' "$prefix"
        ;;
    1:--uninstall)
        rm -f -- "$binary" "$desktop" "$icon" \
            "${binary}.update-lock" "${binary}.update-old" "${binary}.update-new"
        printf 'Uninstalled Multi-Agent Explorer from %s\n' "$prefix"
        ;;
    *)
        printf 'Usage: %s [--uninstall]\n' "$0" >&2
        exit 2
        ;;
esac
