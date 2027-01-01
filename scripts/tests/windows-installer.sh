#!/usr/bin/env bash
# Runs the real NSIS installer, sections taken from placemat-app's manifest, against stand-in
# programs on Windows: an install or uninstall must wait for open windows and never end one, an
# update must install beside running `placemat mcp` servers or write nothing, and one asked to
# relaunch must start the app with the board it was given. A `.board` file must open in the
# installed app, unless another program has the file type.
# Needs Git Bash, jq, rustc and cargo-packager 0.11.8. It installs to and removes
# %LOCALAPPDATA%\Placemat, and writes and removes the file type in both registry hives, so it
# runs in CI only.
set -euo pipefail

[[ ${GITHUB_ACTIONS:-} == true ]] || { echo "windows-installer: runs in CI only" >&2; exit 1; }

ROOT=$(cygpath -m "$(cd "$(dirname "$0")/../.." && pwd)")
WORK=$(cygpath -m "$(mktemp -d)")
HOME_DIR=$(cygpath -m "$LOCALAPPDATA")/Placemat
SPACED_DIR="$(cygpath -m "$LOCALAPPDATA")/Placemat in a folder"
MINE='HKCU\Software\Classes'
MACHINE='HKLM\Software\Classes'
# Where the installer keeps its folder, which the uninstaller leaves behind.
SAVED='HKCU\Software\placemat\Placemat'
KEYS=("$MINE\.board" "$MINE\Placemat.Board" "$MINE\Foreign.Board"
  "$MACHINE\.board" "$MACHINE\Placemat.Board" "$MACHINE\Foreign.Board" "$SAVED"
  "$MINE\First.Board")
FAILS=0
STARTED=()
TEST=setup

fail() { echo "FAIL $TEST: $*" >&2; FAILS=$((FAILS + 1)); }

# check <what> <expected> <found>: prints both, so one run shows every value.
check() {
  local verdict=ok
  [[ $2 == "$3" ]] || { verdict="FAIL $TEST"; FAILS=$((FAILS + 1)); }
  printf '   %s: %s\n      expected: %s\n      found:    %s\n' "$verdict" "$1" "$2" "$3"
}

# The switches and keys of a Windows program must not be rewritten as paths.
raw() { MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' "$@"; }
reg_() { raw reg.exe "$@"; }

# reg_get <key> [value name]: prints the type and data, or "none". Without a name, the default.
reg_get() {
  local found
  if (($# > 1)); then
    found=$(reg_ query "$1" /v "$2" 2>/dev/null) || true
  else
    found=$(reg_ query "$1" /ve 2>/dev/null) || true
  fi
  found=$(tr -d '\r' <<<"$found" | sed -nE 's/^ {4}.* {4}(REG_[A-Z_]+)( {4}(.*))?$/\1 \3/p')
  found=${found%"${found##*[! ]}"}
  [[ -n $found && $found != *'(value not set)' ]] || found=none
  echo "$found"
}

# reg_set <key> <value name, or nothing for the default> <data>
reg_set() {
  local name=(/ve)
  [[ -z $2 ]] || name=(/v "$2")
  reg_ add "$1" "${name[@]}" /t REG_SZ /d "$3" /f >/dev/null || fail "cannot write $1"
}

# registration: prints everything either hive holds for the file type.
registration() {
  local key
  for key in "$MINE\.board" "$MINE\Placemat.Board" "$MACHINE\.board" "$MACHINE\Placemat.Board"; do
    reg_ query "$key" /s 2>/dev/null || true
  done | tr -d '\r'
}

# Windows notes here which programs it has met for each file type.
MET='HKCU\Software\Microsoft\Windows\CurrentVersion\ApplicationAssociationToasts'
NOTES='HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.board'
met() {
  { reg_ query "$MET" 2>/dev/null || true; } | tr -d '\r' |
    sed -nE 's/^ {4}(.*_\.board) {4}REG_.*$/\1/p'
}

# Whole keys go, whoever wrote below them, and so do the notes Windows made. That is safe only on
# a throwaway runner, which the check at the top makes sure of.
reset_registry() {
  local key name
  for key in "${KEYS[@]}" "$NOTES" \
    'HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Placemat'; do
    reg_ delete "$key" /f >/dev/null 2>&1 || true
  done
  met | while IFS= read -r name; do reg_ delete "$MET" /v "$name" /f >/dev/null || true; done
}

# Windows asks for a program with OpenWith.exe. One that was not there at the start came from a
# test, and is ended by its process id so the next open does not wait behind it.
running_prompts() {
  raw tasklist.exe /fi 'imagename eq OpenWith.exe' /fo csv /nh |
    tr -d '\r' | awk -F'","' '/^"OpenWith/ {print $2}'
}
OLD_PROMPTS=" $(running_prompts | xargs) "
prompts() {
  local pid
  for pid in $(running_prompts); do [[ $OLD_PROMPTS == *" $pid "* ]] || echo "$pid"; done
}
close_prompts() {
  local pid
  for pid in $(prompts); do raw taskkill.exe /PID "$pid" /F || true; done
}

# Only processes this script started are ended.
stop_started() {
  local pid
  for pid in "${STARTED[@]}"; do kill -9 "$pid" 2>/dev/null || true; done
  STARTED=()
}
# Runs on every way out, so a failed run leaves nothing in the registry either.
finish() { stop_started; close_prompts; reset_registry; }
trap finish EXIT

# The stand-in writes its arguments and the board it was handed to started.txt beside itself,
# then sleeps for the given seconds, under whichever name it is copied to.
mkdir -p "$WORK/bin" "$WORK/open" "$WORK/foreign" "$WORK/first"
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
cp "$WORK/bin/placemat-app.exe" "$WORK/foreign/foreign.exe"
cp "$WORK/bin/placemat-app.exe" "$WORK/first/first.exe"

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

# Prints the command line Windows has for a file type, which tells a wrong registration from a
# program that did not start.
cat >"$WORK/assoc.rs" <<'RUST'
#[link(name = "shlwapi")]
extern "system" {
    fn AssocQueryStringW(
        flags: u32,
        what: u32,
        assoc: *const u16,
        extra: *const u16,
        out: *mut u16,
        len: *mut u32,
    ) -> i32;
}

fn main() {
    const COMMAND: u32 = 1;
    let kind = std::env::args().nth(1).unwrap();
    let kind: Vec<u16> = kind.encode_utf16().chain(Some(0)).collect();
    let mut out = [0u16; 2048];
    let mut len = out.len() as u32;
    let result = unsafe {
        AssocQueryStringW(0, COMMAND, kind.as_ptr(), std::ptr::null(), out.as_mut_ptr(), &mut len)
    };
    if result == 0 {
        println!("{}", String::from_utf16_lossy(&out[..len.saturating_sub(1) as usize]));
    } else {
        println!("nothing ({:#x})", result);
    }
}
RUST
rustc -o "$WORK/assoc.exe" "$WORK/assoc.rs"

# Tells Windows that file types changed, as a program that registers itself does.
cat >"$WORK/notify.rs" <<'RUST'
#[link(name = "shell32")]
extern "system" {
    fn SHChangeNotify(event: i32, flags: u32, one: *const u8, two: *const u8);
}

fn main() {
    unsafe { SHChangeNotify(0x0800_0000, 0, std::ptr::null(), std::ptr::null()) }
}
RUST
rustc -o "$WORK/notify.exe" "$WORK/notify.rs"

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
clean() { stop_started; close_prompts; sleep 1; rm -rf "$HOME_DIR" "$SPACED_DIR"; reset_registry; }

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
  check "the registry after a refused install" "" "$(registration)"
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
  local before
  run "$GUARDED" /S
  before=$(registration)
  [[ -n $before ]] || fail "nothing was registered, so nothing could be removed"
  open_window 100
  uninstall
  is_open "$WINDOW" || fail "the window was ended"
  [[ $CODE == 2 && -f $HOME_DIR/placemat-app.exe ]] || fail "exit $CODE"
  check "the registry after a refused uninstall" "$before" "$(registration)"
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

# What a double-click opens. The long form of the folder, so the program is handed the same path.
BOARD_FILE="$(cygpath -wl "$WORK")"'\100% %TEMP% & my ø.board'
touch "$BOARD_FILE"

# The programs that can open it, as the stand-in prints being started.
OURS="args [\"--\", \"${BOARD_FILE//\\/\\\\}\"] board None"
FOREIGN="args [\"foreign\", \"${BOARD_FILE//\\/\\\\}\"] board None"
FIRST="args [\"first\", \"${BOARD_FILE//\\/\\\\}\"] board None"

# open_board: opens the board by its file type, as a double-click does, and sets $GOT to what the
# program that got it was started with, to "prompt" when Windows asks instead, or to "nothing".
# shellcheck disable=SC2016
open_board() {
  local _ file code=0
  rm -f "$HOME_DIR/started.txt" "$WORK/foreign/started.txt" "$WORK/first/started.txt"
  echo "   .board resolves to: $("$WORK/assoc.exe" .board)"
  MSYS2_ENV_CONV_EXCL=BOARD_TO_OPEN BOARD_TO_OPEN=$BOARD_FILE timeout 30 \
    powershell.exe -NoProfile -NonInteractive -Command \
    'Start-Process -ErrorAction Stop -FilePath $env:BOARD_TO_OPEN' </dev/null || code=$?
  GOT=nothing
  for _ in {1..40}; do
    for file in "$HOME_DIR/started.txt" "$WORK/foreign/started.txt" "$WORK/first/started.txt"; do
      if [[ -e $file ]]; then GOT=$(cat "$file"); break 2; fi
    done
    sleep 0.25
  done
  [[ $GOT != nothing || -z $(prompts) ]] || GOT=prompt
  echo "   Start-Process exit $code; OpenWith.exe running: $(prompts | xargs)"
  # The stand-in ends by itself a second after it wrote.
  sleep 2
}

# show_registry <when>: prints all that Windows decides from.
show_registry() {
  local key
  echo "   the registry $1, then the programs Windows has met:"
  registration
  for key in "$MINE\Foreign.Board" "$MACHINE\Foreign.Board" "$MINE\First.Board" "$NOTES"; do
    reg_ query "$key" /s 2>/dev/null | tr -d '\r' || true
  done
  met
}

# check_opens <what> <expected> [also accepted]: shows the registry after an open that went wrong,
# and before and after every open in a test that sets $SHOW.
check_opens() {
  local want=$2
  [[ -z ${SHOW:-} ]] || show_registry "before the open"
  open_board
  [[ -z ${3:-} || $GOT != "$3" ]] || want=$3
  check "$1" "$want" "$GOT"
  [[ -z ${SHOW:-} && $GOT == "$want" ]] || show_registry "after the open"
  close_prompts
}

# check_registered <default>: our values for the app in $HOME_DIR, and the per-user default.
check_registered() {
  local app
  app=$(cygpath -w "$HOME_DIR")'\placemat-app.exe'
  check "the name" "REG_SZ Placemat board" "$(reg_get "$MINE\Placemat.Board")"
  check "the icon" "REG_SZ \"$app\",0" "$(reg_get "$MINE\Placemat.Board\DefaultIcon")"
  check "the command" "REG_SZ \"$app\" -- \"%1\"" \
    "$(reg_get "$MINE\Placemat.Board\shell\open\command")"
  check "the per-user default" "$1" "$(reg_get "$MINE\.board")"
}

# check_uninstalled <default>: our type is gone, and the per-user default is this.
check_uninstalled() {
  check "the exit code of the uninstall" 0 "$CODE"
  check "our type" "" "$(reg_ query "$MINE\Placemat.Board" /s 2>/dev/null | tr -d '\r' || true)"
  check "the per-user default after the uninstall" "$1" "$(reg_get "$MINE\.board")"
}

# foreign_default <hive>: gives `.board` to another program.
foreign_default() {
  local command
  command="\"$(cygpath -w "$WORK/foreign/foreign.exe")\" foreign \"%1\""
  reg_set "$1\Foreign.Board\shell\open\command" "" "$command"
  reg_set "$1\.board" "" Foreign.Board
  check "the other program's command" "REG_SZ $command" \
    "$(reg_get "$1\Foreign.Board\shell\open\command")"
  "$WORK/notify.exe"
}

test_an_install_opens_boards_in_the_app() {
  run "$GUARDED" /S
  check "the exit code" 0 "$CODE"
  check_registered "REG_SZ Placemat.Board"
  check_opens "what opens the board" "$OURS"
}

# keeps_foreign_default <hive> <expected per-user default>: the first open is the control, and the
# second install is the one that finds the per-user keys the first one made.
keeps_foreign_default() {
  foreign_default "$1"
  check_opens "what opens the board before the install" "$FOREIGN"
  run "$GUARDED" /S
  check_registered "$2"
  run "$GUARDED" /S
  check_registered "$2"
  check_opens "what opens the board after two installs" "$FOREIGN"
  uninstall
  check_uninstalled "$2"
  check "the other program's default" "REG_SZ Foreign.Board" "$(reg_get "$1\.board")"
  check_opens "what opens the board after the uninstall" "$FOREIGN"
}

test_a_default_of_this_user_is_kept() { keeps_foreign_default "$MINE" "REG_SZ Foreign.Board"; }
test_a_default_of_the_machine_is_kept() { keeps_foreign_default "$MACHINE" none; }

# What Windows does when a program takes `.board` from one that has opened a board, with no
# Placemat involved: "prompt" when it asks, empty when it opens the new program. Keyed by the case
# and by the first or second open after the change. The control tests sort before their users, and
# a case without an answer counts as empty, which is the strict one.
declare -A CONTROL=()

# takes_over_from_another_program <case>: the control. Anything but the new program or a prompt
# means it measured nothing, and fails.
takes_over_from_another_program() {
  local SHOW=1 app turn
  app=$(cygpath -wl "$WORK/first/first.exe")
  reg_set "$MINE\First.Board" "" "First board"
  reg_set "$MINE\First.Board\DefaultIcon" "" "\"$app\",0"
  reg_set "$MINE\First.Board\shell\open\command" "" "\"$app\" first \"%1\""
  reg_set "$MINE\.board" "" First.Board
  "$WORK/notify.exe"
  check_opens "what opens the board first" "$FIRST"
  [[ $1 != offered ]] || reg_set "$MINE\.board\OpenWithProgids" Foreign.Board ""
  foreign_default "$MINE"
  for turn in 1 2; do
    check_opens "what opens the board after the change, open $turn" "$FOREIGN" prompt
    echo "   CONTROL $1, open $turn: $GOT"
    [[ $GOT != prompt ]] || CONTROL[$1 $turn]=prompt
    "$WORK/notify.exe"
  done
}

test_a_control_another_program_is_replaced() { takes_over_from_another_program plain; }
test_a_control_another_program_is_replaced_by_an_offered_one() {
  takes_over_from_another_program offered
}

# yields_to_a_later_default [case]: another program takes the file type from an installed Placemat.
# With a case, Windows may ask where it also asked in that control, while Placemat is installed.
yields_to_a_later_default() {
  foreign_default "$MINE"
  check_opens "what opens the board once the other program has it" "$FOREIGN" \
    "${CONTROL[${1:-none} 1]:-}"
  run "$GUARDED" /P
  check "the exit code of the update" 0 "$CODE"
  check_registered "REG_SZ Foreign.Board"
  check_opens "what opens the board after our update" "$FOREIGN" "${CONTROL[${1:-none} 2]:-}"
  uninstall
  check_uninstalled "REG_SZ Foreign.Board"
  check_opens "what opens the board after our uninstall" "$FOREIGN"
}

test_a_later_default_is_kept() {
  run "$GUARDED" /S
  check_registered "REG_SZ Placemat.Board"
  yields_to_a_later_default
}

# Windows notes the program that opened a board, so this can differ from the test above.
test_a_later_default_is_kept_after_we_opened_a_board() {
  local SHOW=1
  run "$GUARDED" /S
  check_opens "what opens the board first" "$OURS"
  yields_to_a_later_default plain
}

test_a_later_default_that_is_also_offered_under_open_with_is_kept() {
  local SHOW=1
  run "$GUARDED" /S
  check_opens "what opens the board first" "$OURS"
  reg_set "$MINE\.board\OpenWithProgids" Foreign.Board ""
  yields_to_a_later_default offered
  check "the other program's offer" REG_SZ "$(reg_get "$MINE\.board\OpenWithProgids" Foreign.Board)"
}

# Windows decides between a user's default and a later one of the machine, so this only prints.
test_a_later_default_of_the_machine_is_shown() {
  run "$GUARDED" /S
  foreign_default "$MACHINE"
  open_board
  echo "   NOT JUDGED, ours first and then a machine-wide default: $GOT"
  close_prompts
}

test_a_default_that_was_given_up_is_claimed_by_the_next_setup() {
  foreign_default "$MINE"
  run "$GUARDED" /S
  check_registered "REG_SZ Foreign.Board"
  reg_ delete "$MINE\.board" /ve /f >/dev/null || fail "the default could not be removed"
  reg_ delete "$MINE\Foreign.Board" /f >/dev/null || fail "the other type could not be removed"
  "$WORK/notify.exe"
  run "$GUARDED" /S
  check_registered "REG_SZ Placemat.Board"
  check_opens "what opens the board" "$OURS"
}

test_a_default_that_names_a_removed_type_is_left_alone() {
  foreign_default "$MINE"
  reg_ delete "$MINE\Foreign.Board" /f >/dev/null || fail "the other type could not be removed"
  "$WORK/notify.exe"
  run "$GUARDED" /S
  check_registered "REG_SZ Foreign.Board"
}

test_an_uninstall_removes_our_values_and_keeps_others() {
  run "$GUARDED" /S
  reg_set "$MINE\.board\OpenWithProgids" Foreign.Board ""
  check "the default before" "REG_SZ Placemat.Board" "$(reg_get "$MINE\.board")"
  uninstall
  check_uninstalled none
  check "the other program's offer" REG_SZ "$(reg_get "$MINE\.board\OpenWithProgids" Foreign.Board)"
}

test_an_update_from_a_version_without_the_file_type_registers_it() {
  run "$PLAIN" /S
  check "the registry before the update" "" "$(registration)"
  run "$GUARDED" /P
  check "the exit code" 0 "$CODE"
  check_registered "REG_SZ Placemat.Board"
}

# `/D=` cannot name a folder with a space from here, so the folder comes from the saved one. For
# the same reason the uninstaller runs as Windows runs it: it returns at once and works on.
test_an_install_folder_with_a_space_opens_boards() {
  local _ HOME_DIR=$SPACED_DIR
  reg_set "$SAVED" "" "$(cygpath -w "$SPACED_DIR")"
  run "$GUARDED" /S
  check "the exit code" 0 "$CODE"
  check_registered "REG_SZ Placemat.Board"
  check_opens "what opens the board" "$OURS"
  run "$HOME_DIR/uninstall.exe" /S
  for _ in {1..120}; do [[ -e $HOME_DIR/uninstall.exe ]] || break; sleep 0.25; done
  [[ ! -e $HOME_DIR/uninstall.exe ]] || fail "the uninstall did not finish"
  check_uninstalled none
}

# The installer without the wait also lacks the file type, as versions before it did.
build plain 'gsub("Section (un\\.)?Placemat(WaitForWindows|FileType)\n[\\s\\S]*?\nSectionEnd\n"; "")'
PLAIN=$SETUP
build guarded .
GUARDED=$SETUP
build unasked 'gsub("(?<b>\n *MessageBox [^\n]*)"; "")'
UNASKED=$SETUP

echo "== the registry before the tests"
registration

for t in $(declare -F | awk '{print $3}' | grep '^test_'); do echo "== $t"; TEST=$t; clean; "$t"; done
TEST=cleanup
clean
for key in "${KEYS[@]}"; do
  ! reg_ query "$key" >/dev/null 2>&1 || fail "$key was left in the registry"
done
if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "windows-installer: ok"
