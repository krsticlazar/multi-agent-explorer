#!/bin/sh
# Exercise the packaged installer in a disposable HOME, including Ubuntu's umask.
set -eu
umask 002
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
export HOME="$root/test home" XDG_CONFIG_HOME="$root/config"
id=io.github.krsticlazar.MultiAgentExplorer
app="$HOME/.local/lib/$id"
launcher="$HOME/.local/bin/max"
desktop="$HOME/.local/share/applications/$id.desktop"
icon="$HOME/.local/share/icons/hicolor/256x256/apps/$id.png"
cp packaging/linux/* "$root/"
cp assets/icon.png "$root/$id.png"
cp /bin/true "$root/max"
mkdir -p "${launcher%/*}"
printf 'foreign' > "$launcher"
if "$root/install.sh" 2>"$root/error"; then exit 1; fi
grep -F 'Path already exists' "$root/error"
if grep -F -- '--uninstall' "$root/error"; then exit 1; fi
if "$root/install.sh" --uninstall; then exit 1; fi
test "$(cat "$launcher")" = foreign
test ! -e "$app"
rm "$launcher"
ln -s missing "$launcher"
if "$root/install.sh"; then exit 1; fi
test "$(readlink "$launcher")" = missing
rm "$launcher"

"$root/install.sh"
if "$root/install.sh" 2>"$root/error"; then exit 1; fi
grep -F -- './install.sh --uninstall' "$root/error"
test "$(stat -c %a "$app")" = 700
test "$(stat -c %a "${launcher%/*}")" = 775
test "$(readlink "$launcher")" = "$app/max"
"$launcher"
grep -F ".local/lib/$id/max" "$desktop"
cmp "$icon" assets/icon.png
touch "$app/max.update-lock" "$app/max.update-old" "$app/max.update-new"
"$root/install.sh" --uninstall
test ! -e "$app"
for link in "$launcher" "$desktop" "$icon"; do
    test ! -L "$link"
done

"$root/install.sh"
rm "$launcher" "$desktop" "$icon"
printf 'replacement' > "$launcher"
ln -s elsewhere "$desktop"
printf 'replacement' > "$icon"
"$root/install.sh" --uninstall
test "$(cat "$launcher")" = replacement
test "$(readlink "$desktop")" = elsewhere
test "$(cat "$icon")" = replacement
