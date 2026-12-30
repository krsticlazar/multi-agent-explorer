#!/usr/bin/env bash
set -euo pipefail

if (( $# == 0 )); then
    set -- linux windows
elif (( $# > 1 )) || [[ $1 != linux && $1 != windows ]]; then
    echo "Usage: $0 [linux|windows]" >&2
    exit 2
fi

ci_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
repo_dir=$(dirname -- "$ci_dir")
# A worktree needs its own Cargo build artifacts even though the mount path is always /workspace.
worktree_key=$(printf '%s' "$repo_dir" | sha256sum)
worktree_key=${worktree_key%% *}

check_platform() {
    local platform=$1 target=$2 image="localhost/max-ci-$1:latest"
    printf '\n==> Building %s check image\n' "$platform"
    podman build --file "$ci_dir/Containerfile.$platform" --tag "$image" "$ci_dir" || return

    # Disable SELinux container labeling instead of relabeling any project files.
    podman run --rm --security-opt label=disable \
        --volume "$repo_dir:/workspace:ro" \
        --volume "max-ci-$platform-cache:/cache" \
        --env CARGO_HOME=/cache/cargo --env "CARGO_TARGET_DIR=/cache/target/$worktree_key" \
        --workdir /workspace "$image" sh -c '
            XDG_CONFIG_HOME=$(mktemp -d) || exit
            export XDG_CONFIG_HOME
            status=0
            printf "\n==> %s clippy\n" "$1"
            cargo clippy --locked --target "$1" --all-targets -- -D warnings || status=$?
            printf "\n==> %s tests\n" "$1"
            cargo test --locked --target "$1" || status=$?
            if [ "$1" = x86_64-unknown-linux-gnu ]; then
                printf "\n==> Linux installer tests\n"
                sh tests/linux-install.sh || status=$?
            fi
            exit "$status"
        ' check "$target"
}

status=0
for platform in "$@"; do
    case "$platform" in
        linux) check_platform linux x86_64-unknown-linux-gnu || status=$? ;;
        windows) check_platform windows x86_64-pc-windows-gnu || status=$? ;;
    esac
done
exit "$status"
