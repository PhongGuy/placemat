#!/usr/bin/env bash
# Runs the real NSIS installer, sections taken from placemat-app's manifest, against stand-in
# programs on Windows: an install or uninstall must wait for open windows and never end one.
# Needs Git Bash, jq, rustc and cargo-packager 0.11.8. It installs to and removes
# %LOCALAPPDATA%\Placemat, so it runs in CI only.
set -euo pipefail

[[ ${GITHUB_ACTIONS:-} == true ]] || { echo "windows-installer: runs in CI only" >&2; exit 1; }

ROOT=$(cygpath -m "$(cd "$(dirname "$0")/../.." && pwd)")
WORK=$(cygpath -m "$(mktemp -d)")
HOME_DIR=$(cygpath -m "$LOCALAPPDATA")/Placemat
FAILS=0
STARTED=()

fail() { echo "FAIL ${FUNCNAME[1]}: $*" >&2; FAILS=$((FAILS + 1)); }

# Only processes this script started are ended.
stop_started() {
  local pid
  for pid in "${STARTED[@]}"; do kill -9 "$pid" 2>/dev/null || true; done
  STARTED=()
}
trap stop_started EXIT

# The stand-in sleeps for the given seconds, under whichever name it is copied to.
mkdir -p "$WORK/bin" "$WORK/open"
cat >"$WORK/standin.rs" <<'RUST'
fn main() {
    let seconds = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    std::thread::sleep(std::time::Duration::from_secs(seconds));
}
RUST
rustc -o "$WORK/bin/placemat-app.exe" "$WORK/standin.rs"
cp "$WORK/bin/placemat-app.exe" "$WORK/bin/placemat.exe"
cp "$WORK/bin/placemat-app.exe" "$WORK/bin/placemat.exe" "$WORK/open/"

SECTIONS=$(cargo metadata --locked --no-deps --format-version 1 --manifest-path "$ROOT/Cargo.toml" |
  jq '.packages[] | select(.name == "placemat-app") | .metadata.packager.nsis.preinstallSection')

# build <name> <jq filter over the sections>: packages the stand-ins and sets $SETUP.
build() {
  mkdir -p "$WORK/$1"
  jq -n --argjson sections "$SECTIONS" --arg bin "$WORK/bin" --arg out "$WORK/$1" '{
    name: "placemat-app", version: "0.0.1", productName: "Placemat",
    identifier: "dev.placemat.app", authors: ["The Placemat authors"],
    binaries: [{path: "placemat-app", main: true}, {path: "placemat", main: false}],
    binariesDir: $bin, outDir: $out,
    nsis: {preinstallSection: ($sections | '"$2"')}
  }' >"$WORK/$1.json"
  cargo packager --config "$WORK/$1.json" --formats nsis
  SETUP=$(find "$WORK/$1" -maxdepth 1 -name '*-setup.exe')
  [[ -n $SETUP ]] || { echo "windows-installer: no installer for $1" >&2; exit 1; }
}

# open_window <seconds> [name]: starts a stand-in and sets $WINDOW to its pid.
open_window() {
  "$WORK/open/${2:-placemat-app}.exe" "$1" &
  WINDOW=$!
  STARTED+=("$WINDOW")
}
is_open() { kill -0 "$1" 2>/dev/null; }

# run <program> <args...>: sets $CODE and $TOOK. The switches must not be rewritten as paths.
run() {
  local from=$SECONDS
  CODE=0
  MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' timeout 120 "$@" || CODE=$?
  TOOK=$((SECONDS - from))
  echo "   exit $CODE after ${TOOK}s: ${*:2}"
}
uninstall() { run "$HOME_DIR/uninstall.exe" /S "_?=$(cygpath -w "$HOME_DIR")"; }
clean() { stop_started; sleep 1; rm -rf "$HOME_DIR"; }

test_without_the_wait_an_update_ends_an_open_window() {
  open_window 100
  run "$PLAIN" /S
  ! is_open "$WINDOW" || fail "the window survived, so the other tests prove nothing"
}

test_an_open_window_survives_and_stops_the_install() {
  open_window 100
  run "$GUARDED" /S
  is_open "$WINDOW" || fail "the window was ended"
  [[ $CODE == 2 ]] || fail "exit $CODE"
  [[ ! -e $HOME_DIR ]] || fail "files were written: $(ls "$HOME_DIR")"
}

test_a_window_that_quits_in_time_lets_the_install_finish() {
  open_window 3
  run "$GUARDED" /S
  [[ $CODE == 0 && -f $HOME_DIR/placemat-app.exe ]] || fail "exit $CODE"
}

test_the_command_line_program_survives_an_install() {
  open_window 100 placemat
  run "$GUARDED" /S
  is_open "$WINDOW" || fail "placemat.exe was ended"
  [[ $CODE == 0 ]] || fail "exit $CODE"
}

test_an_open_window_survives_and_stops_the_uninstall() {
  run "$GUARDED" /S
  open_window 100
  uninstall
  is_open "$WINDOW" || fail "the window was ended"
  [[ $CODE == 2 && -f $HOME_DIR/placemat-app.exe ]] || fail "exit $CODE"
}

test_a_window_that_quits_in_time_lets_the_uninstall_finish() {
  run "$GUARDED" /S
  open_window 3
  uninstall
  [[ $CODE == 0 && ! -e $HOME_DIR/placemat-app.exe ]] || fail "exit $CODE"
}

# The updater's own mode shows the box, which nobody answers here.
test_an_update_asks_and_waits_for_an_answer() {
  open_window 100
  MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' "$GUARDED" /P &
  local setup=$!
  STARTED+=("$setup")
  sleep 20
  is_open "$WINDOW" || fail "the window was ended"
  is_open "$setup" || fail "the installer did not wait"
  [[ ! -e $HOME_DIR ]] || fail "files were written"
}

# With the box taken out, the same path runs on to Quit, as it does after Cancel.
test_a_cancelled_update_ends_with_code_2() {
  open_window 100
  run "$UNASKED" /P
  is_open "$WINDOW" || fail "the window was ended"
  [[ $CODE == 2 && ! -e $HOME_DIR ]] || fail "exit $CODE"
}

build plain 'gsub("Section (un\\.)?PlacematWaitForWindows\n[\\s\\S]*?\nSectionEnd\n"; "")'
PLAIN=$SETUP
build guarded .
GUARDED=$SETUP
build unasked 'gsub("(?<b>\n *MessageBox [^\n]*)"; "")'
UNASKED=$SETUP

for t in $(declare -F | awk '{print $3}' | grep '^test_'); do echo "== $t"; clean; "$t"; done
clean
if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "windows-installer: ok"
