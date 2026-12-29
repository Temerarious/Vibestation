@echo off
setlocal
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0get-cores.ps1" %*
exit /b %ERRORLEVEL%
