#!/bin/zsh
set -eu
pause() { if [[ -t 0 ]]; then read -k 1 '?Press any key to close.'; print; fi }
trap 'result=$?; if ((result != 0)); then print "\nSetup did not complete. Read the error above, then run this installer again."; pause; fi' EXIT
cd -- "${0:A:h}"
./lightroom-mcp install
print '\nInstalled. Next steps:'
print '  1. Quit and reopen Lightroom Classic.'
print '  2. Add the "binary" path shown above to your MCP client with the argument "stdio"'
print '     (or copy the generated mcp.json shown above).'
pause
