#!/usr/bin/env python3
"""Build the Lightroom MCP release files from prebuilt binaries. Never uploads or publishes.

Writes into --output: lightroom-mcp-<ver>-macos.zip, lightroom-mcp-<ver>-windows-x64.zip,
lightroom-mcp-<ver>.mcpb, arc-photo-lightroom-mcp-<ver>.tgz (needs both binaries unless
--allow-partial-npm) and SHA256SUMS. The ZIP files and the .mcpb are also written without the
version (lightroom-mcp-macos.zip, ...) as byte-identical copies, for the README's links to the
latest release. Output is deterministic for identical inputs.
"""
from __future__ import annotations

import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REPO_URL = 'https://github.com/goodmorningcode/lightroom-mcp'
NPM_NAME = '@arc-photo/lightroom-mcp'
LATEST_SUFFIXES = ('-macos.zip', '-windows-x64.zip', '.mcpb')
ZIP_TIME = (1980, 1, 1, 0, 0, 0)
TAR_TIME = 315532800  # 1980-01-01, matching the ZIP timestamp.

README = """Lightroom MCP {version} for {platform}

1. Double-click {installer}.
2. Quit and reopen Adobe Lightroom Classic.
3. In your MCP client, add the "binary" path the installer printed as the
   command, with the single argument: stdio
   (the installer also writes a ready-made mcp.json next to it).

Full instructions: {repo}#readme
"""


def cargo_version(root: Path = ROOT) -> str:
    match = re.search(r'^version\s*=\s*"([^"]+)"', (root / 'Cargo.toml').read_text(), re.M)
    if not match:
        raise SystemExit('No version found in Cargo.toml')
    return match.group(1)


def write_zip(path: Path, members: dict[str, tuple[bytes, int]]) -> None:
    with zipfile.ZipFile(path, 'w', zipfile.ZIP_DEFLATED) as archive:
        for name in sorted(members):
            data, mode = members[name]
            info = zipfile.ZipInfo(name, ZIP_TIME)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 3  # Unix, so the mode bits below are honoured.
            info.external_attr = (0o100000 | mode) << 16
            archive.writestr(info, data)


def write_tgz(path: Path, members: dict[str, tuple[bytes, int]]) -> None:
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode='w', format=tarfile.PAX_FORMAT) as archive:
        for name in sorted(members):
            data, mode = members[name]
            info = tarfile.TarInfo('package/' + name)
            info.size, info.mode, info.mtime = len(data), mode, TAR_TIME
            info.uid = info.gid = 0
            info.uname = info.gname = ''
            archive.addfile(info, io.BytesIO(data))
    with open(path, 'wb') as raw, gzip.GzipFile(filename='', mode='wb', fileobj=raw, mtime=0) as out:
        out.write(buffer.getvalue())


def latest_name(name: str, version: str) -> str | None:
    """The version-less twin of a versioned release file, or None if it has none."""
    prefix = f'lightroom-mcp-{version}'
    for suffix in LATEST_SUFFIXES:
        if name == prefix + suffix:
            return 'lightroom-mcp' + suffix
    return None


def check_binary(binary: Path, version: str, windows: bool) -> bytes:
    head = binary.read_bytes()[:4]
    if windows:
        runnable = os.name == 'nt' and head.startswith(b'MZ')
    else:  # Mach-O on macOS; a '#!' script stands in for it in tests on POSIX hosts.
        runnable = sys.platform == 'darwin' or (os.name != 'nt' and head.startswith(b'#!'))
    if not runnable:
        print(f'Not executing {binary}: it cannot run on this host; its version is checked in CI.')
    else:
        actual = subprocess.run([str(binary), '--version'], capture_output=True, text=True,
                                timeout=30, check=True).stdout.strip()
        if actual != f'lightroom-mcp {version}':
            raise SystemExit(f'{binary} reports {actual!r}, expected "lightroom-mcp {version}" (Cargo.toml)')
    return binary.read_bytes()


def manifest(version: str, mac: bool, windows: bool) -> dict:
    command = '${__dirname}/server/lightroom-mcp' + ('' if mac else '.exe')
    config: dict = {'command': command, 'args': ['stdio']}
    if mac and windows:
        config['platform_overrides'] = {'win32': {'command': '${__dirname}/server/lightroom-mcp.exe'}}
    return {
        'manifest_version': '0.3',
        'name': 'lightroom-mcp',
        'display_name': 'Lightroom MCP',
        'version': version,
        'description': 'Search, organize, edit, color grade and export photos in Adobe Lightroom Classic.',
        'long_description': 'Requires Lightroom Classic on macOS or Windows. The first launch installs the '
                            'bundled Lightroom plugin; quit and reopen Lightroom Classic once. All tools are '
                            'local; no account or upload is needed.',
        'author': {'name': 'Arc'},
        'license': 'MIT',
        'repository': {'type': 'git', 'url': REPO_URL},
        'homepage': REPO_URL,
        'server': {'type': 'binary', 'entry_point': command.replace('${__dirname}/', ''), 'mcp_config': config},
        'tools_generated': True,
        'compatibility': {'platforms': [p for p, given in (('darwin', mac), ('win32', windows)) if given]},
    }


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--mac-binary', type=Path, help='universal macOS lightroom-mcp')
    parser.add_argument('--windows-binary', type=Path, help='x64 Windows lightroom-mcp.exe')
    parser.add_argument('--output', type=Path, default=ROOT / 'dist')
    parser.add_argument('--allow-partial-npm', action='store_true',
                        help='also build the npm tarball when only one binary is given')
    args = parser.parse_args(argv)
    if not args.mac_binary and not args.windows_binary:
        parser.error('give --mac-binary and/or --windows-binary')

    version = cargo_version()
    mac = check_binary(args.mac_binary, version, False) if args.mac_binary else None
    win = check_binary(args.windows_binary, version, True) if args.windows_binary else None
    common = {name: ((ROOT / name).read_bytes(), 0o644) for name in ('LICENSE', 'THIRD_PARTY_NOTICES.md')}
    packaging = ROOT / 'packaging'
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    written: list[Path] = []

    def emit(name: str, writer, members) -> None:
        writer(out / name, members)
        written.append(out / name)
        latest = latest_name(name, version)
        if latest:
            (out / latest).write_bytes((out / name).read_bytes())
            written.append(out / latest)

    if mac is not None:
        readme = README.format(version=version, platform='macOS', installer='Install.command', repo=REPO_URL)
        emit(f'lightroom-mcp-{version}-macos.zip', write_zip, {
            **common, 'lightroom-mcp': (mac, 0o755), 'README.txt': (readme.encode(), 0o644),
            'Install.command': ((packaging / 'Install.command').read_bytes(), 0o755)})
    if win is not None:
        readme = README.format(version=version, platform='Windows', installer='Install.cmd', repo=REPO_URL)
        emit(f'lightroom-mcp-{version}-windows-x64.zip', write_zip, {
            **common, 'lightroom-mcp.exe': (win, 0o755),
            'README.txt': (readme.replace('\n', '\r\n').encode(), 0o644),
            'Install.cmd': ((packaging / 'Install.cmd').read_bytes(), 0o644)})

    bundle = dict(common)
    bundle['manifest.json'] = (json.dumps(manifest(version, mac is not None, win is not None), indent=2).encode() + b'\n', 0o644)
    if mac is not None:
        bundle['server/lightroom-mcp'] = (mac, 0o755)
    if win is not None:
        bundle['server/lightroom-mcp.exe'] = (win, 0o755)
    emit(f'lightroom-mcp-{version}.mcpb', write_zip, bundle)

    if (mac is not None and win is not None) or args.allow_partial_npm:
        metadata = json.loads((ROOT / 'package.json').read_text())
        if metadata.get('name') != NPM_NAME or metadata.get('version') != version:
            raise SystemExit(f'package.json must be {NPM_NAME}@{version} (Cargo.toml)')
        metadata.pop('private', None)
        npm = {**common,
               'package.json': (json.dumps(metadata, indent=2).encode() + b'\n', 0o644),
               'cli.cjs': ((packaging / 'npm/cli.cjs').read_bytes(), 0o755),
               'README.md': ((ROOT / 'README.md').read_bytes(), 0o644)}
        if mac is not None:
            npm['bin/darwin/lightroom-mcp'] = (mac, 0o755)
        if win is not None:
            npm['bin/win32-x64/lightroom-mcp.exe'] = (win, 0o755)
        emit(f'arc-photo-lightroom-mcp-{version}.tgz', write_tgz, npm)
    else:
        print('Skipped the npm tarball: it needs both binaries (or --allow-partial-npm).')

    (out / 'SHA256SUMS').write_text(''.join(
        f'{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n' for p in sorted(written)))
    for path in sorted(written):
        print(path)
    print(f'Wrote {len(written)} files and SHA256SUMS to {out}. Nothing was published.')


if __name__ == '__main__':
    main()
