#!/usr/bin/env bash
# A stand-in for cargo's install, install --list and uninstall, used by install-test.sh. It keeps
# cargo's install records in $FAKE_STATE/records, one `name|version|path|bin` line per binary
# (an empty path is a registry source), and writes the binaries into <root>/bin. Every call is
# logged to $FAKE_LOG. FAKE_VERSION is the version of the tree being installed, and
# FAKE_FAIL=<package> fails that package's install or uninstall.
set -euo pipefail
echo "jobs=${CARGO_BUILD_JOBS:-} $*" >>"$FAKE_LOG"
records=$FAKE_STATE/records
mkdir -p "$FAKE_STATE"
touch "$records"
version=${FAKE_VERSION:-0.3.0}

# Cargo reports every refusal modelled here with exit 101.
die() {
  echo "error: $*" >&2
  exit 101
}

cmd=$1
shift
root=${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}
list=0 force=0 path='' spec='' only=''
while (($#)); do
  case $1 in
    --root) root=$2; shift ;;
    --path) path=$2; shift ;;
    --bin) only=$2; shift ;;
    --list) list=1 ;;
    --force) force=1 ;;
    --locked) ;;
    *) spec=$1 ;;
  esac
  shift
done

# drop <awk condition>: rewrite the records without the lines that match. The condition reads
# its values from the environment, so a path is never parsed as awk source.
drop() {
  awk -F'|' "!($1)" "$records" >"$records.new"
  mv "$records.new" "$records"
}
same_record='$1 == ENVIRON["N"] && $2 == ENVIRON["V"] && $3 == ENVIRON["P"]'

# remove_record NAME VERSION PATH: delete a whole record and the binaries it owns.
remove_record() {
  local n v p b
  while IFS='|' read -r n v p b; do
    if [[ $n == "$1" && $v == "$2" && $p == "$3" ]]; then rm -f "$root/bin/$b"; fi
  done <"$records"
  N=$1 V=$2 P=$3 drop "$same_record"
}

case $cmd in
  install)
    if ((list)); then
      awk -F'|' '
        { id = $1 FS $2 FS $3
          if (!(id in bins)) { order[++n] = id; head[id] = $1 " v" $2 ($3 == "" ? "" : " (" $3 ")") }
          bins[id] = bins[id] "    " $4 "\n" }
        END { for (i = 1; i <= n; i++) printf "%s:\n%s", head[order[i]], bins[order[i]] }' "$records"
      exit 0
    fi
    name=${path##*/}
    echo "$name ${CARGO_PROFILE_RELEASE_TRIM_PATHS:-full paths}" >>"$FAKE_STATE/trim"
    [[ ${FAKE_FAIL:-} != "$name" ]] || die "could not compile \`$name\`"
    case $name in placemat-cli) bin=placemat ;; *) bin=$name ;; esac
    owner=$(B=$bin awk -F'|' '$4 == ENVIRON["B"] { print $1 " v" $2 " (" $3 ")" }' "$records")
    # A binary of another package, or of nobody, is only taken over with --force.
    if [[ -n $owner && ${owner%% *} != "$name" ]]; then
      ((force)) || die "binary \`$bin\` already exists in destination as part of \`$owner\`"
      B=$bin drop '$4 == ENVIRON["B"]'
    elif [[ -z $owner && -e $root/bin/$bin ]]; then
      ((force)) || die "binary \`$bin\` already exists in destination"
    fi
    # The same package from another version or path replaces the old record only when a binary
    # overlaps; a record that shares no binary stays, which is what strands an old `placemat`.
    while IFS='|' read -r n v p b; do
      [[ $n == "$name" && $b == "$bin" ]] || continue
      [[ $v != "$version" || $p != "$path" ]] || continue
      remove_record "$n" "$v" "$p"
    done < <(cat "$records")
    grep -qxF -- "$name|$version|$path|$bin" "$records" || echo "$name|$version|$path|$bin" >>"$records"
    mkdir -p "$root/bin"
    echo "$name $version" >"$root/bin/$bin"
    ;;
  uninstall)
    want_ver='' want_path='' has_path=0
    case $spec in
      path+file://*)
        rest=${spec#path+file://}
        enc=${rest%%#*}
        frag=${rest#*#}
        # The first # starts the fragment, so a raw one in the path breaks the spec, and a %
        # must begin an escape.
        [[ $rest == *'#'* && $frag != *'#'* ]] || die "invalid package ID specification: \`$spec\`"
        [[ $(printf '%s' "$enc" | sed 's/%[0-9A-Fa-f][0-9A-Fa-f]//g') != *%* ]] ||
          die "invalid package ID specification: \`$spec\`"
        want_path=$(printf '%b' "${enc//%/\\x}")
        has_path=1
        want_name=${frag%@*}
        want_ver=${frag#*@}
        ;;
      *@*) want_name=${spec%@*} want_ver=${spec#*@} ;;
      *) want_name=$spec ;;
    esac
    [[ ${FAKE_FAIL:-} != "$want_name" ]] || die "failed to remove \`$want_name\`"
    ids=$(N=$want_name V=$want_ver P=$want_path H=$has_path awk -F'|' '
      $1 == ENVIRON["N"] && (ENVIRON["V"] == "" || $2 == ENVIRON["V"]) &&
        (ENVIRON["H"] == 0 || $3 == ENVIRON["P"]) { print $1 FS $2 FS $3 }' "$records" | sort -u)
    [[ -n $ids ]] || die "package ID specification \`$spec\` did not match any packages"
    [[ $(printf '%s\n' "$ids" | wc -l) -eq 1 ]] || die "specification \`$spec\` is ambiguous"
    IFS='|' read -r n v p <<<"$ids"
    if [[ -n $only ]]; then
      grep -qxF -- "$n|$v|$p|$only" "$records" || die "binary \`$only\` not installed as part of \`$n v$v\`"
      rm -f "$root/bin/$only"
      N=$n V=$v P=$p B=$only drop "$same_record && \$4 == ENVIRON[\"B\"]"
    else
      remove_record "$n" "$v" "$p"
    fi
    ;;
esac
