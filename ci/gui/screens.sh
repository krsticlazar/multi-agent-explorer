#!/usr/bin/env bash
set -euo pipefail

backend=$1
export GTK_THEME=Adwaita:dark
export MAGICK_THREAD_LIMIT=1 OMP_THREAD_LIMIT=1
pids=()
preview=$XDG_RUNTIME_DIR/preview.png
cleanup() {
    local status=$?
    if (( status )); then
        capture /out/failure.png 2>/dev/null || true
    fi
    if (( ${#pids[@]} )); then kill "${pids[@]}" 2>/dev/null || true; fi
}
trap cleanup EXIT

wait_for() {
    local label=$1
    shift
    for ((i = 0; i < 60; i++)); do
        if "$@"; then return; fi
        sleep 0.2
    done
    echo "Timed out waiting for $label" >&2
    return 1
}

if [[ $backend == x11 ]]; then
    export DISPLAY=:91 XDG_SESSION_TYPE=x11
    Xvfb "$DISPLAY" -screen 0 1440x1000x24 -dpi 96 -nolisten tcp > /out/xvfb.log 2>&1 &
    pids+=("$!")
    x11_ready() { xdotool getdisplaygeometry > /dev/null 2>&1; }
    wait_for Xvfb x11_ready
    openbox > /out/openbox.log 2>&1 &
    pids+=("$!")

    capture() { scrot -o "$1"; }
    click() {
        if [[ ${3:-1} == 2 ]]; then
            xdotool mousemove "$1" "$2" click --repeat 2 --delay 80 1
        else
            xdotool mousemove "$1" "$2" mousedown 1 sleep 0.08 mouseup 1
        fi
    }
    key() { xdotool key --clearmodifiers "$1"; }
    type_text() { xdotool type --clearmodifiers -- "$1"; }
    clipboard() { timeout 3 xclip -selection clipboard -o; }
    app_window() { xdotool search --onlyvisible --pid "$max_pid" | head -n 1; }
    resize() { xdotool windowsize "$window" "$1" "$2" windowmove "$window" 120 75; }
    new_window() { xdotool search --onlyvisible --name '^Multi-Agent Explorer$' | head -n 1; }
    close_new() { xdotool windowactivate --sync "$1" key alt+F4 windowactivate --sync "$window"; }
else
    export XDG_SESSION_TYPE=wayland WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman
    sway --unsupported-gpu --config /gui/sway.conf > /out/sway.log 2>&1 &
    pids+=("$!")
    sway_ready() {
        local ipc=("$XDG_RUNTIME_DIR"/sway-ipc.*.sock)
        local display=("$XDG_RUNTIME_DIR"/wayland-*)
        if [[ -S ${ipc[0]} && -S ${display[0]} ]]; then
            export SWAYSOCK=${ipc[0]} WAYLAND_DISPLAY=${display[0]##*/}
        else
            return 1
        fi
    }
    wait_for Sway sway_ready
    cc -std=c11 -Wall -Wextra -Werror /gui/virtual-pointer.c -lwayland-client -o "$XDG_RUNTIME_DIR/virtual-pointer"
    "$XDG_RUNTIME_DIR/virtual-pointer" > /out/virtual-pointer.log 2>&1 &
    pids+=("$!")
    # Keep keyboard focus available between wtype invocations for the Wayland clipboard.
    wtype -s 180000 > /out/wtype.log 2>&1 &
    pids+=("$!")
    seat_ready() { swaymsg -t get_seats | jq -e 'any(.[]; .name == "seat0" and .capabilities == 3)' > /dev/null; }
    wait_for 'Sway pointer and keyboard capabilities' seat_ready

    capture() { grim "$1"; }
    click() {
        local count=${3:-1}
        swaymsg -q "seat seat0 cursor set $1 $2"
        sleep 0.12
        for ((press = 0; press < count; press++)); do
            swaymsg -q 'seat seat0 cursor press button1'
            sleep 0.05
            swaymsg -q 'seat seat0 cursor release button1'
            sleep 0.05
        done
    }
    key() {
        case $1 in
            ctrl+shift+n) wtype -M ctrl -M shift -k n -m shift -m ctrl ;;
            ctrl+*) wtype -M ctrl -k "${1#ctrl+}" -m ctrl ;;
            *) wtype -k "$1" ;;
        esac
    }
    type_text() { wtype -- "$1"; }
    clipboard() { timeout 3 wl-paste --no-newline; }
    app_window() {
        swaymsg -t get_tree | jq -er --argjson pid "$max_pid" \
            'first(.. | objects | select(.pid? == $pid and .shell? == "xdg_shell") | .id)'
    }
    resize() { swaymsg -q "[con_id=$window] resize set width $1 px height $2 px, move position center"; }
    new_window() {
        swaymsg -t get_tree | jq -er \
            'first(.. | objects | select(.name? == "Multi-Agent Explorer" and .shell? == "xdg_shell") | .id)'
    }
    close_new() { swaymsg -q "[con_id=$1] kill; [con_id=$window] focus"; }
fi

locate() {
    local threshold
    if [[ $backend == wayland ]]; then
        # The software cursor can cover text in the captured image.
        swaymsg -q 'seat seat0 cursor set 0 0'
        sleep 0.07
    fi
    capture "$preview" || return
    # Enlarge and binarize light text on the dark app and picker backgrounds.
    for threshold in 40 55; do
        if convert "$preview" -colorspace gray -resize 200% -threshold "$threshold%" -negate png:- |
            tesseract stdin stdout --psm 11 tsv 2>/dev/null |
            awk -v query="$1" -v min_x="${2:-0}" -v max_x="${3:-1440}" -f /gui/text-position.awk; then
            return
        fi
    done
    return 1
}

visible() {
    local label=$1
    shift
    for ((attempt = 0; attempt < 10; attempt++)); do
        if locate "$label" "$@"; then return; fi
        sleep 0.2
    done
    echo "Could not find UI text '$label'" >&2
    return 1
}

click_text() {
    local position x y
    position=$(visible "$@") || return
    read -r x y <<< "$position"
    click "$x" "$y"
}

shot() {
    local name=$1
    shift
    sleep 0.25
    visible "$@" > /dev/null
    cp "$preview" "/out/$name.png"
    echo "$name.png"
}

pick_folder() {
    local folder=$1 position x y
    click_text Home
    # GTK changes the dialog geometry when it switches from Recent to a folder.
    sleep 0.5
    position=$(visible "${folder##*/}") || return
    read -r x y <<< "$position"
    click "$x" "$y" 2
    sleep 0.3
    click_text OK
    wait_for 'selected fixture folder in workspace list' grep -Fxq -- "$folder" \
        "$XDG_CONFIG_HOME/max/workspaces.txt"
}

/max > /out/max.log 2>&1 &
max_pid=$!
pids+=("$max_pid")
window_ready() { window=$(app_window 2>/dev/null); }
wait_for 'MAX window' window_ready
resize 1200 850
sleep 0.3

shot 01-launcher-empty 'No workspaces yet'
click_text 'Add folder'
shot 02-folder-picker 'Cancel'
pick_folder "$PROJECT"
shot 03-launcher-saved 'Remove'
click_text 'Atlas Workshop'
shot 04-sessions 'Atlas Review'
click_text 'Expand all'
shot 05-tree-expanded 'Surveyor'
click_text 'Surveyor'
shot 06-claude-details 'Session ID'
click_text 'Atlas Review'
shot 07-codex-details 'Thread ID'
click_text 'Copy ID'
sleep 0.2
if [[ $backend == wayland ]]; then
    swaymsg -q 'seat seat0 cursor set 0 0'
fi
clipboard_matches() { [[ $(clipboard 2>/dev/null) == "$CODEX_ID" ]]; }
wait_for 'fixture thread ID on the clipboard' clipboard_matches
capture /out/08-copy-id.png
echo '08-copy-id.png'

click_text 'Search sessions'
type_text 'NoSuchSession'
shot 09-search-empty 'No matching sessions'
key ctrl+a
type_text 'Atlas'
shot 10-search-match 'Atlas Review' 135 750
click_text 'Clear filters'
click_text 'Provider'
shot 11-provider-menu All 300 460
click_text 'Claude Code' 300 460
shot 12-provider-filter 'Clear filters'
click_text 'Clear filters'
key F5
visible 'Atlas Review' 135 750 > /dev/null
shot 13-refresh Provider 300 460
click_text 'Overview'
shot 14-overview 'Rows marked done'
resize 680 400
sleep 0.3
shot 15-small-window 'Overview'
resize 1200 850
sleep 0.3

key ctrl+shift+n
second_window_ready() { second_window=$(new_window 2>/dev/null); }
wait_for 'second MAX window' second_window_ready
shot 16-new-window 'Workspaces'
close_new "$second_window"

click_text 'Documentation'
shot 17-documentation-menu 'How MAX works'
key Escape
pages=( 'How MAX works' 'Session statuses' 'Keyboard shortcuts' 'Privacy and permissions' 'Licenses' 'About MAX' )
names=( how-max-works statuses shortcuts privacy licenses about )
for i in "${!pages[@]}"; do
    click_text 'Documentation'
    click_text "${pages[i]}"
    shot "$(printf '%02d' "$((18+i))")-${names[i]}" "${pages[i]}" 400
    key Escape
done
click_text 'Want to delete sessions'
shot 24-delete-help 'Want to delete sessions' 400
key Escape
click_text File
shot 25-file-menu 'Close workspace'
click_text 'Close workspace'
shot 26-back-to-launcher Remove
click_text Remove
shot 27-workspace-removed 'No workspaces yet'
click_text File
click_text 'Open folder'
visible 'Cancel' > /dev/null
pick_folder "$EMPTY_PROJECT"
shot 28-empty-project 'No sessions found'
