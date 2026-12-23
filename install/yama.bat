@echo off
setlocal EnableDelayedExpansion

set "PROJECT_DIR=C:\Users\Mehmet\Downloads\vibe-1b1v\vibe"
set "INSTALL_DIR=%LOCALAPPDATA%\Programs\VIBE"
set "BIN_PATH=%INSTALL_DIR%\vibe.exe"

cd /d "%PROJECT_DIR%" || exit /b 1

if not exist "src\main.rs" (
    echo [ERR] src\main.rs not found: %PROJECT_DIR%
    exit /b 1
)

echo [1/4] Starting release build...
cargo build --release || exit /b 1

echo [2/4] Preparing install directory: %INSTALL_DIR%
if not exist "%INSTALL_DIR%" mkdir "%INSTALL_DIR%"

echo [3/4] Copying binary...
copy /Y "target\release\vibe.exe" "%BIN_PATH%" >nul || exit /b 1

echo [4/4] Running verification...
where.exe vibe
"%BIN_PATH%" dt "src\main.rs"
"%BIN_PATH%" conf show

echo [OK] Patch complete: %BIN_PATH%
endlocal