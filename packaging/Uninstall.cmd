@echo off
copy /y "%~dp0uninstall.ps1" "%TEMP%\sticky-uninstall.ps1" >nul
powershell -NoProfile -ExecutionPolicy Bypass -File "%TEMP%\sticky-uninstall.ps1"
pause
