# VIBE (v1b1v)
> Note: This project is vibe-coded.

Cross-platform terminal code editor and CLI utility built with a multi-language architecture (Rust, C, Python, and Java) for the **COIL Foundation**.

## Layout & Navigation
- **Top Header Bar:** Displays `VIBE | v1b1v`, current focus mode, and active file name.
- **Left Pane (Tree):** Shows the directory tree and highlights the active file (`<-- HERE`).
- **Right Pane (Editor):** Displays line numbers, C-backed line diagnostics, and `syntect` syntax highlighting.
- **Tab Key Switching:** Press `Tab` to switch focus between the editor and the tree panel.
- **Switch Warning / Notice:** Switching files from the tree prompts a warning if there are unsaved changes (`Y/S/N`) or a notice if the file was recently saved.
- **Mouse Support:** Click to position the cursor, drag to select text, click tree items to focus or open, and scroll either pane with the wheel.
- **Flicker-Free Rendering:** Uses buffered `BufWriter` and `queue!` frame flushes instead of clearing lines individually.

## CLI Commands
- `vibe help` — Print usage instructions and the Ctrl shortcut guide.
- `vibe "<file>"` — Open an existing file or create a new one.
- `vibe cr "<file>"` — Create parent directories and file if needed, then open.
- `vibe rm "<file>"` — Remove a file or directory.
- `vibe mv "<source>" "<destination>"` — Move or rename a file or directory.
- `vibe ls [dir]` — List contents of the current or specified directory.
- `vibe ls -t [dir]` — Display the directory tree of the current or specified directory.
- `vibe lib` — Interactive CLI manager to install or uninstall packages via `pip` (Python) or `cargo` (Rust).
- `vibe dt "<file_or_path>"` — Inspect file type, language, compilation state, timestamps, license, and maker/Authenticode metadata (quote paths containing spaces).
- `vibe conf init|show|load <path|url>|reset` — Manage `.vibeconf` JSON themes.

## Path Normalization
- Normalizes Windows drive letters and mixed slashes across commands (`cr`, `rm`, `mv`, `dt`, and opening files), including `C:/dir/file.rs`, `C:\\dir\\file.rs`, `c.//dir/file.rs`, and repeated slashes (`//`).

## Install & Update Scripts (`install/`)
- **Installers:**
  - Windows 11: `install/install-win11.bat` (`%LOCALAPPDATA%\Programs\VIBE\vibe.exe`)
  - macOS: `install/install-macos.sh`
  - Linux: `install/install-linux.sh`
- **Updaters (`yama`):**
  - Windows 11: `install/yama.bat` — Pulls latest changes (if `.git` exists), recompiles `VibeDetect.java` if `javac` is available, builds `vibe.exe` with `cargo build --release`, and updates the installed binary.
  - macOS / Linux: `install/yama.sh` — Pulls latest changes (if `.git` exists), recompiles `VibeDetect.java` if `javac` is available, builds `vibe` with `cargo build --release`, and updates the installed binary.
- **Uninstallers:**
  - Windows 11: `install/uninstall.bat`
  - macOS / Linux: `install/uninstall.sh`

## Editor Shortcuts
- `Ctrl+S` — Save the current file.
- `Ctrl+X` — Quit the editor (`Ctrl+Q` removed).
- `Ctrl+F` — Search text (`Enter` for next, `Esc` to cancel).
- `Ctrl+L` — Display cursor coordinates and counts (`Ln X/Total, Col Y/LineLen`).
- `Ctrl+A` — Select all text.
- `Ctrl+C` / `Ctrl+V` — Copy to or paste from the system clipboard.
- `Ctrl+Z` — Undo the last edit.
- `Ctrl+T` — Toggle the left Tree panel open or closed.
- `Tab` — Switch focus between Editor and Tree.
- `Ctrl+R` — Save and run the current file in a separate window (with headless fallback).
- `Ctrl+B` — Save and build/compile the current file in a separate window (with headless fallback).
- `Ctrl+D` — Save and launch a debugger (`pdb`, `rust-gdb`/`gdb`, `jdb`) in a separate window.
- `Ctrl+K` — Open the package/library prompt (`pip install`, `cargo add`, or language hints).
- `Ctrl+H` — Show the Ctrl shortcut guide in the bottom bar.

## Theme & CLI Styling
- Uses neutral grey/white editor chrome with configurable `.vibeconf` colors (including comment styling) and ANSI colors for `vibe help`, `vibe ls`, `vibe dt`, and `vibe conf`.

## License
Released under the [MIT License](LICENSE).

MIT License © 2026 COIL Foundation
