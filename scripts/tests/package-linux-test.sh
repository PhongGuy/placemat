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

# fake_cargo <path>: a cargo stand-in for package_app. Its packager call records its arguments
# and environment under $FAKE_DIR and prints $FAKE_PACKAGER_OUTPUT; every other call does nothing.
fake_cargo() {
  cat >"$1" <<'SH'
#!/usr/bin/env bash
if [[ ${1:-} == packager ]]; then
  echo "$*" >"$FAKE_DIR/args"
  env >"$FAKE_DIR/env"
  [[ -z ${FAKE_PACKAGER_OUTPUT:-} ]] || echo "$FAKE_PACKAGER_OUTPUT" >&2
  exit "${FAKE_PACKAGER_EXIT:-0}"
fi
SH
  chmod +x "$1"
}

# seeded_runtime <dir>: seed a stand-in runtime for this machine from a local manifest into
# <dir>/cache, without the network, and print the sha256 its manifest row pins.
seeded_runtime() {
  local d=$1 sum
  mkdir -p "$d"
  printf 'pinned runtime bytes' >"$d/upstream-runtime"
  sum=$(sha256sum "$d/upstream-runtime" | cut -d' ' -f1)
  echo "$(uname -m) runtime-$(uname -m) $sum file://$d/upstream-runtime" >"$d/manifest"
  XDG_CACHE_HOME=$d/cache seed_tools "$d/manifest" "$(uname -m)" >&2 || return 1
  echo "$sum"
}

test_the_manifest_pins_both_runtimes_by_hash() {
  local manifest
  manifest=$(dirname "${BASH_SOURCE[0]}")/../appimage-tools.txt
  grep -qxF "x86_64 runtime-x86_64 617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46 https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64" "$manifest" ||
    fail "no pinned x86_64 runtime row"
  grep -qxF "aarch64 runtime-aarch64 9a72a744d221576c9347ec074243acc5c3c7568896b12714e0e82e9f0bf47900 https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-aarch64" "$manifest" ||
    fail "no pinned aarch64 runtime row"
}

test_seed_tools_refuses_a_runtime_that_changed_upstream() {
  local d=$WORK/seed-moved msg
  mkdir -p "$d"
  printf 'moved' >"$d/upstream-runtime"
  echo "$(uname -m) runtime-$(uname -m) $(printf 'pinned' | sha256sum | cut -d' ' -f1) file://$d/upstream-runtime" >"$d/manifest"
  if msg=$(XDG_CACHE_HOME=$d/cache seed_tools "$d/manifest" "$(uname -m)" 2>&1); then fail "a changed runtime was seeded"; fi
  [[ $msg == *"sha256 mismatch for runtime-$(uname -m)"* ]] || fail "moved-runtime message: $msg"
  [[ ! -e $d/cache/.cargo-packager/AppImage/runtime-$(uname -m) ]] || fail "a changed runtime reached the tools folder"
}

test_package_app_hands_the_pinned_runtime_to_the_appimage_step() {
  local d=$WORK/pkg-env sum file
  sum=$(seeded_runtime "$d") || fail "seeding failed"
  fake_cargo "$d/cargo"
  FAKE_DIR=$d PACKAGE_LINUX_CARGO=$d/cargo XDG_CACHE_HOME=$d/cache package_app "$d/out" >/dev/null ||
    fail "package_app failed with a seeded runtime"
  file=$(sed -n 's/^LDAI_RUNTIME_FILE=//p' "$d/env")
  [[ $file == /* ]] || fail "LDAI_RUNTIME_FILE is not absolute: '$file'"
  [[ -f $file ]] || fail "LDAI_RUNTIME_FILE names no file: '$file'"
  [[ $(sha256sum "$file" 2>/dev/null | cut -d' ' -f1) == "$sum" ]] || fail "LDAI_RUNTIME_FILE does not hash to its manifest row"
  grep -qxF 'LDAI_NO_APPSTREAM=1' "$d/env" || fail "LDAI_NO_APPSTREAM=1 not set"
  grep -qxF 'NO_STRIP=1' "$d/env" || fail "NO_STRIP=1 lost"
}

test_package_app_stops_before_packaging_without_the_runtime() {
  local d=$WORK/pkg-missing msg
  mkdir -p "$d"
  fake_cargo "$d/cargo"
  if msg=$(FAKE_DIR=$d PACKAGE_LINUX_CARGO=$d/cargo XDG_CACHE_HOME=$d/cache package_app "$d/out" 2>&1); then
    fail "packaged without a pinned runtime"
  fi
  [[ $msg == *"pinned AppImage runtime is missing: $d/cache/.cargo-packager/AppImage/runtime-$(uname -m)"* ]] ||
    fail "missing-runtime message: $msg"
  [[ ! -e $d/args ]] || fail "the packager ran without a pinned runtime"
}

test_package_app_refuses_a_relative_runtime_path() {
  local d=$WORK/pkg-relative msg
  seeded_runtime "$d" >/dev/null || fail "seeding failed"
  fake_cargo "$d/cargo"
  if msg=$(cd "$d" && FAKE_DIR=$d PACKAGE_LINUX_CARGO=$d/cargo XDG_CACHE_HOME=cache package_app "$d/out" 2>&1); then
    fail "packaged with a relative runtime path"
  fi
  [[ $msg == *"pinned AppImage runtime path is not absolute: cache/"* ]] || fail "relative-path message: $msg"
  [[ ! -e $d/args ]] || fail "the packager ran with a relative runtime path"
}

test_package_app_fails_when_the_log_shows_a_runtime_download() {
  local d=$WORK/pkg-download msg
  seeded_runtime "$d" >/dev/null || fail "seeding failed"
  fake_cargo "$d/cargo"
  if msg=$(FAKE_DIR=$d PACKAGE_LINUX_CARGO=$d/cargo XDG_CACHE_HOME=$d/cache \
    FAKE_PACKAGER_OUTPUT='[appimage/stderr] Downloading runtime file from https://example.invalid/runtime' \
    package_app "$d/out" 2>&1); then
    fail "a build that downloaded a runtime was accepted"
  fi
  [[ $msg == *"[appimage/stderr] Downloading runtime file from"* ]] || fail "the packager's output was hidden: $msg"
  [[ $msg == *"package-linux: the AppImage step downloaded a runtime"* ]] || fail "download message: $msg"
}

test_package_app_shows_the_packager_output_and_keeps_its_failure() {
  local d=$WORK/pkg-output msg
  seeded_runtime "$d" >/dev/null || fail "seeding failed"
  fake_cargo "$d/cargo"
  msg=$(FAKE_DIR=$d PACKAGE_LINUX_CARGO=$d/cargo XDG_CACHE_HOME=$d/cache FAKE_PACKAGER_OUTPUT='a packager line' \
    package_app "$d/out" 2>&1) || fail "a clean log was refused"
  [[ $msg == *"a packager line"* ]] || fail "the packager's output was hidden: $msg"
  # The plugin's own lines are only logged at cargo-packager's debug level.
  [[ " $(cat "$d/args") " == *" -v "* ]] || fail "the packager ran without -v: $(cat "$d/args")"
  if FAKE_DIR=$d PACKAGE_LINUX_CARGO=$d/cargo XDG_CACHE_HOME=$d/cache FAKE_PACKAGER_EXIT=3 \
    package_app "$d/out" >/dev/null 2>&1; then
    fail "a failed packager run was accepted"
  fi
}

test_package_app_leaves_other_formats_without_a_runtime() {
  local d=$WORK/pkg-other
  mkdir -p "$d"
  fake_cargo "$d/cargo"
  FAKE_DIR=$d PACKAGE_LINUX_CARGO=$d/cargo XDG_CACHE_HOME=$d/cache package_app "$d/out" nsis >/dev/null ||
    fail "a format without an AppImage needed the runtime"
  if grep -q '^LDAI_' "$d/env"; then fail "runtime settings leaked into another format"; fi
  [[ " $(cat "$d/args") " != *" -v "* ]] || fail "another format ran with -v"
}

# The section table of the pinned x86_64 runtime as `readelf -SW` prints it, cut to the rows
# around the one the parser must find.
READELF_SECTIONS='There are 30 section headers, starting at offset 0xe6278:

Section Headers:
  [Nr] Name              Type            Address          Off    Size   ES Flg Lk Inf Al
  [ 0]                   NULL            0000000000000000 000000 000000 00      0   0  0
  [ 1] .appimage         PROGBITS        0000000000000400 000400 000003 00   A  0   0 1024
  [21] .data             PROGBITS        00000000000e2000 0e2000 001900 00  WA  0   0 32
  [22] .digest_md5       PROGBITS        00000000000e3900 0e3900 000010 00  WA  0   0  1
  [23] .upd_info         PROGBITS        00000000000e3910 0e3910 000400 00  WA  0   0  1
  [29] .shstrtab         STRTAB          0000000000000000 0e6164 000114 00      0   0  1
Key to Flags:
  W (write), A (alloc), X (execute), M (merge), S (strings), I (info),'

test_digest_section_range_reads_the_file_offset_and_size() {
  local msg
  [[ $(digest_section_range <<<"$READELF_SECTIONS") == "932096 16" ]] ||
    fail "range: $(digest_section_range <<<"$READELF_SECTIONS" 2>&1)"
  if msg=$(grep -v digest_md5 <<<"$READELF_SECTIONS" | digest_section_range 2>&1); then
    fail "a table without .digest_md5 gave a range: $msg"
  fi
  [[ $msg == *"no .digest_md5 section"* ]] || fail "no-section message: $msg"
}

# runtime_fixture <dir>: a 4096-byte stand-in runtime <dir>/pin whose bytes 1000..1015 play the
# digest section, and <dir>/image, which is the pin with a digest written there plus a payload.
runtime_fixture() {
  local d=$1
  mkdir -p "$d"
  head -c 4096 /dev/zero | tr '\0' 'r' >"$d/pin"
  cp "$d/pin" "$d/image"
  printf '0123456789abcdef' | dd of="$d/image" bs=1 seek=1000 conv=notrunc status=none
  printf 'hsqs payload' >>"$d/image"
}

test_runtime_bytes_ok_allows_a_difference_only_inside_the_digest_section() {
  local d=$WORK/rt-ok
  runtime_fixture "$d"
  runtime_bytes_ok "$d/image" "$d/pin" 4096 1000 16 || fail "an image that differs only in its digest was refused"
}

test_runtime_bytes_ok_names_the_first_differing_byte_outside_the_section() {
  local d=$WORK/rt-bad msg at
  # One byte before the section, its last byte's neighbour, and an early byte with equal blocks after it.
  for at in 999 1016 10; do
    runtime_fixture "$d"
    printf 'X' | dd of="$d/image" bs=1 seek="$at" conv=notrunc status=none
    if msg=$(runtime_bytes_ok "$d/image" "$d/pin" 4096 1000 16 2>&1); then fail "a changed byte at $at was accepted"; fi
    [[ $msg == *"differs from the pinned runtime at byte $at"* ]] || fail "message for byte $at: $msg"
  done
}

test_runtime_bytes_ok_accepts_an_image_equal_to_the_pin() {
  local d=$WORK/rt-same
  runtime_fixture "$d"
  cp "$d/pin" "$d/image"
  runtime_bytes_ok "$d/image" "$d/pin" 4096 1000 16 || fail "an image equal to the pin was refused"
}

test_runtime_bytes_ok_sees_an_early_difference_in_a_large_runtime() {
  local d=$WORK/rt-large msg
  mkdir -p "$d"
  head -c 1000000 /dev/zero >"$d/pin"
  cp "$d/pin" "$d/image"
  printf 'X' | dd of="$d/image" bs=1 seek=10 conv=notrunc status=none
  if msg=$(runtime_bytes_ok "$d/image" "$d/pin" 1000000 932096 16 2>&1); then fail "an early changed byte was accepted"; fi
  [[ $msg == *"at byte 10"* ]] || fail "large-runtime message: $msg"
}

test_runtime_bytes_ok_refuses_a_wrong_offset() {
  local d=$WORK/rt-offset msg
  runtime_fixture "$d"
  if msg=$(runtime_bytes_ok "$d/image" "$d/pin" 4000 1000 16 2>&1); then fail "an offset short of the pin was accepted"; fi
  [[ $msg == *"payload starts at 4000, the pinned runtime is 4096 bytes"* ]] || fail "offset message: $msg"
  if runtime_bytes_ok "$d/image" "$d/pin" 4100 1000 16 2>/dev/null; then fail "an offset past the pin was accepted"; fi
  if runtime_bytes_ok "$d/image" "$d/pin" "" 1000 16 2>/dev/null; then fail "an empty offset was accepted"; fi
}

test_runtime_bytes_ok_refuses_an_image_shorter_than_the_runtime() {
  local d=$WORK/rt-short
  runtime_fixture "$d"
  head -c 2000 "$d/pin" >"$d/image"
  if runtime_bytes_ok "$d/image" "$d/pin" 4096 1000 16 2>/dev/null; then fail "a truncated image was accepted"; fi
}

test_verify_checks_the_runtime_after_the_image_runs() {
  local sh
  sh=$(dirname "${BASH_SOURCE[0]}")/../package-linux.sh
  grep -qE '^    appimage_runtime_ok "\$appimage" "\$runtime" \|\| exit 1$' "$sh" ||
    fail "verify_packages does not check the AppImage's runtime"
}

test_the_manifest_no_longer_pins_an_apprun() {
  local manifest
  manifest=$(dirname "${BASH_SOURCE[0]}")/../appimage-tools.txt
  if grep -qiE 'AppRun|apprun-old' "$manifest"; then fail "the manifest still names an AppRun: $(grep -iE 'AppRun|apprun-old' "$manifest")"; fi
  [[ $(grep -cvE '^(#|$)' "$manifest") == 6 ]] || fail "want three pinned tools per architecture: $(grep -cvE '^(#|$)' "$manifest") rows"
}

test_seed_apprun_installs_the_script_under_the_packager_s_name() {
  local d=$WORK/apprun-seed dest msg
  dest=$d/cache/.cargo-packager/AppImage/AppRun-$(uname -m)
  mkdir -p "$d/cache/.cargo-packager/AppImage"
  printf '#!/bin/sh\necho ours\n' >"$d/AppRun"
  chmod 644 "$d/AppRun"
  # An earlier build's pinned binary, with the mode seed_tools gave it.
  printf 'apprun-old' >"$dest"
  chmod 764 "$dest"
  XDG_CACHE_HOME=$d/cache seed_apprun "$d/AppRun" "$(uname -m)" || fail "seed_apprun failed"
  cmp -s "$d/AppRun" "$dest" || fail "the earlier AppRun was not replaced by the script"
  [[ $(stat -c %a "$dest") == 755 ]] || fail "seeded AppRun has mode $(stat -c %a "$dest"), want 755"
  rm -rf "$d/cache"
  XDG_CACHE_HOME=$d/cache seed_apprun "$d/AppRun" "$(uname -m)" || fail "seed_apprun failed without a tools folder"
  [[ -f $dest ]] || fail "seed_apprun did not make the tools folder"
  rm -f "$dest"
  if msg=$(XDG_CACHE_HOME=$d/cache seed_apprun "$d/no-such-script" "$(uname -m)" 2>&1); then fail "a missing script was seeded"; fi
  [[ $msg == *"no AppRun script at $d/no-such-script"* ]] || fail "missing-script message: $msg"
  [[ ! -e $dest ]] || fail "a missing script left an AppRun behind"
}

test_seed_tools_then_seed_apprun_leaves_ours_in_place() {
  local d=$WORK/apprun-order dest
  seeded_runtime "$d" >/dev/null || fail "seeding failed"
  dest=$d/cache/.cargo-packager/AppImage/AppRun-$(uname -m)
  printf '#!/bin/sh\n' >"$d/AppRun"
  XDG_CACHE_HOME=$d/cache seed_apprun "$d/AppRun" "$(uname -m)" || fail "seed_apprun failed"
  XDG_CACHE_HOME=$d/cache seed_tools "$d/manifest" "$(uname -m)" || fail "a second seed_tools failed"
  cmp -s "$d/AppRun" "$dest" || fail "seed_tools disturbed the seeded AppRun"
}

test_main_seeds_the_apprun_after_the_tools_and_before_packaging() {
  local sh tools apprun package
  sh=$(dirname "${BASH_SOURCE[0]}")/../package-linux.sh
  tools=$(grep -n '^  seed_tools "\$root/scripts/appimage-tools.txt" "\$(uname -m)"$' "$sh" | cut -d: -f1 || true)
  apprun=$(grep -n '^  seed_apprun "\$root/scripts/AppRun" "\$(uname -m)"$' "$sh" | cut -d: -f1 || true)
  package=$(grep -n '^  package_app "\$out"$' "$sh" | cut -d: -f1 || true)
  [[ -n $tools && -n $apprun && -n $package && $tools -lt $apprun && $apprun -lt $package ]] ||
    fail "main does not seed the tools, then the AppRun, then package (lines '$tools' '$apprun' '$package')"
}

test_apprun_ok_needs_the_script_s_bytes_and_mode_755() {
  local d=$WORK/apprun-ok msg
  mkdir -p "$d/root"
  printf '#!/bin/sh\necho ours\n' >"$d/script"
  if msg=$(apprun_ok "$d/root" "$d/script" 2>&1); then fail "a tree without AppRun accepted"; fi
  [[ $msg == *"lacks a regular AppRun"* ]] || fail "missing-AppRun message: $msg"
  install -m 755 "$d/script" "$d/root/AppRun"
  apprun_ok "$d/root" "$d/script" || fail "the script at mode 755 refused"
  chmod 764 "$d/root/AppRun"
  if msg=$(apprun_ok "$d/root" "$d/script" 2>&1); then fail "mode 764 accepted"; fi
  [[ $msg == *"AppRun has mode 764, want 755"* ]] || fail "mode message: $msg"
  chmod 755 "$d/root/AppRun"
  printf 'apprun-old' >"$d/root/AppRun"
  if msg=$(apprun_ok "$d/root" "$d/script" 2>&1); then fail "another AppRun accepted"; fi
  [[ $msg == *"AppRun differs from $d/script"* ]] || fail "bytes message: $msg"
  rm "$d/root/AppRun"
  ln -s ../script "$d/root/AppRun"
  if apprun_ok "$d/root" "$d/script" 2>/dev/null; then fail "a link in place of AppRun accepted"; fi
}

test_unresolved_sonames_looks_in_the_image_then_on_the_system() {
  local d=$WORK/sonames known
  mkdir -p "$d/lib"
  : >"$d/lib/libxkbcommon.so.0"
  # Lines as `ldconfig -p` prints them, a tab first.
  known=$(printf '4 libs found in cache\n\tlibxcb.so.1 (libc6,x86-64) => /usr/lib/libxcb.so.1\n\tlibstdc++.so.6 (libc6,x86-64) => /usr/lib/libstdc++.so.6\n\tlibvulkan.so.10 (libc6,x86-64) => /usr/lib/libvulkan.so.10\n')
  [[ -z $(unresolved_sonames "libxkbcommon.so.0 libxcb.so.1 libstdc++.so.6" "$d/lib" "$known") ]] ||
    fail "resolved names reported: $(unresolved_sonames "libxkbcommon.so.0 libxcb.so.1 libstdc++.so.6" "$d/lib" "$known")"
  # A longer version, a name that only appears as a path, and a name nobody has.
  [[ $(unresolved_sonames "libvulkan.so.1 libxcb.so libfoo.so.3 libxcb.so.1" "$d/lib" "$known" | paste -sd' ') == "libvulkan.so.1 libxcb.so libfoo.so.3" ]] ||
    fail "unresolved: $(unresolved_sonames "libvulkan.so.1 libxcb.so libfoo.so.3 libxcb.so.1" "$d/lib" "$known" | paste -sd' ')"
  [[ -z $(unresolved_sonames "" "$d/lib" "$known") ]] || fail "an empty list reported a name"
}

# fake_image <dir>: <dir>/Placemat.AppImage, a script that is the command line when called
# under the name placemat and the app otherwise, as the image is, and <dir>/bare/placemat, the
# unpacked command line. Each image call logs its TMPDIR and extract setting to <dir>/log.
# FAKE_IMAGE_BREAK=name|bytes|status|cwd breaks one promise of the image.
fake_image() {
  local d=$1
  mkdir -p "$d/bare" "$d/boards"
  printf 'board bytes' >"$d/boards/a.board"
  cat >"$d/bare/placemat" <<'SH'
#!/usr/bin/env bash
[[ ${1:-} == --version ]] && { echo "placemat 1.2.3"; exit 0; }
[[ ${1:-} == export && ${2:-} != -* && -f ${2:-} ]] || { echo "placemat: refused" >&2; exit 2; }
printf '<svg>%s</svg>' "$(cat "$2")"
SH
  cat >"$d/Placemat.AppImage" <<'SH'
#!/usr/bin/env bash
here=$(dirname "$(realpath "$0")")
echo "${TMPDIR:-unset} ${APPIMAGE_EXTRACT_AND_RUN:-unset} ${DISPLAY:-unset}" >>"$here/log"
name=${0##*/}
[[ ${FAKE_IMAGE_BREAK:-} != name ]] || name=Placemat.AppImage
if [[ $name != placemat ]]; then echo "placemat-app 1.2.3"; exit 0; fi
[[ ${FAKE_IMAGE_BREAK:-} != cwd ]] || cd /
if [[ ${FAKE_IMAGE_BREAK:-} == status && ${2:-} == -* ]]; then exit 1; fi
"$here/bare/placemat" "$@" || exit $?
[[ ${FAKE_IMAGE_BREAK:-} != bytes || ${1:-} != export ]] || printf 'x'
SH
  chmod +x "$d/bare/placemat" "$d/Placemat.AppImage"
}

test_appimage_cli_ok_accepts_an_image_that_is_the_command_line_by_name() {
  local d=$WORK/cli-link
  fake_image "$d"
  DISPLAY=:0 appimage_cli_ok "$d/Placemat.AppImage" 1.2.3 "$d/bare/placemat" "$d/boards/a.board" "$d/scratch" ||
    fail "a working image was refused"
  [[ $(wc -l <"$d/log") == 4 ]] || fail "want four image runs, got: $(cat "$d/log")"
  [[ $(sort -u "$d/log") == "$d/scratch/tmp 1 unset" ]] ||
    fail "a run lacked the scratch TMPDIR, extract-and-run, or kept the display: $(sort -u "$d/log")"
  [[ $(readlink "$d/scratch/bin/placemat") == "$d/Placemat.AppImage" ]] || fail "the link is not named placemat or misses the image"
}

test_appimage_cli_ok_names_each_broken_promise() {
  local d=$WORK/cli-broken msg kind want
  fake_image "$d"
  for kind in name bytes status cwd; do
    case $kind in
      name) want="--version printed 'placemat-app 1.2.3', want 'placemat 1.2.3'" ;;
      bytes) want="export through the placemat link differs" ;;
      status) want="a refused line through the placemat link exited 1, want 2" ;;
      cwd) want="a relative board path through the placemat link failed" ;;
    esac
    rm -rf "$d/scratch"
    if msg=$(FAKE_IMAGE_BREAK=$kind appimage_cli_ok "$d/Placemat.AppImage" 1.2.3 "$d/bare/placemat" "$d/boards/a.board" "$d/scratch" 2>&1); then
      fail "an image with a broken $kind was accepted"
    fi
    [[ $msg == *"$want"* ]] || fail "message for a broken $kind: $msg"
  done
  rm -rf "$d/scratch"
  if appimage_cli_ok "$d/Placemat.AppImage" 1.2.4 "$d/bare/placemat" "$d/boards/a.board" "$d/scratch" 2>/dev/null; then
    fail "the wrong version was accepted"
  fi
}

test_verify_runs_the_appimage_checks_with_a_scratch_temp_dir() {
  local sh
  sh=$(dirname "${BASH_SOURCE[0]}")/../package-linux.sh
  grep -qF 'expect_version placemat-app "$version" env APPIMAGE_EXTRACT_AND_RUN=1 "TMPDIR=$work/tmp" "$appimage" || exit 1' "$sh" ||
    fail "the image's own-name run has no scratch TMPDIR"
  grep -qF 'apprun_ok "$root" "$repo/scripts/AppRun" || exit 1' "$sh" || fail "verify_packages does not check the image's AppRun"
  grep -qF 'appimage_cli_ok "$appimage" "$version" "$root/usr/bin/placemat"' "$sh" ||
    fail "verify_packages does not run the command line through a link"
  grep -qF 'unresolved_sonames "$sonames" "$root/usr/lib"' "$sh" || fail "verify_packages does not resolve the app's libraries"
  if grep -qF 'AppRun starts whatever' "$sh"; then fail "the comment still describes the old AppRun"; fi
  [[ -f $(dirname "${BASH_SOURCE[0]}")/../../crates/placemat-core/tests/fixtures/export/shapes.board ]] ||
    fail "the board verify_packages exports is gone"
}

for t in $(declare -F | awk '{print $3}' | grep '^test_'); do "$t"; done
if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "package-linux-test: ok"
