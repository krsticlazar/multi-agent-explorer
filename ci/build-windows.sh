#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "$0")/.."
changes=$(git --no-optional-locks status --porcelain --untracked-files=normal)
if [[ -n $changes ]]; then
    echo "Build the Windows candidate from a clean working tree." >&2
    exit 1
fi
commit=$(git rev-parse --verify HEAD)

case $(uname -s) in
    MINGW*|MSYS*) ;;
    *)
        echo "Build the Windows candidate with Git Bash on Windows and the MSVC toolchain." >&2
        exit 1
        ;;
esac

dist_dir=target/dist/windows
if [[ -e $dist_dir || -L $dist_dir ]]; then
    echo "Move the existing $dist_dir directory before building another candidate." >&2
    exit 1
fi

printf 'Commit: %s\n' "$commit"
rustc --version

target=x86_64-pc-windows-msvc
version=$(awk -F '"' '/^version = "/ { print $2; exit }' Cargo.toml)
name="max-$version-windows-x86_64.exe"
cargo test --locked --target "$target" --target-dir target
cargo build --release --locked --target "$target" --target-dir target

mkdir -p target/dist
stage=$(mktemp -d target/dist/.windows.XXXXXX)
trap 'rm -rf -- "$stage"' EXIT
cp -- "target/$target/release/max.exe" "$stage/$name"
(
    cd -- "$stage"
    sha256sum -b -- "$name" > SHA256SUMS.txt
)
mv -T -- "$stage" "$dist_dir"
printf 'Windows candidate: %s\n' "$dist_dir"
