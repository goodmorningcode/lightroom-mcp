#!/usr/bin/env python3
"""Regenerate the dependency section of THIRD_PARTY_NOTICES.md from Cargo.lock, offline.

Covers the crates built into the shipped binaries (normal and build dependencies for
aarch64-apple-darwin, x86_64-apple-darwin and x86_64-pc-windows-msvc). License texts come
from each crate's source directory in the local cargo registry (run `cargo fetch --locked`
first if it is empty). --check exits 1 when the file is out of date.
"""
from __future__ import annotations

import argparse
from collections import Counter
import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
NOTICES = ROOT / 'THIRD_PARTY_NOTICES.md'
TARGETS = ('aarch64-apple-darwin', 'x86_64-apple-darwin', 'x86_64-pc-windows-msvc')
BEGIN = '<!-- BEGIN GENERATED DEPENDENCY NOTICES: scripts/third_party_notices.py -->'
END = '<!-- END GENERATED DEPENDENCY NOTICES -->'
LICENSE_FILE = re.compile(r'^(licen[sc]e|copying|notice|unlicense)', re.I)
# SPDX id -> words that identify its license file by name.
FILE_HINTS = {'Apache-2.0': ('apache',), 'MIT': ('mit',), 'Zlib': ('zlib',), 'Unlicense': ('unlicense',),
              'BSD-3-Clause': ('bsd',), 'BSD-2-Clause': ('bsd',), 'Unicode-3.0': ('unicode',),
              'ISC': ('isc',), 'BSL-1.0': ('boost', 'bsl')}
FENCE = '````'


def metadata(target: str) -> dict:
    result = subprocess.run(['cargo', 'metadata', '--format-version', '1', '--locked', '--filter-platform', target],
                            cwd=ROOT, capture_output=True, text=True, check=True)
    return json.loads(result.stdout)


def shipped_packages() -> list[dict]:
    packages: dict[str, dict] = {}
    for target in TARGETS:
        data = metadata(target)
        nodes = {node['id']: node for node in data['resolve']['nodes']}
        by_id = {pkg['id']: pkg for pkg in data['packages']}
        root = data['resolve']['root']
        seen, stack = set(), [root]
        while stack:
            node = nodes[stack.pop()]
            for dep in node['deps']:
                if any(kind['kind'] in (None, 'build') for kind in dep['dep_kinds']) and dep['pkg'] not in seen:
                    seen.add(dep['pkg'])
                    stack.append(dep['pkg'])
        for pkg_id in seen - {root}:
            packages[pkg_id] = by_id[pkg_id]
    return sorted(packages.values(), key=lambda p: (p['name'], p['version']))


def normalise(text: str) -> str:
    lines = [line.rstrip() for line in text.replace('\r\n', '\n').replace('\r', '\n').split('\n')]
    return '\n'.join(lines).strip('\n')


def license_files(pkg: dict) -> list[tuple[str, str]]:
    directory = Path(pkg['manifest_path']).parent
    if not directory.is_dir():
        raise SystemExit(f'{pkg["name"]} {pkg["version"]}: source not found; run cargo fetch --locked')
    files = sorted((p for p in directory.iterdir() if p.is_file() and LICENSE_FILE.match(p.name)),
                   key=lambda p: p.name.lower())
    return [(p.name, normalise(p.read_text(encoding='utf-8', errors='replace'))) for p in files]


def spdx_ids(expression: str) -> list[str]:
    return sorted(set(re.findall(r'[A-Za-z0-9.\-]+', expression.replace('/', ' OR '))) - {'OR', 'AND', 'WITH'})


def file_license(name: str, crate_ids: list[str]) -> str | None:
    lowered = name.lower()
    for spdx, hints in FILE_HINTS.items():
        if spdx in crate_ids and any(h in lowered for h in hints):
            return spdx
    return crate_ids[0] if len(crate_ids) == 1 else None


def standard_text(spdx: str, texts: Counter) -> str | None:
    """The most widely shared text for this license, preferring one without a copyright line."""
    candidates = sorted(texts.items(), key=lambda item: (-item[1], item[0]))
    for text, _ in candidates:
        if 'copyright (c)' not in text.lower() and not re.search(r'^\s*copyright\b.*\d{4}', text, re.I | re.M):
            return text
    return None


def crate_label(pkg: dict) -> str:
    return f'{pkg["name"]} {pkg["version"]}'


def render(packages: list[dict]) -> tuple[str, list[str]]:
    texts: dict[str, list[str]] = {}
    by_license: dict[str, Counter] = {}
    missing: list[dict] = []
    for pkg in packages:
        expression = pkg.get('license') or 'NOASSERTION'
        ids = spdx_ids(expression)
        found = license_files(pkg)
        if not found:
            missing.append(pkg)
        for name, text in found:
            texts.setdefault(text, []).append(crate_label(pkg))
            spdx = file_license(name, ids)
            if spdx:
                by_license.setdefault(spdx, Counter())[text] += 1

    out = [f'{len(packages)} crates are compiled into the release binaries for macOS (arm64, x86_64) '
           'and Windows (x86_64). Each license text below is given once, followed by the crates it '
           'comes from.', '', '| Crate | Version | License | Repository |', '| --- | --- | --- | --- |']
    for pkg in packages:
        repo = pkg.get('repository') or ''
        out.append(f'| {pkg["name"]} | {pkg["version"]} | {pkg.get("license") or "NOASSERTION"} | {repo} |')

    gaps: list[str] = []
    if missing:
        out += ['', '### Crates without a license file in their source', '',
                'These crates declare the licenses below in Cargo.toml but ship no license file. '
                'A standard copy of each license they need follows the list.', '']
        needed: set[str] = set()
        for pkg in missing:
            out.append(f'- {crate_label(pkg)}: {pkg.get("license") or "NOASSERTION"}')
            needed |= set(spdx_ids(pkg.get('license') or ''))
        for spdx in sorted(needed):
            text = standard_text(spdx, by_license.get(spdx, Counter()))
            if text is None:
                gaps.append(spdx)
                continue
            out += ['', f'#### Standard {spdx} text', '', FENCE + 'text', text, FENCE]

    out += ['', '### License texts']
    ordered = sorted(texts.items(), key=lambda item: (-len(item[1]), sorted(item[1])[0], item[0]))
    for number, (text, crates) in enumerate(ordered, 1):
        out += ['', f'#### Text {number}', '', 'Applies to: ' + ', '.join(sorted(set(crates))) + '.', '',
                FENCE + 'text', text, FENCE]
    return '\n'.join(out) + '\n', gaps


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--check', action='store_true', help='exit 1 if THIRD_PARTY_NOTICES.md is out of date')
    args = parser.parse_args()
    current = NOTICES.read_text(encoding='utf-8')
    if BEGIN not in current or END not in current:
        raise SystemExit(f'{NOTICES.name}: generated-section markers not found')
    head, rest = current.split(BEGIN, 1)
    tail = rest.split(END, 1)[1]
    body, gaps = render(shipped_packages())
    updated = f'{head}{BEGIN}\n\n{body}\n{END}{tail}'
    for spdx in gaps:
        print(f'warning: no standard {spdx} text available locally', file=sys.stderr)
    if args.check:
        if updated != current:
            raise SystemExit(f'{NOTICES.name} is out of date: run python3 scripts/third_party_notices.py')
        print(f'ok  {NOTICES.name}')
        return
    NOTICES.write_text(updated, encoding='utf-8', newline='\n')
    print(f'Wrote {NOTICES.name}')


if __name__ == '__main__':
    main()
