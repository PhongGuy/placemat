#!/usr/bin/env bash
# Tests for scripts/check-sig-alg.sh.
set -euo pipefail
CHECK=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/check-sig-alg.sh

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
FAILS=0
fail() { echo "FAIL: $*" >&2; FAILS=$((FAILS + 1)); }

# A signature file whose second line is base64 of the two algorithm bytes followed by
# <n> filler bytes standing in for the key id and signature.
sig_file() {
  local path=$1 alg=$2 n=$3
  {
    printf 'untrusted comment: signature from minisign secret key\n'
    { printf '%s' "$alg"; head -c "$n" /dev/zero | tr '\0' 'x'; } | base64 -w0
    printf '\ntrusted comment: timestamp:0\tfile:latest.json\n'
  } >"$path"
}

# Runs the check on its arguments; succeeds only when it exits 1 with one stderr line
# carrying the script prefix and the expected phrase.
refused_with() {
  local phrase=$1 msg status=0; shift
  msg=$("$CHECK" "$@" 2>&1 >/dev/null) || status=$?
  ((status == 1)) || { echo "exit $status"; return 1; }
  [[ $msg == "check-sig-alg.sh: "*"$phrase"* && $msg != *$'\n'* ]] || { echo "message: $msg"; return 1; }
}

test_script_is_executable() {
  [[ -x $CHECK ]] || fail "scripts/check-sig-alg.sh is not executable"
}

test_accepts_a_prehashed_signature() {
  sig_file "$WORK/ok.minisig" ED 72
  "$CHECK" "$WORK/ok.minisig" || fail "prehashed signature refused"
}

test_refuses_a_legacy_signature() {
  sig_file "$WORK/legacy.minisig" Ed 72
  local why; why=$(refused_with legacy "$WORK/legacy.minisig") || fail "legacy signature: $why"
}

test_refuses_an_unknown_algorithm() {
  sig_file "$WORK/unknown.minisig" XY 72
  local why; why=$(refused_with "unknown algorithm" "$WORK/unknown.minisig") || fail "unknown algorithm: $why"
}

test_refuses_a_file_without_a_signature_line() {
  printf 'untrusted comment: only a comment\n' >"$WORK/short.minisig"
  local why; why=$(refused_with "no signature line" "$WORK/short.minisig") || fail "one-line file: $why"
}

test_refuses_a_line_that_is_not_base64() {
  printf 'untrusted comment: x\nnot*base64!\n' >"$WORK/junk.minisig"
  local why; why=$(refused_with "not base64" "$WORK/junk.minisig") || fail "non-base64 line: $why"
}

test_refuses_a_signature_of_the_wrong_length() {
  local n why
  for n in 71 73; do
    sig_file "$WORK/len$n.minisig" ED "$n"
    why=$(refused_with "bytes, not 74" "$WORK/len$n.minisig") || fail "decoded length $((n + 2)): $why"
  done
}

test_refuses_a_missing_file() {
  local why; why=$(refused_with "cannot read" "$WORK/absent.minisig") || fail "missing file: $why"
}

test_needs_exactly_one_argument() {
  local status=0 msg
  msg=$("$CHECK" 2>&1) || status=$?
  ((status == 2)) || fail "no argument exit $status"
  [[ $msg == *"usage:"* ]] || fail "no argument message: $msg"
  status=0
  "$CHECK" a b 2>/dev/null || status=$?
  ((status == 2)) || fail "two arguments exit $status"
}

for t in $(declare -F | awk '{print $3}' | grep '^test_'); do "$t"; done
if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "check-sig-alg-test: ok"
