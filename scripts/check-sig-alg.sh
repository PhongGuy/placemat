#!/usr/bin/env bash
# Usage: check-sig-alg.sh <file.minisig>
# Passes only a prehashed (ED) minisign signature. minisign -V also accepts the legacy (Ed)
# form, which the app's updater refuses, so the release checks the algorithm bytes itself.
# The second line of the file is base64 of 2 algorithm bytes, an 8-byte key id and a
# 64-byte signature.
set -euo pipefail

die() { echo "check-sig-alg.sh: $*" >&2; exit 1; }

if (($# != 1)); then
  echo "usage: check-sig-alg.sh <file.minisig>" >&2
  exit 2
fi
sig=$1
[[ -f $sig && -r $sig ]] || die "cannot read $sig"

# The decoded box holds arbitrary bytes, so it goes through a temp file, never a variable.
box=$(mktemp)
trap 'rm -f "$box"' EXIT

line=$(sed -n 2p "$sig")
[[ -n $line ]] || die "$sig has no signature line"
printf '%s' "$line" | base64 -d >"$box" 2>/dev/null || die "the signature line in $sig is not base64"

len=$(wc -c <"$box")
((len == 74)) || die "the signature in $sig decodes to $len bytes, not 74"

alg=$(head -c 2 "$box")
case $alg in
  ED) ;;
  Ed) die "$sig holds a legacy (Ed) signature; sign with prehashing (ED)" ;;
  *) die "$sig uses an unknown algorithm" ;;
esac
