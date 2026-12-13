@echo off
rem Test versions only: puts you on the chain-gun steed (see TEST-VERSION.md).
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\give-steed.ps1" %*
echo.
pause
