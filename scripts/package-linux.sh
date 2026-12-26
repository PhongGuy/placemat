#!/usr/bin/env bash
# Builds the Linux release artifacts: a .deb and an AppImage, each carrying
# THIRD-PARTY-NOTICES.html; the release scripts reuse its helpers for other platforms. Sourcing this file only defines functions; running it calls main.
set -euo pipefail

# The cache that holds verified tool downloads, keyed by their sha256.
tools_cache_dir() {
  echo "${XDG_CACHE_HOME:-$HOME/.cache}/placemat/appimage-tools"
}

# Seed cargo-packager's AppImage tools dir with the pinned tools for ARCH.
# Each tool is downloaded once into a hash-keyed cache, then reinstalled on
# every run, because cargo-packager patches linuxdeploy in place.
seed_tools() {
  local manifest=$1 arch=$2
  local cache dest_dir
  cache=$(tools_cache_dir)
  dest_dir="${XDG_CACHE_HOME:-$HOME/.cache}/.cargo-packager/AppImage"
  mkdir -p "$cache" "$dest_dir"
  local line_arch name sum url
  # The `|| -n` clause keeps a final line that lacks a trailing newline.
  while read -r line_arch name sum url || [[ -n ${line_arch:-} ]]; do
    [[ -z ${line_arch:-} || $line_arch == \#* || $line_arch != "$arch" ]] && continue
    local cached=$cache/$sum
    if [[ ! -f $cached ]]; then
      curl -sSLf -A 'placemat-package-linux' -o "$cached.part" "$url" || {
        rm -f "$cached.part"
        echo "download failed for $name: $url" >&2
        return 1
      }
      local got
      got=$(sha256sum "$cached.part" | cut -d' ' -f1)
      if [[ $got != "$sum" ]]; then
        rm -f "$cached.part"
        echo "sha256 mismatch for $name: got $got, want $sum" >&2
        return 1
      fi
      mv "$cached.part" "$cached"
    fi
    install -m 0764 "$cached" "$dest_dir/$name"
  done <"$manifest"
}

# Install Placemat's own AppRun SCRIPT as the AppRun-ARCH that cargo-packager copies into the
# AppDir, mode 755, over whatever an earlier build left there.
seed_apprun() {
  local script=$1 arch=$2
  local dest_dir="${XDG_CACHE_HOME:-$HOME/.cache}/.cargo-packager/AppImage"
  if [[ ! -f $script ]]; then
    echo "package-linux: no AppRun script at $script" >&2
    return 1
  fi
  mkdir -p "$dest_dir" || return 1
  install -m 0755 "$script" "$dest_dir/AppRun-$arch"
}

# Validate OUT and empty it of earlier artifacts only. OUT must be a dedicated directory
# strictly inside ROOT that is neither ROOT nor HOME; nothing else is ever deleted.
prepare_out_dir() {
  local root=$1 out=$2
  if [[ -z $out ]]; then echo "package-linux: empty output directory (OUT_DIR)" >&2; return 1; fi
  local r o h
  r=$(realpath -m -- "$root"); o=$(realpath -m -- "$out"); h=$(realpath -m -- "${HOME:-/}")
  if [[ $o == / || $o == "$r" || $o == "$h" || $o != "$r"/* ]]; then
    echo "package-linux: refusing output directory $o (OUT_DIR must lie strictly inside $r)" >&2
    return 1
  fi
  mkdir -p -- "$o"
  rm -rf -- "$o/.cargo-packager" "$o/Placemat.app"
  rm -f -- "$o/THIRD-PARTY-NOTICES.html" "$o/SHA256SUMS" \
    "$o"/placemat_*.deb "$o"/placemat_*.AppImage "$o"/placemat_*.exe "$o"/Placemat_*.dmg \
    "$o"/placemat-app_*.deb "$o"/placemat-app_*.AppImage "$o"/placemat-app_*.exe
}

# cargo-packager names its outputs after the main binary, placemat-app; give each package
# directly in OUT its public placemat_ name. An existing public name is never overwritten:
# the whole output directory is uploaded, so a stale file must stop the run instead.
rename_outputs() {
  local out=$1 f target
  for f in "$out"/placemat-app_*.deb "$out"/placemat-app_*.AppImage "$out"/placemat-app_*.exe; do
    # An unmatched glob stays as its literal pattern, which is no file.
    [[ -f $f ]] || continue
    target=${f##*/}
    target=$out/placemat_${target#placemat-app_}
    if [[ -e $target ]]; then
      echo "package-linux: refusing to overwrite $target" >&2
      return 1
    fi
    mv -- "$f" "$target" || return 1
  done
}

# Print where seed_tools puts the pinned AppImage runtime for ARCH. The path goes to the
# appimage plugin, which runs in another directory, so a relative or missing one fails here.
pinned_runtime() {
  local file="${XDG_CACHE_HOME:-$HOME/.cache}/.cargo-packager/AppImage/runtime-$1"
  if [[ $file != /* ]]; then
    echo "package-linux: pinned AppImage runtime path is not absolute: $file" >&2
    return 1
  fi
  if [[ ! -f $file ]]; then
    echo "package-linux: pinned AppImage runtime is missing: $file" >&2
    return 1
  fi
  echo "$file"
}

# Generate the packager config, which may hold signing values, into a private temporary
# directory and run cargo-packager on it for FORMATS (default deb,appimage); the directory
# is removed on every exit path. The notices are expected loose in OUT. An AppImage embeds
# the pinned runtime, and a build whose log shows a runtime download fails.
package_app() {
  local out=$1 formats=${2:-deb,appimage} cargo=${PACKAGE_LINUX_CARGO:-${CARGO:-cargo}} saved_umask
  local runtime=
  if [[ ,$formats, == *,appimage,* ]]; then
    runtime=$(pinned_runtime "$(uname -m)") || return 1
  fi
  saved_umask=$(umask)
  (
    umask 077
    dir=$(mktemp -d) || exit 1
    trap 'rm -rf -- "$dir"' EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    chmod 700 "$dir"
    "$cargo" xtask packager-config --out-dir "$out" --output "$dir/packager-config.json" \
      --notices "$out/THIRD-PARTY-NOTICES.html" || exit 1
    umask "$saved_umask"
    # linuxdeploy's bundled strip cannot read newer ELF sections, so stripping is left to cargo.
    if [[ -z $runtime ]]; then
      NO_STRIP=1 "$cargo" packager --config "$dir/packager-config.json" --formats "$formats" || exit 1
      exit 0
    fi
    # Without a runtime file appimagetool fetches whatever upstream serves that day. The plugin
    # hands it ours, and -v puts the plugin's lines in the log so a fetch cannot pass unseen.
    set -o pipefail
    LDAI_RUNTIME_FILE=$runtime LDAI_NO_APPSTREAM=1 NO_STRIP=1 \
      "$cargo" packager -v --config "$dir/packager-config.json" --formats "$formats" 2>&1 |
      tee "$dir/packager.log" || exit 1
    if grep -q 'Downloading runtime' "$dir/packager.log"; then
      echo "package-linux: the AppImage step downloaded a runtime instead of using $runtime" >&2
      exit 1
    fi
  )
}

# The Debian architecture name for a `uname -m` MACHINE; unknown machines fail.
deb_arch() {
  case $1 in
    x86_64) echo amd64 ;;
    aarch64) echo arm64 ;;
    *) echo "package-linux: no Debian architecture for $1" >&2; return 1 ;;
  esac
}

# Map a soname to the Debian package that provides it: one of the declared
# Depends, "essential" for the C runtime (aarch64 loader is .so.1), or "unknown".
soname_package() {
  case $1 in
    libxcb.so.1) echo libxcb1 ;;
    libxkbcommon.so.0) echo libxkbcommon0 ;;
    libxkbcommon-x11.so.0) echo libxkbcommon-x11-0 ;;
    libvulkan.so.1) echo libvulkan1 ;;
    libwayland-client.so.0) echo libwayland-client0 ;;
    libwayland-egl.so.1) echo libwayland-egl1 ;;
    libEGL.so.1) echo libegl1 ;;
    libstdc++.so.6) echo libstdc++6 ;;
    libc.so.6 | libm.so.6 | libgcc_s.so.1 | ld-linux-*.so.[12]) echo essential ;;
    *) echo unknown ;;
  esac
}

# Print "SONAME (PACKAGE)" for each soname in the space-separated SONAMES
# whose package is unknown or not an exact entry of the comma-separated DEPENDS.
missing_depends() {
  local sonames=$1 depends=$2
  local -A declared=()
  local entry entries
  IFS=',' read -ra entries <<<"$depends"
  for entry in "${entries[@]}"; do
    entry=${entry//[[:space:]]/}
    [[ -n $entry ]] && declared[$entry]=1
  done
  local so pkg
  for so in $sonames; do
    pkg=$(soname_package "$so")
    [[ $pkg == essential ]] && continue
    if [[ $pkg == unknown || -z ${declared[$pkg]:-} ]]; then
      echo "$so ($pkg)"
    fi
  done
}

# The sorted sonames an ELF loads: its NEEDED entries plus the ones it names
# as strings for dlopen, as wgpu and winit do.
binary_sonames() {
  local elf=$1
  # The group runs in a pipeline subshell, so a readelf failure exits it and pipefail carries
  # the failure out; only the dlopen string search may come up empty.
  {
    readelf -d "$elf" | sed -n 's/.*Shared library: \[\(.*\)\].*/\1/p' || exit 1
    strings "$elf" | grep -oE 'lib[A-Za-z0-9_+-]+\.so\.[0-9]+' || true
  } | LC_ALL=C sort -u
}

# Succeed when the desktop FILE names APP_ID as both its window class and its icon, so the
# shell can match the running window to the entry; otherwise name the missing line.
desktop_entry_ok() {
  local file=$1 app_id=$2 line
  for line in "StartupWMClass=$app_id" "Icon=$app_id"; do
    if ! grep -qxF -- "$line" "$file" 2>/dev/null; then
      echo "package-linux: verify: $file lacks $line" >&2
      return 1
    fi
  done
}

# Succeed when the first word of the desktop FILE's Exec= value is BIN, so the launcher
# starts the app and never the command line; otherwise name the program it would run.
desktop_exec_ok() {
  local file=$1 bin=$2 exec
  # An unreadable file leaves the word empty, which is refused below like any other mismatch.
  exec=$(sed -n 's/^Exec=//p' "$file" 2>/dev/null | head -n1) || true
  exec=${exec%% *}
  if [[ $exec != "$bin" ]]; then
    echo "package-linux: verify: $file runs '$exec', want $bin" >&2
    return 1
  fi
}

# Print each file the .deb must ship that is absent from its unpacked DATA_DIR. The desktop
# entry and the resource directory carry the main binary's name, placemat-app.
deb_layout_missing() {
  local data=$1 f
  for f in usr/bin/placemat-app usr/bin/placemat usr/share/applications/placemat-app.desktop \
    usr/lib/placemat-app/Inter-OFL.txt usr/lib/placemat-app/Lucide-ISC.txt \
    usr/lib/placemat-app/PlacematHand-OFL.txt usr/lib/placemat-app/THIRD-PARTY-NOTICES.html; do
    [[ -f $data/$f ]] || echo "$f"
  done
}

# Unpack DEB into DIR/data and DIR/control. A .deb is an ar archive of control and
# data tarballs, so no dpkg-deb is needed.
unpack_deb() {
  local deb dir=$2
  deb=$(realpath -- "$1") || return 1
  mkdir -p "$dir/data" "$dir/control" || return 1
  (cd "$dir" && ar x "$deb") || return 1
  local data control
  data=$(compgen -G "$dir/data.tar.*" | head -n1) || return 1
  control=$(compgen -G "$dir/control.tar.*" | head -n1) || return 1
  tar -C "$dir/data" -xf "$data" || return 1
  tar -C "$dir/control" -xf "$control" || return 1
}

# The Depends: value of the control file unpacked under DIR.
deb_depends() {
  sed -n 's/^Depends: //p' "$1/control/control"
}

# Write DIR/SHA256SUMS over every release artifact and notes.json under DIR, named relative
# to DIR in byte order; with none found, fail and leave no SHA256SUMS behind.
write_sums() {
  local dir=$1
  (
    cd "$dir" || exit 1
    find . -type f \( -name '*.deb' -o -name '*.AppImage' \
      -o -name '*.dmg' -o -name '*.exe' -o -name notes.json \) \
      -printf '%P\n' | LC_ALL=C sort | xargs -r -d '\n' sha256sum >SHA256SUMS || exit 1
    if [[ ! -s SHA256SUMS ]]; then
      rm -f SHA256SUMS
      echo "package-linux: no release artifacts under $dir to checksum" >&2
      exit 1
    fi
  )
}

# Run COMMAND... --version without a display and require it to print "NAME VERSION". The
# program named in a failure is the command's last word, so an `env ...` wrapper is skipped.
expect_version() {
  local name=$1 version=$2 got
  shift 2
  local program=${*: -1}
  got=$(env -u DISPLAY -u WAYLAND_DISPLAY "$@" --version) || {
    echo "package-linux: verify: $program --version failed" >&2
    return 1
  }
  if [[ $got != "$name $version" ]]; then
    echo "package-linux: verify: $program --version printed '$got', want '$name $version'" >&2
    return 1
  fi
}

# Succeed when the package tree at ROOT ships the command line as an executable
# usr/bin/placemat that prints "placemat VERSION"; otherwise say what is wrong with it.
cli_ok() {
  local root=$1 version=$2
  if [[ ! -f $root/usr/bin/placemat ]]; then
    echo "package-linux: verify: $root lacks usr/bin/placemat" >&2
    return 1
  fi
  if [[ ! -x $root/usr/bin/placemat ]]; then
    echo "package-linux: verify: $root/usr/bin/placemat is not executable" >&2
    return 1
  fi
  expect_version placemat "$version" "$root/usr/bin/placemat"
}

# Succeed when ROOT/AppRun is a regular file, no link, of mode 755 with SCRIPT's bytes;
# otherwise say which of the three is wrong.
apprun_ok() {
  local root=$1 script=$2 mode
  if [[ -L $root/AppRun || ! -f $root/AppRun ]]; then
    echo "package-linux: verify: $root lacks a regular AppRun" >&2
    return 1
  fi
  mode=$(stat -c %a -- "$root/AppRun") || return 1
  if [[ $mode != 755 ]]; then
    echo "package-linux: verify: $root/AppRun has mode $mode, want 755" >&2
    return 1
  fi
  if ! cmp -s -- "$root/AppRun" "$script"; then
    echo "package-linux: verify: $root/AppRun differs from $script" >&2
    return 1
  fi
}

# Print each soname of the space-separated SONAMES that is neither a file in LIBDIR nor the
# first field of a line of KNOWN, the text `ldconfig -p` prints.
unresolved_sonames() {
  local sonames=$1 libdir=$2 known=$3 so
  for so in $sonames; do
    [[ -f $libdir/$so ]] && continue
    # The whole field is compared, so a longer version never stands in for a shorter one.
    awk -v so="$so" '$1 == so { found = 1 } END { exit !found }' <<<"$known" || echo "$so"
  done
}

# Succeed when IMAGE, called through a link named placemat in SCRATCH/bin, is the command line
# of VERSION: it prints that version, exports BOARD with the bytes the unpacked command line
# BARE gives, exits 2 on a refused line, and reads a relative board path against the caller's
# folder. Every run is an extract-and-run without a display whose temp dir is SCRATCH/tmp.
# IMAGE, BOARD and SCRATCH are absolute; SCRATCH is made here and removed by the caller.
appimage_cli_ok() {
  local image=$1 version=$2 bare=$3 board=$4 scratch=$5 rc=0
  local link=$scratch/bin/placemat
  mkdir -p "$scratch/bin" "$scratch/tmp" || return 1
  ln -sfn -- "$image" "$link" || return 1
  local -a through=(env -u DISPLAY -u WAYLAND_DISPLAY APPIMAGE_EXTRACT_AND_RUN=1
    "TMPDIR=$scratch/tmp" "$link")
  expect_version placemat "$version" "${through[@]}" || return 1

  if ! env -u DISPLAY -u WAYLAND_DISPLAY "$bare" export "$board" -o - >"$scratch/bare.out"; then
    echo "package-linux: verify: $bare cannot export $board" >&2
    return 1
  fi
  if ! "${through[@]}" export "$board" -o - >"$scratch/link.out"; then
    echo "package-linux: verify: export through the placemat link failed" >&2
    return 1
  fi
  if [[ ! -s $scratch/link.out ]] || ! cmp -s -- "$scratch/link.out" "$scratch/bare.out"; then
    echo "package-linux: verify: export through the placemat link differs from $bare" >&2
    return 1
  fi

  "${through[@]}" export --no-such-flag "$board" >/dev/null 2>&1 || rc=$?
  if [[ $rc != 2 ]]; then
    echo "package-linux: verify: a refused line through the placemat link exited $rc, want 2" >&2
    return 1
  fi

  # A missing board is refused like any bad line, so this run is the one that shows the image
  # left the caller's directory alone.
  if ! (cd -- "$(dirname -- "$board")" && "${through[@]}" export "${board##*/}" -o -) \
    >"$scratch/relative.out" 2>/dev/null; then
    echo "package-linux: verify: a relative board path through the placemat link failed" >&2
    return 1
  fi
  if ! cmp -s -- "$scratch/relative.out" "$scratch/bare.out"; then
    echo "package-linux: verify: a relative export through the placemat link differs from $bare" >&2
    return 1
  fi
}

# Read `readelf -SW` text on stdin and print the file offset and size, in decimal, of the
# .digest_md5 section, where appimagetool writes the payload's digest into the runtime.
digest_section_range() {
  local range
  range=$(sed -n 's/^ *\[ *[0-9]*\] *\.digest_md5  *[A-Z_]*  *[0-9a-f]*  *\([0-9a-f]*\)  *\([0-9a-f]*\) .*/0x\1 0x\2/p' | head -n1)
  if [[ -z $range ]]; then
    echo "package-linux: verify: no .digest_md5 section in the pinned runtime" >&2
    return 1
  fi
  printf '%d %d\n' "${range% *}" "${range#* }"
}

# Succeed when IMAGE's payload starts at OFFSET, OFFSET is the size of the runtime PIN, and
# the bytes before it equal PIN outside the LEN bytes at START; otherwise name the first
# byte that differs, counted from zero.
runtime_bytes_ok() {
  local image=$1 pin=$2 offset=$3 start=$4 len=$5 size diffs rc=0 bad
  size=$(stat -c %s -- "$pin") || return 1
  if [[ $offset != "$size" ]]; then
    echo "package-linux: verify: $image payload starts at ${offset:-nothing}, the pinned runtime is $size bytes" >&2
    return 1
  fi
  if (($(stat -c %s -- "$image") < size)); then
    echo "package-linux: verify: $image is shorter than the pinned runtime" >&2
    return 1
  fi
  # cmp -l lists every differing byte from 1; its exit status is not used to tell a difference,
  # since GNU cmp 3.12 reports success when only an early block differs.
  diffs=$(cmp -l -n "$size" -- "$image" "$pin") || rc=$?
  if ((rc > 1)); then
    echo "package-linux: verify: cannot compare $image with the pinned runtime" >&2
    return 1
  fi
  bad=$(awk -v s="$start" -v n="$len" 'NF { o = $1 - 1; if (o < s || o >= s + n) { print o; exit } }' <<<"$diffs")
  if [[ -n $bad ]]; then
    echo "package-linux: verify: $image differs from the pinned runtime at byte $bad" >&2
    return 1
  fi
}

# Succeed when the runtime embedded in IMAGE is the pinned runtime file PIN. The offset is
# asked of the image itself, since that is the value its runtime mounts the payload at.
appimage_runtime_ok() {
  local image=$1 pin=$2 offset range start len
  offset=$(env -u APPIMAGE_EXTRACT_AND_RUN "$image" --appimage-offset) || {
    echo "package-linux: verify: $image --appimage-offset failed" >&2
    return 1
  }
  range=$(LC_ALL=C readelf -SW "$pin" | digest_section_range) || return 1
  read -r start len <<<"$range"
  runtime_bytes_ok "$image" "$pin" "$offset" "$start" "$len"
}

# Check that the .deb and AppImage in OUT hold a working app and command line of VERSION,
# start the app from their desktop entries, ship the notices, that the AppImage embeds the
# pinned runtime and Placemat's AppRun and is the command line through a link named placemat,
# that the .deb declares every library the app loads, and that this system or the AppImage
# holds each of them. Any failure is fatal.
verify_packages() {
  local out=$1 version=$2
  (
    work=$(mktemp -d)
    trap 'rm -rf -- "$work"' EXIT
    die() { echo "package-linux: verify: $*" >&2; exit 1; }

    local arch data missing
    arch=$(deb_arch "$(uname -m)") || die "unsupported machine $(uname -m)"
    unpack_deb "$out/placemat_${version}_$arch.deb" "$work/deb" || die "cannot unpack the .deb"
    data=$work/deb/data
    missing=$(deb_layout_missing "$data")
    [[ -z $missing ]] || die ".deb lacks: $(paste -sd' ' <<<"$missing")"
    local entry=$data/usr/share/applications/placemat-app.desktop
    desktop_entry_ok "$entry" placemat-app || die ".deb desktop entry is incomplete"
    desktop_exec_ok "$entry" placemat-app || die ".deb desktop entry does not start the app"
    expect_version placemat-app "$version" "$data/usr/bin/placemat-app" || exit 1
    cli_ok "$data" "$version" || exit 1
    local sonames
    sonames=$(binary_sonames "$data/usr/bin/placemat-app") || die "cannot read the libraries placemat-app loads"
    missing=$(missing_depends "$sonames" "$(deb_depends "$work/deb")")
    [[ -z $missing ]] || die "libraries missing from Depends: $missing"

    # Both AppImage modes unpack in user space, so no FUSE is needed.
    local appimage=$out/placemat_${version}_$(uname -m).AppImage root=$work/squashfs-root
    local runtime repo known
    repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd) || exit 1
    runtime=$(pinned_runtime "$(uname -m)") || exit 1
    # An extract-and-run leaves its tree in the temp dir for good, so each gets one under $work.
    mkdir -p "$work/tmp" || exit 1
    expect_version placemat-app "$version" env APPIMAGE_EXTRACT_AND_RUN=1 "TMPDIR=$work/tmp" "$appimage" || exit 1
    appimage_runtime_ok "$appimage" "$runtime" || exit 1
    (cd "$work" && "$appimage" --appimage-extract >/dev/null) || die "cannot extract the AppImage"
    desktop_entry_ok "$root/usr/share/applications/placemat-app.desktop" placemat-app ||
      die "AppImage desktop entry is incomplete"
    # Launchers read the entry at the AppDir root, a link into usr/share; AppRun never does.
    desktop_exec_ok "$root/placemat-app.desktop" placemat-app ||
      die "AppImage root desktop entry does not start the app"
    cli_ok "$root" "$version" || exit 1
    apprun_ok "$root" "$repo/scripts/AppRun" || exit 1
    appimage_cli_ok "$appimage" "$version" "$root/usr/bin/placemat" "$repo/crates/placemat-core/tests/fixtures/export/shapes.board" "$work/cli" || exit 1
    # Nothing points the loader at the AppDir, so a library the image does not carry on its
    # binaries' run path has to come from the system.
    sonames=$(binary_sonames "$root/usr/bin/placemat-app") || die "cannot read the libraries the AppImage's placemat-app loads"
    known=$(PATH=$PATH:/usr/sbin:/sbin ldconfig -p) || die "cannot list this system's libraries"
    missing=$(unresolved_sonames "$sonames" "$root/usr/lib" "$known")
    [[ -z $missing ]] || die "libraries neither in the AppImage nor on this system: $(paste -sd' ' <<<"$missing")"
    [[ -f $root/usr/lib/placemat-app/THIRD-PARTY-NOTICES.html ]] ||
      die "AppImage lacks usr/lib/placemat-app/THIRD-PARTY-NOTICES.html"
  )
}

# Print the build's SOURCE_DATE_EPOCH: the environment's when set, else ROOT's last commit
# date. Fail when neither gives a whole number, since an empty value crashes bindgen.
source_date_epoch() {
  local epoch=${SOURCE_DATE_EPOCH:-}
  if [[ -z $epoch ]]; then
    epoch=$(git -C "$1" log -1 --format=%ct 2>/dev/null) || epoch=
  fi
  if [[ ! $epoch =~ ^[0-9]+$ ]]; then
    echo "package-linux: no SOURCE_DATE_EPOCH (got '$epoch'); set it or package from a git checkout" >&2
    return 1
  fi
  echo "$epoch"
}

main() {
  local root cargo=${CARGO:-cargo}
  root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
  local want=0.11.8 got
  got=$("$cargo" packager --version 2>/dev/null) || got=none
  if [[ $got != "cargo-packager $want" ]]; then
    echo "package-linux: need cargo-packager $want (found: $got);" \
      "run: cargo install --locked cargo-packager --version $want" >&2
    return 1
  fi

  prepare_out_dir "$root" "${OUT_DIR:-$root/target/dist/linux}" || return 1
  local out
  out=$(realpath -m -- "${OUT_DIR:-$root/target/dist/linux}")
  cd "$root"

  # A bad tool pin or an unaccepted licence fails here, before the long release build;
  # the fetch is needed because cargo-about runs offline.
  seed_tools "$root/scripts/appimage-tools.txt" "$(uname -m)"
  seed_apprun "$root/scripts/AppRun" "$(uname -m)"
  local version
  version=$("$cargo" pkgid -p placemat-app)
  version=${version##*[#@]}
  SOURCE_DATE_EPOCH=$(source_date_epoch "$root") || return 1
  export SOURCE_DATE_EPOCH
  "$cargo" fetch --locked
  "$cargo" xtask notices --out "$out/THIRD-PARTY-NOTICES.html"

  "$cargo" build --release --locked -p placemat-app -p placemat-cli
  package_app "$out"
  rename_outputs "$out"
  rm -rf -- "$out/.cargo-packager"
  verify_packages "$out" "$version"
  write_sums "$out"
  echo "package-linux: artifacts in $out"
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then main "$@"; fi
