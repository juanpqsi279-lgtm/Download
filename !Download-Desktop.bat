@echo off
setlocal disabledelayedexpansion
cd /d "%~dp0"

set "NEED_SETUP=0"
if not exist "runtime\pythonw.exe" set "NEED_SETUP=1"
if not exist "site-packages\fastapi" set "NEED_SETUP=1"
if not exist "bin\ffmpeg.exe" set "NEED_SETUP=1"
if not exist "bin\ffprobe.exe" set "NEED_SETUP=1"
if not exist "bin\deno.exe" set "NEED_SETUP=1"

if "%NEED_SETUP%"=="1" (
  powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\bootstrap.ps1"
  if errorlevel 1 (
    echo.
    echo No se pudo completar la configuracion inicial de !Download.
    pause
    exit /b 1
  )
)

start "" "%~dp0runtime\pythonw.exe" "%~dp0desktop_main.py"
