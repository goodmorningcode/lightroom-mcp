from __future__ import annotations
import json
from pathlib import Path
import subprocess
import sys
import tomllib
import pytest
from jsonschema import Draft202012Validator
ROOT = Path(__file__).resolve().parents[1]
TOOLS = json.loads((ROOT / 'plugin/LightroomMCP.lrplugin/tools.json').read_text())
DEVELOP = json.loads((ROOT / 'plugin/LightroomMCP.lrplugin/develop.json').read_text())
BY_NAME = {t['name']: t for t in TOOLS}


def test_tool_count():
    assert len(BY_NAME) == len(TOOLS) == 62


def test_single_source_is_reproducible():
    names = ['plugin/LightroomMCP.lrplugin/tools.json',
             'plugin/LightroomMCP.lrplugin/develop.json']
    before = {name: (ROOT / name).read_bytes() for name in names}
    subprocess.run([sys.executable, str(ROOT / 'scripts/generate_contracts.py')], check=True, capture_output=True)
    for name, data in before.items():
        assert data == (ROOT / name).read_bytes()


@pytest.mark.parametrize('tool', TOOLS, ids=lambda t: t['name'])
def test_all_schemas_are_valid(tool):
    Draft202012Validator.check_schema(tool['inputSchema'])
    Draft202012Validator.check_schema(tool['outputSchema'])
    assert tool['inputSchema']['additionalProperties'] is False
    assert tool['annotations']['readOnlyHint'] == (not tool['write'])


def test_only_implemented_schema_keywords_are_emitted():
    allowed = {'type', 'enum', 'anyOf', 'not', 'properties', 'required', 'additionalProperties',
               'minProperties', 'items', 'minItems', 'maxItems', 'uniqueItems', 'minLength',
               'maxLength', 'minimum', 'maximum', 'description'}
    def walk(schema):
        assert set(schema) <= allowed
        for value in schema.get('properties', {}).values():
            walk(value)
        for value in schema.get('anyOf', []):
            walk(value)
        if 'not' in schema:
            walk(schema['not'])
        if 'items' in schema:
            walk(schema['items'])
    for tool in TOOLS:
        walk(tool['inputSchema'])
        walk(tool['outputSchema'])


def representative(schema):
    if 'anyOf' in schema:
        return representative(schema['anyOf'][-1])
    if 'enum' in schema:
        return schema['enum'][0]
    if schema['type'] == 'number' or schema['type'] == 'integer':
        return schema['minimum']
    if schema['type'] == 'string':
        return 'Custom'
    if schema['type'] == 'boolean':
        return True
    if schema['type'] == 'array':
        return [0, 0, 255, 255]
    raise AssertionError(schema)


@pytest.mark.parametrize('key', DEVELOP['properties'])
def test_each_develop_key_has_a_valid_typed_value(key):
    settings = {key: representative(DEVELOP['properties'][key])}
    Draft202012Validator(DEVELOP).validate(settings)
    # Every scalar setting rejects the wrong kind; every array rejects a scalar.
    kind = DEVELOP['properties'][key].get('type')
    wrong = 7 if kind in {'boolean', 'string', 'array'} else True
    assert list(Draft202012Validator(DEVELOP).iter_errors({key: wrong}))


@pytest.mark.parametrize('args', [
    {'catalog_id': 'c', 'photo_id': 'c:1', 'settings': {'Exposure2012': True}},
    {'catalog_id': 'c', 'photo_id': 'c:1', 'settings': {'Exposure2012': 6}},
    {'catalog_id': 'c', 'photo_id': 'c:1', 'settings': {}},
    {'catalog_id': 'c', 'photo_id': 'c:1', 'settings': {'Unknown': 1}},
    {'catalog_id': 'c', 'photo_id': 'c:1', 'settings': {'Temperature': 500}},
    {'catalog_id': 'c', 'photo_id': 'c:1', 'settings': {'LensProfileEnable': .5}},
    {'photo_id': 'c:1', 'settings': {'Exposure2012': 1}},
])
def test_invalid_edit_inputs(args):
    assert list(Draft202012Validator(BY_NAME['set_develop_settings']['inputSchema']).iter_errors(args))


def test_no_remote_approval_credentials_shell_or_arbitrary_url_tools():
    for t in TOOLS:
        assert t['name'] not in {'approve', 'login', 'logout', 'eval', 'execute', 'upload_file', 'set_selection', 'get_account', 'list_destinations', 'prepare_upload'}
        assert not ({'token', 'access_token', 'password', 'refresh_token', 'upload_url'} & t['inputSchema']['properties'].keys())


def test_rust_manifest_modules_and_non_placeholder_sources():
    manifest = tomllib.loads((ROOT / 'Cargo.toml').read_text())
    assert manifest['dependencies']['rmcp']['version'] == '=3.5.1'
    import re
    for module in re.findall(r'pub mod (\w+);', (ROOT / 'src/lib.rs').read_text()):
        text = (ROOT / 'src' / f'{module}.rs').read_text()
        assert 'todo!(' not in text and 'unimplemented!(' not in text
    assert (ROOT / 'src/main.rs').is_file()


def test_recursive_import_contract_defaults_and_ownership():
    t=BY_NAME['import_photos']
    assert t['backend']=='companion'
    assert 'recursive' in t['inputSchema']['properties']
    assert 'files' not in t['inputSchema']['properties']
    Draft202012Validator(t['inputSchema']).validate({'catalog_id':'c','source_path':'C:\\Photos','recursive':False})


def test_all_requested_iptc_fields_are_available_for_editing():
    fields=BY_NAME['set_metadata']['inputSchema']['properties']
    for name in ['creator_email','creator_address','creator_phone','description_writer','iptc_subject_code','instructions','job_identifier','source','provider','rights_usage_terms']:
        assert fields[name]['type']=='string'
    assert 'copyright_state' not in fields  # This field remains read-only intentionally.


def test_resolver_is_read_only_and_does_not_allow_ambiguous_write_switch():
    assert BY_NAME['resolve_photo']['annotations']['readOnlyHint']
    assert not any('allow_ambiguous' in t['inputSchema']['properties'] for t in TOOLS)


@pytest.mark.parametrize('name,extra', [
    ('create_mask', {'mask_type': 'people'}),
    ('create_mask', {'mask_type': 'radial'}),
    ('create_mask', {'mask_type': 'linear', 'geometry': {'type': 'linear', 'center_x': .5, 'center_y': .5, 'angle': 90, 'feather': 0}}),
    ('create_mask', {'mask_type': 'radial', 'geometry': {'type': 'radial', 'center_x': .5, 'center_y': .5, 'angle': 0, 'width': .3, 'height': .3, 'feather': 101}}),
    ('set_mask_geometry', {'mask_id': 'm', 'geometry': {'type': 'linear', 'center_x': .5, 'center_y': .5, 'angle': 0, 'feather': .3}}),
    ('set_mask_settings', {'mask_id': 'm', 'settings': {'Exposure2012': 1}}),
    ('set_mask_settings', {'mask_id': 'm', 'settings': {'local_Exposure': True}}),
    ('set_mask_settings', {'mask_id': 'm', 'settings': {}}),
    ('delete_cleanup_spot', {'spot_index': 1}),
    ('edit_cleanup_spot', {'spot_index': 1, 'expected_spot': {}}),
    ('edit_cleanup_spot', {'spot_index': 1, 'expected_spot': {}, 'spot_type': 'generative'}),
    ('get_cleanup_spot', {'spot_index': 0}),
    ('open_cleanup_tool', {'tool': 'arbitrary_tool'}),
])
def test_mask_and_cleanup_contracts_reject_unsafe_inputs(name, extra):
    arguments = {'catalog_id': 'c', 'photo_id': '1', **extra}
    assert list(Draft202012Validator(BY_NAME[name]['inputSchema']).iter_errors(arguments))


def test_original_exif_field_coverage_in_adapter():
    fields=(ROOT/'plugin/LightroomMCP.lrplugin/MetadataFields.lua').read_text()
    original=['dateTimeOriginal','dateTimeDigitized','cameraMake','cameraModel','cameraSerialNumber','lens','isoSpeedRating','focalLength','focalLength35mm','aperture','shutterSpeed','exposureBias','exposureProgram','meteringMode','flash','dimensions','fileSize','fileFormat','artist','software']
    for field in original:
        assert "'"+field+"'" in fields


def test_preview_modes_are_explicit_and_reject_unknown_modes():
    for tool, key in [('get_photo_preview', 'mode'), ('create_contact_sheet', 'preview_mode')]:
        schema = BY_NAME[tool]['inputSchema']
        base = {'catalog_id': 'c', **({'photo_id': 'c:1'} if tool == 'get_photo_preview' else {'photo_refs': ['c:1']})}
        validator = Draft202012Validator(schema)
        validator.validate(base)
        for mode in ['auto', 'fast', 'fresh']:
            validator.validate({**base, key: mode})
        assert list(validator.iter_errors({**base, key: 'cached'}))


def test_comparisons_bind_baseline_and_acceptance_without_caller_paths():
    capture = Draft202012Validator(BY_NAME['capture_edit_baseline']['inputSchema'])
    capture.validate({'catalog_id': 'c', 'photo_id': 'c:1', 'size': 1024})
    for size in [255, 1601, True]:
        assert list(capture.iter_errors({'catalog_id': 'c', 'photo_id': 'c:1', 'size': size}))
    compare = Draft202012Validator(BY_NAME['compare_photo_edit']['inputSchema'])
    args = {'catalog_id': 'c', 'comparison_id': '12345678-1234-1234-1234-123456789abc'}
    compare.validate(args)
    for mode in ['auto', 'fast', 'fresh']:
        capture.validate({'catalog_id': 'c', 'photo_id': 'c:1', 'mode': mode})
        compare.validate({**args, 'mode': mode})
    assert list(compare.iter_errors({**args, 'mode': 'cached'}))
    assert list(capture.iter_errors({'catalog_id': 'c', 'photo_id': 'c:1', 'mode': 'cached'}))
    for key in ['photo_id', 'size', 'destination', 'initial', 'settings']:
        assert list(compare.iter_errors({**args, key: 'injected'}))
    accept = Draft202012Validator(BY_NAME['accept_edit_comparison']['inputSchema'])
    assert list(accept.iter_errors(args))
    accept.validate({**args, 'candidate_id': args['comparison_id'], 'expected_accepted_id': args['comparison_id']})
