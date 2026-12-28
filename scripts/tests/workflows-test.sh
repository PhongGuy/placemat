#!/usr/bin/env bash
# Structural checks on the workflows that actionlint does not make: which runs start and save build caches,
# the release notes job, where notes.json joins the release, and the attest binding of notes_asset
# before anything is signed.
set -euo pipefail
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
RELEASE=$ROOT/.github/workflows/release.yml
FAILS=0
fail() { echo "FAIL: $*" >&2; FAILS=$((FAILS + 1)); }

# Print "job=minutes " for every job under jobs:, sorted by job name.
job_timeouts() {
  awk '/^jobs:/ { in_jobs = 1; next }
       in_jobs && /^  [a-z][a-z0-9_-]*:$/ { job = $1; sub(":", "", job) }
       in_jobs && /^    timeout-minutes:/ { print job "=" $2 }' "$1" | LC_ALL=C sort | tr '\n' ' '
}

# Print the lines of job JOB in FILE, from its key to the next job.
job_body() {
  awk -v job="  $2:" '/^jobs:/ { in_jobs = 1; next }
       in_jobs && /^  [a-z][a-z0-9_-]*:$/ { on = ($0 == job) }
       in_jobs && on' "$1"
}

# Print the lines of the step named NAME in job JOB of FILE, up to the next step. The reader drains
# its input after the step ends: exiting early would kill job_body with SIGPIPE under pipefail.
step_body() {
  job_body "$1" "$2" | awk -v name="      - name: $3" \
    'done { next } $0 == name { on = 1; print; next } on && /^      - / { done = 1; next } on'
}

test_every_release_job_has_its_timeout() {
  [[ $(job_timeouts "$RELEASE") == "attest=15 build-desktop=90 build-linux=90 checksums=30 draft=30 guard=5 notes=10 " ]] \
    || fail "release timeouts: $(job_timeouts "$RELEASE")"
}

# The notes job never compiles and holds no secret; it gates its steps rather than itself, so a
# dry run still reaches checksums.
test_the_notes_job_is_secret_free_and_never_skips_checksums() {
  local notes
  notes=$(job_body "$RELEASE" notes)
  [[ -n $notes ]] || { fail "release.yml has no notes job"; return 0; }
  grep -qxF '    needs: guard' <<<"$notes" || fail "notes does not need guard"
  if grep -qE '^    if:' <<<"$notes"; then fail "the notes job has a job-level if, which would skip checksums"; fi
  if grep -nE 'secrets\.|cargo|make |environment:' <<<"$notes"; then fail "the notes job builds or holds secrets"; fi
  [[ $(grep -cxF "        if: github.ref_type == 'tag' && !inputs.dry_run" <<<"$notes") == 2 ]] || fail "notes steps are not gated"
  grep -qxF '      contents: write # generate-notes is a Contents write endpoint; it saves nothing' <<<"$notes" \
    || fail "the notes job lacks its commented contents: write"
  grep -qxF '          persist-credentials: false' <<<"$notes" || fail "the notes checkout keeps credentials"
  grep -qxF '          fetch-depth: 0' <<<"$notes" || fail "the notes checkout lacks the tags"
  grep -qF 'run: scripts/release-notes.sh files "$GITHUB_REF_NAME" notes' <<<"$notes" || fail "no step writes the notes"
  grep -qxF '          GH_TOKEN: ${{ github.token }}' <<<"$notes" || fail "the notes step has no GH_TOKEN"
  grep -qxF '          name: notes-${{ needs.guard.outputs.version }}' <<<"$notes" || fail "notes uploads no artifact"
  grep -qxF '          retention-days: 31' <<<"$notes" \
    || fail "the notes artifact must be kept 31 days, since draft reads it after an approval that can wait 30"
}

# The exact set: without the two read scopes GitHub could answer the issue lookup with empty lists and no error,
# and anything more is a scope the job has no use for.
test_the_notes_job_has_exactly_its_permissions() {
  local perms
  perms=$(awk '/^    permissions:/ { on = 1; print; next } on && /^      / { print; next } { on = 0 }' <<<"$(job_body "$RELEASE" notes)" \
    | sed 's/ *#.*//; s/^ *//; /^$/d' | LC_ALL=C sort | tr '\n' '|')
  [[ $perms == 'contents: write|issues: read|permissions:|pull-requests: read|' ]] || fail "notes permissions: $perms"
}

# Only the notes and draft jobs may write contents.
test_contents_write_only_in_notes_and_draft() {
  [[ $(grep -c 'contents: write' "$RELEASE") == 2 ]] || fail "contents: write appears $(grep -c 'contents: write' "$RELEASE") times"
  grep -q 'contents: write' <<<"$(job_body "$RELEASE" notes)" || fail "notes lacks contents: write"
  grep -q 'contents: write' <<<"$(job_body "$RELEASE" draft)" || fail "draft lacks contents: write"
}

# notes.json joins dist/ before the sums, so SHA256SUMS lists it and the attestation covers it.
test_checksums_adds_notes_before_the_sums() {
  local checksums add sums
  checksums=$(job_body "$RELEASE" checksums)
  grep -qxF '    needs: [guard, build-linux, build-desktop, notes]' <<<"$checksums" || fail "checksums does not wait for notes"
  grep -qxF '          name: notes-${{ needs.guard.outputs.version }}' <<<"$checksums" || fail "checksums does not download the notes"
  add=$(grep -nF 'run: cp notes/notes.json dist/notes.json' <<<"$checksums" | cut -d: -f1) || true
  sums=$(grep -nF 'run: scripts/release.sh sums dist' <<<"$checksums" | cut -d: -f1) || true
  [[ -n $add && -n $sums && $add -lt $sums ]] || fail "notes.json is not added before the sums"
  [[ $(grep -cxF "        if: github.ref_type == 'tag' && !inputs.dry_run" <<<"$(step_body "$RELEASE" checksums 'Add the release notes')") == 1 ]] \
    || fail "adding the notes is not gated like the manifest"
}

# Clients trust notes.json only through the signed manifest, so attest binds notes_asset to the
# file before the key is ever used, with no secret and no repository code in that step.
test_attest_checks_the_notes_before_signing() {
  local attest check sign body
  attest=$(job_body "$RELEASE" attest)
  check=$(grep -nxF '      - name: Check the release notes' <<<"$attest" | cut -d: -f1) || true
  sign=$(grep -nxF '      - name: Sign the update manifest' <<<"$attest" | cut -d: -f1) || true
  [[ -n $check && -n $sign && $check -lt $sign ]] || fail "the notes check does not run before signing"
  body=$(step_body "$RELEASE" attest 'Check the release notes')
  grep -qxF "        if: hashFiles('update/latest.json') != ''" <<<"$body" || fail "the notes check does not wait for a manifest"
  if grep -nE 'secrets\.|scripts/|gh |cargo' <<<"$body"; then fail "the notes check holds a secret or runs repository code"; fi
  local want
  for want in 'jq -er .notes_asset.url update/latest.json' 'jq -er .notes_asset.size update/latest.json' \
    'jq -er .notes_asset.sha256 update/latest.json' 'stat -c %s dist/notes.json' 'sha256sum dist/notes.json' \
    '*/releases/download/v$VERSION/notes.json' '49152'; do
    grep -qF -- "$want" <<<"$body" || fail "the notes check lacks: $want"
  done
}

# The draft takes its body from the notes job, so generate-notes runs once per release.
test_the_draft_uses_the_notes_artifact() {
  local draft
  draft=$(job_body "$RELEASE" draft)
  grep -qxF '    needs: [guard, checksums, attest, notes]' <<<"$draft" || fail "draft does not wait for notes"
  grep -qxF '          name: notes-${{ needs.guard.outputs.version }}' <<<"$draft" || fail "draft does not download the notes"
  grep -qF -- '--title "Placemat $VERSION" --notes-file notes/notes.md dist/* update/*' <<<"$draft" || fail "draft does not use notes/notes.md"
  if grep -qF 'release-notes.sh' <<<"$draft"; then fail "draft still generates its own notes"; fi
  if grep -qF -- '--generate-notes' "$RELEASE"; then fail "release.yml asks gh to generate notes"; fi
  [[ $(grep -c 'release-notes.sh' "$RELEASE") == 1 ]] || fail "release-notes.sh runs more than once"
}

# No other pull request can read a cache one saved, and GitHub keeps 10 GB per repository, so
# those copies would push out the ones from master that every run starts from.
test_only_master_saves_build_caches() {
  local file steps saves
  for file in "$ROOT"/.github/workflows/*.yml; do
    steps=$(grep -c 'uses: Swatinem/rust-cache@' "$file") || true
    # Counts the condition only inside a rust-cache step, which ends where the next step starts.
    saves=$(awk '/^      - / { on = /uses: Swatinem\/rust-cache@/ }
                 on && $0 == "          save-if: ${{ github.ref == \047refs/heads/master\047 }}" { n++ }
                 END { print n + 0 }' "$file")
    [[ $steps == "$saves" ]] || fail "$(basename "$file"): $saves of $steps rust-cache steps save only on master"
  done
}

# Print the trigger EVENT of FILE: its lines under on:, up to the next trigger.
trigger() {
  awk -v event="  $2:" '/^[a-z]/ { in_on = ($0 == "on:"); next }
       in_on && /^  [a-z_]+:/ { on = (index($0, event) == 1) }
       in_on && on' "$1"
}

# Every pull request runs CI on the merged result, so master repeats it only to refresh the build
# caches: when a file behind their key changes, and weekly for a new Rust or new system packages.
test_master_runs_ci_only_to_refresh_caches() {
  local ci=$ROOT/.github/workflows/ci.yml push path
  push=$(trigger "$ci" push)
  grep -qxF '    branches: [master]' <<<"$push" || fail "ci.yml does not run on master"
  for path in '**/Cargo.toml' '**/Cargo.lock' .github/workflows/ci.yml; do
    grep -qE "^      - [\"']?${path//\*/\\*}[\"']?\$" <<<"$push" || fail "ci.yml on master does not wait for a change to $path"
  done
  grep -qE '^    - cron: ' <<<"$(trigger "$ci" schedule)" || fail "ci.yml has no weekly run"
  [[ -n $(trigger "$ci" workflow_dispatch) ]] || fail "ci.yml cannot be started by hand"
  [[ $(trigger "$ci" pull_request) == '  pull_request:' ]] || fail "ci.yml filters pull requests"
}

# A scheduled or hand-started run on master refreshes the system packages too, and nothing else may.
test_any_master_run_saves_the_system_packages() {
  local ci=$ROOT/.github/workflows/ci.yml
  if grep -n "github.event_name == 'push'" "$ci"; then fail "ci.yml saves packages only on a push"; fi
  [[ $(grep -cF "        if: always() && github.ref == 'refs/heads/master' && steps.apt-restore" "$ci") == 4 ]] \
    || fail "the package cache steps are not limited to master"
}

for t in $(declare -F | awk '{print $3}' | grep '^test_'); do "$t"; done
if ((FAILS > 0)); then echo "$FAILS failure(s)" >&2; exit 1; fi
echo "workflows-test: ok"
