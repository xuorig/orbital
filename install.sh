#!/bin/sh
# Installs Orbital: the orbital program, and the Lua file that gives Rex the
# action that opens it.
#
#   curl -fsSL https://raw.githubusercontent.com/xuorig/orbital/main/install.sh | sh
#
# Run it again to update. These variables change what it does:
#
#   ORBITAL_VERSION      the release to install, such as v0.1.0 (default: the latest)
#   ORBITAL_INSTALL_DIR  where the program goes (default: ~/.local/bin)

set -eu

repo="https://github.com/xuorig/orbital"

fail() {
  echo "install.sh: $*" >&2
  exit 1
}

# The release archive is named after the Rust target it was built for.
target() {
  case "$(uname -m)" in
    arm64 | aarch64) arch=aarch64 ;;
    x86_64 | amd64) arch=x86_64 ;;
    *) fail "there is no Orbital build for $(uname -m) processors; build it from source: $repo" ;;
  esac
  case "$(uname -s)" in
    Darwin) echo "$arch-apple-darwin" ;;
    Linux) echo "$arch-unknown-linux-musl" ;;
    *) fail "there is no Orbital build for $(uname -s); build it from source: $repo" ;;
  esac
}

# Rex loads modules from beside its config file.
rex_config() {
  if [ -n "${REX_CONFIG:-}" ]; then
    echo "$REX_CONFIG"
  else
    echo "${XDG_CONFIG_HOME:-$HOME/.config}/rex/init.lua"
  fi
}

main() {
  for program in curl tar; do
    command -v "$program" >/dev/null || fail "$program is needed, and isn't installed"
  done

  target=$(target)
  archive="orbital-$target.tar.gz"
  if [ -n "${ORBITAL_VERSION:-}" ]; then
    url="$repo/releases/download/$ORBITAL_VERSION/$archive"
  else
    url="$repo/releases/latest/download/$archive"
  fi

  bin_dir="${ORBITAL_INSTALL_DIR:-$HOME/.local/bin}"
  init=$(rex_config)
  config_dir=$(dirname "$init")

  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT

  curl -fsSL "$url" -o "$tmp/$archive" || fail "couldn't download $url"
  tar -xzf "$tmp/$archive" -C "$tmp"

  # Move the program into place rather than copy over it, so that an orbital
  # that is running keeps the file it started from.
  mkdir -p "$bin_dir"
  bin_dir=$(cd "$bin_dir" && pwd)
  cp "$tmp/orbital" "$bin_dir/.orbital.new"
  chmod 755 "$bin_dir/.orbital.new"
  mv -f "$bin_dir/.orbital.new" "$bin_dir/orbital"
  echo "Installed $("$bin_dir/orbital" --version) as $bin_dir/orbital"

  # A link here is a checkout someone is working from. Leave it alone.
  lua="$config_dir/orbital.lua"
  if [ -L "$lua" ]; then
    echo "Left $lua as it is: it is a link to $(readlink "$lua")"
  else
    # The action is told where the program is, rather than left to find it
    # on the PATH: Rex starts it from a login shell, whose PATH can lack a
    # directory that an interactive shell's has.
    mkdir -p "$config_dir"
    program=$(printf '%s' "$bin_dir/orbital" | sed 's/[&|\\]/\\&/g')
    sed "s|^local program = .*|local program = [[$program]]|" "$tmp/orbital.lua" >"$lua.new"
    mv -f "$lua.new" "$lua"
    echo "Installed the Rex action as $lua"
  fi

  case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *)
      echo
      echo "$bin_dir isn't on your PATH. Rex finds orbital without it."
      echo "Add it to run orbital update yourself."
      ;;
  esac

  echo
  if grep -q 'require *(\{0,1\} *["'\'']orbital["'\'']' "$init" 2>/dev/null; then
    echo "$init already loads it. To pick up this version, run:"
    echo
  else
    echo "To finish, add these lines to $init:"
    echo
    echo '  require("orbital")'
    echo '  rex.bind("ctrl+a>o", "orbital")'
    echo
    echo "Then run:"
    echo
  fi
  echo "  rex config reload"
}

# Everything runs from this last line, so that a download that stops halfway
# runs nothing.
main
