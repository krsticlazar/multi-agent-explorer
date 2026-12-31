# MAX Windows release handoff

Read this handoff from `main` and keep that copy open while working from the detached release commit. The release commit is `05b64cf141bda18de844866dae767bac822fc229`, already filled into the command blocks below (the copy of this handoff inside that commit is outdated; do not use it). Both candidates come from that commit and take their version from its `Cargo.toml`. Use a USB stick that both systems can read, such as an exFAT stick labeled `MAXRELEASE`.

Use [minisign 2.x](https://github.com/jedisct1/minisign/releases/tag/2.0.1) on both Windows and Linux. Check with `minisign -v`. The official `minisign-2.0.1-win64.zip` contains `minisign.exe` in both `minisign-win64\x86_64` and `minisign-win64\aarch64`. Extract it and put the x86_64 directory on the Windows session's `PATH`. On Linux use `minisign-linux/x86_64/minisign` from `minisign-2.0.1-linux.tar.gz` if the distribution still ships 0.x.

## Build, test and sign on Windows

Use x64 Windows with Git, PowerShell 7.4 or newer, rustup with stable Rust, minisign on `PATH`, and installed Visual Studio C++ Build Tools with a Windows SDK. From Start, open **x64 Native Tools Command Prompt for VS**, then run `pwsh -NoProfile` to keep the developer environment. Check that `dumpbin` and `minisign` resolve with `Get-Command dumpbin,minisign`. [Microsoft C++ command-line tools](https://learn.microsoft.com/en-us/cpp/build/building-on-the-command-line?view=msvc-170)

In the Windows PowerShell session, start in a writable directory where `max-release` is available. The script defaults to `%USERPROFILE%\.minisign\max.key`. Keep the private key off the transfer USB and out of the checkout.

```powershell
$commit = '05b64cf141bda18de844866dae767bac822fc229'
git clone --no-checkout https://github.com/krsticlazar/multi-agent-explorer.git max-release
Set-Location max-release
git switch --detach $commit
rustup update stable
rustup target add --toolchain stable x86_64-pc-windows-msvc
rustup component add --toolchain stable clippy
rustup run stable pwsh -NoProfile -File .\ci\windows-release.ps1 -Commit $commit
```

Check that each setup command succeeds. If rerunning, use the verified checkout and move an existing `target\dist\windows` directory aside first. The script checks the clean tree and exact HEAD, runs native MSVC clippy and tests, and builds using the static CRT setting in `.cargo/config.toml`. It checks the PE version and DLL imports with DUMPBIN, checks `--dump` against two synthetic sessions, and waits for the first frame of the launcher with temporary config and agent folders. [Microsoft DUMPBIN /DEPENDENTS](https://learn.microsoft.com/en-us/cpp/build/reference/dependents?view=msvc-170)

### At the GUI prompt

1. Switch to **Multi-Agent Explorer**. Expect the **Workspaces** launcher with **No workspaces yet** and a responsive window. On Windows 11 with transparency enabled, check that the backdrop looks like Mica on a supported system. The window must still be readable with an opaque fallback. Check the MAX icon on the taskbar.
2. Click **Add folder...**. Paste the **Smoke-test folder** path printed by the script into the native folder picker's address bar, press Enter, then select that folder. Expect a **Smoke Project** row. Click it and expect a dashboard with one **Claude smoke** and one **Codex smoke** session. Click each row and confirm its details open. Press F5 and expect both rows to return.
3. Click **File → Close workspace**. Expect the saved **Smoke Project** row on the launcher. Click its **Remove** control and expect **No workspaces yet** again.
4. Drag the title bar, resize from a corner, then maximize and restore. On a mixed-scale setup, drag the window between the displays in both directions and expect it to stay on the destination display, with readable text and usable controls. Record any hardware-dependent check you could not exercise.
5. Close the window with **X**. If the checks passed, return to PowerShell and type `PASS`. Otherwise, stop the release and note the failure. If Windows shows a security prompt, inspect it for the exact local candidate and keep Defender and SmartScreen enabled.
6. At the minisign prompt, enter the key password interactively. Expect `Verified Windows candidate:` followed by the output directory. That means the prehashed signature verified against the public key compiled into MAX and the signed checksum matched the exe. Minisign signs the checksum manifest. The exe has no Authenticode signature.

### Bring back the Windows candidate

In File Explorer, open `max-release\target\dist\windows`. Copy `max-<ver>-windows-x86_64.exe`, `SHA256SUMS.txt` and `SHA256SUMS.txt.minisig` into a new `MAX-Windows` folder on the `MAXRELEASE` USB stick. Note the tested commit and GUI results, including any skipped checks. Eject the stick before returning to Linux.

## Verify the transfer and sign Linux

On Linux, open a terminal at the repository root and run `bash` first. That starts a child shell so `set -e` returns you to the parent shell on error and leaves the terminal open. Confirm the commit printed by the completed `ci/build-linux.sh` run that produced `target/dist/linux`. If the candidate's commit is uncertain, preserve the existing directory by moving it aside and run `ci/build-linux.sh` from the exact clean checkout. Adjust the USB mount path as needed. The Linux signing key is `~/.minisign/max.key`. Keep the two checksum manifests in their respective platform directories. If `target/dist/windows` already exists, move it aside before running the transfer commands.

```bash
set -euo pipefail
commit='05b64cf141bda18de844866dae767bac822fc229'
repo=krsticlazar/multi-agent-explorer
usb="/run/media/$USER/MAXRELEASE/MAX-Windows"
linux_key="$HOME/.minisign/max.key"

git switch --detach "$commit"
test "$(git rev-parse --verify HEAD)" = "$commit"
changes=$(git --no-optional-locks status --porcelain --untracked-files=normal)
test -z "$changes"
git fetch origin main
git merge-base --is-ancestor "$commit" FETCH_HEAD
ver=$(git show "$commit:Cargo.toml" | sed -n 's/^version = "\([0-9][0-9.]*\)"$/\1/p')
public_key=$(git show "$commit:src/update/mod.rs" | sed -n 's/^pub const RELEASE_PUBLIC_KEY: &str = "\(.*\)";$/\1/p')
[[ $ver =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && -n $public_key ]]
windows_notes="docs/release-notes/$ver/windows.md"
linux_notes="docs/release-notes/$ver/linux.md"
windows_tag="v$ver"
linux_tag="linux-v$ver"
windows_exe="max-$ver-windows-x86_64.exe"
linux_binary="max-$ver-linux-x86_64"
windows_dist=target/dist/windows
linux_dist=target/dist/linux

verify_assets() (
    cd -- "$1" || exit
    expected_comment=$2
    shift 2
    signed_comment=$(minisign -Vm SHA256SUMS.txt -H -Q -P "$public_key" -x SHA256SUMS.txt.minisig) || exit
    test "$signed_comment" = "$expected_comment" || exit 1
    sha256sum -b -- "$@" | diff -u SHA256SUMS.txt -
)

mkdir -- "$windows_dist"
cp -- "$usb/$windows_exe" "$usb/SHA256SUMS.txt" "$usb/SHA256SUMS.txt.minisig" "$windows_dist/"
windows_comment="MAX $ver Windows x86-64 $commit"
verify_assets "$windows_dist" "$windows_comment" "$windows_exe"

linux_comment="MAX $ver Linux x86-64 $commit"
(
    cd -- "$linux_dist"
    sha256sum -b -- "$linux_binary" "$linux_binary.tar.gz" | diff -u SHA256SUMS.txt -
    test ! -e SHA256SUMS.txt.minisig && test ! -L SHA256SUMS.txt.minisig || {
        echo 'A Linux signature already exists. Verify it or move it aside before signing.' >&2
        exit 1
    }
    minisign -Sm SHA256SUMS.txt -s "$linux_key" -x SHA256SUMS.txt.minisig -t "$linux_comment"
)
verify_assets "$linux_dist" "$linux_comment" "$linux_binary" "$linux_binary.tar.gz"
```

Enter the Linux signing password at the minisign prompt. Both verification commands should exit 0. They verify the prehashed signature and signed commit, then compare the exact asset names and hashes to the manifest. If a Linux signature already exists with the expected signed comment, use `verify_assets` on it before proceeding.

## Publish on Linux after owner approval

Continue in the same Bash session with `gh` authenticated for the release repository. Finish the Windows GUI checks and the Linux package smoke test in [Releasing MAX](RELEASING.md) before approving publication. If a remote tag exists, the commands check its peeled commit against the tested SHA. Each platform has its own `Yes` prompt before creating a draft or publishing. The commands download the draft assets into a fresh directory and verify them before making the draft public. [GitHub CLI release creation](https://cli.github.com/manual/gh_release_create) · [GitHub CLI release editing](https://cli.github.com/manual/gh_release_edit)

```bash
check_tag() {
    local tag=$1 refs tagged status=0
    refs=$(git ls-remote --exit-code origin "refs/tags/$tag" "refs/tags/$tag^{}") || status=$?
    case $status in
        0)
            tagged=$(awk '{ sha = $1; if ($2 ~ /\^\{\}$/) { print sha; found = 1; exit } }
                         END { if (!found) print sha }' <<< "$refs")
            if [[ $tagged != "$commit" ]]; then
                echo "$tag points to $tagged, expected $commit." >&2
                return 1
            fi
            ;;
        2) ;; # Git found no matching remote tag.
        *) return "$status" ;;
    esac
}

download_and_verify() (
    local tag=$1 comment=$2 verify_dir asset
    shift 2
    verify_dir=$(mktemp -d)
    trap 'rm -r -- "$verify_dir"' EXIT
    for asset in "$@" SHA256SUMS.txt SHA256SUMS.txt.minisig; do
        gh release download "$tag" --repo "$repo" --dir "$verify_dir" --pattern "$asset"
    done
    verify_assets "$verify_dir" "$comment" "$@"
)

publish_releases() {
    local answer
    expected_latest=$(gh api "repos/$repo/releases/latest" --jq .tag_name)
    [[ $expected_latest =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]
    published_tags=()
    IFS= read -r -p "Create, verify and publish Windows $windows_tag from $commit as latest? Yes/No? " answer || return 1
    if [[ $answer == Yes ]]; then
        check_tag "$windows_tag"
        gh release create "$windows_tag" "$windows_dist/$windows_exe" \
            "$windows_dist/SHA256SUMS.txt" "$windows_dist/SHA256SUMS.txt.minisig" \
            --repo "$repo" --draft --target "$commit" --title "$windows_tag" --notes-file "$windows_notes"
        download_and_verify "$windows_tag" "$windows_comment" "$windows_exe"
        check_tag "$windows_tag"
        gh release edit "$windows_tag" --repo "$repo" --draft=false --latest=true
        expected_latest=$windows_tag
        published_tags+=("$windows_tag")
    fi

    # Confirm the expected Windows release is latest before proceeding.
    test "$(gh api "repos/$repo/releases/latest" --jq .tag_name)" = "$expected_latest"
    IFS= read -r -p "Create, verify and publish Linux $linux_tag from $commit with --latest=false? Yes/No? " answer || return 1
    if [[ $answer == Yes ]]; then
        check_tag "$linux_tag"
        gh release create "$linux_tag" "$linux_dist/$linux_binary" "$linux_dist/$linux_binary.tar.gz" \
            "$linux_dist/SHA256SUMS.txt" "$linux_dist/SHA256SUMS.txt.minisig" \
            --repo "$repo" --draft --latest=false --target "$commit" --title "$linux_tag" --notes-file "$linux_notes"
        download_and_verify "$linux_tag" "$linux_comment" "$linux_binary" "$linux_binary.tar.gz"
        check_tag "$linux_tag"
        gh release edit "$linux_tag" --repo "$repo" --draft=false --latest=false
        published_tags+=("$linux_tag")
    fi
}
```

Wait for the Bash prompt to return after pasting the definitions above. Paste the next line on its own, with no other commands queued. At each prompt, type `Yes` and press Enter to approve that platform, or type `No` to skip it.

```bash
publish_releases
```

When you are done with the release commit, return to `main` from the repository root. That commit still tracks the local agent folders, so switching back removes them; this restores them:

```bash
git switch main && git archive 05b64cf141bda18de844866dae767bac822fc229 .agents .claude | tar -x
```

Never sign or publish anything from `target/dist/linux.old-c56a06b`.

After publishing, run the following in the same session. Expect the Windows tag from `releases/latest`, even if only Linux shipped. For each release you published, expect a stable public release, a remote tag pointing to the release commit, and verified downloads.

```bash
test "$(gh api "repos/$repo/releases/latest" --jq .tag_name)" = "$expected_latest"
for tag in "${published_tags[@]}"; do
    git ls-remote --exit-code origin "refs/tags/$tag"
    check_tag "$tag"
    test "$(gh release view "$tag" --repo "$repo" --json isDraft,isPrerelease \
        --jq '(.isDraft or .isPrerelease) | not')" = true
    if [[ $tag == "$windows_tag" ]]; then
        download_and_verify "$tag" "$windows_comment" "$windows_exe"
    else
        download_and_verify "$tag" "$linux_comment" "$linux_binary" "$linux_binary.tar.gz"
    fi
done
```

**Windows v0.1.4 through v0.1.7 cannot verify signatures made with the new key.** Close MAX and replace the exe manually once with v0.1.8 or later. You can then use **Update & restart** again. Verify the Windows download and launch it manually after publication. Test the live updater from v0.1.8 when the next Windows release ships. Record the releases in `PLAN.md` after returning to Linux.

## Coverage

Native MSVC tests run in this PowerShell script and in `ci/build-windows.sh`, which the release workflow invokes. Routine `ci/check.sh` runs Linux GNU checks and Windows GNU checks under Wine. The container dry run of this script uses stubs. Native MSVC build, clippy and tests, the PE resources and actual imports, real Windows dump and GUI behavior, signing with the production key, the USB transfer, publishing and the live updater remain owner checks. Windows 11 Mica, mixed-DPI dragging and the actual graphics driver require suitable hardware. The first live Linux self-update needs a second Linux release. macOS is outside this release's test coverage.
