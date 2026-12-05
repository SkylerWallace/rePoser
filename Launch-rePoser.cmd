@echo off
if exist "%~dp0rePoser.exe" (
    start "" "%~dp0rePoser.exe" %*
    exit /b
)
if exist "%~dp0target\release\rePoser.exe" (
    start "" "%~dp0target\release\rePoser.exe" %*
    exit /b
)
if exist "%~dp0target\debug\rePoser.exe" (
    start "" "%~dp0target\debug\rePoser.exe" %*
    exit /b
)
echo Build rePoser with cargo build --locked first.
exit /b 1
