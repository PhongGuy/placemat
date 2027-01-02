# Releasing Placemat

## Overview

A release is a `v<version>` tag. Pushing it runs `.github/workflows/release.yml`, which checks that the tag matches the workspace version, that `assets/update/keys.txt` holds a real key, and that no commit since the previous `v*` tag credits an AI agent. It then builds the five targets (Linux x86_64 and arm64, Windows x64, macOS Apple silicon and Intel). Beside the builds, the `notes` job writes `notes.md` and `notes.json` once with `scripts/release-notes.sh files`. The workflow then adds a copy of every package under a name without the version (such as `Placemat_aarch64.dmg`, for `/releases/latest/download/` links), adds `notes.json` to the release files, writes one `SHA256SUMS` over them, writes the update manifest `latest.json`, which names `notes.json` as `notes_asset`, signs it, checks the signature against the committed keys, attests every file and drafts a GitHub release. The draft's notes are that `notes.md`: `packaging/release-notes.md` with the version filled in and a What's Changed section taken from GitHub's generated notes since the previous tag, grouped by label through `.github/release.yml`. Under a pull request that closed two or more issues, `scripts/release-issues.sh` adds one line per issue, on the page and in `notes.json`. `notes.json` holds the notes the app shows, for at most 20 releases, newest first. `scripts/release-notes.sh v<version>` prints the same draft body locally with an authenticated `gh`. A human reviews the draft and publishes it. Nothing is published automatically.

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

The app trusts the public keys in `assets/update/keys.txt`, one base64 line each (the `.pub` file's content, base64-encoded onto one line), compiled into `placemat-core`. A key must be of the Ed25519 kind, as the current one is; minisign 2 makes a post-quantum one unless told otherwise, and a release build refuses it. The current key ID is `EDC6EC51A51F1A1E`. A build only accepts a manifest signed by a key it was shipped with. `scripts/release.sh keys assets/update/keys.txt` runs the same check the release guard runs.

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
5. On the built image, check again what the app relies on the runtime for: `--version` prints with `APPIMAGE_EXTRACT_AND_RUN=1` and without it, `--appimage-extract` unpacks, `--appimage-offset` prints the size of the pinned file, `--appimage-version` names the commit you expect, the app opens a board given as an argument, and its process has both `APPIMAGE` and `APPDIR` set, mounted and with `APPIMAGE_EXTRACT_AND_RUN=1` (without either one it stops updating itself). The runtime keeps every argument that starts with `--appimage-` for itself, so check that this has not widened to other arguments.

## Rehearsal

Dispatch a dry run from `master`. It builds the chosen platforms and drafts nothing:

```sh
gh workflow run release.yml --ref master -f dry_run=true -f platforms=linux,windows,macos-arm64
gh run watch <id> --exit-status
```

The `release-<version>` artifact of the run holds every file plus `SHA256SUMS`. Download it with `gh run download <id> -n release-<version>` and run `sha256sum -c SHA256SUMS` there.

The platform tokens are `linux`, `windows`, `macos-arm64` and `macos-intel`. The default leaves out `macos-intel`, because every macOS minute bills 10x. A real release must build all four tokens, and the guard refuses a subset unless `dry_run` is set.

### Upgrade rehearsal

A release build reads only the public feed, and `releases/latest/download` skips drafts, so an installed release cannot be offered a candidate before it is published. To try the upgrade first, build a throwaway copy of the previous release that follows a feed on the same machine:

1. Generate a test key pair with `cargo packager signer generate`. In a checkout of the previous tag, make three one-line changes: `MANIFEST_URL` in `crates/placemat-core/src/update/mod.rs` becomes `http://127.0.0.1:8787/latest.json`, the release arm of `build_config_with` in `crates/placemat-core/src/update/config.rs` allows loopback http, and `assets/update/keys.txt` holds the test public key, encoded as Keys describes. Never commit this patch.
2. Package that checkout with `PLACEMAT_RELEASE_BUILD=1` set (`make package` on Linux) and install the result. A build without it counts as built from source and only tells the user to download by hand.
3. In an empty folder, put the dry run's files and a `latest.json` shaped as `scripts/release.sh manifest` writes it, without `notes_asset` (a dry run has no `notes.json`): the candidate's version, and for each target a `http://127.0.0.1:8787/<file>` URL with the file's size and SHA-256. Sign it with the test key and write the signature beside it as `latest.json.sig`, the way the `attest` job does: `minisign -S`, then `base64 -w0`.
4. Serve the folder with `python3 -m http.server 8787 --bind 127.0.0.1`, start the patched install and update through its notice. The candidate opens and reports its own version.
5. Delete the test key and the patched checkout.

The candidate is a release build, so it cannot follow the test feed, and updating twice cannot be rehearsed.

Two upgrades do not use the updater:

- `.deb`: install the previous release's `.deb`, then `dpkg -i` the dry run's. One launcher entry remains, it starts the app, and `placemat --version` prints the new version.
- Source install: with `PREFIX=<scratch>` and `XDG_DATA_HOME=<data>` set to two empty folders on every command, run `make install` in a checkout of the previous tag, then in the candidate's checkout. `<scratch>/bin/placemat --version` prints the candidate's version. `make uninstall` there then leaves `<scratch>/bin` empty and no Placemat entry in `<data>/applications`. The bash tests run the install script against a stand-in for cargo, so this is the only check of what cargo itself does.

### Crash rehearsal

Tests crash a small program with the app's own hook, but only a person can click in a real window. Do this when the hook, GPUI or the release profile has changed since the previous release, with a build made like the release, on X11, Wayland, macOS and Windows:

1. In a throwaway checkout, add a `panic!` at one of these places at a time, and never commit it: a button's click handler in `main_view.rs`, `MainView::render` behind a condition that a click sets, and a task that a click starts with `cx.spawn`.
2. Package that checkout with `PLACEMAT_RELEASE_BUILD=1` set (`make package` on Linux), start it, draw something and wait three seconds, then click. The app ends within about three seconds.
3. Start it again, wait ten seconds, and check that the recovered board and the crash report are both offered. The report's Where line names the place of the panic, or a place in a library with the panic under Shortly before, and never reads `(path left out)`.
4. Choose Report on GitHub, read the text and choose Open GitHub. The form opens with the version, the operating system and the log filled in. Close the page without submitting it.
5. Crash it once more, choose Don't show again, crash it again, and check that the next start offers no report and says that reports are off. Turn on brings them back.

Delete the checkout, discard the recovered boards this left, and delete the `crashes` folder that the README names.

## Tagging

1. Set `[workspace.package] version` in `Cargo.toml` and commit.
2. Wait for a green CI run on the exact `master` commit to tag. The version change starts one; if later commits started none, run `gh workflow run ci.yml --ref master`.
3. With the commit to tag checked out, read the notes this release will get. This prints them and saves nothing:

   ```sh
   gh api 'repos/{owner}/{repo}/releases/generate-notes' -f tag_name=v<version> -f target_commitish="$(git rev-parse HEAD)" \
     -f previous_tag_name=v<previous> --jq .body | scripts/release-issues.sh
   ```

   An issue's line has the name of its heading in the pull request, `## <what is better now> (#<number>)`, or the issue's own title where there is no such heading. Correct a name that is blank, wrong or says nothing to a user on the pull request or the issue itself, and a wrong label too, then run the command again.
4. `git tag v<version>`
5. `git push origin v<version>`

The guard fails on a tag that does not match the workspace version, before any build starts. A branch can only start a dry run.

## Before approving

The run waits at the `attest` job for the maintainer's approval. The `notes` job has written this release's notes by then, and they are what gets signed, so read them first, in an empty folder:

```sh
gh run download <id> --repo PhongGuy/placemat -n notes-<version>
cat notes.md
jq -r 'def line(n): .text + (n | if . then " #\(.)" else "" end);
  .releases[0].groups[] | .title, (.items[] | "* " + line(.pr), (.issues[]? | "  - " + line(.issue)))' notes.json
```

Both must list the same issues as the preview did. No issue lines at all where the preview had some means the job's token could not read them. If the `notes` job's log says that `notes.json` leaves out the newest release's issue lists, they did not fit, and only the page has them.

If something is wrong, nothing is signed yet and the tag stays:

1. Reject the deployment on the run's page.
2. Correct the text on the pull request or the issue.
3. Re-run all jobs with `gh run rerun <id> --repo PhongGuy/placemat`. Re-running only the failed jobs keeps the old notes.
4. Wait until the new attempt's `notes` job has finished, then download into a new empty folder and read again. Until then there is nothing to download, or only the old notes.

GitHub allows re-runs for 30 days after the first run. The notes are kept for 31 days, so an approval on the last day still finds them.

## Rules crate tags

`placemat-rules-vX.Y.Z` tags the `placemat-rules` crate, which Potluck pins by tag; the first is `placemat-rules-v0.1.0`. It is an annotated tag on a `master` merge commit, pushed once the crate's pull request has merged and CI is green on that exact commit; if the merge started no run, start one with `gh workflow run ci.yml --ref master`. It does not start with `v`, so `release.yml` never runs, and `scripts/release.sh` builds only `placemat-app` and `placemat-cli`. It is not an app release and needs no maintainer approval. A tag never moves; a fix is a new patch tag.

## Draft review

1. Download the draft's files, run `sha256sum -c SHA256SUMS`, and run `gh attestation verify` on one of them.
2. Check the update manifest's signature against the committed key, and that its version is the release's:

   ```sh
   base64 -d assets/update/keys.txt > placemat-update.pub
   base64 -d latest.json.sig > latest.json.minisig
   minisign -V -p placemat-update.pub -m latest.json -x latest.json.minisig
   ```

   Then check every entry against the downloaded files: each target's URL, size and digest, and `notes_asset` against `notes.json`. This must print nothing:

   ```sh
   base=https://github.com/PhongGuy/placemat/releases/download/v<version>
   jq -r '.targets[], .notes_asset | [.url, .size, .sha256] | @tsv' latest.json |
     while IFS=$'\t' read -r url size sha; do
       f=${url##*/}
       [[ $url == "$base/$f" && $(wc -c <"$f") -eq $size && $(sha256sum "$f" | cut -d' ' -f1) == "$sha" ]] || echo "mismatch: $f"
     done
   ```

3. Mount the `.dmg` and run `codesign -v` on the `.app`.
4. Install the `.deb` on stock Ubuntu 22.04 or 24.04; it installs `/usr/bin/placemat-app` and `/usr/bin/placemat`.
5. Check that each package holds `THIRD-PARTY-NOTICES.html`, and that the release carries no loose copy.
6. Edit the notes: replace the intro placeholder with one to three sentences on this release's headline changes. The in-app notes for this release carry no intro, since `notes.json` was signed before this edit; the intro written here appears in the app's notes from the next release on. The same holds for every other edit on this page: it never changes this release's signed notes. Check the placeholder is gone; this must print `0`:

   ```sh
   gh release view v<version> --json body -q .body | grep -c '<!-- intro:'
   ```

7. The maintainer publishes the release, in the GitHub UI or with `gh release edit v<version> --draft=false --latest`.

## After publishing

Update a real install of the previous version through its own notice, on each platform at hand.

If an upgrade is broken, run `gh release edit v<version> --prerelease`. `releases/latest` then falls back to the previous release, so installed copies stop being offered the broken one. The published files are still never replaced: fix it in a new version.

## Actions minutes

Each job is billed in whole minutes; Windows bills 2x and macOS 10x. No release run has been measured yet, so every job's `timeout-minutes` is a cap, not a measurement: `guard` 5, the builds 90, `notes` 10, `checksums` 30, `attest` 15, `draft` 30. Release jobs restore no cache, so every build compiles from scratch.
