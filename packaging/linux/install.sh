#!/bin/sh
set -eu

app_id=io.github.krsticlazar.MultiAgentExplorer
prefix="${HOME:?Set HOME to your user home}/.local"
app="$prefix/lib/$app_id"
binary="$app/max"
launcher="$prefix/bin/max"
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

# Keep private operations relative to the same directory even if a parent moves.
enter_app() {
    if [ -L "$app" ] || ! cd -P -- "$app" ||
       [ "$(stat -c '%u:%a' .)" != "$(id -u):700" ]; then
        printf 'No private MAX installation found at %s\n' "$app" >&2
        exit 1
    fi
}

enter_installation() {
    enter_app
    if [ -L .installed ] || [ ! -f .installed ] || [ "$(cat .installed)" != "$app_id" ]; then
        printf 'No private MAX installation found at %s\n' "$app" >&2
        exit 1
    fi
}

# Public paths are links only. Never follow a conflicting link or replace a file.
links_to() {
    [ -L "$1" ] && [ "$(readlink -n -- "$1" && printf .)" = "$2." ]
}

remove_link() {
    if links_to "$1" "$2"; then
        rm -- "$1"
    fi
}

case $#:$* in
    0:)
        source_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
        for path in "$launcher" "$desktop" "$icon" "$app"; do
            if [ -e "$path" ] || [ -L "$path" ]; then
                printf 'Cannot install MAX. Path already exists: %s\n' "$path" >&2
                if links_to "$launcher" "$binary" && (enter_installation) 2>/dev/null; then
                    printf 'To reinstall MAX, run ./install.sh --uninstall first.\n' >&2
                fi
                exit 1
            fi
        done
        mkdir -p -- "$prefix/lib" "$prefix/bin" "${desktop%/*}" "${icon%/*}"
        mkdir -m 700 -- "$app"
        enter_app
        printf '%s\n' "$app_id" > .installed
        install -m 755 -- "$source_dir/max" ./max
        install -m 644 -- "$source_dir/$app_id.desktop" "$source_dir/$app_id.png" .
        ln -sT -- "$binary" "$launcher"
        ln -sT -- "$app/$app_id.desktop" "$desktop"
        ln -sT -- "$app/$app_id.png" "$icon"
        check_runtime ./max
        printf 'Installed Multi-Agent Explorer in %s\n' "$prefix"
        ;;
    1:--uninstall)
        enter_installation
        remove_link "$launcher" "$binary"
        remove_link "$desktop" "$app/$app_id.desktop"
        remove_link "$icon" "$app/$app_id.png"
        rm -f -- max "$app_id.desktop" "$app_id.png" .installed \
            max.update-lock max.update-old max.update-new
        rmdir -- "$app"
        printf 'Uninstalled Multi-Agent Explorer from %s\n' "$prefix"
        ;;
    *)
        printf 'Usage: %s [--uninstall]\n' "$0" >&2
        exit 2
        ;;
esac
