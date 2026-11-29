@echo off
chcp 65001 >nul
title PointHub - Preview (installed data copy)
cd /d "%~dp0"
echo Starting preview against a COPY of the installed app data.
echo The installed folder is only read, never written.
echo.
powershell -NoProfile -ExecutionPolicy Bypass -File "scripts\preview.ps1" -CloneData
if errorlevel 1 pause
