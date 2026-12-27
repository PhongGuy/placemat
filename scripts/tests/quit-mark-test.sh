#!/usr/bin/env bash
# On Windows a quit the app has not marked counts as the end of the session, and the update waits
# instead of installing. So the app quits through quit_app, which marks it, and never through GPUI.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
SRC=crates/placemat-app/src
MARKED=$SRC/updates/quit_by.rs

FAILS=0
fail() { echo "FAIL: $*" >&2; FAILS=$((FAILS + 1)); }

# The one real call, which also shows that the pattern still finds one.
CALL='\.quit\(\)|\bApp::quit\b'
grep -vE '^\s*//' "$MARKED" | grep -qE "$CALL" || fail "$MARKED no longer quits the app"

bare=$(grep -rnE --include='*.rs' "$CALL" "$SRC" | grep -v "^$MARKED:" || true)
[[ -z $bare ]] || fail "quits without a mark; call updates::quit_app instead: $bare"

if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "quit-mark-test: ok"
