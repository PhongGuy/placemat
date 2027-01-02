#!/usr/bin/env bash
# Installs or uninstalls placemat for this OS: `install.sh install|uninstall`.
# PLACEMAT_PREFIX becomes cargo's --root; JOBS caps the build; PLACEMAT_INSTALL_SKIP_CARGO=1 skips
# cargo so tests can check the desktop entry alone.
set -euo pipefail

if [ $# -ne 1 ] || { [ "$1" != install ] && [ "$1" != uninstall ]; }; then
  echo "usage: $0 install|uninstall" >&2
  exit 2
fi
action=$1
root=$(cd "$(dirname "$0")/.." && pwd)
cargo=${CARGO:-cargo}
skip_cargo=${PLACEMAT_INSTALL_SKIP_CARGO:-}

# The bin directory cargo installs into, in cargo's own order of precedence.
root_args=()
if [ -n "${PLACEMAT_PREFIX:-}" ]; then
  prefix=$PLACEMAT_PREFIX
  case $prefix in /*) ;; *) prefix=$PWD/$prefix ;; esac
  root_args=(--root "$prefix")
  bin=$prefix/bin
elif [ -n "${CARGO_INSTALL_ROOT:-}" ]; then
  bin=$CARGO_INSTALL_ROOT/bin
else
  bin=${CARGO_HOME:-$HOME/.cargo}/bin
fi
case $bin in /*) ;; *) bin=$PWD/$bin ;; esac

# Exec quoted per the desktop entry spec. The string escape doubles each backslash that
# quoting adds, so a backslash becomes four and " ` $ get two in front; % is doubled.
exec_path=$(printf '%s' "$bin/placemat-app" | sed -e 's/\\/\\\\\\\\/g' -e 's/["`$]/\\\\&/g' -e 's/%/%%/g')

# XDG requires an absolute data home and says a relative one is ignored.
data=${XDG_DATA_HOME:-}
case $data in /*) ;; *) data=$HOME/.local/share ;; esac
# The same file name, icon name and window class as the .deb and AppImage entry.
desktop=$data/applications/placemat-app.desktop
hicolor=$data/icons/hicolor
# hicolor has no 1024 directory, so the largest committed export is left out.
sizes=(16 24 32 48 64 128 256 512)

# Cache refreshers are optional and their failure never fails the install.
refresh_caches() {
  if command -v update-desktop-database >/dev/null; then
    update-desktop-database -q "$data/applications" 2>/dev/null || true
  fi
  # Only an existing user cache is refreshed: a new one would hide icons other apps add later.
  if command -v gtk-update-icon-cache >/dev/null && [ -f "$hicolor/icon-theme.cache" ]; then
    gtk-update-icon-cache -q -t "$hicolor" 2>/dev/null || true
  fi
}

# An install from before the split named its entry and icons after the one binary. Left in
# place, that entry would show a second launcher item that starts the command line.
remove_old_entry() {
  command rm -f "$data/applications/placemat.desktop"
  for n in "${sizes[@]}"; do
    command rm -f "$hicolor/${n}x$n/apps/placemat.png"
  done
}

# cargo_install PACKAGE [FLAG]: build and install one package of this checkout.
cargo_install() {
  CARGO_PROFILE_RELEASE_TRIM_PATHS=object CARGO_BUILD_JOBS=${JOBS:-4} "$cargo" install --locked ${2+"$2"} ${root_args[@]+"${root_args[@]}"} \
    --path "$root/crates/$1"
}

# Cargo keys an install record by name, version and source path, so only its own list says what
# is installed. Each record lands in rec_name, rec_ver and rec_path (the path is empty unless the
# source is a directory), and the record that owns the `placemat` binary in placemat_owner.
read_records() {
  local list line header name='' ver='' path=''
  list=$("$cargo" install --list ${root_args[@]+"${root_args[@]}"}) || return 1
  rec_count=0 placemat_owner=''
  while IFS= read -r line; do
    case $line in
      '    '*)
        if [ "$line" = '    placemat' ] && [ -n "$name" ]; then placemat_owner=$((rec_count - 1)); fi
        ;;
      [!\ ]*:)
        # `name vX.Y.Z (/abs/path):`; a registry record has no parenthesis.
        header=${line%:}
        name=${header%% *} path=''
        case $header in
          *' (/'*')')
            path=${header#* (}
            path=${path%)}
            header=${header%% (*}
            ;;
        esac
        ver=${header#* v}
        rec_name[rec_count]=$name rec_ver[rec_count]=$ver rec_path[rec_count]=$path
        rec_count=$((rec_count + 1))
        ;;
    esac
  done <<EOF
$list
EOF
}

# Before the split the app package built `placemat`, and cargo keeps that file and its claim on
# the name across reinstalls. Only that leftover is replaced; a `placemat` of anyone else stops
# the install here, before the build, and is never overwritten.
install_command_line() {
  local owner force=''
  [ -z "$skip_cargo" ] || return 0
  read_records
  if [ -n "$placemat_owner" ]; then
    owner=${rec_name[placemat_owner]}
    if [ "$owner" = placemat-app ] && [ -n "${rec_path[placemat_owner]}" ]; then
      force=--force
      echo "Replacing $bin/placemat, left by an earlier make install of Placemat."
    elif [ "$owner" != placemat-cli ]; then
      echo "$bin/placemat belongs to cargo package \`$owner\`, not Placemat; uninstall it and run make install again." >&2
      exit 1
    fi
  elif [ -e "$bin/placemat" ] || [ -L "$bin/placemat" ]; then
    echo "$bin/placemat exists and was not installed by cargo; move it aside and run make install again." >&2
    exit 1
  fi
  cargo_install placemat-cli ${force:+"$force"}
}

# Every record of the two packages that came from a checkout is removed by its full spec: a bare
# name is ambiguous once two versions or two checkouts are on record. In the spec % is escaped
# first, so the escapes of the other characters are not escaped again.
uninstall_packages() {
  local i name spec failed=0
  read_records || return 1
  i=0
  while [ "$i" -lt "$rec_count" ]; do
    name=${rec_name[i]}
    if [ "$name" = placemat-app ] || [ "$name" = placemat-cli ]; then
      if [ -z "${rec_path[i]}" ]; then
        echo "Leaving $name v${rec_ver[i]} alone: it was not installed from a Placemat checkout."
      else
        spec=$(printf '%s' "${rec_path[i]}" | sed -e 's/%/%25/g' -e 's/#/%23/g' -e 's/?/%3F/g' -e 's/ /%20/g')
        spec="path+file://$spec#$name@${rec_ver[i]}"
        if ! "$cargo" uninstall ${root_args[@]+"${root_args[@]}"} "$spec"; then
          echo "install.sh: could not uninstall $name ${rec_ver[i]} (${rec_path[i]})" >&2
          failed=1
        fi
      fi
    fi
    i=$((i + 1))
  done
  return "$failed"
}

# Whether $bin is an entry of PATH, compared as text once trailing slashes are dropped. An empty
# entry means the current directory and never matches.
bin_on_path() {
  local want=$bin rest=${PATH:-}: entry
  while [ "${want%/}" != "$want" ]; do want=${want%/}; done
  while [ -n "$rest" ]; do
    entry=${rest%%:*}
    rest=${rest#*:}
    [ -n "$entry" ] || continue
    while [ "${entry%/}" != "$entry" ]; do entry=${entry%/}; done
    [ "$entry" != "$want" ] || return 0
  done
  return 1
}

# Without $bin on PATH the `placemat` command is not found, so say the line that adds it, quoted
# so it is right when pasted: for fish in single quotes, for the others in double quotes.
path_hint() {
  local quoted shell=${SHELL:-}
  ! bin_on_path || return 0
  echo "$bin is not on PATH. To use the placemat command, add this line to your shell's startup file:"
  quoted=${bin//\\/\\\\}
  if [ "${shell##*/}" = fish ]; then
    quoted=${quoted//\'/\\\'}
    echo "  fish_add_path '$quoted'"
  else
    quoted=${quoted//\"/\\\"}
    quoted=${quoted//\$/\\\$}
    quoted=${quoted//\`/\\\`}
    echo "  export PATH=\"$quoted:\$PATH\""
  fi
}

os=$(uname -s)
if [ "$os" != Linux ] && [ "$os" != Darwin ]; then
  echo "install.sh: $os is not supported; only Linux and macOS are" >&2
  exit 1
fi

if [ "$action" = install ]; then
  # The app goes first and alone: if its build fails nothing has been touched, and an older
  # install keeps working.
  if [ -z "$skip_cargo" ]; then
    cargo_install placemat-app
  fi
  if [ "$os" = Darwin ]; then
    install_command_line
    echo "Installed placemat in $bin; the .app bundle comes with the release milestone."
    path_hint || true
    exit 0
  fi
  mkdir -p "$(dirname "$desktop")"
  for n in "${sizes[@]}"; do
    mkdir -p "$hicolor/${n}x$n/apps"
    command cp -f "$root/assets/icon/generated/png/${n}x$n.png" "$hicolor/${n}x$n/apps/placemat-app.png"
  done
  cat >"$desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Placemat
Comment=A repo-native whiteboard, diagram and notes app
Exec="$exec_path"
Icon=placemat-app
StartupWMClass=placemat-app
Terminal=false
Categories=Office;
EOF
  remove_old_entry
  refresh_caches
  # The entry is in place before the command line is tried, so a failure below still leaves
  # a launcher item that starts the app just installed.
  install_command_line
  echo "Installed placemat in $bin, with a desktop entry at $desktop."
  path_hint || true
else
  # A failed removal is reported after the entries are gone, and nothing claims success.
  cargo_failed=0
  if [ -z "$skip_cargo" ]; then
    uninstall_packages || cargo_failed=1
  fi
  if [ "$os" = Linux ]; then
    command rm -f "$desktop"
    for n in "${sizes[@]}"; do
      command rm -f "$hicolor/${n}x$n/apps/placemat-app.png"
    done
    remove_old_entry
    refresh_caches
  fi
  [ "$cargo_failed" = 0 ] || exit 1
  echo "Uninstalled placemat."
fi
