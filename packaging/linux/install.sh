#!/bin/sh
set -eu

app_id=io.github.krsticlazar.MultiAgentExplorer
prefix="${HOME:?Set HOME to your user home}/.local"
binary="$prefix/bin/max"
desktop="$prefix/share/applications/$app_id.desktop"
icon="$prefix/share/icons/hicolor/256x256/apps/$app_id.png"

case $#:$* in
    0:)
        source_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
        install -D -m 755 -- "$source_dir/max" "$binary"
        install -D -m 644 -- "$source_dir/$app_id.desktop" "$desktop"
        install -D -m 644 -- "$source_dir/$app_id.png" "$icon"
        printf 'Installed Multi-Agent Explorer in %s\n' "$prefix"
        ;;
    1:--uninstall)
        rm -f -- "$binary" "$desktop" "$icon"
        printf 'Uninstalled Multi-Agent Explorer from %s\n' "$prefix"
        ;;
    *)
        printf 'Usage: %s [--uninstall]\n' "$0" >&2
        exit 2
        ;;
esac
