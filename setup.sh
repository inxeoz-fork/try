#!/usr/bin/env bash
# Install trycd as a symlink and print shell configuration instructions.
# Usage: ./setup.sh [--global] [--no-build]
#   TRY_BIN_DIR overrides the symlink directory (default: ~/.local/bin).

set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_SRC="$PROJECT_DIR/target/release/trycd"
GLOBAL=0
DO_BUILD=1

for arg in "$@"; do
  case "$arg" in
    --global) GLOBAL=1 ;;
    --no-build) DO_BUILD=0 ;;
    -h|--help)
      echo "Usage: $0 [--global] [--no-build]"
      echo "  --global    install symlink in /usr/local/bin (uses sudo if needed)"
      echo "  --no-build  do not run cargo build --release"
      echo "  TRY_BIN_DIR overrides the install directory"
      exit 0
      ;;
    *) echo "Unknown option: $arg" >&2; exit 1 ;;
  esac
done

if [ "$GLOBAL" -eq 1 ]; then
  TARGET_DIR="/usr/local/bin"
else
  TARGET_DIR="${TRY_BIN_DIR:-$HOME/.local/bin}"
fi
LINK_PATH="$TARGET_DIR/trycd"

if [ "$DO_BUILD" -eq 1 ] || [ ! -x "$BIN_SRC" ]; then
  (cd "$PROJECT_DIR" && cargo build --release)
fi

if [ ! -x "$BIN_SRC" ]; then
  echo "Error: build failed; $BIN_SRC is missing" >&2
  exit 1
fi

mkdir -p "$TARGET_DIR"
if [ -L "$LINK_PATH" ]; then
  rm -f "$LINK_PATH"
elif [ -e "$LINK_PATH" ]; then
  echo "Error: $LINK_PATH already exists and is not a symlink. Refusing to overwrite it." >&2
  exit 1
fi

if [ ! -w "$TARGET_DIR" ]; then
  if command -v sudo >/dev/null 2>&1; then
    sudo ln -s "$BIN_SRC" "$LINK_PATH"
  else
    echo "Error: $TARGET_DIR is not writable" >&2
    exit 1
  fi
else
  ln -s "$BIN_SRC" "$LINK_PATH"
fi

echo "Installed: $LINK_PATH -> $BIN_SRC"
"$LINK_PATH" --version

case ":$PATH:" in
  *":$TARGET_DIR:"*) ;;
  *) echo "Note: add $TARGET_DIR to your PATH" ;;
esac

echo
echo "=== Nushell (~/.config/nushell/config.nu) ==="
echo "Create the hook file once:"
echo "    trycd init | save -f ~/.config/nushell/try.nu"
echo "Then add this line to ~/.config/nushell/config.nu:"
echo "    source ~/.config/nushell/try.nu"
echo
echo "Or paste this block directly into ~/.config/nushell/config.nu:"
SHELL=/usr/bin/nu "$LINK_PATH" init
echo
echo "=== Bash (~/.bashrc) ==="
echo '    eval "$(trycd init ~/Work)"'
echo
echo "=== Zsh (~/.zshrc) ==="
echo '    eval "$(trycd init ~/Work)"'
echo
echo "=== Fish (~/.config/fish/config.fish) ==="
echo '    trycd init ~/Work | source'
echo
echo "=== PowerShell (\$PROFILE) ==="
echo '    trycd install'
echo
echo "Automatic setup for your current shell: trycd install"
echo "Default tries root: ~/Work  (override with TRY_PATH)"
