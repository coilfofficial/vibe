#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="${VIBE_PROJECT_DIR:-$PWD}"
INSTALL_DIR="${VIBE_INSTALL_DIR:-$HOME/.local/bin}"
BIN_NAME="vibe"

cd "$PROJECT_DIR"

if [[ ! -f "src/main.rs" ]]; then
  echo "[ERR] src/main.rs not found: $PROJECT_DIR" >&2
  exit 1
fi

echo "[1/4] Starting release build..."
cargo build --release

echo "[2/4] Preparing install directory: $INSTALL_DIR"
mkdir -p "$INSTALL_DIR"

echo "[3/4] Copying binary..."
install -m 0755 "target/release/vibe" "$INSTALL_DIR/$BIN_NAME"

echo "[4/4] Running verification..."
command -v vibe || true
"$INSTALL_DIR/$BIN_NAME" dt "src/main.rs"
"$INSTALL_DIR/$BIN_NAME" conf show

echo "[OK] Patch complete: $INSTALL_DIR/$BIN_NAME"