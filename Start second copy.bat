@echo off
rem Starts a second game copy on this PC that joins the first copy (two players on one Steam account).
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\second-copy.ps1" %*
if errorlevel 1 pause
