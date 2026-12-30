#!/usr/bin/env bash
set -euo pipefail

repo_dir=$(cd -- "$(dirname -- "$0")/.." && pwd -P)
changes=$(git -C "$repo_dir" --no-optional-locks status --porcelain --untracked-files=normal)
if [[ -n $changes ]]; then
    echo "Build the Linux candidate from a clean working tree." >&2
    exit 1
fi
commit=$(git -C "$repo_dir" rev-parse --verify HEAD)

if [[ $(uname -m) != x86_64 || $(podman info --format '{{.Host.Security.Rootless}}') != true ]]; then
    echo "Build the Linux candidate with rootless Podman on x86_64." >&2
    exit 1
fi

dist_dir="$repo_dir/target/dist"
if [[ -e $dist_dir/linux || -L $dist_dir/linux ]]; then
    echo "Move the existing $dist_dir/linux directory before building another candidate." >&2
    exit 1
fi
mkdir -p -- "$dist_dir"

worktree_key=$(printf '%s' "$repo_dir" | sha256sum)
worktree_key=${worktree_key%% *}
image=localhost/max-ci-linux:latest
printf 'Commit: %s\n' "$commit"
podman build --file "$repo_dir/ci/Containerfile.linux" --tag "$image" "$repo_dir/ci"

# Use the same build cache as ci/check.sh and keep the source mount read-only.
podman run --rm -i --security-opt label=disable \
    --volume "$repo_dir:/workspace:ro" --volume "$dist_dir:/dist" \
    --volume max-ci-linux-cache:/cache \
    --env CARGO_HOME=/cache/cargo --env "CARGO_TARGET_DIR=/cache/target/$worktree_key" \
    --workdir /workspace "$image" bash -s <<'BUILD'
set -euo pipefail
XDG_CONFIG_HOME=$(mktemp -d)
export XDG_CONFIG_HOME
rustc --version

target=x86_64-unknown-linux-gnu
version=$(awk -F '"' '/^version = "/ { print $2; exit }' Cargo.toml)
name="max-$version-linux-x86_64"
app_id=io.github.krsticlazar.MultiAgentExplorer
cargo build --release --locked --target "$target"

stage=$(mktemp -d /dist/.linux.XXXXXX)
trap 'rm -rf -- "$stage"' EXIT
package=$(mktemp -d)
install -D -m 755 "$CARGO_TARGET_DIR/$target/release/max" "$package/$name/max"
install -m 755 packaging/linux/install.sh "$package/$name/install.sh"
install -m 644 "packaging/linux/$app_id.desktop" "$package/$name/"
install -m 644 assets/icon.png "$package/$name/$app_id.png"
cp -- "$package/$name/max" "$stage/$name"
tar -czf "$stage/$name.tar.gz" -C "$package" "$name"
(
    cd -- "$stage"
    sha256sum -b -- "$name" "$name.tar.gz" > SHA256SUMS.txt
)
chmod 755 "$stage"
mv -T -- "$stage" /dist/linux
BUILD

printf 'Linux candidate: %s/linux\n' "$dist_dir"
