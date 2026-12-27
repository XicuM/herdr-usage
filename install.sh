#!/bin/sh
# Installs or updates herdr-usage on this machine: the program in ~/.local/bin, and where the Herdr app is, its mod.
set -eu

DIR=$(cd "$(dirname "$0")" && pwd)
BIN="$HOME/.local/bin"
APP="$HOME/.config/herdr-app"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$DIR/Cargo.toml" | head -n 1)
[ "$(uname -s)" = Darwin ] && OS=macos || OS=linux
ARCH=$(uname -m)
[ "$ARCH" = arm64 ] && ARCH=aarch64

mkdir -p "$BIN"
new="$BIN/herdr-usage.new"
trap 'rm -f "$new"' EXIT
# This checkout's release, else a build of it.
if curl -fsSL -o "$new" "https://github.com/XicuM/herdr-usage/releases/download/v$VERSION/herdr-usage-$OS-$ARCH"; then
  echo "Downloaded herdr-usage $VERSION"
elif command -v cargo >/dev/null; then
  echo "No release of $VERSION for $OS $ARCH: building it"
  cargo build --release --locked --manifest-path "$DIR/Cargo.toml"
  cp "$DIR/target/release/herdr-usage" "$new"
else
  echo "No release of $VERSION for $OS $ARCH: install Rust (https://rustup.rs) to build it" >&2
  exit 1
fi
chmod 755 "$new"
"$new" --version >/dev/null
mv "$new" "$BIN/herdr-usage"
echo "Installed $BIN/herdr-usage"

if [ -d "$APP" ]; then
  # Copied, not linked: Herdr won't load icons through a link that leaves its home.
  mkdir -p "$APP/mods/herdr-usage"
  cp "$DIR"/mods/herdr-usage/* "$APP/mods/herdr-usage/"
  # Before 0.1.0 the mod read everything itself, through these.
  rm -f "$APP/mods/herdr-usage/helpers/claude-usage.sh" "$APP/mods/herdr-usage/helpers/codex-limits.sh" "$APP/mods/herdr-usage/helpers/turns.sh"
  rmdir "$APP/mods/herdr-usage/helpers" 2>/dev/null || true
  echo "Installed the mod in $APP/mods/herdr-usage; switch layouts away and back to load it"
fi
