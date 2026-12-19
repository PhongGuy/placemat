# Releasing Placemat

## Overview

A release is a `v<version>` tag. Pushing it runs `.github/workflows/release.yml`, which checks that the tag matches the workspace version, that `assets/update/keys.txt` holds a real key, and that no commit since the previous `v*` tag credits an AI agent. It then builds the five targets (Linux x86_64 and arm64, Windows x64, macOS Apple silicon and Intel). Beside the builds, the `notes` job writes `notes.md` and `notes.json` once with `scripts/release-notes.sh files`. The workflow then adds a copy of every package under a name without the version (such as `Placemat_aarch64.dmg`, for `/releases/latest/download/` links), adds `notes.json` to the release files, writes one `SHA256SUMS` over them, writes the update manifest `latest.json`, which names `notes.json` as `notes_asset`, signs it, checks the signature against the committed keys, attests every file and drafts a GitHub release. The draft's notes are that `notes.md`: `packaging/release-notes.md` with the version filled in and a What's Changed section taken from GitHub's generated notes since the previous tag, grouped by label through `.github/release.yml`. `notes.json` holds the notes the app shows, for at most 20 releases, newest first. `scripts/release-notes.sh v<version>` prints the same draft body locally with an authenticated `gh`. A human reviews the draft and publishes it. Nothing is published automatically.

Dry runs have built every platform on real runners, and the Linux set has passed `sha256sum -c SHA256SUMS` with the icon, notices and font licences inside the `.deb`. The signing, attestation and draft jobs only run on a tag, so the first release is their first run.

## Before the first release

The app icon and the in-app updater are both in place: the icon's sources are in `assets/icon/`, their exports in `assets/icon/generated/` are listed as `icons` in `crates/placemat-app/Cargo.toml`'s packager section, and the app checks for, downloads and installs updates through `placemat-core::update`.

## Who acts

Pushing a release `v*` tag, publishing the draft, uploading anything and dispatching any workflow run are the maintainer's own actions, each taken only with their explicit approval. A rules crate tag is not a release; see Rules crate tags.

## Signing

The build jobs compile, which runs every dependency's build script, so they get no secret and restore no cache. They set `PLACEMAT_RELEASE_BUILD=1`, and `placemat-core`'s build script then refuses to compile while `assets/update/keys.txt` holds the placeholder or no key, so no release binary can ship trusting nothing.

Linux builds run in an Ubuntu 22.04 container, so the binary needs at most glibc 2.35 and runs on 22.04 LTS and newer.

Provenance comes from a GitHub build attestation. `checksums` adds the stable copies and `SHA256SUMS`, and on a run that drafts it writes `update/latest.json` with `scripts/release.sh manifest`. It uploads the finished set, `dist/` and `update/`, as the `release-<version>` artifact. The `attest` job is the only job bound to the `release` environment, which accepts only `v*` tags and waits for the maintainer's approval, so a tag run pauses there, and only it holds `id-token: write`.

The `attest` job compiles nothing; it runs only the distro `minisign`, `base64`, `jq`, coreutils and shell builtins. Before anything is signed, it checks the manifest's `notes_asset` against `dist/notes.json`: the URL must point at this release, the size and SHA-256 digest must match the file, and the file must be at most 48 KiB (49152 bytes), the cap the app enforces. It then installs `minisign` from Ubuntu's signed archive at a pinned version before any step holds a secret. The signing key `CARGO_PACKAGER_SIGN_PRIVATE_KEY` and its password `CARGO_PACKAGER_SIGN_PRIVATE_KEY_PASSWORD` are set only on the signing step's environment; that step pipes both to `minisign`, so neither touches disk or a process's arguments. The next step verifies the signature with each key in `assets/update/keys.txt` and fails the release unless one verifies, then writes the signature as `update/latest.json.sig`. The job then attests every file, `SHA256SUMS`, `latest.json` and `latest.json.sig` included, with `actions/attest`. `draft` uploads the signed set, so every file in the release is attested.

The `.app.tar.gz` files are update-only: the updater downloads them, people do not. They live in `update/`, kept out of `dist/` and `SHA256SUMS`, so their digests are in the signed manifest and the attestation instead. The AppImages and the Windows installer serve both purposes and ship from `dist/`.

Anyone can check a download:

```sh
gh attestation verify <file> --repo PhongGuy/placemat
```

A published release's assets are never replaced; a bad release is fixed by a new version.

### macOS

There is no Apple Developer account and no notarization. The `.app` inside the `.dmg` is ad-hoc signed. Gatekeeper blocks the first open of an app that is not notarized; move `Placemat.app` to `/Applications`, then run `xattr -dr com.apple.quarantine /Applications/Placemat.app`.

### Windows

Windows files are not Authenticode-signed: that needs a CA-issued certificate, and a self-signed one only moves the SmartScreen warning.

### Linux

Linux has no OS signing. Verify downloads with `sha256sum -c SHA256SUMS`.

## Keys

The app trusts the public keys in `assets/update/keys.txt`, one base64 line each (the `.pub` file's content, base64-encoded onto one line), compiled into `placemat-core`. The current key ID is `EDC6EC51A51F1A1E`. A build only accepts a manifest signed by a key it was shipped with. `scripts/release.sh keys assets/update/keys.txt` runs the same check the release guard runs.

The private key lives online only as a secret of the `release` environment, and the key file itself stays offline as the backup, since the secret is its only online copy:

```sh
cargo packager signer generate --path placemat-update.key
gh secret set CARGO_PACKAGER_SIGN_PRIVATE_KEY --env release < placemat-update.key
gh secret set CARGO_PACKAGER_SIGN_PRIVATE_KEY_PASSWORD --env release
```

Never set them as repository secrets, which reach any workflow on any branch.

### Rotation and compromise

Rotation takes three releases. First, generate a new pair and add its public key to `keys.txt` beside the old one. Second, ship that release signed by the old key, so every client learns the new key from a manifest it can verify; then switch the release secrets to the new key. Third, remove the old line in a later release, once the new key has signed one.

If a private key leaks, every client that still lists it would accept a manifest an attacker signs with it. Delete the leaked secrets, then ship a release that removes its line from `keys.txt` and is signed by another key those clients already trust. Clients that trust only the leaked key cannot verify a release signed by the new key, so tell their users to reinstall from the Releases page.

## Bumping the AppImage runtime

Every AppImage starts with the runtime, the small program that mounts or unpacks the rest. `scripts/appimage-tools.txt` pins one per architecture by SHA-256, and `make package` hands that file to the AppImage step, fails if the step's log shows a runtime download, and fails unless the finished image begins with the pinned file (only the 16 bytes of its `.digest_md5` section may differ, which the AppImage tool fills in). Upstream publishes the runtime only under the moving `continuous` tag, so when upstream replaces the file, the pinned hash no longer matches and the build stops with `sha256 mismatch for runtime-<arch>`. An image already built is not affected. To move to the new runtime:

1. Download `runtime-x86_64`, `runtime-aarch64` and their `.sig` files from `https://github.com/AppImage/type2-runtime/releases/download/continuous/`, and `signing-pubkey.asc` from the root of the `AppImage/type2-runtime` repository.
2. Verify both signatures in a throwaway keyring: `gpg --homedir <empty dir> --import signing-pubkey.asc`, then `gpg --homedir <empty dir> --verify runtime-<arch>.sig runtime-<arch>` for each. The key's fingerprint was `570C 77AC EA40 C0F1 B758 902C BF96 CCA5 6490 F695` when the current rows were written; a different one needs an explanation from upstream before going on.
3. Put the two new `sha256sum` values in the `runtime-x86_64` and `runtime-aarch64` rows, and the same values in the manifest test in `scripts/tests/package-linux-test.sh`.
4. Run `make package`. It must finish, which includes the check that the image embeds the new file.
5. On the built image, check again what the app relies on the runtime for: `--version` prints with `APPIMAGE_EXTRACT_AND_RUN=1` and without it, `--appimage-extract` unpacks, `--appimage-offset` prints the size of the pinned file, `--appimage-version` names the commit you expect, and the app opens a board given as an argument. The runtime keeps every argument that starts with `--appimage-` for itself, so check that this has not widened to other arguments. Then check what the command line relies on: through a link named `placemat`, `--version` prints `placemat <version>` with and without `APPIMAGE_EXTRACT_AND_RUN=1`; `bash -c 'exec -a placemat-app "$0" --version' ./placemat_<version>_x86_64.AppImage` prints `placemat-app <version>` in both modes; and after an extract-and-run the unpacked tree is still in the temp directory.

## Rehearsal

Dispatch a dry run from `master`. It builds the chosen platforms and drafts nothing:

```sh
gh workflow run release.yml --ref master -f dry_run=true -f platforms=linux,windows,macos-arm64
gh run watch <id> --exit-status
```

The `release-<version>` artifact of the run holds every file plus `SHA256SUMS`. Download it with `gh run download <id> -n release-<version>` and run `sha256sum -c SHA256SUMS` there.

The platform tokens are `linux`, `windows`, `macos-arm64` and `macos-intel`. The default leaves out `macos-intel`, because every macOS minute bills 10x. A real release must build all four tokens, and the guard refuses a subset unless `dry_run` is set.

## Tagging

1. Set `[workspace.package] version` in `Cargo.toml` and commit.
2. `git tag v<version>`
3. `git push origin v<version>`

The guard fails on a tag that does not match the workspace version, before any build starts. A branch can only start a dry run.

## Rules crate tags

`placemat-rules-vX.Y.Z` tags the `placemat-rules` crate, which Potluck pins by tag; the first is `placemat-rules-v0.1.0`. It is an annotated tag on a `master` merge commit, pushed once the crate's pull request has merged and master CI is green. It does not start with `v`, so `release.yml` never runs, and `scripts/release.sh` builds only `placemat-app` and `placemat-cli`. It is not an app release and needs no maintainer approval. A tag never moves; a fix is a new patch tag.

## Draft review

1. Download the draft's files, run `sha256sum -c SHA256SUMS`, and run `gh attestation verify` on one of them.
2. Check the update manifest's signature against the committed key, and that its version and file names match the release:

   ```sh
   base64 -d assets/update/keys.txt > placemat-update.pub
   base64 -d latest.json.sig > latest.json.minisig
   minisign -V -p placemat-update.pub -m latest.json -x latest.json.minisig
   ```

3. Mount the `.dmg` and run `codesign -v` on the `.app`.
4. Install the `.deb` on stock Ubuntu 22.04 or 24.04; it installs `/usr/bin/placemat-app` and `/usr/bin/placemat`.
5. AppImage on a real desktop, once under Wayland and once under X11: double-click it with no board; use "open with" on a board; make a link named `placemat` to it and run `placemat rel.board` from the board's folder; open the open dialog and note the folder it starts in; check the cursor's shape over the canvas; quit. No automated run has a display, so this list is the only check of the app's start through the new entry point.
6. Check that each package holds `THIRD-PARTY-NOTICES.html`, and that the release carries no loose copy.
7. Edit the notes: replace the intro placeholder with one to three sentences on this release's headline changes. The in-app notes for this release carry no intro, since `notes.json` was signed before this edit; the intro written here appears in the app's notes from the next release on. Check it is gone; this must print `0`:

   ```sh
   gh release view v<version> --json body -q .body | grep -c '<!-- intro:'
   ```

8. Publish the release in the GitHub UI.

## First release with the command-line split

The release after v0.2.0 moves the app to `placemat-app` and makes `placemat` the command line. A v0.2.0 install has to cross that change with the updater it already has, so check each upgrade by hand before publishing that release. Each check starts from an installed v0.2.0 and updates through its own notice to a release-built candidate. Remove this section once that release is out.

1. Windows: press Restart now. The installer finishes with no dialog, `placemat-app.exe` starts, the desktop and Start menu shortcuts open the app, and `placemat.exe --version` prints in a console. From a console in another folder, run the install folder's `placemat.exe` with a board path: the app from that install folder opens the board. Repeat with the old app held open past the installer's start, so the installer finds `placemat.exe` locked: it still finishes with no dialog and leaves `placemat.exe.old` beside the new files. Then update once more and confirm `placemat.exe.old` is gone.
2. macOS: press Restart now. The app opens. Record which executable the relaunch started, with `ps -axo comm | grep Placemat.app`: `placemat-app`, or `placemat` when the old name was cached. Either is correct.
3. AppImage: press Restart now. The app opens, and the file kept its name and its mode.
4. `.deb`: run `dpkg -i` over v0.2.0. One launcher entry remains, it starts the app with the Placemat icon, and `placemat --version` answers.

Three more checks do not go through the updater, and no CI job covers them:

5. macOS, a link to the command line: in an empty folder, run `ln -s /Applications/Placemat.app/Contents/MacOS/placemat placemat`, then `./placemat` with a board path. The app from `/Applications` opens the board. Linux hands a program its own path with links already resolved, so the tests that run on Linux cannot show whether the command line resolves the link itself. That has to be seen on macOS, and CI runs no tests there. A start through a link on Windows is untested.
6. Source install, with real cargo on Linux: the bash tests run the install script against a stand-in for cargo, so this is the only check of what cargo itself does. `<scratch>` and `<data>` are two empty folders given as absolute paths, and the candidate's version is later than 0.2.0. Every command below carries `PREFIX=<scratch> XDG_DATA_HOME=<data>`.

   1. In a checkout of the `v0.2.0` tag, run `make install`. `<scratch>/bin` holds `placemat` alone and `<data>/applications` holds `placemat.desktop`.
   2. In the candidate's checkout, at another path, run `make install`. It prints `Replacing <scratch>/bin/placemat, left by an earlier make install of Placemat.` and finishes. `<scratch>/bin` holds `placemat-app` and `placemat`, `<scratch>/bin/placemat --version` prints the candidate's version, and `<data>/applications` holds `placemat-app.desktop` and no `placemat.desktop`.
   3. Run `make install` there again. It finishes without the install script's own line, `Replacing <scratch>/bin/placemat, left by an earlier make install of Placemat.`, and leaves the same files. Lines from cargo that start with `Replacing` are expected: cargo prints them on every reinstall.
   4. Run `make uninstall` there. It prints `Uninstalled placemat.`, `cargo install --list --root <scratch>` prints nothing, `<scratch>/bin` is empty and `<data>/applications` holds no Placemat entry.
7. macOS, from Terminal: run `/Applications/Placemat.app/Contents/MacOS/placemat` with a board path. A focused window comes forward with the Placemat Dock icon, and the prompt returns while the app is still open.

Add these lines to that release's notes:

- The released files keep the names they had in 0.2.0.
- `placemat open board.board` opens a board, the same as `placemat board.board`, and `placemat help` prints the help. `placemat completions <shell>` prints a completion script for bash, zsh or fish. The words `mcp` and `update` are kept for later commands and are refused until they exist. Open a file with such a name as `placemat open mcp` or `placemat ./mcp`.
- `placemat export board.board` writes a board as an SVG or PNG image without opening a window. `-f` picks the format, `-o` names the output (`-o -` writes to standard output) and `--scale` sets a PNG's scale. `placemat export --help` gives the details, and the completion scripts offer its flags and values.
- `placemat board.board` now returns the prompt on every platform and no longer reports the app's exit code. A missing file or a folder is refused before the app starts. Run `placemat-app` directly to see the app's output.
- Windows: a taskbar pin made before this release opens a console window for a moment before the app. Unpin it and pin the running app again. The same goes for a shortcut that still points at `placemat.exe`, such as the desktop shortcut after running the installer by hand with its desktop shortcut box left unticked: delete it and make a new one to `placemat-app.exe`.
- Windows: an update puts the desktop shortcut back if you had deleted it.
- Windows: an update that found the old app still running leaves `placemat.exe.old` in the install folder until the next update. Uninstalling before then leaves the folder behind; it is safe to delete by hand.
- Windows: `placemat.exe` returns as soon as it has started the app. A script that captures its output still waits until the app closes (#348).
- Linux `.deb`: the launcher entry is now `placemat-app.desktop`, so a favourite of the old entry has to be added again.
- AppImage: a link named `placemat` that points at the AppImage is the command line: `ln -s "$PWD/placemat_<version>_x86_64.AppImage" ~/.local/bin/placemat`. The link keeps working after updates.
- AppImage: `Placemat.AppImage rel.board` from a terminal now opens the board in the terminal's folder. It used to look for it inside the image.
- AppImage: a launcher entry AppImageLauncher made from v0.2.0 does not group with the updated window until it is made again.
- Source install: run `make` from the new checkout. It replaces the `placemat` an earlier source install left and says so. A `placemat` that belongs to another cargo package, or that cargo did not install, stops the install with a message and is not overwritten.

## Actions minutes

Each job is billed in whole minutes; Windows bills 2x and macOS 10x. No release run has been measured yet, so every job's `timeout-minutes` is a cap, not a measurement: `guard` 5, the builds 90, `notes` 10, `checksums` 30, `attest` 15, `draft` 30. Release jobs restore no cache, so every build compiles from scratch.
