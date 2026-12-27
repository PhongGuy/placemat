#!/usr/bin/env bash
# Runs the real NSIS installer, sections taken from placemat-app's manifest, against stand-in
# programs on Windows: an install or uninstall must wait for open windows and never end one, an
# update must install beside running `placemat mcp` servers or write nothing, and one asked to
# relaunch must start the app with the board it was given.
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

# The stand-in writes its arguments and the board it was handed to started.txt beside itself,
# then sleeps for the given seconds, under whichever name it is copied to.
mkdir -p "$WORK/bin" "$WORK/open"
cat >"$WORK/standin.rs" <<'RUST'
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let board = std::env::var_os("PLACEMAT_REOPEN");
    // Renamed into place, so a reader never sees half a line.
    let part = std::env::current_exe().unwrap().with_extension("part");
    std::fs::write(&part, format!("args {:?} board {:?}", args, board)).unwrap();
    std::fs::rename(&part, part.with_file_name("started.txt")).unwrap();
    let seconds = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    std::thread::sleep(std::time::Duration::from_secs(seconds));
}
RUST
rustc -o "$WORK/bin/placemat-app.exe" "$WORK/standin.rs"
cp "$WORK/bin/placemat-app.exe" "$WORK/bin/placemat.exe"
cp "$WORK/bin/placemat-app.exe" "$WORK/bin/placemat.exe" "$WORK/open/"

# Holds the file named first open, shared with nobody, and creates the second once it does.
cat >"$WORK/hold.rs" <<'RUST'
use std::os::windows::fs::OpenOptionsExt as _;

fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    // A virus scanner may still be reading the fresh file, so try again for eight seconds, less
    // than the test waits.
    let start = std::time::Instant::now();
    let held = loop {
        match std::fs::OpenOptions::new().read(true).share_mode(0).open(&args[1]) {
            Err(_) if start.elapsed().as_secs() < 8 => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            opened => break opened.unwrap(),
        }
    };
    std::fs::write(&args[2], "").unwrap();
    std::thread::sleep(std::time::Duration::from_secs(100));
    drop(held);
}
RUST
rustc -o "$WORK/hold.exe" "$WORK/hold.rs"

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

# A path the installer would trip over if it ever read it: its own switches, a variable of each
# kind, spaces and a letter outside ASCII. $SEEN is how the stand-in prints it.
# shellcheck disable=SC2016
BOARD='C:\my boards\100% %TEMP% & $TEMP /P /R ø.board'
# shellcheck disable=SC2016
SEEN='Some("C:\\my boards\\100% %TEMP% & $TEMP /P /R ø.board")'

# started: prints what the app that the installer started wrote, or nothing after ten seconds.
started() {
  local _
  for _ in {1..40}; do
    if [[ -e $HOME_DIR/started.txt ]]; then cat "$HOME_DIR/started.txt"; return; fi
    sleep 0.25
  done
}

# update <switches...>: installs, then updates that install as the app does, with $PASSED as the
# board when it is set. The value must not be rewritten as a path. Sets $GOT to what started.
update() {
  run "$GUARDED" /S
  if [[ -n ${PASSED:-} ]]; then
    MSYS2_ENV_CONV_EXCL=PLACEMAT_REOPEN PLACEMAT_REOPEN=$PASSED run "$GUARDED" "$@"
  else
    run "$GUARDED" "$@"
  fi
  GOT=$(started)
  # The stand-in ends by itself a second after it wrote.
  sleep 2
}

test_a_restarting_update_starts_the_app_with_the_board() {
  PASSED=$BOARD update /P /R
  [[ $CODE == 0 && $GOT == "args [] board $SEEN" ]] || fail "exit $CODE, started: $GOT"
}

test_a_restarting_update_without_a_board_passes_none() {
  update /P /R
  [[ $CODE == 0 && $GOT == "args [] board None" ]] || fail "exit $CODE, started: $GOT"
}

test_a_plain_update_starts_nothing() {
  PASSED=$BOARD update /P
  [[ $CODE == 0 && -z $GOT ]] || fail "exit $CODE, started: $GOT"
}

# start_server: runs the installed command line, as an AI client runs `placemat mcp`, and sets
# $SERVER to its pid once it is up.
start_server() {
  rm -f "$HOME_DIR/started.txt"
  "$HOME_DIR/placemat.exe" 100 &
  SERVER=$!
  STARTED+=("$SERVER")
  [[ -n $(started) ]] || fail "the server did not start"
}

# moved: prints the names of the programs moved aside, on one line.
moved() { (cd "$HOME_DIR" 2>/dev/null && compgen -G 'placemat.exe.old*' | sort | xargs) || true; }

# The stand-ins are all the same program, so only the names tell the three copies apart.
test_an_update_beside_two_running_servers_moves_each_aside() {
  local first second
  run "$GUARDED" /S
  start_server
  first=$SERVER
  run "$GUARDED" /S
  [[ $(moved) == placemat.exe.old ]] || fail "after one server: $(moved)"
  start_server
  second=$SERVER
  run "$GUARDED" /S
  is_open "$first" || fail "the first server was ended"
  is_open "$second" || fail "the second server was ended"
  [[ $CODE == 0 ]] || fail "exit $CODE"
  [[ $(moved) == "placemat.exe.old placemat.exe.old1" ]] || fail "after two servers: $(moved)"
  [[ -f $HOME_DIR/placemat.exe ]] || fail "no new placemat.exe"

  stop_started
  sleep 1
  run "$GUARDED" /S
  [[ $CODE == 0 && -z $(moved) ]] || fail "exit $CODE, left behind: $(moved)"
}

test_an_uninstall_removes_every_program_moved_aside() {
  run "$GUARDED" /S
  touch "$HOME_DIR/placemat.exe.old" "$HOME_DIR/placemat.exe.old1" "$HOME_DIR/placemat.exe.old2"
  uninstall
  [[ $CODE == 0 && -z $(moved) ]] || fail "exit $CODE, left behind: $(moved)"
}

# A program that can be neither written nor moved stops the update while the old install is whole.
test_a_program_that_cannot_be_moved_stops_the_install() {
  local _
  run "$GUARDED" /S
  echo untouched >"$HOME_DIR/placemat-app.exe"
  "$WORK/hold.exe" "$HOME_DIR/placemat.exe" "$WORK/held" &
  STARTED+=("$!")
  for _ in {1..40}; do [[ ! -e $WORK/held ]] || break; sleep 0.25; done
  [[ -e $WORK/held ]] || fail "placemat.exe was never held"
  run "$GUARDED" /S
  [[ $CODE == 2 ]] || fail "exit $CODE"
  [[ $(cat "$HOME_DIR/placemat-app.exe") == untouched ]] || fail "placemat-app.exe was replaced"
  [[ -z $(moved) ]] || fail "moved aside: $(moved)"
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
