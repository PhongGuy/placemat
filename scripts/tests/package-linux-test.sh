#!/usr/bin/env bash
# Tests for the helper functions in scripts/package-linux.sh.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/../package-linux.sh"

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
FAILS=0
fail() { echo "FAIL: $*" >&2; FAILS=$((FAILS + 1)); }

test_deb_layout_names_each_missing_file() {
  local data=$WORK/data f
  for f in usr/bin/placemat usr/share/applications/placemat.desktop usr/lib/placemat/Inter-OFL.txt \
    usr/lib/placemat/Lucide-ISC.txt usr/lib/placemat/PlacematHand-OFL.txt \
    usr/lib/placemat/THIRD-PARTY-NOTICES.html; do
    mkdir -p "$data/$(dirname "$f")" && : >"$data/$f"
  done
  [[ -z $(deb_layout_missing "$data") ]] || fail "complete layout reported: $(deb_layout_missing "$data")"
  rm "$data/usr/lib/placemat/THIRD-PARTY-NOTICES.html"
  [[ $(deb_layout_missing "$data") == usr/lib/placemat/THIRD-PARTY-NOTICES.html ]] || fail "missing notices not named"
}

test_deb_layout_needs_the_hand_font_licence() {
  local data=$WORK/data-hand f
  for f in usr/bin/placemat usr/share/applications/placemat.desktop usr/lib/placemat/Inter-OFL.txt \
    usr/lib/placemat/Lucide-ISC.txt usr/lib/placemat/PlacematHand-OFL.txt \
    usr/lib/placemat/THIRD-PARTY-NOTICES.html; do
    mkdir -p "$data/$(dirname "$f")" && : >"$data/$f"
  done
  [[ -z $(deb_layout_missing "$data") ]] || fail "complete layout reported: $(deb_layout_missing "$data")"
  rm "$data/usr/lib/placemat/PlacematHand-OFL.txt"
  [[ $(deb_layout_missing "$data") == usr/lib/placemat/PlacematHand-OFL.txt ]] || fail "missing hand font licence not named"
}

test_desktop_entry_needs_the_window_class_and_icon() {
  printf '[Desktop Entry]\nIcon=placemat\nStartupWMClass=placemat\n' >"$WORK/ok.desktop"
  desktop_entry_ok "$WORK/ok.desktop" placemat || fail "complete entry refused"
  printf '[Desktop Entry]\nIcon=placemat\n' >"$WORK/bad.desktop"
  if desktop_entry_ok "$WORK/bad.desktop" placemat 2>/dev/null; then fail "entry without StartupWMClass accepted"; fi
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
