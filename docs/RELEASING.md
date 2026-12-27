# Releasing MAX

How MAX releases are built, signed and published so that the self-update in MAX can verify them. MAX accepts an update only if `SHA256SUMS.txt` carries a valid minisign (Ed25519) signature from the public key compiled into the running exe.

GitHub Actions is currently blocked by a billing lock on the owner's account, so releases are made locally with the steps below. `.github/workflows/release.yml` does the same on a tag push and is kept for when Actions works again.

## One-time owner setup: the signing key

The owner created the production key on 2026-12-22 and its public key is in `RELEASE_PUBLIC_KEY` in `src/update/mod.rs`. The steps below record how it was made and apply again on rotation. If `RELEASE_PUBLIC_KEY` is ever empty, release builds make no update request at all.

1. Install a minisign-compatible tool. Either:
   - `cargo install rsign2 --locked --version 0.7.0` (the command is `rsign`), or
   - minisign (`minisign -G`).
2. Create an Ed25519 key pair with a password:

   ```sh
   rsign generate -E -p minisign.pub -s minisign.key
   ```

   `-E` is required. Without it rsign2 0.7 creates an SLH-DSA key, which MAX cannot verify. Run this outside the repository, for example in a folder on an encrypted drive.
3. Store `minisign.key` and its password offline: in a password manager and in an offline backup. Never put either in the repository, an issue, a chat or a CI log. If the key or the password is lost, MAX cannot be updated in place any more (see Rotation).
4. Open `minisign.pub`. The second line (starting with `RW`) is the public key. Paste it as the value of `RELEASE_PUBLIC_KEY` in `src/update/mod.rs` and commit that change. The public key is safe to publish. Make sure `RELEASE_PUBLIC_KEY` is set in the commit you release from; a release built without it never checks.
5. For CI only: store the secret key file's full text as the repository secret `MINISIGN_SECRET_KEY` and the password as `MINISIGN_PASSWORD`. The workflow fails if either is missing, if `RELEASE_PUBLIC_KEY` is empty, or if the new signature does not verify with that key. Its signing step has not been run, because Actions is locked.

## Local release steps

Run these from the repository root on Windows, in Git Bash (for `sha256sum`). `<ver>` is the version without `v`, for example `0.1.4`.

1. On the version branch, set `version = "<ver>"` in `Cargo.toml`, update `Cargo.lock` by building, run `python assets/make_licenses.py` (the license list of the Rust libraries), update the README download link and PLAN.md, and commit and push. `main` moves only in step 8.
2. `cargo test`
3. `cargo build --release`. A running MAX locks `target/release/max.exe`; then build with `--target-dir <other folder>` and copy the exe from there.
4. Copy the exe to its release name, in an empty folder so that only release files are listed. The project uses `target/dist` and first moves the previous release to `target/dist-<old ver>`:

   ```sh
   mkdir target/dist
   cp target/release/max.exe target/dist/max-<ver>-windows-x86_64.exe
   cd target/dist
   ```

5. Write the checksums. `-b` produces the `<hex> *<name>` format; `<hex>  <name>` also works:

   ```sh
   sha256sum -b max-<ver>-windows-x86_64.exe > SHA256SUMS.txt
   ```

6. Sign. The password prompt is interactive; in a test with rsign2 0.7.0, piping the password did not work. Do not pass `-E` here, because it cannot be combined with `-s`:

   ```sh
   rsign sign -s /path/to/minisign.key -x SHA256SUMS.txt.minisig SHA256SUMS.txt
   ```

   With minisign: `minisign -Sm SHA256SUMS.txt`, which writes `SHA256SUMS.txt.minisig`.
7. Verify with the public key before publishing:

   ```sh
   rsign verify -p /path/to/minisign.pub -x SHA256SUMS.txt.minisig SHA256SUMS.txt
   ```

   With minisign: `minisign -Vm SHA256SUMS.txt -p /path/to/minisign.pub`. MAX accepts only prehashed signatures, which both tools produce by default (the second line of the `.minisig` file starts with `RU`).
8. Once the owner approves the release, merge the version branch into `main` with `git merge --ff-only` and push `main`. Then create the release with all three assets in one call, as a draft, then publish it. A release is then never public while incomplete:

   ```sh
   gh release create v<ver> max-<ver>-windows-x86_64.exe SHA256SUMS.txt SHA256SUMS.txt.minisig --draft --title "v<ver>" --notes "<release notes>"
   gh release edit v<ver> --draft=false
   ```

   `gh` creates the tag on the default branch unless you pass `--target`.
9. Optional check: download the assets again and verify the signature and the SHA-256 of the exe.
10. Free disk space: `cargo clean --profile dev` removes only `target/debug`. Never run plain `cargo clean`: it also deletes the signed files in `target/dist*`.

Rules MAX applies to a release, so that a release is found as an update: it is the latest release, not a draft or pre-release, its tag is `MAJOR.MINOR.PATCH` (with an optional `v`), and it has exactly these asset names: `max-<ver>-windows-x86_64.exe`, `SHA256SUMS.txt`, `SHA256SUMS.txt.minisig`. A release that lacks one of them is ignored by MAX. Releases older than the first one that contains the key have no updater and must be replaced by hand.

## Key rotation

- The key count stays at one. Do not publish a second trusted key at the same time.
- Planned rotation: create the new key pair, put the new public key in `RELEASE_PUBLIC_KEY`, and publish a release whose `SHA256SUMS.txt` is signed with the OLD key. Running copies verify it with the old key and then carry the new key. Sign every later release with the new key.
- If the old key is compromised, there is no in-band recovery. An attacker with the old key could sign any update, and MAX has no other channel to deliver a new key. Users must download a fixed version by hand from the release page.

## Future options

These are not built.

- Authenticode code signing of the exe: costs money, and a signed exe can still show a SmartScreen warning until it has built reputation.
- GitHub Immutable Releases, to stop assets from being changed after publication.

Never bypass or disable Windows Defender or SmartScreen to make a build run. The exe is unsigned, so a hand-downloaded copy can show a SmartScreen warning; the owner accepted that on 2026-12-13 (PLAN.md, Decisions).
