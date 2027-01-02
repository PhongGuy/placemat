#!/usr/bin/env bash
# Tests for scripts/install.sh, run against a temporary data home with cargo skipped or faked.
set -euo pipefail
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
INSTALL_SH=$ROOT/scripts/install.sh

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
FAILS=0
fail() { echo "FAIL: $*" >&2; FAILS=$((FAILS + 1)); }

SIZES=(16 24 32 48 64 128 256 512)

# Run install.sh ACTION in a fresh case directory DIR with cargo skipped, the data home in
# DIR/data and PREFIX (relative to DIR) as the install root; output goes to DIR/out.
run_in() {
  local dir=$1 action=$2 prefix=$3
  mkdir -p "$dir"
  (cd "$dir" && env -u PREFIX PLACEMAT_INSTALL_SKIP_CARGO=1 XDG_DATA_HOME="$dir/data" \
    PLACEMAT_PREFIX="$prefix" bash "$INSTALL_SH" "$action" >"$dir/out" 2>&1 </dev/null)
}

entry() { cat "$1/data/applications/placemat-app.desktop"; }
has_line() { grep -qxF -- "$2" <(entry "$1"); }

# The validator is optional on the host; when present the entry must pass it silently.
validate() {
  local file=$1/data/applications/placemat-app.desktop got
  command -v desktop-file-validate >/dev/null || return 0
  got=$(desktop-file-validate "$file" 2>&1) || { fail "desktop-file-validate: $got"; return; }
  [[ -z $got ]] || fail "desktop-file-validate warned: $got"
}

test_install_writes_the_entry() {
  local d=$WORK/entry line
  run_in "$d" install prefix || { fail "install failed: $(cat "$d/out")"; return; }
  for line in "[Desktop Entry]" "Type=Application" "Name=Placemat" \
    "Comment=A repo-native whiteboard, diagram and notes app" "Exec=\"$d/prefix/bin/placemat-app\"" \
    "Icon=placemat-app" "StartupWMClass=placemat-app" "Terminal=false" "Categories=Office;"; do
    has_line "$d" "$line" || fail "entry lacks $line: $(entry "$d")"
  done
  validate "$d"
}

test_install_copies_each_hicolor_icon() {
  local d=$WORK/icons n
  run_in "$d" install prefix || { fail "install failed: $(cat "$d/out")"; return; }
  for n in "${SIZES[@]}"; do
    cmp -s "$ROOT/assets/icon/generated/png/${n}x$n.png" "$d/data/icons/hicolor/${n}x$n/apps/placemat-app.png" ||
      fail "icon ${n}x$n missing or different"
  done
  [[ ! -e $d/data/icons/hicolor/1024x1024 ]] || fail "hicolor has no 1024 directory"
}

test_exec_quotes_spaces_quotes_and_percent() {
  local d=$WORK/quoting
  run_in "$d" install 'my "odd" $dir 100%' || { fail "install failed: $(cat "$d/out")"; return; }
  # Inside the quoted Exec value " and $ take a backslash, which the string escape doubles.
  has_line "$d" "Exec=\"$d/my \\\\\"odd\\\\\" \\\\\$dir 100%%/bin/placemat-app\"" ||
    fail "Exec not quoted: $(grep '^Exec=' <(entry "$d"))"
  validate "$d"
}

test_uninstall_removes_the_entry_and_icons() {
  local d=$WORK/uninstall n
  run_in "$d" install prefix || { fail "install failed: $(cat "$d/out")"; return; }
  run_in "$d" uninstall prefix || { fail "uninstall failed: $(cat "$d/out")"; return; }
  [[ ! -e $d/data/applications/placemat-app.desktop ]] || fail "entry kept"
  for n in "${SIZES[@]}"; do
    [[ ! -e $d/data/icons/hicolor/${n}x$n/apps/placemat-app.png ]] || fail "icon ${n}x$n kept"
  done
  grep -q 'Uninstalled placemat' "$d/out" || fail "no uninstall message: $(cat "$d/out")"
}

test_uninstall_without_an_install_succeeds() {
  run_in "$WORK/fresh" uninstall prefix || fail "uninstall of nothing failed: $(cat "$WORK/fresh/out")"
}

test_bad_arguments_are_a_usage_error() {
  local args code
  for args in "" "frobnicate" "install extra"; do
    code=0
    # shellcheck disable=SC2086 # each case is split into its words on purpose
    PLACEMAT_INSTALL_SKIP_CARGO=1 XDG_DATA_HOME=$WORK/bad bash "$INSTALL_SH" $args >/dev/null 2>"$WORK/bad.err" </dev/null || code=$?
    [[ $code == 2 ]] || fail "args '$args' exited $code, want 2"
    grep -q usage "$WORK/bad.err" || fail "args '$args' printed no usage"
  done
  [[ ! -e $WORK/bad ]] || fail "a usage error touched the data home"
}

# The fake cargo keeps cargo's install records by name, version and source path, so the tests
# below can start from what an earlier install left; see its header for the state it keeps.
command cp -f "$ROOT/scripts/tests/fake-cargo.sh" "$WORK/fake-cargo"
chmod +x "$WORK/fake-cargo"
APP=$ROOT/crates/placemat-app
CLI=$ROOT/crates/placemat-cli

# Run install.sh ACTION in DIR against the fake cargo, with DIR/state as its state, DIR/cargo.log
# as its log, DIR/p as the install root and any further arguments as environment; output goes to
# DIR/out.
fake_run() {
  local d=$1 action=$2
  shift 2
  mkdir -p "$d/state"
  (cd "$d" && env "$@" CARGO="$WORK/fake-cargo" FAKE_LOG="$d/cargo.log" FAKE_STATE="$d/state" \
    PLACEMAT_PREFIX=p XDG_DATA_HOME="$d/data" bash "$INSTALL_SH" "$action" >"$d/out" 2>&1 </dev/null)
}

# seed DIR NAME VERSION PATH BIN: an install record cargo already holds, and its binary.
seed() {
  mkdir -p "$1/state" "$1/p/bin"
  echo "$2|$3|$4|$5" >>"$1/state/records"
  echo "$2 $3" >"$1/p/bin/$5"
}
# The single-binary install: the app package at 0.2.0 owning `placemat`.
seed_0_2_0() { seed "$1" placemat-app 0.2.0 "${2:-$APP}" placemat; }
recs() { LC_ALL=C sort "$1/state/records" 2>/dev/null || true; }
# The records a finished install of VERSION from this checkout leaves.
both_at() { printf '%s\n%s' "placemat-app|$1|$APP|placemat-app" "placemat-cli|$1|$CLI|placemat"; }
replacing_line() { echo "Replacing $1/p/bin/placemat, left by an earlier make install of Placemat."; }

# An upgrade must end with one record per package, the forced step on the command line only,
# the line that says what was replaced, and the launcher entry moved to the new name.
check_upgrade() {
  local d=$1 version=$2
  [[ $(recs "$d") == "$(both_at "$version")" ]] || fail "$d records: $(recs "$d")"
  [[ $(cat "$d/p/bin/placemat") == "placemat-cli $version" ]] || fail "$d: placemat is not the command line"
  [[ $(sort -u "$d/state/trim") == $'placemat-app object\nplacemat-cli object' ]] ||
    fail "$d: built with the folders of this machine: $(cat "$d/state/trim")"
  [[ $(grep -c -- --force "$d/cargo.log") == 1 ]] || fail "$d: --force count: $(cat "$d/cargo.log")"
  grep -qxF "jobs=4 install --locked --force --root $d/p --path $CLI" "$d/cargo.log" ||
    fail "$d: the command line was not forced: $(cat "$d/cargo.log")"
  grep -qxF "$(replacing_line "$d")" "$d/out" || fail "$d: replacement not reported: $(cat "$d/out")"
  [[ -f $d/data/applications/placemat-app.desktop ]] || fail "$d: no new entry"
  [[ ! -e $d/data/applications/placemat.desktop ]] || fail "$d: the old entry is still there"
}

test_install_runs_cargo_install_into_the_prefix() {
  local d=$WORK/cargo
  fake_run "$d" install JOBS=3 || fail "install with fake cargo failed: $(cat "$d/out")"
  # Between the two installs cargo is asked who owns `placemat`: a reinstall of the app keeps
  # the one it built before the split, and that would block the command line's name.
  [[ $(cat "$d/cargo.log") == "jobs=3 install --locked --root $d/p --path $APP
jobs= install --list --root $d/p
jobs=3 install --locked --root $d/p --path $CLI" ]] || fail "cargo install calls: $(cat "$d/cargo.log")"
}

test_fresh_install_needs_no_force() {
  local d=$WORK/fresh-install
  fake_run "$d" install || { fail "fresh install failed: $(cat "$d/out")"; return; }
  ! grep -q -- --force "$d/cargo.log" || fail "a fresh install forced: $(cat "$d/cargo.log")"
  ! grep -q Replacing "$d/out" || fail "a fresh install reported a replacement: $(cat "$d/out")"
  [[ $(recs "$d") == "$(both_at 0.3.0)" ]] || fail "records: $(recs "$d")"
  grep -q "^Installed placemat in $d/p/bin, with a desktop entry at " "$d/out" || fail "message: $(cat "$d/out")"
}

test_upgrade_from_0_2_0_same_path() {
  local d=$WORK/up-same
  old_install "$d"
  seed_0_2_0 "$d"
  fake_run "$d" install FAKE_VERSION=0.2.0 || { fail "upgrade failed: $(cat "$d/out")"; return; }
  check_upgrade "$d" 0.2.0
}

test_upgrade_after_a_version_bump() {
  local d=$WORK/up-bump
  old_install "$d"
  seed_0_2_0 "$d"
  fake_run "$d" install || { fail "upgrade failed: $(cat "$d/out")"; return; }
  check_upgrade "$d" 0.3.0
}

test_upgrade_from_another_checkout() {
  local d=$WORK/up-path
  old_install "$d"
  seed "$d" placemat-app 0.3.0 /elsewhere/crates/placemat-app placemat
  fake_run "$d" install || { fail "upgrade failed: $(cat "$d/out")"; return; }
  check_upgrade "$d" 0.3.0
}

test_rerun_is_quiet() {
  local d=$WORK/rerun run
  for run in first second; do
    fake_run "$d" install || { fail "$run install failed: $(cat "$d/out")"; return; }
    ! grep -q Replacing "$d/out" || fail "$run install reported a replacement: $(cat "$d/out")"
  done
  ! grep -q -- --force "$d/cargo.log" || fail "a re-run forced: $(cat "$d/cargo.log")"
  [[ $(recs "$d") == "$(both_at 0.3.0)" ]] || fail "records after two installs: $(recs "$d")"
}

# refused DIR MESSAGE: the install stopped with exit 1 and MESSAGE before the command line was
# built, the `placemat` in the way is as it was, and the app and its entry are in place.
refused() {
  local d=$1 code=0
  fake_run "$d" install || code=$?
  [[ $code == 1 ]] || fail "$d: exit $code, want 1: $(cat "$d/out")"
  grep -qxF "$2" "$d/out" || fail "$d: message: $(cat "$d/out")"
  [[ $(cat "$d/p/bin/placemat") == mine ]] || fail "$d: the placemat in the way was touched"
  ! grep -q placemat-cli "$d/cargo.log" || fail "$d: the command line was built: $(cat "$d/cargo.log")"
  [[ -f $d/p/bin/placemat-app ]] || fail "$d: the app was not installed"
  has_line "$d" "Exec=\"$d/p/bin/placemat-app\"" || fail "$d: no entry for the installed app"
}

test_untracked_placemat_is_refused() {
  local d=$WORK/untracked
  mkdir -p "$d/p/bin"
  echo mine >"$d/p/bin/placemat"
  refused "$d" "$d/p/bin/placemat exists and was not installed by cargo; move it aside and run make install again."
}

test_placemat_of_another_package_is_refused() {
  local d=$WORK/other-package
  seed "$d" other 1.0.0 /src/other placemat
  echo mine >"$d/p/bin/placemat"
  refused "$d" "$d/p/bin/placemat belongs to cargo package \`other\`, not Placemat; uninstall it and run make install again."
  # A registry package that happens to carry the app's name did not come from a checkout either.
  d=$WORK/registry-package
  seed "$d" placemat-app 0.1.0 "" placemat
  echo mine >"$d/p/bin/placemat"
  refused "$d" "$d/p/bin/placemat belongs to cargo package \`placemat-app\`, not Placemat; uninstall it and run make install again."
}

test_failed_cli_build_keeps_old_placemat_and_new_entry() {
  local d=$WORK/cli-fail code=0
  seed_0_2_0 "$d"
  fake_run "$d" install FAKE_FAIL=placemat-cli || code=$?
  [[ $code != 0 ]] || fail "a failed command-line build was reported as success"
  [[ $(cat "$d/p/bin/placemat") == "placemat-app 0.2.0" ]] || fail "the old placemat is gone"
  has_line "$d" "Exec=\"$d/p/bin/placemat-app\"" || fail "no entry starting the app: $(cat "$d/out")"
  [[ -f $d/p/bin/placemat-app ]] || fail "the app was not installed"
}

test_failed_app_install_stops_first() {
  local d=$WORK/app-fail code=0
  seed_0_2_0 "$d"
  fake_run "$d" install FAKE_FAIL=placemat-app || code=$?
  [[ $code != 0 ]] || fail "a failed cargo install was reported as success"
  [[ $(wc -l <"$d/cargo.log") == 1 ]] || fail "cargo ran again after failing: $(cat "$d/cargo.log")"
  [[ ! -e $d/data ]] || fail "a failed install wrote a desktop entry"
  [[ $(cat "$d/p/bin/placemat") == "placemat-app 0.2.0" ]] || fail "the old install was touched"
}

# uninstalled DIR: the uninstall succeeded and left cargo no record and the root no binary.
uninstalled() {
  local d=$1
  fake_run "$d" uninstall || { fail "$d: uninstall failed: $(cat "$d/out")"; return; }
  [[ -z $(recs "$d") ]] || fail "$d: cargo still holds: $(recs "$d")"
  [[ -z $(command ls "$d/p/bin") ]] || fail "$d: binaries left: $(command ls "$d/p/bin")"
  grep -qxF "Uninstalled placemat." "$d/out" || fail "$d: no uninstall message: $(cat "$d/out")"
}

test_uninstall_after_upgrade() {
  local d=$WORK/un-upgraded
  seed_0_2_0 "$d"
  fake_run "$d" install || { fail "upgrade failed: $(cat "$d/out")"; return; }
  : >"$d/cargo.log"
  uninstalled "$d"
  # Each record is named in full: a bare package name is ambiguous as soon as two exist.
  [[ $(cat "$d/cargo.log") == "jobs= install --list --root $d/p
jobs= uninstall --root $d/p path+file://$APP#placemat-app@0.3.0
jobs= uninstall --root $d/p path+file://$CLI#placemat-cli@0.3.0" ]] || fail "uninstall calls: $(cat "$d/cargo.log")"
  [[ ! -e $d/data/applications/placemat-app.desktop ]] || fail "entry kept"
}

test_uninstall_from_0_2_0() {
  local d=$WORK/un-old
  old_install "$d"
  seed_0_2_0 "$d"
  uninstalled "$d"
  [[ ! -e $d/data/applications/placemat.desktop ]] || fail "the old entry kept"
}

test_uninstall_two_records_same_name() {
  local d=$WORK/un-two-versions
  seed_0_2_0 "$d"
  seed "$d" placemat-app 0.3.0 "$APP" placemat-app
  uninstalled "$d"
}

test_uninstall_same_version_two_paths() {
  local d=$WORK/un-two-paths
  seed "$d" placemat-app 0.3.0 /elsewhere/crates/placemat-app placemat
  seed "$d" placemat-app 0.3.0 "$APP" placemat-app
  uninstalled "$d"
}

test_uninstall_odd_path() {
  local d=$WORK/un-odd
  seed "$d" placemat-app 0.3.0 '/src/my #odd 100% dir?/crates/placemat-app' placemat
  uninstalled "$d"
  # % is escaped first, or the escapes of the other characters would be escaped again.
  grep -qF 'path+file:///src/my%20%23odd%20100%25%20dir%3F/crates/placemat-app#placemat-app@0.3.0' "$d/cargo.log" ||
    fail "the path was not escaped: $(cat "$d/cargo.log")"
}

test_uninstall_leaves_foreign_placemat() {
  local d=$WORK/un-foreign
  seed "$d" other 1.0.0 /src/other other-bin
  seed "$d" placemat-app 0.1.0 "" placemat-app
  echo mine >"$d/p/bin/placemat"
  fake_run "$d" uninstall || fail "uninstall failed: $(cat "$d/out")"
  [[ $(cat "$d/p/bin/placemat") == mine ]] || fail "a placemat cargo does not know was touched"
  [[ $(recs "$d") == "other|1.0.0|/src/other|other-bin
placemat-app|0.1.0||placemat-app" ]] || fail "records of other sources were touched: $(recs "$d")"
  grep -q "placemat-app v0.1.0" "$d/out" || fail "the registry package is not named: $(cat "$d/out")"
}

test_uninstall_failure_is_reported() {
  local d=$WORK/un-fail code=0
  old_install "$d"
  seed "$d" placemat-app 0.3.0 "$APP" placemat-app
  seed "$d" placemat-cli 0.3.0 "$CLI" placemat
  fake_run "$d" uninstall FAKE_FAIL=placemat-app || code=$?
  [[ $code == 1 ]] || fail "a failed uninstall exited $code, want 1"
  ! grep -q "Uninstalled placemat" "$d/out" || fail "a failed uninstall claimed success: $(cat "$d/out")"
  grep -q "placemat-app 0.3.0" "$d/out" || fail "the failure does not name the record: $(cat "$d/out")"
  [[ $(recs "$d") == "placemat-app|0.3.0|$APP|placemat-app" ]] || fail "did not carry on: $(recs "$d")"
  [[ ! -e $d/data/applications/placemat.desktop ]] || fail "the entries were not removed"
}

test_an_exported_prefix_does_not_move_the_install() {
  local d=$WORK/stray
  mkdir -p "$d"
  (cd "$d" && env -u PLACEMAT_PREFIX PREFIX="$d/stray" PLACEMAT_INSTALL_SKIP_CARGO=1 \
    XDG_DATA_HOME="$d/data" CARGO_INSTALL_ROOT="$d/root" bash "$INSTALL_SH" install >/dev/null 2>&1 </dev/null) ||
    fail "install failed"
  has_line "$d" "Exec=\"$d/root/bin/placemat-app\"" || fail "Exec ignores CARGO_INSTALL_ROOT: $(entry "$d")"
}

# Put a fake uname printing OS first on PATH, so the OS branches run on this host.
fake_os() {
  mkdir -p "$WORK/os-$1"
  printf '#!/bin/sh\necho %s\n' "$1" >"$WORK/os-$1/uname"
  chmod +x "$WORK/os-$1/uname"
  echo "$WORK/os-$1"
}

test_macos_installs_the_binary_only() {
  local d=$WORK/mac bin
  bin=$(fake_os Darwin)
  mkdir -p "$d"
  (cd "$d" && PATH=$bin:$PATH PLACEMAT_INSTALL_SKIP_CARGO=1 PLACEMAT_PREFIX=p XDG_DATA_HOME=$d/data \
    bash "$INSTALL_SH" install >"$d/out" 2>&1 </dev/null) || fail "macOS install failed: $(cat "$d/out")"
  [[ ! -e $d/data ]] || fail "macOS install wrote to the data home"
  grep -qF "Installed placemat in $d/p/bin; the .app bundle comes with the release milestone." "$d/out" ||
    fail "macOS message: $(cat "$d/out")"
}

test_macos_runs_the_same_cargo_steps() {
  local d=$WORK/mac-cargo bin
  bin=$(fake_os Darwin)
  seed_0_2_0 "$d"
  fake_run "$d" install PATH="$bin:$PATH" || { fail "macOS upgrade failed: $(cat "$d/out")"; return; }
  [[ $(cat "$d/cargo.log") == "jobs=4 install --locked --root $d/p --path $APP
jobs= install --list --root $d/p
jobs=4 install --locked --force --root $d/p --path $CLI" ]] || fail "macOS cargo calls: $(cat "$d/cargo.log")"
  grep -qxF "$(replacing_line "$d")" "$d/out" || fail "replacement not reported: $(cat "$d/out")"
  [[ ! -e $d/data ]] || fail "macOS install wrote to the data home"
}

test_other_oses_are_refused() {
  local d=$WORK/other bin code=0
  bin=$(fake_os FreeBSD)
  mkdir -p "$d"
  (cd "$d" && PATH=$bin:$PATH PLACEMAT_INSTALL_SKIP_CARGO=1 XDG_DATA_HOME=$d/data \
    bash "$INSTALL_SH" install >"$d/out" 2>&1 </dev/null) || code=$?
  [[ $code == 1 ]] || fail "FreeBSD install exited $code, want 1"
  grep -q FreeBSD "$d/out" || fail "refusal does not name the OS: $(cat "$d/out")"
  [[ ! -e $d/data ]] || fail "refused install wrote to the data home"
}

test_make_passes_cargo_jobs_and_prefix() {
  local got
  got=$(make -s -n -C "$ROOT" install CARGO=c JOBS=7 PREFIX=/x 2>&1) || true
  [[ $got == *'CARGO="c" JOBS="7" PLACEMAT_PREFIX="/x" scripts/install.sh install'* ]] || fail "make install: $got"
  got=$(make -s -n -C "$ROOT" uninstall CARGO=c PREFIX=/x 2>&1) || true
  [[ $got == *'CARGO="c" PLACEMAT_PREFIX="/x" scripts/install.sh uninstall'* ]] || fail "make uninstall: $got"
}

# old_install <dir>: the desktop entry and icons an install before the split left in <dir>/data.
old_install() {
  local d=$1 n
  mkdir -p "$d/data/applications"
  printf '[Desktop Entry]\nExec="%s/prefix/bin/placemat"\n' "$d" >"$d/data/applications/placemat.desktop"
  for n in "${SIZES[@]}"; do
    mkdir -p "$d/data/icons/hicolor/${n}x$n/apps"
    : >"$d/data/icons/hicolor/${n}x$n/apps/placemat.png"
  done
}

test_install_replaces_the_entry_and_icons_of_the_single_binary_install() {
  local d=$WORK/stale n
  old_install "$d"
  run_in "$d" install prefix || { fail "install failed: $(cat "$d/out")"; return; }
  [[ ! -e $d/data/applications/placemat.desktop ]] || fail "the old entry is still there, beside the new one"
  [[ -f $d/data/applications/placemat-app.desktop ]] || fail "no new entry"
  for n in "${SIZES[@]}"; do
    [[ ! -e $d/data/icons/hicolor/${n}x$n/apps/placemat.png ]] || fail "old icon ${n}x$n kept"
  done
}

test_uninstall_removes_what_the_single_binary_install_left() {
  local d=$WORK/stale-uninstall n
  old_install "$d"
  run_in "$d" uninstall prefix || { fail "uninstall failed: $(cat "$d/out")"; return; }
  [[ ! -e $d/data/applications/placemat.desktop ]] || fail "the old entry kept"
  for n in "${SIZES[@]}"; do
    [[ ! -e $d/data/icons/hicolor/${n}x$n/apps/placemat.png ]] || fail "old icon ${n}x$n kept"
  done
}

# Run install.sh ACTION in DIR with cargo skipped and PATH_VALUE as the whole PATH, a home in
# DIR/home, a bash login shell and no install root set; further arguments are environment.
# Standard output goes to DIR/out and standard error to DIR/err.
hint_run() {
  local dir=$1 action=$2 path=$3
  shift 3
  mkdir -p "$dir"
  (cd "$dir" && env -u PREFIX -u PLACEMAT_PREFIX -u CARGO_HOME -u CARGO_INSTALL_ROOT \
    PLACEMAT_INSTALL_SKIP_CARGO=1 XDG_DATA_HOME="$dir/data" HOME="$dir/home" SHELL=/bin/bash \
    PATH="$path" "$@" bash "$INSTALL_SH" "$action" >"$dir/out" 2>"$dir/err" </dev/null)
}
TOOLS=/usr/bin:/bin

# hinted DIR BIN LINE: the output is the install message, then the two lines of the hint with
# LINE as the second, and nothing else.
hinted() {
  local d=$1 want
  want="Installed placemat in $2, with a desktop entry at $d/data/applications/placemat-app.desktop.
$2 is not on PATH. To use the placemat command, add this line to your shell's startup file:
$3"
  [[ $(cat "$d/out") == "$want" ]] || fail "$d: output: $(cat "$d/out" "$d/err")"
}
# The install said where it went and nothing about PATH.
not_hinted() {
  [[ $(wc -l <"$1/out") == 1 ]] || fail "$1: more than the install message: $(cat "$1/out")"
  ! grep -q 'PATH' "$1/out" "$1/err" || fail "$1: a hint was printed: $(cat "$1/out" "$1/err")"
}

test_path_hint_is_absent_when_the_bin_folder_is_on_path() {
  local d=$WORK/hint-on
  hint_run "$d" install "$TOOLS:$d/home/.cargo/bin" || { fail "install failed: $(cat "$d/err")"; return; }
  not_hinted "$d"
}

test_path_hint_is_absent_when_the_path_entry_ends_in_a_slash() {
  local d=$WORK/hint-slash
  hint_run "$d" install "$d/home/.cargo/bin//:$TOOLS" || { fail "install failed: $(cat "$d/err")"; return; }
  not_hinted "$d"
}

test_path_hint_names_the_line_to_add() {
  local d=$WORK/hint-off
  # A folder that only starts with the bin folder's name is a different folder.
  hint_run "$d" install "$TOOLS:$d/home/.cargo/bin2:$d/home/.cargo" || { fail "install failed: $(cat "$d/err")"; return; }
  hinted "$d" "$d/home/.cargo/bin" "  export PATH=\"$d/home/.cargo/bin:\$PATH\""
  [[ ! -s $d/err ]] || fail "the hint went to standard error: $(cat "$d/err")"
}

test_path_hint_follows_a_prefix_install() {
  local d=$WORK/hint-prefix
  hint_run "$d" install "$TOOLS:$d/home/.cargo/bin" PLACEMAT_PREFIX=pre || { fail "install failed: $(cat "$d/err")"; return; }
  hinted "$d" "$d/pre/bin" "  export PATH=\"$d/pre/bin:\$PATH\""
  hint_run "$d" install "$d/pre/bin:$TOOLS" PLACEMAT_PREFIX=pre || { fail "install failed: $(cat "$d/err")"; return; }
  not_hinted "$d"
}

test_path_hint_escapes_the_folder_for_a_double_quoted_string() {
  local d=$WORK/hint-quoting
  hint_run "$d" install "$TOOLS" PLACEMAT_PREFIX='my "odd" $dir `x` b\s' || { fail "install failed: $(cat "$d/err")"; return; }
  hinted "$d" "$d/my \"odd\" \$dir \`x\` b\\s/bin" \
    "  export PATH=\"$d/my \\\"odd\\\" \\\$dir \\\`x\\\` b\\\\s/bin:\$PATH\""
}

test_path_hint_speaks_fish_to_a_fish_user() {
  local d=$WORK/hint-fish
  hint_run "$d" install "$TOOLS" SHELL=/usr/bin/fish PLACEMAT_PREFIX="it's a b\\s" || { fail "install failed: $(cat "$d/err")"; return; }
  hinted "$d" "$d/it's a b\\s/bin" "  fish_add_path '$d/it\\'s a b\\\\s/bin'"
}

test_path_hint_treats_an_empty_path_entry_as_no_match() {
  local d=$WORK/hint-empty
  hint_run "$d" install "::$TOOLS:" || { fail "install failed: $(cat "$d/err")"; return; }
  hinted "$d" "$d/home/.cargo/bin" "  export PATH=\"$d/home/.cargo/bin:\$PATH\""
  hint_run "$d" install "::$TOOLS::$d/home/.cargo/bin" || { fail "install failed: $(cat "$d/err")"; return; }
  not_hinted "$d"
}

test_path_hint_is_printed_on_macos() {
  local d=$WORK/hint-mac os
  os=$(fake_os Darwin)
  hint_run "$d" install "$os:$TOOLS" || { fail "macOS install failed: $(cat "$d/err")"; return; }
  [[ $(cat "$d/out") == "Installed placemat in $d/home/.cargo/bin; the .app bundle comes with the release milestone.
$d/home/.cargo/bin is not on PATH. To use the placemat command, add this line to your shell's startup file:
  export PATH=\"$d/home/.cargo/bin:\$PATH\"" ]] || fail "macOS output: $(cat "$d/out" "$d/err")"
  hint_run "$d" install "$os:$TOOLS:$d/home/.cargo/bin" || { fail "macOS install failed: $(cat "$d/err")"; return; }
  not_hinted "$d"
}

test_uninstall_prints_no_path_hint() {
  local d=$WORK/hint-uninstall
  hint_run "$d" uninstall "$TOOLS" || { fail "uninstall failed: $(cat "$d/err")"; return; }
  [[ $(cat "$d/out") == "Uninstalled placemat." ]] || fail "uninstall output: $(cat "$d/out")"
  [[ ! -s $d/err ]] || fail "uninstall wrote to standard error: $(cat "$d/err")"
}

for t in $(declare -F | awk '{print $3}' | grep '^test_'); do "$t"; done
if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "install-test: ok"
