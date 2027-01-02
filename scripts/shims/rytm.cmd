@echo off
if "%~1"=="" (
  start "" "%~dp0UltraFastYT.exe"
  exit /b %ERRORLEVEL%
)
"%~dp0UltraFastYT.exe" %*
exit /b %ERRORLEVEL%
