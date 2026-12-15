#!/usr/bin/env bash
# GPU stats recorded from several test threads crashed the NVIDIA driver, so the pilot host's
# gpu-stats feature stays off by default, out of every gate and CI, and on only in pilot-gpu,
# whose test runs hold one thread each.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

FAILS=0
fail() { echo "FAIL: $*" >&2; FAILS=$((FAILS + 1)); }

# The dry run expands each recipe with its prerequisites, as make would run it.
recipe() { make -n --no-print-directory "$1" CARGO=cargo; }

# No gate that builds the pilot workspace may name the feature or switch every feature on.
for target in pilot-check pilot-check-ci pilot-perf test check; do
  lines=$(recipe "$target") || { fail "make -n $target failed"; continue; }
  hits=$(grep -E 'gpu-stats|placemat-pilot.*--all-features|--all-features.*placemat-pilot' <<<"$lines" || true)
  [[ -z $hits ]] || fail "$target turns gpu-stats on: $hits"
done

# pilot-gpu turns it on, and every test run it makes holds one thread.
lines=$(recipe pilot-gpu) || fail "make -n pilot-gpu failed"
grep -qF -- '--features gpu-stats' <<<"$lines" || fail "pilot-gpu does not pass --features gpu-stats"
while read -r line; do
  [[ $line == *--test-threads=1* ]] || fail "pilot-gpu runs tests on several threads: $line"
done < <(grep -E 'cargo test' <<<"$lines" || true)
grep -qE 'cargo test' <<<"$lines" || fail "pilot-gpu runs no test"

# The feature exists, forwards to the host, and is not a default.
manifest=tools/placemat-pilot/Cargo.toml
grep -qxF 'gpu-stats = ["gpui-pilot-host/gpu-stats"]' "$manifest" \
  || fail "$manifest declares no gpu-stats feature forwarding to gpui-pilot-host"
if grep -E '^default *=' "$manifest" | grep -qF gpu-stats; then
  fail "$manifest turns gpu-stats on by default"
fi
if grep -E '^gpui-pilot-host *=' "$manifest" | grep -qF gpu-stats; then
  fail "$manifest enables gpu-stats on the host dependency itself"
fi

# No workflow names the feature or the target.
hits=$(grep -nE 'gpu-stats|pilot-gpu' .github/workflows/*.yml || true)
[[ -z $hits ]] || fail "a workflow names gpu-stats or pilot-gpu: $hits"

if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "pilot-gpu-test: ok"
