@echo off
setlocal
"%~dp0lightroom-mcp.exe" install
if errorlevel 1 (
  echo.
  echo Setup did not complete. Read the error above, then run this installer again.
  pause
  exit /b 1
)
echo.
echo Installed. Next steps:
echo   1. Quit and reopen Lightroom Classic.
echo   2. Add the "binary" path shown above to your MCP client with the argument "stdio"
echo      (or copy the generated mcp.json shown above).
pause
