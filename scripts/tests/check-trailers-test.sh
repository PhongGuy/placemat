#!/usr/bin/env bash
# Tests for scripts/check-trailers.sh in a throwaway repository. Commits are made with plumbing
# (commit-tree), so no hook runs, and the user's git config is not read.
set -euo pipefail
CHECK=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/check-trailers.sh

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
FAILS=0
fail() { echo "FAIL: $*" >&2; FAILS=$((FAILS + 1)); }

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
git init -q "$WORK/repo"
cd "$WORK/repo"
tree=$(git mktree </dev/null)
commit() { # commit PARENT MESSAGE; prints the new sha
  if [[ -n $1 ]]; then git commit-tree "$tree" -p "$1" -m "$2"; else git commit-tree "$tree" -m "$2"; fi
}

# A rules crate tag is not a release, so the range still starts at the previous v* tag.
test_a_rules_tag_does_not_move_the_starting_point() {
  local c1 c2 c3 c4 out
  c1=$(commit "" "chore: first release")
  git tag v0.1.0 "$c1"
  c2=$(commit "$c1" "feat: after the release")
  c3=$(commit "$c2" "feat(rules): the rules crate")
  git tag -a -m "rules crate" placemat-rules-v0.1.0 "$c3"
  c4=$(commit "$c3" "fix: after the rules tag")
  out=$("$CHECK" "$c4" 2>&1) || fail "a clean history was refused: $out"
  [[ $out == "trailers OK: 3 commit(s) since v0.1.0" ]] || fail "range not from v0.1.0: $out"
}

for t in $(declare -F | awk '{print $3}' | grep '^test_'); do "$t"; done
if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "check-trailers-test: ok"
