@echo off
if "%~1"=="" (
  start "" "%~dp0UltraFastYT.exe" --youtube
  exit /b %ERRORLEVEL%
)
"%~dp0UltraFastYT.exe" --youtube %*
exit /b %ERRORLEVEL%
