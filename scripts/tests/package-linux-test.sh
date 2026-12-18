#!/usr/bin/env bash
# Tests for the helper functions in scripts/package-linux.sh.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/../package-linux.sh"

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
FAILS=0
fail() { echo "FAIL: $*" >&2; FAILS=$((FAILS + 1)); }

# deb_tree <dir>: every file the .deb must ship, empty, under <dir>.
deb_tree() {
  local data=$1 f
  for f in usr/bin/placemat-app usr/bin/placemat usr/share/applications/placemat-app.desktop \
    usr/lib/placemat-app/Inter-OFL.txt usr/lib/placemat-app/Lucide-ISC.txt \
    usr/lib/placemat-app/PlacematHand-OFL.txt usr/lib/placemat-app/THIRD-PARTY-NOTICES.html; do
    mkdir -p "$data/$(dirname "$f")" && : >"$data/$f"
  done
}

test_deb_layout_names_each_missing_file() {
  local data=$WORK/data
  deb_tree "$data"
  [[ -z $(deb_layout_missing "$data") ]] || fail "complete layout reported: $(deb_layout_missing "$data")"
  rm "$data/usr/lib/placemat-app/THIRD-PARTY-NOTICES.html"
  [[ $(deb_layout_missing "$data") == usr/lib/placemat-app/THIRD-PARTY-NOTICES.html ]] || fail "missing notices not named"
}

test_deb_layout_needs_the_hand_font_licence() {
  local data=$WORK/data-hand
  deb_tree "$data"
  rm "$data/usr/lib/placemat-app/PlacematHand-OFL.txt"
  [[ $(deb_layout_missing "$data") == usr/lib/placemat-app/PlacematHand-OFL.txt ]] || fail "missing hand font licence not named"
}

test_deb_layout_needs_both_binaries() {
  local data=$WORK/data-bins
  deb_tree "$data"
  rm "$data/usr/bin/placemat"
  [[ $(deb_layout_missing "$data") == usr/bin/placemat ]] || fail "missing command line not named"
  deb_tree "$data"
  rm "$data/usr/bin/placemat-app"
  [[ $(deb_layout_missing "$data") == usr/bin/placemat-app ]] || fail "missing app not named"
}

test_deb_layout_refuses_the_names_of_the_single_binary_package() {
  local data=$WORK/data-old f
  for f in usr/bin/placemat usr/share/applications/placemat.desktop usr/lib/placemat/Inter-OFL.txt \
    usr/lib/placemat/Lucide-ISC.txt usr/lib/placemat/PlacematHand-OFL.txt \
    usr/lib/placemat/THIRD-PARTY-NOTICES.html; do
    mkdir -p "$data/$(dirname "$f")" && : >"$data/$f"
  done
  [[ $(deb_layout_missing "$data" | wc -l) == 6 ]] || fail "old layout accepted: $(deb_layout_missing "$data")"
}

test_desktop_entry_needs_the_window_class_and_icon() {
  printf '[Desktop Entry]\nIcon=placemat-app\nStartupWMClass=placemat-app\n' >"$WORK/ok.desktop"
  desktop_entry_ok "$WORK/ok.desktop" placemat-app || fail "complete entry refused"
  printf '[Desktop Entry]\nIcon=placemat-app\n' >"$WORK/bad.desktop"
  if desktop_entry_ok "$WORK/bad.desktop" placemat-app 2>/dev/null; then fail "entry without StartupWMClass accepted"; fi
  printf '[Desktop Entry]\nIcon=placemat\nStartupWMClass=placemat\n' >"$WORK/old.desktop"
  if desktop_entry_ok "$WORK/old.desktop" placemat-app 2>/dev/null; then fail "the old window class accepted"; fi
}

test_desktop_exec_starts_the_app_not_the_command_line() {
  local msg
  # cargo-packager renders `Exec={{exec}} {{exec_arg}}`, so the line ends in a space with no argument code.
  printf '[Desktop Entry]\nExec=placemat-app \n' >"$WORK/exec.desktop"
  desktop_exec_ok "$WORK/exec.desktop" placemat-app || fail "Exec=placemat-app refused"
  printf '[Desktop Entry]\nExec=placemat-app %%F\n' >"$WORK/exec-arg.desktop"
  desktop_exec_ok "$WORK/exec-arg.desktop" placemat-app || fail "Exec with an argument code refused"
  printf '[Desktop Entry]\nExec=placemat \n' >"$WORK/exec-cli.desktop"
  if msg=$(desktop_exec_ok "$WORK/exec-cli.desktop" placemat-app 2>&1); then fail "Exec=placemat accepted"; fi
  [[ $msg == *"exec-cli.desktop runs 'placemat', want placemat-app"* ]] || fail "exec message: $msg"
  printf '[Desktop Entry]\nExec=placemat-apple \n' >"$WORK/exec-prefix.desktop"
  if desktop_exec_ok "$WORK/exec-prefix.desktop" placemat-app 2>/dev/null; then fail "a longer program name accepted"; fi
  printf '[Desktop Entry]\n' >"$WORK/exec-none.desktop"
  if desktop_exec_ok "$WORK/exec-none.desktop" placemat-app 2>/dev/null; then fail "an entry without Exec accepted"; fi
}

test_cli_ok_needs_an_executable_that_prints_its_version() {
  local d=$WORK/cli msg
  mkdir -p "$d/usr/bin"
  if msg=$(cli_ok "$d" 1.2.3 2>&1); then fail "a missing command line accepted"; fi
  [[ $msg == *"lacks usr/bin/placemat"* ]] || fail "missing message: $msg"
  printf '#!/bin/sh\n[ "$1" = --version ] && echo "placemat 1.2.3"\n' >"$d/usr/bin/placemat"
  if msg=$(cli_ok "$d" 1.2.3 2>&1); then fail "a command line without its exec bit accepted"; fi
  [[ $msg == *"usr/bin/placemat is not executable"* ]] || fail "exec-bit message: $msg"
  chmod +x "$d/usr/bin/placemat"
  cli_ok "$d" 1.2.3 || fail "a working command line refused"
  if cli_ok "$d" 1.2.4 2>/dev/null; then fail "the wrong version accepted"; fi
  printf '#!/bin/sh\necho "placemat-app 1.2.3"\n' >"$d/usr/bin/placemat"
  if cli_ok "$d" 1.2.3 2>/dev/null; then fail "the app's version line accepted for the command line"; fi
}

test_the_linux_build_names_both_packages_and_renames_before_verifying() {
  local sh build rename verify
  sh=$(dirname "${BASH_SOURCE[0]}")/../package-linux.sh
  [[ $(grep -E '^[[:space:]]*"\$cargo" build ' "$sh") == '  "$cargo" build --release --locked -p placemat-app -p placemat-cli' ]] ||
    fail "package-linux.sh builds: $(grep -E '"\$cargo" build ' "$sh")"
  build=$(grep -n '^  package_app "\$out"$' "$sh" | cut -d: -f1 || true)
  rename=$(grep -n '^  rename_outputs "\$out"$' "$sh" | cut -d: -f1 || true)
  verify=$(grep -n '^  verify_packages "\$out" "\$version"$' "$sh" | cut -d: -f1 || true)
  [[ -n $build && -n $rename && -n $verify && $build -lt $rename && $rename -lt $verify ]] ||
    fail "main does not package, rename, then verify (lines '$build' '$rename' '$verify')"
}

test_missing_depends_skips_the_c_runtime_and_names_the_rest() {
  [[ -z $(missing_depends "libc.so.6 libvulkan.so.1" "libvulkan1, libegl1") ]] || fail "declared library reported"
  [[ $(missing_depends "libEGL.so.1" "libvulkan1") == "libEGL.so.1 (libegl1)" ]] || fail "undeclared library not named"
  [[ $(missing_depends "libfoo.so.3" "") == "libfoo.so.3 (unknown)" ]] || fail "unknown library not named"
}

test_write_sums_covers_the_packages_only() {
  mkdir -p "$WORK/out"
  printf a >"$WORK/out/placemat_1.0.0_amd64.deb"
  printf b >"$WORK/out/THIRD-PARTY-NOTICES.html"
  write_sums "$WORK/out" || fail "write_sums failed"
  [[ $(cut -d' ' -f3 "$WORK/out/SHA256SUMS") == placemat_1.0.0_amd64.deb ]] || fail "sums: $(cat "$WORK/out/SHA256SUMS")"
  mkdir -p "$WORK/empty"
  if write_sums "$WORK/empty" 2>/dev/null; then fail "sums over nothing accepted"; fi
  [[ ! -e $WORK/empty/SHA256SUMS ]] || fail "empty SHA256SUMS left behind"
}

test_rename_outputs_gives_the_packages_their_public_names() {
  local d=$WORK/rename f
  mkdir -p "$d"
  for f in placemat-app_1.2.3_amd64.deb placemat-app_1.2.3_x86_64.AppImage placemat-app_1.2.3_x64-setup.exe \
    THIRD-PARTY-NOTICES.html; do
    printf '%s' "$f" >"$d/$f"
  done
  rename_outputs "$d" || fail "rename_outputs failed"
  [[ $(find "$d" -type f -printf '%f\n' | LC_ALL=C sort | tr '\n' ' ') == \
    "THIRD-PARTY-NOTICES.html placemat_1.2.3_amd64.deb placemat_1.2.3_x64-setup.exe placemat_1.2.3_x86_64.AppImage " ]] ||
    fail "renamed: $(find "$d" -type f -printf '%f ')"
  [[ $(cat "$d/placemat_1.2.3_amd64.deb") == placemat-app_1.2.3_amd64.deb ]] || fail "the .deb lost its content"
  rename_outputs "$d" || fail "a second run with nothing to rename failed"
}

test_rename_outputs_refuses_to_overwrite() {
  local d=$WORK/rename-clash msg
  mkdir -p "$d"
  printf new >"$d/placemat-app_1.2.3_amd64.deb"
  printf old >"$d/placemat_1.2.3_amd64.deb"
  if msg=$(rename_outputs "$d" 2>&1); then fail "an existing public name was overwritten"; fi
  [[ $msg == *"refusing to overwrite $d/placemat_1.2.3_amd64.deb"* ]] || fail "clash message: $msg"
  [[ $(cat "$d/placemat_1.2.3_amd64.deb") == old && $(cat "$d/placemat-app_1.2.3_amd64.deb") == new ]] ||
    fail "a refused rename changed a file"
}

test_prepare_out_dir_clears_both_spellings_of_an_earlier_package() {
  local root=$WORK/prep out=$WORK/prep/target/dist f
  mkdir -p "$out"
  for f in placemat-app_1.0.0_amd64.deb placemat-app_1.0.0_x86_64.AppImage placemat-app_1.0.0_x64-setup.exe \
    placemat_1.0.0_amd64.deb placemat_1.0.0_x86_64.AppImage placemat_1.0.0_x64-setup.exe keep.txt; do
    : >"$out/$f"
  done
  prepare_out_dir "$root" "$out" || fail "prepare_out_dir failed"
  [[ $(find "$out" -type f -printf '%f ') == "keep.txt " ]] || fail "left behind: $(find "$out" -type f -printf '%f ')"
}

for t in $(declare -F | awk '{print $3}' | grep '^test_'); do "$t"; done
if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "package-linux-test: ok"
