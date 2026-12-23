#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

if command -v javac >/dev/null 2>&1; then
    javac scripts/VibeDetect.java
fi

cargo build --release
sudo install -m 0755 target/release/vibe /usr/local/bin/vibe
echo "Installed VIBE 1b1v to /usr/local/bin/vibe"
