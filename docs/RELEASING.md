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

The owner created the production key on 2026-12-22. The private `minisign.key` is stored offline outside the repository, and its password is kept by the owner. Use the owner's actual path in place of `/path/to/minisign.key`. MAX trusts the key in `RELEASE_PUBLIC_KEY` in `src/update/mod.rs`. An empty value disables update checks in release builds.

Run these commands separately from each platform's output directory. Enter the signing password interactively.

```sh
minisign -Sm SHA256SUMS.txt -s /path/to/minisign.key
minisign -Vm SHA256SUMS.txt -P '<RELEASE_PUBLIC_KEY from the release commit>'
sha256sum -c SHA256SUMS.txt
```

With rsign2 0.7.0, use `rsign sign -s /path/to/minisign.key -x SHA256SUMS.txt.minisig SHA256SUMS.txt` and `rsign verify -p /path/to/minisign.pub -x SHA256SUMS.txt.minisig SHA256SUMS.txt`. If verifying with a public key file, confirm its second line equals `RELEASE_PUBLIC_KEY` in the release commit. MAX requires a prehashed signature, whose second line begins with `RU`.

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

- To generate a new key offline, use `minisign -G` or `rsign generate -E -p minisign.pub -s minisign.key`. rsign2 0.7 needs `-E` for the Ed25519 key that MAX verifies. Keep an offline backup and store the password separately.
- For a planned rotation, put the new public key in `RELEASE_PUBLIC_KEY` and sign the transition release's manifest with the old key. Existing copies verify the old signature, then the updated copy trusts the new key. Ship a transition on each platform that uses the old key before signing its later releases with the new key. To publish a transition, use the local steps and verify with the old public key.
- If the key is lost or compromised, users must install a fixed version by hand from the release page.

Windows may show a SmartScreen warning for the unsigned executable. Keep Windows Defender and SmartScreen enabled. Use `cargo clean --profile dev` if you need to free debug build space. A full `cargo clean` also removes the candidates and signatures in `target/dist`.
