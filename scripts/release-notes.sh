#!/usr/bin/env bash
# Usage: release-notes.sh <tag> [template]
#        release-notes.sh generate <tag>
#        release-notes.sh markdown <tag> <generated-file> [template]
# The old form prints the draft release notes for <tag>: the template with {version} filled in and {changes}
# replaced by GitHub's generated notes since the previous v* tag, grouped by PR label through .github/release.yml
# and ending in a Full Changelog link. `generate` prints only GitHub's body, and `markdown` splices a saved body
# into the template. Runs in the repo's directory and needs gh with a token that can read the repo's contents.
set -euo pipefail
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
TEMPLATE=$ROOT/packaging/release-notes.md

generate() {
  local tag=$1 prev
  git rev-parse -q --verify "refs/tags/$tag" >/dev/null || { echo "release-notes: no tag $tag" >&2; exit 1; }
  # The previous release is the nearest v* tag behind this one; the first release has none and GitHub picks the start.
  prev=$(git describe --tags --abbrev=0 --match 'v*' "$tag^" 2>/dev/null || true)
  local args=(-f "tag_name=$tag")
  [[ -z $prev ]] || args+=(-f "previous_tag_name=$prev")
  gh api 'repos/{owner}/{repo}/releases/generate-notes' "${args[@]}" --jq .body
}

# markdown_of <tag> <generated body> <template>: the draft body.
markdown_of() {
  local tag=$1 generated=$2 template=$3 changes
  # The template owns the What's Changed heading, so GitHub's own heading and config comment go, and its other
  # sections (New Contributors) drop a level to stay inside What's Changed. Blank edges are trimmed.
  changes=$(awk '
    /^<!-- Release notes generated/ { next }
    /^## What.s Changed$/ && !seen { seen = 1; next }
    { sub(/^## /, "### "); lines[++n] = $0 }
    END {
      for (first = 1; first <= n && lines[first] == ""; first++) {}
      for (last = n; last >= first && lines[last] == ""; last--) {}
      for (i = first; i <= last; i++) print lines[i]
    }' <<<"$generated")
  if ! grep -qvE '^(\*\*Full Changelog\*\*:.*)?$' <<<"$changes"; then
    changes="- No pull requests were merged for this release."$'\n\n'$changes
  fi
  # Fill {version} in the template first, so a PR title that mentions it is printed as written. The changes
  # arrive as a file, since a long release overflows the size limit of one argument or environment variable.
  awk -v version="${tag#v}" '
    FNR == NR { changes = changes (FNR > 1 ? "\n" : "") $0; next }
    $0 == "{changes}" { print changes; next }
    { gsub(/\{version\}/, version); print }' <(printf '%s\n' "$changes") "$template"
}

case ${1:-} in
  generate) generate "${2:?usage: release-notes.sh generate <tag>}" ;;
  markdown)
    [[ $# -ge 3 ]] || { echo "usage: release-notes.sh markdown <tag> <generated-file> [template]" >&2; exit 2; }
    markdown_of "$2" "$(<"$3")" "${4:-$TEMPLATE}"
    ;;
  *)
    tag=${1:?usage: release-notes.sh <tag> [template]}
    generated=$(generate "$tag")
    markdown_of "$tag" "$generated" "${2:-$TEMPLATE}"
    ;;
esac
