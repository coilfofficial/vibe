@echo off
setlocal
cd /d "%~dp0.."

where javac >nul 2>nul
if %errorlevel%==0 (
    javac scripts\VibeDetect.java
)

cargo build --release
if errorlevel 1 exit /b 1

set "INSTALL_DIR=%LOCALAPPDATA%\Programs\vibe"
if not exist "%INSTALL_DIR%" mkdir "%INSTALL_DIR%"
copy /Y "target\release\vibe.exe" "%INSTALL_DIR%\vibe.exe" >nul

for /f "skip=2 tokens=2*" %%A in ('reg query "HKCU\Environment" /v Path 2^>nul') do set "USER_PATH=%%B"
echo "%USER_PATH%" | find /I "%INSTALL_DIR%" >nul
if errorlevel 1 (
    if defined USER_PATH (
        setx PATH "%USER_PATH%;%INSTALL_DIR%" >nul
    ) else (
        setx PATH "%INSTALL_DIR%" >nul
    )
)

echo Installed VIBE 1b1v (vibe.exe) to %INSTALL_DIR%
endlocal
