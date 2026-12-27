@echo off
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0setup-desk.ps1"
if errorlevel 1 (
  echo MarathonManager setup failed.
  pause
  exit /b 1
)
start "" "%~dp0marathon-manager.exe"
