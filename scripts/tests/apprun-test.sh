#!/usr/bin/env bash
# Runs scripts/AppRun against a fake AppDir whose two tools are stubs that print their name,
# directory and arguments: no image and no FUSE. Each case runs under every shell at hand.
set -euo pipefail
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
APPRUN=$ROOT/scripts/AppRun
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
FAILS=0
fail() { echo "FAIL: $*" >&2; FAILS=$((FAILS + 1)); }

# need_tool NAME: succeed when NAME is on PATH. A missing tool is skipped aloud, and is a
# failure when PLACEMAT_REQUIRE_SHELLS=1, which the CI gate sets.
need_tool() {
  if command -v "$1" >/dev/null 2>&1; then return 0; fi
  if [[ ${PLACEMAT_REQUIRE_SHELLS:-} == 1 ]]; then
    fail "$1 is not on PATH and PLACEMAT_REQUIRE_SHELLS=1"
  else
    echo "SKIPPED: $1 is not on PATH, so apprun-test ran without it" >&2
  fi
  return 1
}

# The AppDir and the caller's directory carry spaces and a non-ASCII letter on purpose.
APPDIR_FAKE="$WORK/sp ace/App Dir ø"
CALLER="$WORK/cwd here"
LINKS="$WORK/li nks"
mkdir -p "$APPDIR_FAKE/usr/bin" "$CALLER" "$LINKS" "$WORK/empty"
CALLER_REAL=$(cd "$CALLER" && pwd -P)
install -m 755 "$APPRUN" "$APPDIR_FAKE/AppRun"
for tool in placemat placemat-app; do
  cat >"$APPDIR_FAKE/usr/bin/$tool" <<'SH'
#!/bin/sh
printf 'tool=%s\n' "${0##*/}"
printf 'cwd=%s\n' "$(pwd -P)"
for a in "$@"; do printf 'arg=<%s>\n' "$a"; done
[ -z "${STUB_ENV:-}" ] || env >"$STUB_ENV"
exit "${STUB_EXIT:-0}"
SH
  chmod 755 "$APPDIR_FAKE/usr/bin/$tool"
done
ln -s "$APPDIR_FAKE/AppRun" "$LINKS/placemat"
ln -s "$APPDIR_FAKE/AppRun" "$LINKS/Placemat.AppImage"
ln -s "../sp ace/App Dir ø/AppRun" "$LINKS/relative"
mkdir "$WORK/rel" && ln -s "../sp ace/App Dir ø/AppRun" "$WORK/rel/placemat"

# `direct` starts the script through its #! line, as the runtime does.
SHELLS=(sh direct)
if need_tool dash; then SHELLS+=(dash); fi

# run SHELL SCRIPT ARGS...: start SCRIPT from the caller's directory with only PATH and the
# variables in ENVV. Leaves stdout in $WORK/out, stderr in $WORK/err and the status in RC.
ENVV=()
RC=0
run() {
  local sh=$1 script=$2
  shift 2
  local -a cmd=("$sh" "$script")
  [[ $sh != direct ]] || cmd=("$script")
  RC=0
  (cd "$CALLER" && env -i PATH="$PATH" "${ENVV[@]}" "${cmd[@]}" "$@") >"$WORK/out" 2>"$WORK/err" || RC=$?
}

# expect LABEL TOOL ARGS...: the last run started TOOL with exactly ARGS in the caller's
# directory, exited 0 and wrote nothing of its own.
expect() {
  local label=$1 tool=$2 want a
  shift 2
  want=$(printf 'tool=%s\ncwd=%s\n' "$tool" "$CALLER_REAL"; for a in "$@"; do printf 'arg=<%s>\n' "$a"; done)
  [[ $RC == 0 ]] || fail "$label: exit $RC: $(cat "$WORK/err")"
  [[ $(cat "$WORK/out") == "$want" ]] || fail "$label: got: $(cat "$WORK/out")"
  [[ ! -s $WORK/err ]] || fail "$label: wrote to stderr: $(cat "$WORK/err")"
}

test_only_the_name_placemat_starts_the_command_line() {
  local sh name
  for sh in "${SHELLS[@]}"; do
    for name in placemat ./placemat "/some dir/placemat" ../bin/placemat; do
      ENVV=(APPDIR="$APPDIR_FAKE" ARGV0="$name")
      run "$sh" "$APPDIR_FAKE/AppRun" a
      expect "$sh, ARGV0='$name'" placemat a
    done
    for name in placemat-app 'placemat ' placemat/ -placemat Placemat placemat-mcp placemat.AppImage \
      ./Placemat.AppImage /opt/placemat/Placemat.AppImage placemat_0.3.0_x86_64.AppImage open export; do
      ENVV=(APPDIR="$APPDIR_FAKE" ARGV0="$name")
      run "$sh" "$APPDIR_FAKE/AppRun" a
      expect "$sh, ARGV0='$name'" placemat-app a
    done
  done
}

test_without_argv0_the_script_path_names_the_tool() {
  local sh extra
  for sh in "${SHELLS[@]}"; do
    # NONE=1 stands for no ARGV0 at all; an empty ARGV0 counts as unset.
    for extra in NONE=1 ARGV0=; do
      ENVV=(APPDIR="$APPDIR_FAKE" "$extra")
      run "$sh" "$APPDIR_FAKE/AppRun"
      expect "$sh, $extra, AppRun" placemat-app
      run "$sh" "$LINKS/placemat"
      expect "$sh, $extra, a link named placemat" placemat
      run "$sh" "$LINKS/Placemat.AppImage"
      expect "$sh, $extra, a link of another name" placemat-app
    done
  done
}

test_without_appdir_the_tree_is_found_through_links() {
  local sh extra
  for sh in "${SHELLS[@]}"; do
    # NONE=1 stands for no APPDIR at all; an empty APPDIR counts as unset.
    for extra in NONE=1 APPDIR=; do
      ENVV=("$extra")
      run "$sh" "$APPDIR_FAKE/AppRun" a
      expect "$sh, $extra, AppRun itself" placemat-app a
      run "$sh" "$LINKS/placemat" a
      expect "$sh, $extra, an absolute link" placemat a
      run "$sh" ../rel/placemat a
      expect "$sh, $extra, a relative link by a relative path" placemat a
      run "$sh" "$LINKS/relative" a
      expect "$sh, $extra, a relative link of another name" placemat-app a
    done
  done
}

# A terminal that is itself an AppImage leaves its own variables to everything it starts.
test_another_images_variables_do_not_move_an_unpacked_tree() {
  local sh
  for sh in "${SHELLS[@]}"; do
    ENVV=(APPDIR="$WORK/empty" ARGV0=terminal APPIMAGE=/opt/Terminal.AppImage)
    run "$sh" "$LINKS/placemat" a
    expect "$sh, foreign APPDIR and ARGV0" placemat a
    ENVV=(ARGV0=terminal)
    run "$sh" "$LINKS/placemat" a
    expect "$sh, foreign ARGV0 alone" placemat a
  done
}

test_an_unpacked_tree_goes_by_the_link_and_not_by_argv0() {
  local sh
  for sh in "${SHELLS[@]}"; do
    ENVV=(ARGV0=placemat)
    run "$sh" "$LINKS/Placemat.AppImage" a
    expect "$sh, a link of another name with ARGV0=placemat" placemat-app a
  done
}

test_an_unpacked_tree_passes_appdir_on_as_it_was() {
  local sh appdir got
  for sh in "${SHELLS[@]}"; do
    for appdir in "$WORK/empty" ''; do
      rm -f "$WORK/env"
      ENVV=(APPDIR="$appdir" STUB_ENV="$WORK/env")
      run "$sh" "$LINKS/placemat"
      got=$(grep '^APPDIR=' "$WORK/env" 2>/dev/null) || true
      [[ $got == "APPDIR=$appdir" ]] || fail "$sh: APPDIR='$appdir' reached the tool as '${got:-nothing}'"
    done
  done
}

test_arguments_arrive_as_given() {
  local sh
  local -a args=('a b' '' 'ø 漢' -x -- '*' '$HOME' $'line\nbreak' "'\"q" ' lead' 'trail ' '%f' '$(id)' --appimage-offset)
  for sh in "${SHELLS[@]}"; do
    ENVV=(APPDIR="$APPDIR_FAKE" ARGV0=placemat)
    run "$sh" "$APPDIR_FAKE/AppRun" "${args[@]}"
    expect "$sh, awkward arguments" placemat "${args[@]}"
    run "$sh" "$APPDIR_FAKE/AppRun"
    expect "$sh, no arguments" placemat
  done
}

test_the_exit_status_is_the_tools() {
  local sh code
  for sh in "${SHELLS[@]}"; do
    for code in 1 2 101 255; do
      ENVV=(APPDIR="$APPDIR_FAKE" ARGV0=placemat STUB_EXIT="$code")
      run "$sh" "$APPDIR_FAKE/AppRun"
      [[ $RC == "$code" ]] || fail "$sh: the tool exited $code, the caller saw $RC"
    done
  done
}

test_the_environment_arrives_unchanged() {
  local sh got want
  for sh in "${SHELLS[@]}"; do
    ENVV=(APPDIR="$APPDIR_FAKE" ARGV0=placemat FOO='a b' STUB_ENV="$WORK/env")
    run "$sh" "$APPDIR_FAKE/AppRun"
    # A shell may add these four on its own; the script must add nothing and drop nothing.
    got=$(grep -vE '^(PWD|SHLVL|OLDPWD|_)=' "$WORK/env" | LC_ALL=C sort)
    want=$(printf '%s\n' "APPDIR=$APPDIR_FAKE" ARGV0=placemat 'FOO=a b' "PATH=$PATH" "STUB_ENV=$WORK/env" | LC_ALL=C sort)
    [[ $got == "$want" ]] || fail "$sh: the tool's environment: $got"
  done
}

test_a_tree_without_the_tool_exits_127() {
  local sh
  install -m 755 "$APPRUN" "$WORK/empty/AppRun"
  for sh in "${SHELLS[@]}"; do
    ENVV=(APPDIR="$WORK/empty" ARGV0=placemat)
    run "$sh" "$WORK/empty/AppRun"
    [[ $RC == 127 ]] || fail "$sh: a missing command line exited $RC, want 127"
    [[ ! -s $WORK/out ]] || fail "$sh: a missing command line printed: $(cat "$WORK/out")"
  done
}

test_strict_shell_options_do_not_trip() {
  local sh out
  for sh in "${SHELLS[@]}"; do
    [[ $sh != direct ]] || continue
    "$sh" -n "$APPRUN" || fail "$sh -n refuses the script"
    out=$(cd "$CALLER" && env -i PATH="$PATH" "$sh" -eu "$LINKS/placemat" a 2>&1) || fail "$sh -eu: exit $?"
    [[ $out == "tool=placemat"$'\n'"cwd=$CALLER_REAL"$'\n'"arg=<a>" ]] || fail "$sh -eu: $out"
  done
}

test_shellcheck_accepts_the_script_as_sh() {
  need_tool shellcheck || return 0
  shellcheck --shell=sh "$APPRUN" || fail "shellcheck --shell=sh reports the script"
}

test_git_stores_the_script_executable() {
  local mode
  mode=$(git -C "$ROOT" ls-files -s -- scripts/AppRun | cut -d' ' -f1)
  [[ $mode == 100755 ]] || fail "git stores scripts/AppRun as '${mode:-untracked}', want 100755"
}

test_a_missing_tool_is_skipped_unless_required() {
  local out
  out=$(FAILS=0; PLACEMAT_REQUIRE_SHELLS=; need_tool no-such-tool-for-apprun-test 2>&1; echo "rc=$? fails=$FAILS")
  [[ $out == "SKIPPED: no-such-tool-for-apprun-test is not on PATH"*"rc=1 fails=0" ]] || fail "skip: $out"
  out=$(FAILS=0; PLACEMAT_REQUIRE_SHELLS=1; need_tool no-such-tool-for-apprun-test 2>&1; echo "rc=$? fails=$FAILS")
  [[ $out == "FAIL: no-such-tool-for-apprun-test is not on PATH and PLACEMAT_REQUIRE_SHELLS=1"*"rc=1 fails=1" ]] ||
    fail "required: $out"
}

test_the_ci_gate_installs_dash_and_shellcheck() {
  local deps
  deps=$(sed -n 's/^  SHELL_TEST_DEPS: //p' "$ROOT/.github/workflows/ci.yml")
  [[ " $deps " == *" dash "* && " $deps " == *" shellcheck "* ]] || fail "SHELL_TEST_DEPS lacks dash or shellcheck: '$deps'"
  [[ " $deps " == *" zsh "* && " $deps " == *" fish "* ]] || fail "SHELL_TEST_DEPS lost a completion shell: '$deps'"
}

for t in $(declare -F | awk '{print $3}' | grep '^test_'); do "$t"; done
if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "apprun-test: ok"
