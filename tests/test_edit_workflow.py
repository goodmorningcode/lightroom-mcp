"""Scope, evidence reuse, recipe expansion and outcome checks for the bundled batch helper."""
import importlib.util
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('edit_batch', ROOT/'skills/lightroom-edit/scripts/batch.py')
batch = importlib.util.module_from_spec(spec)
spec.loader.exec_module(batch)


@pytest.fixture
def scope():
    return {'catalog_id': 'cat', 'photos': [{'photo_ref': f'cat:{i}', 'filename': f'{i}.DNG'} for i in range(1, 4)]}


@pytest.fixture
def metadata(scope):
    return {p['photo_ref']: {'develop_settings': {'Exposure2012': i / 10, 'GrainAmount': 0, 'Mask': [i]},
                            'metadata': {'cameraSerialNumber': 'one', 'dateTimeOriginal': i*45}}
            for i, p in enumerate(scope['photos'])}


def test_context_hash_tracks_scope_metadata_and_threshold(scope, metadata):
    a = batch.prepare(scope, metadata)
    assert a['time_candidates'] == [['p001', 'p002', 'p003']]
    assert batch.prepare(scope, metadata)['context_id'] == a['context_id']
    assert batch.prepare(scope, metadata, 44)['time_candidates'] == [['p001'], ['p002'], ['p003']]
    metadata['cat:1']['develop_settings']['Exposure2012'] = .8
    metadata['cat:1']['develop_settings']['Mask'].append(99)
    assert a['observed']['cat:1']['develop_settings']['Exposure2012'] == 0
    assert a['observed']['cat:1']['develop_settings']['Mask'] == [0]
    assert batch.prepare(scope, metadata)['context_id'] != a['context_id']
    assert 'Mask' not in a['photos'][0]['settings']


def test_unknown_clocks_and_ambiguous_dates_ungrouped(scope, metadata):
    metadata['cat:1']['metadata'].pop('cameraSerialNumber')
    metadata['cat:2']['metadata']['dateTimeOriginal'] = '14.03.2026 12:00:00'
    a = batch.prepare(scope, metadata)
    assert a['ungrouped'] == ['p001', 'p002']
    assert batch.capture_time({'dateTimeOriginalISO8601': '2026-01-01T12:00:00'}) is None
    assert batch.capture_time({'dateTimeOriginal': 0}) == 978307200


def test_recipe_absolute_overrides_preserve_existing_fields_and_zero(scope, metadata):
    context = batch.prepare(scope, metadata)
    recipe = {'context_id': context['context_id'], 'base': {'GrainAmount': 15},
              'groups': [{'members': ['p001', 'p002'], 'settings': {'GrainAmount': 10}}],
              'overrides': {'p002': {'GrainAmount': 0}}}
    plan = batch.expand(context, recipe)
    assert [r['settings'] for r in plan['edits']] == [{'GrainAmount': 10}, {'GrainAmount': 0}, {'GrainAmount': 15}]
    assert all('Exposure2012' not in row['settings'] for row in plan['edits'])
    result = {'photos': [{'photo_ref': r['photo_ref'], 'settings': metadata[r['photo_ref']]['develop_settings'] | r['settings'], 'status': 'applied'} for r in plan['edits']]}
    verified = batch.verify(plan, [result], context)
    assert verified['ok'] and verified['verified_count'] == 3
    assert not batch.expand(context, recipe, verified)['jobs']
    recipe['base']['GrainAmount'] = 20
    with pytest.raises(ValueError, match='completed'): batch.expand(context, recipe, verified)


def test_no_overlapping_groups_or_mismatched_context(scope, metadata):
    context = batch.prepare(scope, metadata)
    with pytest.raises(ValueError, match='another context'): batch.expand(context, {'context_id': 'wrong'})
    with pytest.raises(ValueError, match='Overlapping'):
        batch.expand(context, {'context_id': context['context_id'], 'groups': [{'members': ['p001'], 'settings': {'GrainAmount': 2}}]*2})


@pytest.mark.parametrize('fault', ['missing', 'duplicate', 'wrong_value', 'wrong_status', 'unknown'])
def test_verification_cannot_silently_accept_bad_outcomes(scope, metadata, fault):
    c = batch.prepare(scope, metadata); p = batch.expand(c, {'context_id': c['context_id'], 'base': {'GrainAmount': 12}})
    rows = [{'photo_ref': r['photo_ref'], 'settings': metadata[r['photo_ref']]['develop_settings'] | r['settings'], 'status': 'applied'} for r in p['edits']]
    assert batch.verify(p, [{'photos': rows}], c)['ok']
    if fault == 'missing': rows.pop()
    elif fault == 'duplicate': rows.append(rows[0])
    elif fault == 'wrong_value': rows[0]['settings']['GrainAmount'] = 11
    elif fault == 'wrong_status': rows[0]['status'] = 'pending'
    elif fault == 'unknown': rows.append({'photo_ref': 'other:1', 'settings': {}, 'status': 'applied'})
    assert not batch.verify(p, [{'photos': rows}], c)['ok']


def test_full_diff_detects_added_and_removed_unrequested_fields(scope, metadata):
    c = batch.prepare(scope, metadata); p = batch.expand(c, {'context_id': c['context_id'], 'targets': ['p001'], 'base': {'GrainAmount': 12}})
    r = batch.verify(p, [{'photos': [{'photo_ref': 'cat:1', 'settings': {'GrainAmount': 12, 'New': []}, 'status': 'applied'}]}], c)
    assert not r['ok'] and r['photos'][0]['requested_values_match']
    assert set(r['photos'][0]['unexpected_changes']) == {'New', 'Exposure2012', 'Mask'}


def test_resume_blocks_uncertain_attempts(scope, metadata):
    c = batch.prepare(scope, metadata)
    recipe = {'context_id': c['context_id'], 'base': {'GrainAmount': 12}}
    completed = {'context_id': c['context_id'], 'photos': [{'photo_ref': 'cat:1', 'verified': False, 'status': 'uncertain'}]}
    with pytest.raises(ValueError, match='unresolved'): batch.expand(c, recipe, completed)
    recipe['targets'] = ['p002']
    assert len(batch.expand(c, recipe, completed)['edits']) == 1


def test_evidence_jobs_preserve_scope_order_and_chunk_boundaries(scope):
    jobs = batch.evidence_jobs(scope, 'sheets', page_size=2)['jobs']
    assert [j['args']['photo_refs'] for j in jobs] == [['cat:1', 'cat:2'], ['cat:3']]
    assert batch.evidence_jobs(scope, 'settings')['jobs'][0]['args']['photo_ids'] == ['cat:1', 'cat:2', 'cat:3']
    large = {'catalog_id': 'cat', 'photos': [{'photo_ref': f'cat:{i}'} for i in range(201)]}
    with pytest.raises(ValueError, match='split'): batch.evidence_jobs(large, 'metadata')


@pytest.mark.parametrize('count,first,page', [(1,4,20), (3,4,20), (40,4,20), (40,6,12), (100,1,36), (40,36,4)])
def test_first_sheet_spans_scope_without_duplicates_or_lost_photos(count, first, page):
    scope = {'catalog_id': 'cat', 'photos': [{'photo_ref': f'cat:{i}'} for i in range(count)]}
    jobs = batch.evidence_jobs(scope, 'sheets', page_size=page, first_page_size=first)['jobs']
    pages = [j['args']['photo_refs'] for j in jobs]
    assert len(pages[0]) == min(count, first)
    assert pages[0][0] == 'cat:0'
    if first > 1: assert pages[0][-1] == f'cat:{count-1}'
    flattened = [ref for page in pages for ref in page]
    assert len(flattened) == len(set(flattened)) == count
    assert set(flattened) == set(batch.scope_refs(scope))
    assert [ref for page in pages[1:] for ref in page] == [p['photo_ref'] for p in scope['photos'] if p['photo_ref'] not in pages[0]]
    assert all(len(j['args']['photo_refs']) <= j['args']['page_size'] <= 36 for j in jobs)
    if count == 40 and first == 4: assert pages[0] == ['cat:0', 'cat:13', 'cat:26', 'cat:39']


@pytest.mark.parametrize('kind,size', [('sheets',-1), ('sheets',37), ('previews',4)])
def test_invalid_first_sheet_options_rejected(scope, kind, size):
    with pytest.raises(ValueError, match='First page'): batch.evidence_jobs(scope, kind, first_page_size=size)



def test_metadata_receipts_accept_envelopes_and_reject_conflicting_observations(tmp_path):
    row = {'photo_ref': 'cat:1', 'develop_settings': {'GrainAmount': 12}}
    batch.write(tmp_path/'one.json', {'structuredContent': {'ok': True, 'result': row}})
    assert batch.metadata_inputs([tmp_path/'one.json']) == {'cat:1': row}
    batch.write(tmp_path/'two.json', {'cat:1': {'develop_settings': {'GrainAmount': 13}}})
    with pytest.raises(ValueError, match='Conflicting'):
        batch.metadata_inputs([tmp_path/'one.json', tmp_path/'two.json'])
