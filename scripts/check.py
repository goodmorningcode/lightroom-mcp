#!/usr/bin/env python3
"""Run schema/API tests and Lua SDK-model checks. --rust also builds/tests Rust.
No Lightroom installation is required for these checks.
"""
from __future__ import annotations
import argparse
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]

def run(command: list[str]) -> None:
    print('+ ' + ' '.join(command), flush=True)
    subprocess.run(command, cwd=ROOT, check=True)

def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--rust', action='store_true', help='Requires Cargo; generates lockfile if missing, then tests/builds with --locked')
    parser.add_argument('--lua', help='Lua executable with LuaFileSystem (lfs), e.g. lua5.1 or texlua')
    args = parser.parse_args()
    lua = args.lua or next((shutil.which(name) for name in ('lua5.1', 'lua', 'texlua') if shutil.which(name)), None)
    if not lua:
        parser.error('Install Lua 5.1 + LuaFileSystem, or supply --lua. No Lua tests were run.')
    run([sys.executable, '-m', 'pytest', 'tests/test_contracts.py', 'tests/test_distribution.py', 'tests/test_edit_workflow.py', '-q'])
    run([lua, 'scripts/lua_syntax.lua', *[str(f.relative_to(ROOT)) for f in sorted((ROOT / 'plugin/LightroomMCP.lrplugin').glob('*.lua'))]])
    with tempfile.TemporaryDirectory(prefix='lightroom-mcp-sdk-') as folder:
        run([lua, 'tests/test_lua.lua', str(ROOT), folder])
    if args.rust:
        if not shutil.which('cargo'):
            parser.error('Cargo is not installed. Rust tests/build were NOT run.')
        if not (ROOT / 'Cargo.lock').exists():
            run(['cargo', 'generate-lockfile'])
        run(['cargo', 'test', '--locked'])
        run(['cargo', 'build', '--release', '--locked'])
    else:
        print('Rust compilation/tests NOT requested; use --rust on a machine with Cargo.')
    print('Real Lightroom and native MCP-client acceptance checks remain separate.')

if __name__ == '__main__':
    main()
