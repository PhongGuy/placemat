#!/usr/bin/env bash
# Every top-level script is run directly by make or a workflow, so git must store it executable;
# a checkout of a 644 script fails with "Permission denied" only on the runner.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

FAILS=0
while read -r mode _ _ path; do
  if [[ $mode != 100755 ]]; then echo "FAIL: $path is stored as $mode, not executable" >&2; FAILS=$((FAILS + 1)); fi
done < <(git ls-files -s -- 'scripts/*.sh' ':!scripts/tests/*')
if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "exec-bits-test: ok"
