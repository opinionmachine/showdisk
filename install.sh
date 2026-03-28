#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT"
RELEASE_DIR="$ROOT/target/release"
MSRV="${RUST_MSRV:-1.74}"
echo "showdisk install: checking Rust (MSRV ${MSRV})..."
if ! command -v cargo >/dev/null 2>&1; then
  echo "error: cargo not found. Install https://rustup.rs" >&2
  echo "  Arch: sudo pacman -S rust" >&2
  echo "  Debian/Ubuntu: sudo apt install cargo build-essential" >&2
  exit 1
fi
command -v rustc >/dev/null 2>&1 || { echo "error: rustc not found" >&2; exit 1; }
echo "Building release..."
cargo build --release
BIN="$RELEASE_DIR/showdisk"
echo "Done: $BIN"
echo "  export PATH=\"$RELEASE_DIR:\$PATH\""

MARKER="# showdisk PATH (added by install.sh)"

append_release_to_zshrc() {
  local zshrc="${HOME}/.zshrc"
  if [[ -f "$zshrc" ]] && grep -qF "$MARKER" "$zshrc"; then
    echo "~/.zshrc already contains the showdisk PATH block — not appending again."
    return 0
  fi
  {
    echo ""
    echo "$MARKER"
    echo "export PATH=\"$RELEASE_DIR:\$PATH\""
  } >>"$zshrc"
  echo "Appended to $zshrc (open a new terminal or run: source ~/.zshrc)"
}

if [[ -t 0 ]] && [[ -t 1 ]]; then
  read -r -p "Append $RELEASE_DIR to PATH in ~/.zshrc? [y/N] " reply || true
  if [[ "${reply:-}" =~ ^[Yy]$ ]]; then
    append_release_to_zshrc
  else
    echo "Skipped ~/.zshrc. You can add manually:"
    echo "  echo 'export PATH=\"$RELEASE_DIR:\$PATH\"' >> ~/.zshrc"
  fi
else
  echo "Non-interactive shell: skipped ~/.zshrc prompt. To add PATH yourself:"
  echo "  echo 'export PATH=\"$RELEASE_DIR:\$PATH\"' >> ~/.zshrc"
fi
