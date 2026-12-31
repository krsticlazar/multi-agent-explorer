# Releasing MAX

Build each platform from its release commit on `main`. Both use the version in `Cargo.toml`, and a platform may skip a version. Keep the two releases and their signed checksum manifests separate.

| Platform | Tag | Release assets | Latest |
| --- | --- | --- | --- |
| Windows x86-64 | `v<ver>` | `max-<ver>-windows-x86_64.exe`, `SHA256SUMS.txt`, `SHA256SUMS.txt.minisig` | Yes |
| Linux x86-64 | `linux-v<ver>` | `max-<ver>-linux-x86_64`, `max-<ver>-linux-x86_64.tar.gz`, `SHA256SUMS.txt`, `SHA256SUMS.txt.minisig` | No |

Windows checks GitHub's `releases/latest` and requires the Windows executable and signed manifest under their existing names. The Linux updater selects the highest valid stable `linux-v` release and downloads the raw binary. The tarball is for the first install. Always publish Linux with `--latest=false` so Windows can continue to find updates.

## Build the candidates

1. Set the intended release version in `Cargo.toml` and `Cargo.lock` before running the release checks. Prepare notes for each platform being shipped in `docs/release-notes/<ver>/`. For 0.1.8, see [Windows](release-notes/0.1.8/windows.md) and [Linux](release-notes/0.1.8/linux.md).
2. Run `ci/check.sh` with rootless Podman for the Linux and Windows GNU checks. Build the release candidates from the checked commit on `main`. If an output directory already exists, move it aside to preserve the previous candidate and its signature.
3. On x86-64 Linux, run `ci/build-linux.sh`. It uses the Ubuntu 22.04 container (glibc 2.35) and writes the raw binary, tarball and manifest to `target/dist/linux`. In a clean graphical environment, extract the tarball and test installation, opening the launcher, and `./install.sh --uninstall`.
4. On Windows, use Git Bash with stable Rust and the installed Visual Studio C++ Build Tools and Windows SDK. Run `ci/build-windows.sh`. It tests and builds the MSVC target with the static runtime set in `.cargo/config.toml`, then writes the exe and manifest to `target/dist/windows`. Start the resulting exe before signing. If a running MAX locks the build output, close that copy before rebuilding.
5. Run `sha256sum -c SHA256SUMS.txt` from each candidate directory. Keep the candidate files and their manifest together.

## Sign and verify (owner)

Use [minisign 2.x](https://github.com/jedisct1/minisign/releases/tag/2.0.1) on both Windows and Linux. Check with `minisign -v`. The official `minisign-2.0.1-win64.zip` contains `minisign.exe` in both `minisign-win64\x86_64` and `minisign-win64\aarch64`. Extract it and put the x86_64 directory on the Windows session's `PATH`. On Linux use `minisign-linux/x86_64/minisign` from `minisign-2.0.1-linux.tar.gz` if the distribution still ships 0.x.

MAX trusts the SLH-DSA-SHA2-128s key (`SL`, ID `E172CA286995B3A9`) in `RELEASE_PUBLIC_KEY` in `src/update/mod.rs`. The previous private key was lost. **Windows v0.1.4 through v0.1.7 cannot verify signatures made with the new key.** Close MAX and replace the exe manually once with v0.1.8 or later. You can then use **Update & restart** again.

Keep the password-protected key outside the checkout at `%USERPROFILE%\.minisign\max.key` on Windows and `~/.minisign/max.key` on Linux. Keep an offline backup of `max.key` and store its password separately.

The [Windows handoff](HANDOFF-WINDOWS.md) covers PowerShell signing and transfer. For Bash or Git Bash, run the following in each candidate directory of the clean, tested release checkout. Set `platform` to `Windows` or `Linux` and enter the password interactively.

```sh
(
    set -eu
    platform=Linux
    commit=$(git rev-parse HEAD)
    ver=$(git show HEAD:Cargo.toml | sed -n 's/^version = "\([0-9][0-9.]*\)"$/\1/p')
    public_key=$(git show HEAD:src/update/mod.rs | sed -n 's/^pub const RELEASE_PUBLIC_KEY: &str = "\(.*\)";$/\1/p')
    test -n "$ver" && test -n "$public_key" || exit 1
    comment="MAX $ver $platform x86-64 $commit"
    test ! -e SHA256SUMS.txt.minisig
    minisign -Sm SHA256SUMS.txt -s "$HOME/.minisign/max.key" -x SHA256SUMS.txt.minisig -t "$comment"
    signed=$(minisign -Vm SHA256SUMS.txt -H -Q -P "$public_key" -x SHA256SUMS.txt.minisig)
    test "$signed" = "$comment"
    sha256sum -c SHA256SUMS.txt
)
```

Minisign 2 defaults to `.minisig2` for SLH-DSA. Always specify MAX's `.minisig` filename with `-x`. SLH-DSA signs the manifest's SHA-256 digest and the trusted comment supplied with `-t`. Verification with `-H` requires prehashing and `-Q` prints the authenticated comment. MAX authenticates the comment and checks the asset name and checksum. The release checks also compare the comment to the expected version, platform and commit.

## Publish (owner)

Approve each platform release separately. From the repository root, set `ver` to the version without a prefix and `commit` to the tested `main` commit. If a tag already exists, first check that it points to that commit. Publish only after all the files are on the draft. [GitHub CLI release creation](https://cli.github.com/manual/gh_release_create) · [GitHub CLI release editing](https://cli.github.com/manual/gh_release_edit)

### Windows

```sh
ver='<ver>'
commit='<tested main commit SHA>'
dist=target/dist/windows
tag="v$ver"
gh release create "$tag" "$dist/max-$ver-windows-x86_64.exe" \
  "$dist/SHA256SUMS.txt" "$dist/SHA256SUMS.txt.minisig" \
  --draft --target "$commit" --title "$tag" --notes-file "docs/release-notes/$ver/windows.md"
gh release edit "$tag" --draft=false --latest=true
```

### Linux

```sh
ver='<ver>'
commit='<tested main commit SHA>'
dist=target/dist/linux
tag="linux-v$ver"
gh release create "$tag" "$dist/max-$ver-linux-x86_64" "$dist/max-$ver-linux-x86_64.tar.gz" \
  "$dist/SHA256SUMS.txt" "$dist/SHA256SUMS.txt.minisig" \
  --draft --latest=false --target "$commit" --title "$tag" --notes-file "docs/release-notes/$ver/linux.md"
gh release edit "$tag" --draft=false --latest=false
```

After publication, run `gh api repos/krsticlazar/multi-agent-explorer/releases/latest --jq .tag_name` and confirm it returns the expected Windows tag. Download each release's assets into its own empty directory and repeat both signature and checksum checks. Record the releases in `PLAN.md` and verify the README download links. The first live Linux self-update requires a second Linux release.

## GitHub Actions

Local checks and builds are the release process while Actions is disabled and billing-locked. When Actions is available, `ci.yml` runs the same container checks as `ci/check.sh`. `release.yml` builds the Windows candidate for `v*` and the Linux candidate for `linux-v*`. A manual run on a branch builds both.

For the optional Actions publish step, the owner signs locally and creates a complete, stable draft with the platform's notes for an existing release tag. With the workflow on the default branch, the owner can publish that draft with `gh workflow run release.yml --ref "$tag" -f publish=true`. The workflow verifies the uploaded files against the signed manifest and sets the latest flag for the platform. [GitHub Actions manual runs](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/manually-run-a-workflow)

## Key rotation

- For a future rotation, generate a fresh key in an empty offline directory with `minisign -G -p max.pub -s max.key`. Keep an offline backup and store the password separately.
- For a planned rotation, put the new public key in `RELEASE_PUBLIC_KEY` and sign the transition release's manifest with the old key. Existing copies verify the old signature, then the updated copy trusts the new key. Ship a transition on each platform that uses the old key before signing its later releases with the new key. To publish a transition, use the local steps and verify with the old public key.
- If the key is lost or compromised, users must install a fixed version by hand from the release page.

Windows may show a SmartScreen warning for the unsigned executable. Keep Windows Defender and SmartScreen enabled. Use `cargo clean --profile dev` if you need to free debug build space. A full `cargo clean` also removes the candidates and signatures in `target/dist`.
