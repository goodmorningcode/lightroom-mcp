#!/usr/bin/env python3
"""Validate the files scripts/package.py wrote, then smoke-test the installer and npm launcher
for this host in a throwaway HOME / APPDATA / LOCALAPPDATA. Never touches the real profile."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))
from package import cargo_version, latest_name, NPM_NAME  # noqa: E402

COMMON = {'LICENSE', 'THIRD_PARTY_NOTICES.md'}


def fail(message: str) -> None:
    raise SystemExit(f'check_packages: {message}')


def expect(name: str, actual: set[str], wanted: set[str]) -> None:
    if actual != wanted:
        fail(f'{name}: unexpected members {sorted(actual ^ wanted)}')
    print(f'ok  {name} ({len(actual)} members)')


def isolated_env(home: Path) -> dict:
    env = {**os.environ, 'HOME': str(home), 'USERPROFILE': str(home)}
    for key in ('APPDATA', 'LOCALAPPDATA'):
        env[key] = str(home / key)
        (home / key).mkdir(parents=True)
    env.pop('XDG_CONFIG_HOME', None)
    return env


def run(command: list[str], cwd: Path, env: dict) -> str:
    result = subprocess.run(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                            capture_output=True, text=True, timeout=120)
    if result.returncode:
        fail(f'{command} exited {result.returncode}\n{result.stdout}\n{result.stderr}')
    return result.stdout


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--dist', type=Path, default=ROOT / 'dist')
    parser.add_argument('--no-run', action='store_true', help='skip installer/launcher execution')
    args = parser.parse_args()
    dist, version = args.dist.resolve(), cargo_version()

    sums = dict(reversed(line.split('  ', 1)) for line in (dist / 'SHA256SUMS').read_text().splitlines())
    for name, digest in sums.items():
        if hashlib.sha256((dist / name).read_bytes()).hexdigest() != digest:
            fail(f'checksum mismatch for {name}')
    print(f'ok  SHA256SUMS ({len(sums)} files)')
    mac_zip, win_zip = f'lightroom-mcp-{version}-macos.zip', f'lightroom-mcp-{version}-windows-x64.zip'
    mcpb, tgz = f'lightroom-mcp-{version}.mcpb', f'arc-photo-lightroom-mcp-{version}.tgz'
    unknown = set(p.name for p in dist.iterdir()) - set(sums) - {'SHA256SUMS'}
    if unknown or mcpb not in sums:
        fail(f'unexpected or missing files: {sorted(unknown)} (mcpb present: {mcpb in sums})')
    mac, win = mac_zip in sums, win_zip in sums
    for name in (mac_zip, win_zip, mcpb):
        latest = latest_name(name, version)
        if name in sums and (latest not in sums or sums[latest] != sums[name]):
            fail(f'{latest} is missing or differs from {name}')
    stray = {latest_name(n, version) for n in (mac_zip, win_zip, mcpb) if n not in sums} & set(sums)
    if stray:
        fail(f'version-less files without their versioned twin: {sorted(stray)}')
    print('ok  version-less copies match their versioned files')

    if mac:
        expect(mac_zip, set(zipfile.ZipFile(dist / mac_zip).namelist()),
               COMMON | {'lightroom-mcp', 'Install.command', 'README.txt'})
    if win:
        expect(win_zip, set(zipfile.ZipFile(dist / win_zip).namelist()),
               COMMON | {'lightroom-mcp.exe', 'Install.cmd', 'README.txt'})
    with zipfile.ZipFile(dist / mcpb) as bundle:
        servers = {'server/lightroom-mcp'} if mac else set()
        servers |= {'server/lightroom-mcp.exe'} if win else set()
        expect(mcpb, set(bundle.namelist()), COMMON | {'manifest.json'} | servers)
        manifest = json.loads(bundle.read('manifest.json'))
    platforms = [p for p, given in (('darwin', mac), ('win32', win)) if given]
    if manifest['version'] != version or manifest['compatibility']['platforms'] != platforms:
        fail(f'MCPB manifest version/platforms wrong: {manifest["version"]} {manifest["compatibility"]}')

    if tgz in sums:
        with tarfile.open(dist / tgz) as archive:
            bins = {'package/bin/darwin/lightroom-mcp'} if mac else set()
            bins |= {'package/bin/win32-x64/lightroom-mcp.exe'} if win else set()
            expect(tgz, set(archive.getnames()), {f'package/{n}' for n in COMMON | {'package.json', 'cli.cjs', 'README.md'}} | bins)
            meta = json.load(archive.extractfile('package/package.json'))
        if 'private' in meta or meta['name'] != NPM_NAME or meta['version'] != version \
                or meta['bin'] != {'lightroom-mcp': 'cli.cjs'} or meta['os'] != ['darwin', 'win32']:
            fail(f'npm package.json is not publishable as expected: {meta}')
        print('ok  npm package.json')

    if args.no_run:
        return
    host_zip = mac_zip if sys.platform == 'darwin' and mac else win_zip if os.name == 'nt' and win else None
    if host_zip is None:
        print('Installer/launcher execution skipped: no package for this host.')
        return
    with tempfile.TemporaryDirectory(prefix='lrmcp-', dir=None if os.name == 'nt' else '/tmp',
                                     ignore_cleanup_errors=True) as temp:
        temp = Path(temp)
        env = isolated_env(temp / 'home')
        unpacked = temp / 'zip'
        with zipfile.ZipFile(dist / host_zip) as archive:
            for info in archive.infolist():
                path = Path(archive.extract(info, unpacked))
                path.chmod(info.external_attr >> 16 & 0o777 or 0o644)
        if os.name == 'nt':
            output = run(['cmd.exe', '/c', str(unpacked / 'Install.cmd')], unpacked, env)
            installed = Path(env['LOCALAPPDATA']) / 'LightroomMCP/bin/lightroom-mcp.exe'
        else:
            output = run(['/bin/zsh', str(unpacked / 'Install.command')], unpacked, env)
            installed = temp / 'home/Library/Application Support/LightroomMCP/bin/lightroom-mcp'
        if not installed.is_file() or 'Next steps' not in output:
            fail(f'installer did not install {installed}:\n{output}')
        print(f'ok  {host_zip} installer in isolated home')
        if tgz in sums and shutil.which('node'):
            with tarfile.open(dist / tgz) as archive:
                archive.extractall(temp / 'npm', filter='tar')
            reported = run(['node', 'cli.cjs', '--version'], temp / 'npm/package', env).strip()
            if reported != f'lightroom-mcp {version}':
                fail(f'npm launcher reported {reported!r}')
            print(f'ok  npm launcher: {reported}')


if __name__ == '__main__':
    main()
