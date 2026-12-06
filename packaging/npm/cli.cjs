#!/usr/bin/env node
'use strict';

const { spawn } = require('node:child_process');
const path = require('node:path');

// macOS ships one universal binary; Windows arm64 runs the x64 build under emulation.
function binaryFor(platform, arch) {
  if (platform === 'darwin' && (arch === 'arm64' || arch === 'x64')) {
    return path.join(__dirname, 'bin', 'darwin', 'lightroom-mcp');
  }
  if (platform === 'win32' && (arch === 'x64' || arch === 'arm64')) {
    return path.join(__dirname, 'bin', 'win32-x64', 'lightroom-mcp.exe');
  }
  return null;
}

function main() {
  const binary = binaryFor(process.platform, process.arch);
  if (!binary) {
    console.error(`Lightroom MCP supports macOS and Windows only (not ${process.platform}-${process.arch}).`);
    process.exit(1);
  }
  const child = spawn(binary, process.argv.slice(2), { stdio: 'inherit', windowsHide: true });
  for (const signal of ['SIGINT', 'SIGTERM']) {
    process.on(signal, () => child.kill(signal));
  }
  child.on('error', error => {
    console.error(`Could not launch Lightroom MCP: ${error.message}`);
    process.exit(1);
  });
  child.on('exit', (code, signal) => {
    process.exit(code ?? (signal === 'SIGINT' ? 130 : 143));
  });
}

if (require.main === module) {
  main();
}
module.exports = { binaryFor };
