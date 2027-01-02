#!/usr/bin/env bash
# Tests for the functions in scripts/release.sh.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/../release.sh"
RELEASE_SH=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/release.sh

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
FAILS=0
fail() { echo "FAIL: $*" >&2; FAILS=$((FAILS + 1)); }

LINUX='linux={"include":[{"os":"ubuntu-24.04","target":"x86_64-unknown-linux-gnu"},{"os":"ubuntu-24.04-arm","target":"aarch64-unknown-linux-gnu"}]}'
WINDOWS_ROW='{"os":"windows-2025","target":"x86_64-pc-windows-msvc"}'
ARM_ROW='{"os":"macos-15","target":"aarch64-apple-darwin"}'
INTEL_ROW='{"os":"macos-15-intel","target":"x86_64-apple-darwin"}'
# A real minisign public key line, used only as well-formed input.
KEY=dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEVEQzZFQzUxQTUxRjFBMUUKUldRZUdoK2xVZXpHN2E2djZISU5UUlpWc0U0WjQ1NVY2a3UvQnpGcFhFQ2lGdm9Jd1l3akhwcFoK
# The same box around a key tagged as minisign's post-quantum kind.
SLH_KEY=dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDA4MDcwNjA1MDQwMzAyMDEKVTB3QkFnTUVCUVlIQ0FrS0N3d05EZzhRRVJJVEZCVVdGeGdaR2hzY0hSNGZJQ0VpSXlRbEppY28K

test_release_sh_is_executable() {
  [[ -x $RELEASE_SH ]] || fail "scripts/release.sh is not executable"
}

test_check_ref_accepts_only_the_matching_tag() {
  check_ref tag v1.2.3 1.2.3 false || fail "matching tag refused"
  if check_ref tag v1.2.4 1.2.3 false 2>/dev/null; then fail "mismatched tag accepted"; fi
  if check_ref tag 1.2.3 1.2.3 false 2>/dev/null; then fail "tag without v accepted"; fi
  local msg; msg=$(check_ref tag v9.9.9 1.2.3 false 2>&1) || true
  [[ $msg == "release: tag v9.9.9 does not match the workspace version v1.2.3" ]] || fail "mismatch message: $msg"
}

test_check_ref_allows_a_branch_only_on_a_dry_run() {
  check_ref branch master 1.2.3 true || fail "dry run from a branch refused"
  if check_ref branch master 1.2.3 false 2>/dev/null; then fail "release from a branch accepted"; fi
  if check_ref branch master 1.2.3 "" 2>/dev/null; then fail "empty dry_run treated as a dry run"; fi
  if check_ref pull 1 1.2.3 true 2>/dev/null; then fail "unknown ref type accepted"; fi
}

test_check_keys_refuses_the_placeholder_and_an_empty_file() {
  printf '# comment\nPLACEMAT-UPDATE-KEY-PLACEHOLDER\n' >"$WORK/placeholder.txt"
  local msg
  if msg=$(check_keys "$WORK/placeholder.txt" 2>&1); then fail "placeholder accepted"; fi
  [[ $msg == *"still holds the placeholder key"* ]] || fail "placeholder message: $msg"
  printf '%s\nPLACEMAT-UPDATE-KEY-PLACEHOLDER\n' "$KEY" >"$WORK/both.txt"
  if check_keys "$WORK/both.txt" 2>/dev/null; then fail "placeholder beside a key accepted"; fi
  printf '# nothing\n\n' >"$WORK/empty.txt"
  if msg=$(check_keys "$WORK/empty.txt" 2>&1); then fail "empty file accepted"; fi
  [[ $msg == *"holds no update key"* ]] || fail "empty message: $msg"
  : >"$WORK/zero.txt"
  if check_keys "$WORK/zero.txt" 2>/dev/null; then fail "zero-byte file accepted"; fi
}

test_check_keys_refuses_a_line_that_is_not_a_key() {
  printf '%s\nbm90IGEga2V5Cg==\n' "$KEY" >"$WORK/bad.txt"
  local msg
  if msg=$(check_keys "$WORK/bad.txt" 2>&1); then fail "non-key line accepted"; fi
  [[ $msg == *"line 2 is not a minisign public key"* ]] || fail "bad-line message: $msg"
}

test_check_keys_refuses_a_post_quantum_key() {
  printf '%s\n%s\n' "$SLH_KEY" "$KEY" >"$WORK/slh.txt"
  local msg
  if msg=$(check_keys "$WORK/slh.txt" 2>&1); then fail "post-quantum key accepted"; fi
  [[ $msg == *"line 1 is not a minisign public key of the Ed25519 kind"* ]] || fail "post-quantum message: $msg"
}

test_check_keys_accepts_a_key_and_the_committed_file() {
  printf '%s' "$KEY" >"$WORK/key.txt"
  check_keys "$WORK/key.txt" || fail "key without a final newline refused"
  check_keys "$(dirname "$RELEASE_SH")/../assets/update/keys.txt" || fail "the committed keys.txt refused"
}

test_select_targets_splits_linux_from_the_desktop_runners() {
  local want_all="$LINUX"$'\n'"desktop={\"include\":[$WINDOWS_ROW,$ARM_ROW,$INTEL_ROW]}"
  [[ $(select_targets "" false) == "$want_all" ]] || fail "empty, release: $(select_targets "" false)"
  [[ $(select_targets linux true) == "$LINUX"$'\n'"desktop=" ]] || fail "linux only: $(select_targets linux true)"
  [[ $(select_targets "macos-intel, windows" true) == "linux="$'\n'"desktop={\"include\":[$WINDOWS_ROW,$INTEL_ROW]}" ]] \
    || fail "subset: $(select_targets "macos-intel, windows" true)"
}

test_select_targets_refuses_unknown_and_partial_releases() {
  if select_targets "linux,beos" true 2>/dev/null; then fail "unknown platform accepted"; fi
  if select_targets " , " true 2>/dev/null; then fail "a list with no tokens accepted"; fi
  if select_targets "linux,windows,macos-arm64" false 2>/dev/null; then fail "a release without macos-intel accepted"; fi
  select_targets "windows,macos-intel,macos-arm64,linux" false >/dev/null || fail "a full release refused"
}

test_stable_name_drops_the_version() {
  [[ $(stable_name placemat_1.2.3_amd64.deb 1.2.3) == placemat_amd64.deb ]] || fail "deb"
  [[ $(stable_name Placemat_1.2.3_aarch64.dmg 1.2.3) == Placemat_aarch64.dmg ]] || fail "dmg"
  [[ -z $(stable_name SHA256SUMS 1.2.3) ]] || fail "SHA256SUMS got a stable name"
}

test_write_manifest_lists_every_app_target() {
  mkdir -p "$WORK/dist" "$WORK/update"
  local f
  for f in placemat_1.2.3_x86_64.AppImage placemat_1.2.3_aarch64.AppImage placemat_1.2.3_x64-setup.exe; do
    printf '%s' "$f" >"$WORK/dist/$f"
  done
  for f in Placemat_1.2.3_aarch64.app.tar.gz Placemat_1.2.3_x86_64.app.tar.gz; do
    printf '%s' "$f" >"$WORK/update/$f"
  done
  printf '{"schema":1,"releases":[]}\n' >"$WORK/dist/notes.json"
  write_manifest "$WORK/dist" "$WORK/update" 1.2.3 https://example.invalid/v1.2.3/ || { fail "manifest failed"; return 0; }
  [[ $(jq -r .version "$WORK/update/latest.json") == 1.2.3 ]] || fail "manifest version"
  [[ $(jq -r '.targets | keys | join(",")' "$WORK/update/latest.json") == app-linux-aarch64,app-linux-x86_64,app-macos-aarch64,app-macos-x86_64,app-windows-x86_64 ]] \
    || fail "manifest targets: $(jq -c .targets "$WORK/update/latest.json")"
  [[ $(jq -r '.targets["app-windows-x86_64"].url' "$WORK/update/latest.json") == https://example.invalid/v1.2.3/placemat_1.2.3_x64-setup.exe ]] \
    || fail "manifest url"
  rm "$WORK/update/Placemat_1.2.3_x86_64.app.tar.gz" "$WORK/update/latest.json"
  if write_manifest "$WORK/dist" "$WORK/update" 1.2.3 https://example.invalid 2>/dev/null; then fail "missing file accepted"; fi
  [[ ! -e $WORK/update/latest.json ]] || fail "a failed manifest left latest.json"
}

test_linux_container_trusts_its_checkout_before_packaging() {
  # The container runs as root over a checkout the runner user owns, so git refuses the repo
  # until it is marked safe, and packaging then has no commit date for SOURCE_DATE_EPOCH.
  local wf=$RELEASE_SH
  wf=${wf%/scripts/release.sh}/.github/workflows/release.yml
  local trust pkg
  trust=$(grep -n 'safe.directory' "$wf" | head -1 | cut -d: -f1 || true)
  pkg=$(grep -n 'run: make package' "$wf" | head -1 | cut -d: -f1 || true)
  [[ -n $trust && -n $pkg && $trust -lt $pkg ]] || fail "release.yml packages Linux before trusting the checkout"
}

# manifest_fixture <dir>: every update target file for 1.2.3, plus a notes.json in dist/.
manifest_fixture() {
  local d=$1 f
  mkdir -p "$d/dist" "$d/update"
  for f in placemat_1.2.3_x86_64.AppImage placemat_1.2.3_aarch64.AppImage placemat_1.2.3_x64-setup.exe; do
    printf '%s' "$f" >"$d/dist/$f"
  done
  for f in Placemat_1.2.3_aarch64.app.tar.gz Placemat_1.2.3_x86_64.app.tar.gz; do
    printf '%s' "$f" >"$d/update/$f"
  done
  printf '{"schema":1,"releases":[]}\n' >"$d/dist/notes.json"
}

test_write_manifest_names_the_release_notes() {
  local d=$WORK/manifest-notes base=https://github.com/PhongGuy/placemat/releases/download/v1.2.3 m
  manifest_fixture "$d"
  bash "$RELEASE_SH" manifest "$d/dist" "$d/update" 1.2.3 "$base" || { fail "manifest failed"; return 0; }
  m=$d/update/latest.json
  [[ $(jq -r .notes_asset.url "$m") == "$base/notes.json" ]] || fail "notes url: $(jq -r .notes_asset.url "$m")"
  [[ $(jq -r .notes_asset.size "$m") == "$(wc -c <"$d/dist/notes.json" | tr -d ' ')" ]] || fail "notes size"
  [[ $(jq -r '.notes_asset.size | type' "$m") == number ]] || fail "notes size is not a number"
  [[ $(jq -r .notes_asset.sha256 "$m") == "$(sha256sum "$d/dist/notes.json" | cut -d' ' -f1)" ]] || fail "notes sha256"
  [[ $(jq -r 'keys | join(" ")' "$m") == "notes_asset pub_date targets version" ]] || fail "manifest keys: $(jq -r 'keys | join(" ")' "$m")"
  [[ $(jq -r '.notes_asset | keys | join(" ")' "$m") == "sha256 size url" ]] || fail "notes_asset keys"
}

test_write_manifest_refuses_a_release_without_notes() {
  local d=$WORK/manifest-nonotes msg
  manifest_fixture "$d"
  rm "$d/dist/notes.json"
  if msg=$(bash "$RELEASE_SH" manifest "$d/dist" "$d/update" 1.2.3 https://example.invalid/v1.2.3 2>&1); then fail "no notes still got a manifest"; fi
  [[ $msg == *"needs $d/dist/notes.json"* ]] || fail "message: $msg"
  [[ ! -e $d/update/latest.json ]] || fail "a manifest was left"
}

test_sums_list_the_release_notes() {
  local d=$WORK/sums-notes
  mkdir -p "$d"
  printf a >"$d/placemat_1.2.3_amd64.deb"; printf '{}\n' >"$d/notes.json"; printf x >"$d/other.json"
  bash "$RELEASE_SH" sums "$d" || { fail "sums failed"; return 0; }
  [[ $(cut -d' ' -f3 "$d/SHA256SUMS" | tr '\n' ' ') == "notes.json placemat_1.2.3_amd64.deb " ]] || fail "sums: $(cat "$d/SHA256SUMS")"
}

test_the_installer_moves_a_locked_old_gui_aside() {
  local root=${RELEASE_SH%/scripts/release.sh} got want
  got=$("${CARGO:-cargo}" metadata --locked --no-deps --format-version 1 --manifest-path "$root/Cargo.toml" |
    jq -r '.packages[] | select(.name == "placemat-app") | .metadata.packager.nsis.preinstallSection // empty') || true
  want=$(cat <<'NSIS'
; An update must never end a window that holds work, and the template's own check ends every
; one. So wait for the quitting window with the same lookup, then ask; nothing is written yet.
Section PlacematWaitForWindows
  StrCpy $1 0
  placemat_look:
  nsis_tauri_utils::FindProcess "${MAINBINARYNAME}.exe"
  Pop $0
  ${If} $0 = 0
    ${If} $1 < 40
      IntOp $1 $1 + 1
      Sleep 250
      Goto placemat_look
    ${EndIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Placemat is still open. Save your boards and close every Placemat window, then choose Retry. If you see none, someone else signed in to this computer may have one open." /SD IDCANCEL IDRETRY placemat_look
    SetErrorLevel 2
    Quit
  ${EndIf}
SectionEnd

; `placemat mcp` servers, or a v0.2.0 window, may still run from placemat.exe. A locked file is
; moved aside to the first free name, never deleted in place, and a later update sweeps it. One
; that cannot be moved stops the update here, before the new app lands beside the old command.
Section PlacematMoveOldGui
  Delete "$INSTDIR\placemat.exe.old*"
  placemat_move:
  ${If} ${FileExists} "$INSTDIR\placemat.exe"
    ClearErrors
    FileOpen $0 "$INSTDIR\placemat.exe" a
    ${If} ${Errors}
      StrCpy $1 ""
      placemat_name:
      ${If} ${FileExists} "$INSTDIR\placemat.exe.old$1"
        IntOp $1 $1 + 1
        Goto placemat_name
      ${EndIf}
      ClearErrors
      Rename "$INSTDIR\placemat.exe" "$INSTDIR\placemat.exe.old$1"
      ${If} ${Errors}
        MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Another program is using placemat.exe, so Placemat cannot be updated. Close programs that use Placemat, such as AI clients, then choose Retry." /SD IDCANCEL IDRETRY placemat_move
        SetErrorLevel 2
        Quit
      ${EndIf}
    ${Else}
      FileClose $0
    ${EndIf}
  ${EndIf}
  ClearErrors
SectionEnd

; A double-click on a board opens it in its own window. The user's and the machine's default are
; both read, because a default that anyone has is never replaced.
Section PlacematFileType
  WriteRegStr SHCTX "Software\Classes\Placemat.Board" "" "Placemat board"
  WriteRegStr SHCTX "Software\Classes\Placemat.Board\DefaultIcon" "" '"$INSTDIR\${MAINBINARYNAME}.exe",0'
  WriteRegStr SHCTX "Software\Classes\Placemat.Board\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" -- "%1"'
  ReadRegStr $0 HKCU "Software\Classes\.board" ""
  ReadRegStr $1 HKLM "Software\Classes\.board" ""
  ${If} "$0$1" == ""
    WriteRegStr SHCTX "Software\Classes\.board" "" "Placemat.Board"
  ${EndIf}
  ; Flags 0 tell Explorer without waiting for it: a wait here would give a window time to open.
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ClearErrors
SectionEnd

; The uninstaller has the same check, so it gets the same wait.
Section un.PlacematWaitForWindows
  StrCpy $1 0
  placemat_look:
  nsis_tauri_utils::FindProcess "${MAINBINARYNAME}.exe"
  Pop $0
  ${If} $0 = 0
    ${If} $1 < 40
      IntOp $1 $1 + 1
      Sleep 250
      Goto placemat_look
    ${EndIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Placemat is still open. Save your boards and close every Placemat window, then choose Retry. If you see none, someone else signed in to this computer may have one open." /SD IDCANCEL IDRETRY placemat_look
    SetErrorLevel 2
    Quit
  ${EndIf}
SectionEnd

; NSIS runs an "un." section when uninstalling. This one is defined before the template's own
; Uninstall section, so the moved files are gone when that one removes the empty folder.
Section un.PlacematSweepOldGui
  Delete "$INSTDIR\placemat.exe.old*"
  ClearErrors
SectionEnd

; Only what is still ours goes: other programs may have values below `.board`, so that key stays.
Section un.PlacematFileType
  ReadRegStr $0 SHCTX "Software\Classes\.board" ""
  ${If} $0 == "Placemat.Board"
    DeleteRegValue SHCTX "Software\Classes\.board" ""
  ${EndIf}
  DeleteRegKey SHCTX "Software\Classes\Placemat.Board"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ClearErrors
SectionEnd
NSIS
)
  [[ -n $got ]] || { fail "placemat-app has no nsis.preinstallSection"; return 0; }
  [[ $got == "$want" ]] || fail "pre-install section differs: $(diff <(echo "$want") <(echo "$got") || true)"
}

# windows_host <dir>: a PATH directory whose uname, rustc and cargo stand in for a Windows runner.
# The cargo logs each call to FAKE_LOG, reports FAKE_TARGET as the target directory, and its packager writes the installer under the name
# cargo-packager gives it; FAKE_PE_FAIL=gui|console makes that one subsystem check fail.
windows_host() {
  local bin=$1/bin
  mkdir -p "$bin"
  printf '#!/bin/sh\necho MINGW64_NT-10.0\n' >"$bin/uname"
  printf '#!/bin/sh\necho "host: x86_64-pc-windows-msvc"\n' >"$bin/rustc"
  cat >"$bin/cargo" <<'CARGO'
#!/usr/bin/env bash
echo "$*" >>"$FAKE_LOG"
case "$1 ${2:-}" in
  "pkgid "*) echo "path+file:///x/crates/placemat-app#1.2.3" ;;
  "metadata "*) printf '{"target_directory":"%s","packages":[]}\n' "$FAKE_TARGET" ;;
  "xtask pe-subsystem") [[ ${FAKE_PE_FAIL:-} != "${4:-}" ]] || exit 1 ;;
  "packager "*) : >"$OUT_DIR/placemat-app_1.2.3_x64-setup.exe" ;;
esac
CARGO
  chmod +x "$bin/uname" "$bin/rustc" "$bin/cargo"
  echo "$bin"
}

# package_on_windows <dir> [VAR=value]: run `release.sh package` on the stand-in host; the log is
# <dir>/log and the output directory <dir>/out.
package_on_windows() {
  local d=$1 bin
  shift
  bin=$(windows_host "$d")
  mkdir -p "$d/out" "$d/target/release"
  : >"$d/out/THIRD-PARTY-NOTICES.html"
  : >"$d/log"
  printf '%s' "${APP_PATHS:-/cargo/registry/1a\\gpui-0.3.0\\src\\app.rs}" >"$d/target/release/placemat-app.exe"
  printf '%s' '/cargo/registry/1a\clap_builder-4.5.0\src\lib.rs' >"$d/target/release/placemat.exe"
  env -u CARGO -u PACKAGE_LINUX_CARGO PATH="$bin:$PATH" FAKE_LOG="$d/log" OUT_DIR="$d/out" \
    UPDATE_DIR="$d/update" FAKE_TARGET="$d/target" CARGO_TARGET_DIR="$d/elsewhere" "$@" bash "$RELEASE_SH" package >"$d/stdout" 2>&1
}

test_windows_package_checks_both_subsystems_then_renames_the_installer() {
  local d=$WORK/win gui console pack
  package_on_windows "$d" || { fail "package failed: $(cat "$d/stdout")"; return 0; }
  gui=$(grep -nxF "xtask pe-subsystem $d/target/release/placemat-app.exe gui" "$d/log" | cut -d: -f1 || true)
  console=$(grep -nxF "xtask pe-subsystem $d/target/release/placemat.exe console" "$d/log" | cut -d: -f1 || true)
  pack=$(grep -n '^packager --config .* --formats nsis$' "$d/log" | cut -d: -f1 || true)
  [[ -n $gui && -n $console && -n $pack && $gui -lt $pack && $console -lt $pack ]] ||
    fail "subsystem checks do not both run before NSIS: $(cat "$d/log")"
  [[ $(find "$d/out" -name '*.exe' -printf '%f ') == "placemat_1.2.3_x64-setup.exe " ]] ||
    fail "installer name: $(find "$d/out" -name '*.exe' -printf '%f ')"
}

test_windows_package_stops_before_nsis_on_a_wrong_subsystem() {
  local kind d
  for kind in gui console; do
    d=$WORK/win-bad-$kind
    if package_on_windows "$d" FAKE_PE_FAIL=$kind; then fail "a wrong $kind subsystem still packaged"; fi
    if grep -q '^packager ' "$d/log"; then fail "NSIS ran after a failed $kind check: $(cat "$d/log")"; fi
    [[ -z $(find "$d/out" -name '*.exe') ]] || fail "an installer was written after a failed $kind check"
  done
}

test_windows_package_stops_before_nsis_on_a_path_of_the_build_machine() {
  local d=$WORK/win-paths
  if APP_PATHS='D:\a\.cargo\registry\src\index\gpui-0.3.0\src\app.rs' package_on_windows "$d"; then
    fail "a program with the build machine's paths still packaged"
  fi
  grep -q 'names folders of the build machine' "$d/stdout" || fail "no reason given: $(cat "$d/stdout")"
  if grep -q '^packager ' "$d/log"; then fail "NSIS ran after a failed path check: $(cat "$d/log")"; fi
}

test_release_builds_shorten_paths_without_a_manifest_setting() {
  local root f body
  root=$(dirname "$RELEASE_SH")/..
  # Dependabot's cargo is older than the setting and cannot read a manifest that has it.
  if grep -n 'trim-paths *=' "$root/Cargo.toml" "$root/tools/placemat-pilot/Cargo.toml"; then
    fail "trim-paths is set in a manifest"
  fi
  for f in "$RELEASE_SH" "$root/scripts/package-linux.sh"; do
    body=$(grep -B1 -E '^[[:space:]]*("\$cargo"|cargo) build --release ' "$f" || true)
    [[ $body == "  export CARGO_PROFILE_RELEASE_TRIM_PATHS=object"$'\n'* ]] || fail "$f builds with full paths: $body"
  done
}

test_the_desktop_build_names_both_packages() {
  local builds
  builds=$(grep -E '^[[:space:]]*cargo build ' "$RELEASE_SH" || true)
  [[ $builds == "  cargo build --release --locked -p placemat-app -p placemat-cli" ]] || fail "release.sh builds: $builds"
}

for t in $(declare -F | awk '{print $3}' | grep '^test_'); do "$t"; done
if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "release-test: ok"
