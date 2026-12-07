"""Tests for scripts/package.py and the npm launcher, using fixture binaries."""
from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import zipfile

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))
import package  # noqa: E402

VERSION = package.cargo_version()
COMMON = {'LICENSE', 'THIRD_PARTY_NOTICES.md'}
POSIX = os.name != 'nt'


def fixture_mac(tmp_path: Path, version: str = VERSION) -> Path:
    path = tmp_path / 'mac' / 'lightroom-mcp'
    path.parent.mkdir(exist_ok=True)
    path.write_text(f'#!/bin/sh\necho "lightroom-mcp {version}"\n')
    path.chmod(0o755)
    return path


def fixture_windows(tmp_path: Path) -> Path:
    path = tmp_path / 'win' / 'lightroom-mcp.exe'
    path.parent.mkdir(exist_ok=True)
    path.write_bytes(b'not-a-real-exe\x00\x01')
    return path


def build(tmp_path: Path, *extra: str, mac=True, win=True, out='dist') -> Path:
    args = ['--output', str(tmp_path / out), *extra]
    if mac:
        args += ['--mac-binary', str(fixture_mac(tmp_path))]
    if win:
        args += ['--windows-binary', str(fixture_windows(tmp_path))]
    package.main(args)
    return tmp_path / out


def names(path: Path) -> set[str]:
    if path.suffix == '.tgz':
        with tarfile.open(path) as archive:
            return set(archive.getnames())
    with zipfile.ZipFile(path) as archive:
        return set(archive.namelist())


def test_member_lists(tmp_path):
    dist = build(tmp_path)
    assert sorted(p.name for p in dist.iterdir()) == sorted([
        f'lightroom-mcp-{VERSION}-macos.zip', f'lightroom-mcp-{VERSION}-windows-x64.zip',
        f'lightroom-mcp-{VERSION}.mcpb', f'arc-photo-lightroom-mcp-{VERSION}.tgz', 'SHA256SUMS',
        'lightroom-mcp-macos.zip', 'lightroom-mcp-windows-x64.zip', 'lightroom-mcp.mcpb'])
    for suffix in ('-macos.zip', '-windows-x64.zip', '.mcpb'):
        assert (dist / f'lightroom-mcp{suffix}').read_bytes() == (dist / f'lightroom-mcp-{VERSION}{suffix}').read_bytes()
    assert names(dist / f'lightroom-mcp-{VERSION}-macos.zip') == COMMON | {'lightroom-mcp', 'Install.command', 'README.txt'}
    assert names(dist / f'lightroom-mcp-{VERSION}-windows-x64.zip') == COMMON | {'lightroom-mcp.exe', 'Install.cmd', 'README.txt'}
    assert names(dist / f'lightroom-mcp-{VERSION}.mcpb') == COMMON | {
        'manifest.json', 'server/lightroom-mcp', 'server/lightroom-mcp.exe'}
    assert names(dist / f'arc-photo-lightroom-mcp-{VERSION}.tgz') == {f'package/{n}' for n in COMMON | {
        'package.json', 'cli.cjs', 'README.md', 'bin/darwin/lightroom-mcp', 'bin/win32-x64/lightroom-mcp.exe'}}
    with zipfile.ZipFile(dist / f'lightroom-mcp-{VERSION}-macos.zip') as archive:
        assert archive.getinfo('lightroom-mcp').external_attr >> 16 & 0o777 == 0o755
    assert len((dist / 'SHA256SUMS').read_text().splitlines()) == 7


def test_deterministic(tmp_path):
    first, second = build(tmp_path, out='a'), build(tmp_path, out='b')
    for path in first.iterdir():
        assert path.read_bytes() == (second / path.name).read_bytes(), path.name


@pytest.mark.skipif(not POSIX, reason='the shell-script fixture cannot run on Windows')
def test_version_mismatch_rejected(tmp_path):
    with pytest.raises(SystemExit, match='expected'):
        package.main(['--output', str(tmp_path / 'dist'), '--mac-binary', str(fixture_mac(tmp_path, '0.0.0'))])


def test_npm_requires_both_binaries(tmp_path):
    dist = build(tmp_path, win=False)
    assert not list(dist.glob('*.tgz'))
    assert not (dist / 'lightroom-mcp-windows-x64.zip').exists() and (dist / 'lightroom-mcp-macos.zip').exists()
    assert names(dist / f'lightroom-mcp-{VERSION}.mcpb') == COMMON | {'manifest.json', 'server/lightroom-mcp'}
    partial = build(tmp_path, '--allow-partial-npm', mac=False, out='partial')
    assert 'package/bin/win32-x64/lightroom-mcp.exe' in names(partial / f'arc-photo-lightroom-mcp-{VERSION}.tgz')


def test_published_package_json(tmp_path):
    with tarfile.open(build(tmp_path) / f'arc-photo-lightroom-mcp-{VERSION}.tgz') as archive:
        meta = json.load(archive.extractfile('package/package.json'))
    assert 'private' not in meta and 'cpu' not in meta
    assert meta['name'] == '@arc-photo/lightroom-mcp' and meta['version'] == VERSION
    assert meta['bin'] == {'lightroom-mcp': 'cli.cjs'} and meta['os'] == ['darwin', 'win32']
    assert json.loads((ROOT / 'package.json').read_text())['private'] is True


def test_mcpb_manifest(tmp_path):
    with zipfile.ZipFile(build(tmp_path) / f'lightroom-mcp-{VERSION}.mcpb') as archive:
        manifest = json.loads(archive.read('manifest.json'))
    assert manifest['version'] == VERSION and manifest['display_name'] == 'Lightroom MCP'
    assert manifest['compatibility']['platforms'] == ['darwin', 'win32']
    config = manifest['server']['mcp_config']
    assert config['command'] == '${__dirname}/server/lightroom-mcp' and config['args'] == ['stdio']
    assert config['platform_overrides']['win32']['command'] == '${__dirname}/server/lightroom-mcp.exe'


HARNESS = """
const [platform, arch] = process.argv.slice(1);
const { binaryFor } = require(process.env.CLI);
const found = binaryFor(platform, arch);
console.log(found ? require('node:path').relative(require('node:path').dirname(process.env.CLI), found).split(require('node:path').sep).join('/') : 'none');
"""


@pytest.mark.skipif(not shutil.which('node'), reason='node is not installed')
@pytest.mark.parametrize('platform,arch,expected', [
    ('darwin', 'arm64', 'bin/darwin/lightroom-mcp'), ('darwin', 'x64', 'bin/darwin/lightroom-mcp'),
    ('win32', 'x64', 'bin/win32-x64/lightroom-mcp.exe'), ('win32', 'arm64', 'bin/win32-x64/lightroom-mcp.exe'),
    ('linux', 'x64', 'none'), ('win32', 'ia32', 'none')])
def test_cli_selects_binary(platform, arch, expected):
    env = {**os.environ, 'CLI': str(ROOT / 'packaging/npm/cli.cjs')}
    result = subprocess.run(['node', '-e', HARNESS, platform, arch], env=env, capture_output=True, text=True, check=True)
    assert result.stdout.strip() == expected


@pytest.mark.skipif(not shutil.which('node'), reason='node is not installed')
def test_cli_rejects_unsupported_platform(tmp_path):
    preload = tmp_path / 'linux.cjs'
    preload.write_text("Object.defineProperty(process, 'platform', {value: 'linux'});\n")
    result = subprocess.run(['node', '-r', str(preload), str(ROOT / 'packaging/npm/cli.cjs'), '--version'],
                            capture_output=True, text=True)
    assert result.returncode == 1 and 'macOS and Windows only' in result.stderr
