#!/usr/bin/env bash
set -euo pipefail
if [ -f "/usr/local/bin/vibe" ]; then
    sudo rm -f /usr/local/bin/vibe
    echo "Removed /usr/local/bin/vibe"
else
    echo "VIBE VIBE is not installed at /usr/local/bin/vibe"
fi
