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

# A fake cargo that logs its arguments and CARGO_BUILD_JOBS to FAKE_LOG and keeps cargo's
# ownership rule in FAKE_STATE: `owners` holds "<bin> <package>" lines, `files/<bin>` is a file
# no package owns. Like cargo, a reinstall keeps the binaries a package used to build, and an
# install is refused when its binary belongs to another package or to nobody.
cat >"$WORK/fake-cargo" <<'EOF'
#!/usr/bin/env bash
echo "jobs=${CARGO_BUILD_JOBS:-} $*" >>"$FAKE_LOG"
owners=$FAKE_STATE/owners
mkdir -p "$FAKE_STATE/files"
touch "$owners"
cmd=$1
shift
pkg='' only=''
while (($#)); do
  case $1 in
    --root) shift ;;
    --path) pkg=${2##*/}; shift ;;
    --bin) only=$2; shift ;;
    --locked) ;;
    *) pkg=$1 ;;
  esac
  shift
done
# keep_lines_not <awk condition>: rewrite the owners file without the lines that match.
keep_lines_not() {
  awk -v b="$only" -v p="$pkg" "!($1)" "$owners" >"$owners.new"
  mv "$owners.new" "$owners"
}
case $cmd in
  install)
    [[ ${FAKE_FAIL:-} != "$pkg" ]] || exit 101
    case $pkg in placemat-cli) bin=placemat ;; *) bin=$pkg ;; esac
    owner=$(awk -v b="$bin" '$1 == b { print $2 }' "$owners")
    if [[ -n $owner && $owner != "$pkg" ]] || [[ -z $owner && -e $FAKE_STATE/files/$bin ]]; then
      echo "error: binary \`$bin\` already exists in destination" >&2
      exit 101
    fi
    [[ -n $owner ]] || echo "$bin $pkg" >>"$owners"
    ;;
  uninstall)
    if [[ -n $only ]]; then
      grep -qxF -- "$only $pkg" "$owners" || exit 101
      keep_lines_not '$1 == b && $2 == p'
    else
      grep -q -- " $pkg\$" "$owners" || exit 101
      keep_lines_not '$2 == p'
    fi
    ;;
esac
EOF
chmod +x "$WORK/fake-cargo"

# Run install.sh ACTION in DIR against the fake cargo, with DIR/state as its state, DIR/cargo.log
# as its log, `p` as the prefix and any further arguments as environment; output goes to DIR/out.
fake_run() {
  local d=$1 action=$2
  shift 2
  mkdir -p "$d/state/files"
  (cd "$d" && env "$@" CARGO="$WORK/fake-cargo" FAKE_LOG="$d/cargo.log" FAKE_STATE="$d/state" \
    PLACEMAT_PREFIX=p XDG_DATA_HOME="$d/data" bash "$INSTALL_SH" "$action" >"$d/out" 2>&1 </dev/null)
}

test_install_runs_cargo_install_into_the_prefix() {
  local d=$WORK/cargo log
  log=$d/cargo.log
  fake_run "$d" install JOBS=3 || fail "install with fake cargo failed: $(cat "$d/out")"
  # Between the two installs cargo is asked to drop a `placemat` the app package still owns
  # from before the split: a reinstall keeps it, and it would block the command line's name.
  [[ $(cat "$log") == "jobs=3 install --locked --root $d/p --path $ROOT/crates/placemat-app
jobs= uninstall --root $d/p placemat-app --bin placemat
jobs=3 install --locked --root $d/p --path $ROOT/crates/placemat-cli" ]] ||
    fail "cargo install calls: $(cat "$log")"
  : >"$log"
  fake_run "$d" uninstall || fail "uninstall with fake cargo failed: $(cat "$d/out")"
  [[ $(cat "$log") == "jobs= uninstall --root $d/p placemat-app
jobs= uninstall --root $d/p placemat-cli" ]] || fail "cargo uninstall calls: $(cat "$log")"
}

test_install_upgrades_a_single_binary_install() {
  local d=$WORK/upgrade
  old_install "$d"
  mkdir -p "$d/state"
  echo "placemat placemat-app" >"$d/state/owners"
  fake_run "$d" install || { fail "upgrade install failed: $(cat "$d/out")"; return; }
  grep -qxF "placemat placemat-cli" "$d/state/owners" ||
    fail "the command line does not own placemat: $(cat "$d/state/owners")"
  [[ -f $d/data/applications/placemat-app.desktop ]] || fail "no new entry"
  [[ ! -e $d/data/applications/placemat.desktop ]] || fail "the old entry is still there"
  grep -qxF "Removed the placemat binary an earlier make install left." "$d/out" ||
    fail "the removal was not reported: $(cat "$d/out")"
}

test_install_reruns_cleanly() {
  local d=$WORK/rerun run
  for run in first second; do
    fake_run "$d" install || { fail "$run install failed: $(cat "$d/out")"; return; }
    ! grep -q Removed "$d/out" || fail "$run install reported a removal: $(cat "$d/out")"
  done
  [[ $(LC_ALL=C sort "$d/state/owners") == "placemat placemat-cli
placemat-app placemat-app" ]] || fail "owners after two installs: $(cat "$d/state/owners")"
}

test_install_refuses_an_unrelated_placemat() {
  local d=$WORK/foreign code=0
  mkdir -p "$d/state/files"
  echo mine >"$d/state/files/placemat"
  fake_run "$d" install || code=$?
  [[ $code != 0 ]] || fail "an install over an unrelated placemat was reported as success"
  [[ $(cat "$d/state/files/placemat") == mine ]] || fail "the unrelated placemat was touched"
  grep -q "did not come from Placemat" "$d/out" || fail "no hint: $(cat "$d/out")"
  grep -qxF "placemat-app placemat-app" "$d/state/owners" || fail "the app was not installed"
  [[ -f $d/data/applications/placemat-app.desktop ]] || fail "no entry for the installed app"
}

test_a_failed_cli_install_leaves_a_working_entry() {
  local d=$WORK/cli-fail code=0
  fake_run "$d" install FAKE_FAIL=placemat-cli || code=$?
  [[ $code != 0 ]] || fail "a failed command-line install was reported as success"
  has_line "$d" "Exec=\"$d/p/bin/placemat-app\"" || fail "no entry starting the app: $(cat "$d/out")"
  grep -qxF "placemat-app placemat-app" "$d/state/owners" || fail "the app was not installed"
}

test_uninstall_from_a_single_binary_install() {
  local d=$WORK/old-uninstall
  old_install "$d"
  mkdir -p "$d/state"
  echo "placemat placemat-app" >"$d/state/owners"
  fake_run "$d" uninstall || { fail "uninstall failed: $(cat "$d/out")"; return; }
  [[ ! -s $d/state/owners ]] || fail "cargo still owns: $(cat "$d/state/owners")"
  [[ ! -e $d/data/applications/placemat.desktop ]] || fail "the old entry kept"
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

# Passes before the change too; it guards the two-package loop against carrying on.
test_a_failed_app_install_stops_before_the_command_line() {
  local d=$WORK/cargo-fail log code=0
  mkdir -p "$d"
  log=$d/cargo.log
  printf '#!/bin/sh\necho "$*" >>"$FAKE_LOG"\nexit 101\n' >"$WORK/failing-cargo"
  chmod +x "$WORK/failing-cargo"
  (cd "$d" && CARGO=$WORK/failing-cargo FAKE_LOG=$log PLACEMAT_PREFIX=p XDG_DATA_HOME=$d/data \
    bash "$INSTALL_SH" install >/dev/null 2>&1 </dev/null) || code=$?
  [[ $code != 0 ]] || fail "a failed cargo install was reported as success"
  [[ $(wc -l <"$log") == 1 ]] || fail "cargo ran again after failing: $(cat "$log")"
  [[ ! -e $d/data ]] || fail "a failed install wrote a desktop entry"
}

for t in $(declare -F | awk '{print $3}' | grep '^test_'); do "$t"; done
if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "install-test: ok"
