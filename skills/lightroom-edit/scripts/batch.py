#!/usr/bin/env python3
"""Prepare compact batch context, expand decided recipes and verify Lightroom MCP readback.

Local JSON processing only: never connects to Lightroom or applies edits.
"""
import argparse
from collections import Counter
from copy import deepcopy
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import tempfile

VERSION = 1
SUMMARY_KEYS = ('WhiteBalance', 'Temperature', 'Tint', 'Exposure2012', 'Contrast2012',
                'Highlights2012', 'Shadows2012', 'Whites2012', 'Blacks2012',
                'CameraProfile', 'ProcessVersion', 'ToneCurveName2012', 'GrainAmount')


def read(path):
    return json.loads(Path(path).read_text())


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(',', ':'),
                                     allow_nan=False).encode()).hexdigest()


def write(path, value):
    path = Path(path)
    data = json.dumps(value, indent=2, allow_nan=False) + '\n'
    with tempfile.NamedTemporaryFile(mode='w', dir=path.parent, delete=False) as stream:
        temporary = Path(stream.name)
        try:
            stream.write(data); stream.close()
            os.replace(temporary, path)
        finally:
            temporary.unlink(missing_ok=True)


def scope_refs(scope):
    catalog = scope['catalog_id']
    refs = [p['photo_ref'] for p in scope['photos']]
    if not 1 <= len(refs) <= 10000 or len(set(refs)) != len(refs):
        raise ValueError('Scope needs 1–10000 unique photo references')
    if any(not isinstance(r, str) or not r.startswith(catalog + ':') or
           not r[len(catalog)+1:].isdigit() for r in refs):
        raise ValueError('Use exact catalog-scoped references, not filenames or local IDs')
    return refs


def capture_time(metadata):
    iso = metadata.get('dateTimeOriginalISO8601')
    if iso:
        try:
            value = datetime.fromisoformat(iso.replace('Z', '+00:00'))
            if value.tzinfo is not None:
                return value.timestamp()
        except (ValueError, TypeError):
            pass
    raw = metadata.get('dateTimeOriginal')
    if type(raw) in (float, int) and math.isfinite(raw):
        return raw + datetime(2001, 1, 1, tzinfo=timezone.utc).timestamp()
    return None


def prepare(scope, metadata, gap=45):
    refs = scope_refs(scope)
    if not math.isfinite(gap) or not 0 <= gap <= 3600:
        raise ValueError('Gap must be 0–3600 seconds')
    # Only the frozen scope participates, never the rest of a supplied catalog dump.
    observed = deepcopy({ref: metadata[ref] for ref in refs})
    for row in observed.values():
        if not isinstance(row.get('develop_settings'), dict):
            raise ValueError('Missing full Develop state; fetch only missing rows first')
    context_id = digest({'version': VERSION, 'scope': scope, 'observed': observed, 'gap': gap})
    photos, clocks = [], {}
    for index, (item, ref) in enumerate(zip(scope['photos'], refs), 1):
        state = observed[ref]; md = state.get('metadata', {}); settings = state['develop_settings']
        photo = {'id': f'p{index:03}', 'photo_ref': ref,
                 'filename': item.get('filename', md.get('fileName')),
                 'copy_name': md.get('copyName'), 'capture_time': capture_time(md),
                 'camera_serial': md.get('cameraSerialNumber'),
                 'settings': {k: settings[k] for k in SUMMARY_KEYS if k in settings}}
        photos.append(photo)
        # Camera model alone does not establish aligned clocks between two bodies.
        if photo['camera_serial'] and photo['capture_time'] is not None:
            clocks.setdefault(str(photo['camera_serial']), []).append(photo)
    clusters = []
    for camera in sorted(clocks):
        previous = None
        for photo in sorted(clocks[camera], key=lambda p: (p['capture_time'], p['id'])):
            if previous is None or photo['capture_time'] - previous > gap:
                clusters.append([])
            clusters[-1].append(photo['id']); previous = photo['capture_time']
    grouped = {p for group in clusters for p in group}
    return {'version': VERSION, 'context_id': context_id, 'catalog_id': scope['catalog_id'],
            'gap_seconds': gap, 'photos': photos, 'time_candidates': clusters,
            'ungrouped': [p['id'] for p in photos if p['id'] not in grouped],
            'observed': observed}


def evidence_jobs(scope, kind, size=1200, page_size=20, first_page_size=0):
    refs = scope_refs(scope)
    if not 1 <= page_size <= 36 or not 64 <= size <= 2000:
        raise ValueError('Use page size 1–36 and preview size 64–2000')
    if not 0 <= first_page_size <= 36 or (first_page_size and kind != 'sheets'):
        raise ValueError('First page size must be 0–36 and is only supported for sheets')
    if kind == 'sheets':
        tool = 'create_contact_sheet'
        pages = []
        if first_page_size:
            count = min(first_page_size, len(refs))
            # Spread the first sample across the frozen scope; lighting is still unverified.
            indices = {i * (len(refs)-1) // max(1, count-1) for i in range(count)}
            pages.append([ref for i, ref in enumerate(refs) if i in indices])
            refs = [ref for i, ref in enumerate(refs) if i not in indices]
        pages.extend(refs[i:i+page_size] for i in range(0, len(refs), page_size))
        args = [{'photo_refs': page, 'page_size': len(page) if first_page_size else page_size,
                 'columns': 4, 'preview_mode': 'auto', 'show_filenames': True}
                for page in pages]
    elif kind == 'settings':
        tool = 'get_develop_settings'
        args = [{'photo_ids': refs[i:i+100]} for i in range(0, len(refs), 100)]
    elif kind == 'metadata':
        tool = 'get_photo_metadata'; args = [{'photo_id': ref} for ref in refs]
    elif kind == 'previews':
        tool = 'get_photo_preview'; args = [{'photo_id': ref, 'size': size, 'mode': 'auto'} for ref in refs]
    else:
        raise ValueError('Unknown evidence kind')
    if len(args) > 200:
        raise ValueError('More than 200 jobs: split the explicit scope into smaller evidence phases')
    return {'jobs': [{'tool': tool, 'args': {'catalog_id': scope['catalog_id'], **a}} for a in args]}


def metadata_inputs(paths):
    combined = {}
    for path in paths:
        value = unwrap(read(path))
        records = {value['photo_ref']: value} if 'photo_ref' in value else value
        for ref, row in records.items():
            if not isinstance(row, dict) or 'develop_settings' not in row:
                raise ValueError('Supply get_photo_metadata results or a map of references to metadata records')
            if row.get('photo_ref', ref) != ref: raise ValueError('Metadata identity mismatch')
            if ref in combined and combined[ref] != row: raise ValueError('Conflicting metadata observations')
            combined[ref] = row
    return combined


def members(values, known, label):
    if not isinstance(values, list) or len(values) != len(set(values)) or not set(values) <= known:
        raise ValueError(f'{label} must contain unique IDs from this context')
    return values


def setting_map(value):
    if not isinstance(value, dict) or not value or any(not isinstance(k, str) for k in value):
        raise ValueError('Settings must be a nonempty object')
    digest(value)  # Reject NaN/infinity before constructing an MCP payload.
    return value


def expand(context, recipe, completed=None):
    if recipe.get('context_id') != context['context_id']:
        raise ValueError('Recipe belongs to another context; inspect the new context first')
    photos = {p['id']: p for p in context['photos']}; known = set(photos)
    targets = members(recipe.get('targets', list(photos)), known, 'targets')
    base = recipe.get('base', {}); variants = {}; overrides = recipe.get('overrides', {})
    if base: setting_map(base)
    if not isinstance(overrides, dict) or not set(overrides) <= known:
        raise ValueError('Unknown override target')
    for group in recipe.get('groups', []):
        settings = setting_map(group['settings'])
        for key in members(group['members'], known, 'group members'):
            if key in variants: raise ValueError('Overlapping recipe groups')
            variants[key] = settings
    done = {}
    unresolved = set()
    if completed is not None:
        if completed.get('context_id') != context['context_id']:
            raise ValueError('Completed outcomes belong to another context')
        # A partially failed phase can still contain verified successful rows.
        done = {r['photo_ref']: r['requested'] for r in completed['photos'] if r['verified']}
        unresolved = {r['photo_ref'] for r in completed['photos'] if not r['verified']}
    edits, prior, skipped = [], {}, []
    for key in targets:
        photo = photos[key]; ref = photo['photo_ref']
        if ref in unresolved:
            raise ValueError('Previously attempted photo is unresolved; reconcile before planning another write')
        override = overrides.get(key, {})
        if override: setting_map(override)
        settings = setting_map(base | variants.get(key, {}) | override)
        if ref in done:
            if done[ref] != settings:
                raise ValueError('A completed photo has different requested settings; plan its revision separately')
            skipped.append(ref); continue
        old = context['observed'][ref]['develop_settings']
        prior[ref] = {'values': {k: old[k] for k in settings if k in old},
                      'missing_keys': [k for k in settings if k not in old]}
        edits.append({'photo_ref': ref, 'settings': settings})
    return {'context_id': context['context_id'], 'catalog_id': context['catalog_id'],
            'edits': edits, 'prior': prior, 'skipped_verified': skipped,
            'jobs': [{'tool': 'set_develop_settings', 'args': {'catalog_id': context['catalog_id'],
                     'edits': edits[i:i+100]}} for i in range(0, len(edits), 100)]}


def unwrap(result):
    if result.get('isError'):
        raise ValueError('MCP returned an error')
    body = result.get('structuredContent', result)
    if 'content' in body:
        body = json.loads(next(b['text'] for b in body['content'] if b['type'] == 'text'))
    if body.get('ok') is False:
        raise ValueError(str(body.get('error', body)))
    return body['result'] if body.get('ok') is True else body


def verify(plan, results, context=None):
    requested = {r['photo_ref']: r['settings'] for r in plan['edits']}
    if len(requested) != len(plan['edits']): raise ValueError('Duplicate planned photo')
    if context and context['context_id'] != plan['context_id']: raise ValueError('Context mismatch')
    rows, errors = [], []
    for result in results:
        try:
            body = unwrap(result)
            if not isinstance(body.get('photos'), list): raise ValueError('Missing per-photo outcomes')
            rows.extend(body['photos'])
        except (ValueError, KeyError, StopIteration) as error:
            errors.append(str(error))
    counts = Counter(r.get('photo_ref') for r in rows)
    found = {r.get('photo_ref'): r for r in rows}
    unknown = [ref for ref in found if ref not in requested]
    outcomes = []
    for ref, settings in requested.items():
        row = found.get(ref, {}); actual = row.get('settings', {})
        if not isinstance(actual, dict): actual = {}
        mismatch = {k: {'expected': v, 'actual': actual.get(k), 'missing': k not in actual}
                    for k, v in settings.items() if k not in actual or actual[k] != v}
        unexpected = {}
        if context and actual:
            original = context['observed'][ref]['develop_settings']
            unexpected = {k: {'before': original.get(k), 'after': actual.get(k),
                              'before_present': k in original, 'after_present': k in actual}
                          for k in original.keys() | actual.keys() if k not in settings and
                          (k not in original or k not in actual or original[k] != actual[k])}
        matched = counts[ref] == 1 and row.get('status') == 'applied' and not mismatch
        outcomes.append({'photo_ref': ref, 'requested': settings, 'status': row.get('status', 'missing'),
                         'requested_values_match': matched, 'verified': matched and not unexpected,
                         'mismatches': mismatch, 'unexpected_changes': unexpected})
    return {'context_id': plan.get('context_id'),
            'ok': not errors and not unknown and all(r['verified'] for r in outcomes),
            'verified_count': sum(r['verified'] for r in outcomes), 'photos': outcomes,
            'unexpected_keys': dict(Counter(k for r in outcomes for k in r['unexpected_changes'])),
            'unresolved_photo_refs': [r['photo_ref'] for r in outcomes if not r['verified']],
            'errors': errors, 'unexpected_photo_refs': unknown}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='action', required=True)
    p = commands.add_parser('prepare'); p.add_argument('--scope', required=True); p.add_argument('--metadata', action='append', required=True); p.add_argument('--gap', type=float, default=45); p.add_argument('--output', type=Path, required=True)
    p = commands.add_parser('evidence'); p.add_argument('--scope', required=True); p.add_argument('--kind', choices=('sheets', 'settings', 'metadata', 'previews'), required=True); p.add_argument('--page-size', type=int, default=20); p.add_argument('--first-page-size', type=int, default=0); p.add_argument('--size', type=int, default=1200); p.add_argument('--output', type=Path, required=True)
    p = commands.add_parser('plan'); p.add_argument('--context', required=True); p.add_argument('--recipe', required=True); p.add_argument('--completed'); p.add_argument('--output', type=Path, required=True)
    p = commands.add_parser('verify'); p.add_argument('--plan', required=True); p.add_argument('--context'); p.add_argument('--result', action='append', required=True); p.add_argument('--output', type=Path, required=True)
    a = parser.parse_args()
    if a.action == 'prepare':
        full = prepare(read(a.scope), metadata_inputs(a.metadata), a.gap)
        # Content-addressed cache: changing observed data or scope creates a new context.
        folder = a.output / full['context_id']; folder.mkdir(parents=True, exist_ok=True)
        if not (folder/'state.json').exists(): write(folder/'state.json', full)
        compact = {k: v for k, v in full.items() if k != 'observed'}
        if not (folder/'context.json').exists(): write(folder/'context.json', compact)
        print(json.dumps({'context_id': full['context_id'], 'context': str(folder/'context.json'),
                          'state': str(folder/'state.json'), 'photos': len(full['photos'])}))
    elif a.action == 'evidence':
        result = evidence_jobs(read(a.scope), a.kind, a.size, a.page_size, a.first_page_size)
        write(a.output, result)
        print(json.dumps({'jobs': str(a.output), 'count': len(result['jobs'])}))
    elif a.action == 'plan':
        plan = expand(read(a.context), read(a.recipe), read(a.completed) if a.completed else None)
        write(a.output, plan)
        print(json.dumps({'plan': str(a.output), 'pending': len(plan['edits']), 'skipped_verified': len(plan['skipped_verified'])}))
    else:
        result = verify(read(a.plan), [read(p) for p in a.result], read(a.context) if a.context else None)
        write(a.output, result)
        print(json.dumps({'ok': result['ok'], 'verified_count': result['verified_count'], 'details': str(a.output),
                          'unexpected_keys': result['unexpected_keys'],
                          'unresolved_photo_refs': result['unresolved_photo_refs']}))
        if not result['ok']: raise SystemExit(1)


if __name__ == '__main__':
    main()
