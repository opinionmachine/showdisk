#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT"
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
BIN="$ROOT/target/release/showdisk"
echo "Done: $BIN"
echo "  export PATH=\"$ROOT/target/release:\$PATH\""
