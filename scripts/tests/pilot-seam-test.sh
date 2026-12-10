#!/usr/bin/env bash
# The pilot seam (placemat-app's `pilot` feature and `updates::init_as`) must stay out of what
# the main workspace builds and ships: only the pilot host's own workspace turns it on.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
CARGO=${CARGO:-cargo}
MOD=crates/placemat-app/src/updates/mod.rs

FAILS=0
fail() { echo "FAIL: $*" >&2; FAILS=$((FAILS + 1)); }

# The seam is fenced: the feature is declared, init_as compiles only under it, and a release
# build carrying it fails on the assertion.
meta=$("$CARGO" metadata --locked --no-deps --format-version 1) || fail "cargo metadata failed"
grep -q '"name":"placemat-app"' <<<"$meta" || fail "cargo metadata does not list placemat-app"
grep -q '"pilot":\[\]' <<<"$meta" || fail "placemat-app declares no pilot = [] feature"
grep -B1 -E '^pub fn init_as\(' "$MOD" | head -n1 | grep -qxF '#[cfg(feature = "pilot")]' \
  || fail "init_as in $MOD is not directly under #[cfg(feature = \"pilot\")]"
grep -qF 'assert!(!update::RELEASE_BUILD' "$MOD" || fail "$MOD lost the release-build assertion"

# No main-workspace member turns the feature on, so feature unification never reaches a release.
tree=$("$CARGO" tree --locked --workspace -e features) || fail "cargo tree failed"
grep -q '^placemat-app v' <<<"$tree" || fail "cargo tree does not list placemat-app"
if grep -qF 'placemat-app feature "pilot"' <<<"$tree"; then
  fail "a main-workspace member enables placemat-app's pilot feature"
fi

# Only the pilot host reads its install variable, and only the updater names init_as.
hits=$(grep -rnF --include='*.rs' PLACEMAT_PILOT_INSTALL crates || true)
[[ -z $hits ]] || fail "PLACEMAT_PILOT_INSTALL appears under crates/: $hits"
callers=$(grep -rnw --include='*.rs' init_as crates | grep -v "^$MOD:" || true)
[[ -z $callers ]] || fail "init_as is named under crates/ outside $MOD: $callers"

if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "pilot-seam-test: ok"
