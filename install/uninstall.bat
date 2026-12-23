@echo off
setlocal
set "INSTALL_DIR=%LOCALAPPDATA%\Programs\vibe"
if exist "%INSTALL_DIR%" (
    rmdir /S /Q "%INSTALL_DIR%"
    echo Removed %INSTALL_DIR%
) else (
    echo VIBE is not installed at %INSTALL_DIR%
)
endlocal
