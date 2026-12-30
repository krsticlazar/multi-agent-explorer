#!/usr/bin/env bash
set -euo pipefail

usage() {
    echo "Usage: $0 [--gnome] [path/to/Ubuntu-22.04/max]"
}

gnome=false
case ${1:-} in
    --help|-h) usage; exit 0 ;;
    --gnome) gnome=true; shift ;;
esac
if (( $# > 1 )) || [[ ${1:-} == -* ]]; then
    usage >&2
    exit 2
fi
if [[ $(podman info --format '{{.Host.Security.Rootless}}') != true ]]; then
    echo 'This harness requires rootless Podman.' >&2
    exit 1
fi

gui_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
ci_dir=$(dirname -- "$gui_dir")
repo=$(dirname -- "$ci_dir")
mkdir -p "$repo/target/gui"
run_dir=$(mktemp -d "$repo/target/gui/run.XXXXXXXX")
printf 'GUI output: %s\n' "$run_dir"

linux_image=localhost/max-ci-linux:latest
if { ! "$gnome" || [[ $# == 0 ]]; } && ! podman image exists "$linux_image"; then
    podman build --file "$ci_dir/Containerfile.linux" --tag "$linux_image" "$ci_dir"
fi
if [[ $# == 1 ]]; then
    binary=$(realpath -e -- "$1")
    [[ -f $binary && -x $binary ]] || { echo "Not an executable file: $binary" >&2; exit 2; }
else
    key=$(printf '%s' "$repo" | sha256sum)
    podman run --rm --security-opt label=disable \
        --volume "$repo:/workspace:ro" --volume "$run_dir:/out" \
        --volume max-ci-gui-build-cache:/cache --workdir /workspace \
        --env CARGO_HOME=/cache/cargo --env "CARGO_TARGET_DIR=/cache/target/${key%% *}" \
        "$linux_image" bash -euc '
            cargo build --locked --target x86_64-unknown-linux-gnu
            cp "$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/debug/max" /out/max
        '
    binary=$run_dir/max
fi

if "$gnome"; then
    backends=(gnome)
    image=localhost/max-ci-gui-gnome:harness
    containerfile=$ci_dir/Containerfile.gui-gnome
else
    backends=(x11 wayland)
    image=localhost/max-ci-gui:harness
    containerfile=$ci_dir/Containerfile.gui
fi
podman build --file "$containerfile" --tag "$image" "$ci_dir"

result=0
for backend in "${backends[@]}"; do
    echo "==> $backend"
    mkdir "$run_dir/$backend"
    # Map the caller to the non-root image user. Keep all display and D-Bus sockets private.
    podman run --rm --network=none --cap-drop=all --security-opt label=disable \
        --userns=keep-id:uid=1000,gid=1000 --user 1000:1000 \
        --volume "$gui_dir:/gui:ro" --volume "$binary:/max:ro" \
        --volume "$run_dir/$backend:/out" \
        "$image" timeout --kill-after=5s 180s bash /gui/session.sh "$backend" \
        2>&1 | tee "$run_dir/$backend/run.log" || result=1
done

find "$run_dir" -name '*.png' -print | sort | tee "$run_dir/screenshots.txt"
exit "$result"
