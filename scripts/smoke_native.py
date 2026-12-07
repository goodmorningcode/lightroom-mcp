#!/usr/bin/env python3
"""Native CLI/daemon/MCP smoke test using an isolated home, no Lightroom/account.
Run after cargo build on macOS, Windows or a Linux development machine.
This is not an installer, credential-store or real Lightroom acceptance test.
"""
from __future__ import annotations
import argparse
import json
import os
from pathlib import Path
import queue
import subprocess
import tempfile
import threading
import time
import uuid


def smoke(binary: Path) -> None:
    with tempfile.TemporaryDirectory(prefix='lrb-', dir=None if os.name == 'nt' else '/tmp') as tmp:
        env = dict(os.environ, HOME=tmp, APPDATA=tmp, LOCALAPPDATA=tmp)
        def command(*args: str) -> subprocess.CompletedProcess[str]:
            return subprocess.run([str(binary), *args], env=env, text=True, capture_output=True, timeout=30)
        init = command('init')
        assert init.returncode == 0, init.stderr
        state = Path(json.loads(init.stdout)['state_directory'])
        assert (state / 'config.json').is_file()
        cfg = json.loads(command('mcp-config').stdout)
        assert Path(cfg['mcpServers']['lightroom-mcp']['command']).samefile(binary)
        before = (state / 'config.json').read_bytes()
        assert command('init').returncode == 0
        assert (state / 'config.json').read_bytes() == before
        with (Path(tmp) / 'daemon.log').open('w') as logs:
            daemon = subprocess.Popen([str(binary), 'daemon'], env=env, stdout=logs, stderr=logs)
            mcp = None
            try:
                deadline = time.monotonic() + 20
                while time.monotonic() < deadline:
                    assert daemon.poll() is None, 'Daemon exited:\n' + (Path(tmp) / 'daemon.log').read_text()
                    result = command('doctor')
                    if result.returncode == 0:
                        break
                    time.sleep(.1)
                else:
                    raise AssertionError('Daemon did not become ready')
                # The Lightroom panel checks health through the native mailbox.
                for method, expected_ok in [('doctor', True), ('login', False), ('approve', False)]:
                    request_id = str(uuid.uuid4())
                    request = state / 'spool/native' / f'{request_id}.json'
                    staged = request.with_suffix('.tmp')
                    staged.write_text(json.dumps({'version': 1, 'id': request_id, 'method': method,
                                                  'params': {}, 'expires_at': int(time.time()) + 10}))
                    staged.chmod(0o600)
                    staged.rename(request)
                    receipt = state / 'spool/native-results' / f'{request_id}.json'
                    deadline = time.monotonic() + 10
                    while not receipt.exists() and time.monotonic() < deadline:
                        time.sleep(.05)
                    response = json.loads(receipt.read_text())['response']
                    assert response['ok'] is expected_ok, response
                    if expected_ok:
                        assert response['result']['pid'] == daemon.pid
                    else:
                        assert response['error']['code'] == 'FORBIDDEN'
                assert json.loads(command('jobs').stdout) is not None
                for removed in ('get_account', 'list_destinations', 'prepare_upload'):
                    assert command('call', removed, '{}').returncode != 0
                for removed in ('login', 'logout', 'account', 'approve'):
                    assert command(removed).returncode != 0
                bad = command('call', 'definitely_unknown_tool', '{}')
                assert bad.returncode != 0, 'Unknown tools must be rejected'
                with (Path(tmp) / 'mcp.log').open('w') as mcp_logs:
                    mcp = subprocess.Popen([str(binary), 'stdio'], env=env, stdin=subprocess.PIPE,
                                           stdout=subprocess.PIPE, stderr=mcp_logs, text=True, encoding='utf-8', bufsize=1)
                    messages: queue.Queue[str] = queue.Queue()
                    def read_lines() -> None:
                        assert mcp is not None and mcp.stdout is not None
                        for line in mcp.stdout:
                            messages.put(line)
                    threading.Thread(target=read_lines, daemon=True).start()
                    def send(v: dict) -> None:
                        assert mcp is not None and mcp.stdin is not None
                        mcp.stdin.write(json.dumps(v) + '\n'); mcp.stdin.flush()
                    def response(expected_id: int) -> dict:
                        deadline = time.monotonic() + 15
                        while time.monotonic() < deadline:
                            v = json.loads(messages.get(timeout=max(.1, deadline-time.monotonic())))
                            if v.get('id') == expected_id:
                                assert 'error' not in v, v
                                return v['result']
                        raise AssertionError('Missing MCP response')
                    send({'jsonrpc':'2.0','id':1,'method':'initialize','params':{
                        'protocolVersion':'2025-06-18','capabilities':{},
                        'clientInfo':{'name':'native-smoke-test','version':'0.2.0'}}})
                    server_info = response(1)['serverInfo']
                    assert server_info['name'] == 'lightroom-mcp'
                    assert server_info['title'] == 'Lightroom MCP'
                    send({'jsonrpc':'2.0','method':'notifications/initialized'})
                    send({'jsonrpc':'2.0','id':2,'method':'tools/list','params':{}})
                    tools = response(2)['tools']
                    assert len(tools) == 65
                    assert not {'get_account', 'list_destinations', 'prepare_upload'} & {t['name'] for t in tools}
                    assert any(t['name'] == 'resolve_photo' for t in tools)
                    send({'jsonrpc':'2.0','id':3,'method':'tools/call','params':{'name':'list_jobs','arguments':{}}})
                    result = response(3)
                    assert result.get('isError') is not True, result
                    mcp.terminate(); mcp.wait(timeout=10); mcp = None
                assert command('doctor').returncode == 0, 'MCP exit must not stop the companion'
                print('Native smoke passed: initialization, configuration preservation, daemon IPC, allowlist, MCP tools and independent process lifetime.')
            finally:
                if mcp is not None and mcp.poll() is None:
                    mcp.kill(); mcp.wait(timeout=10)
                if daemon.poll() is None:
                    daemon.terminate(); daemon.wait(timeout=10)

def bench(binary: Path, count: int, plugin_poll_ms: float) -> None:
    """Round-trip latency of N lightroom_status calls through MCP stdio, the daemon and a
    fake plug-in that answers over the spool after sleeping plugin_poll_ms between scans
    (the Lua plug-in's active-mode interval). Isolated home; no Lightroom needed."""
    with tempfile.TemporaryDirectory(prefix='lrb-', dir=None if os.name == 'nt' else '/tmp') as tmp:
        env = dict(os.environ, HOME=tmp, APPDATA=tmp, LOCALAPPDATA=tmp)
        init = subprocess.run([str(binary), 'init'], env=env, text=True, capture_output=True, timeout=30)
        assert init.returncode == 0, init.stderr
        state = Path(json.loads(init.stdout)['state_directory'])
        version = subprocess.run([str(binary), '--version'], env=env, text=True,
                                 capture_output=True, timeout=30).stdout.split()[-1]
        stop = threading.Event()
        def plugin() -> None:
            requests, responses = state / 'spool/requests', state / 'spool/responses'
            while not stop.is_set():
                for path in list(requests.glob('*.json')):
                    try:
                        request = json.loads(path.read_text())
                    except (OSError, ValueError):
                        continue
                    staged = responses / f'.{request["id"]}.tmp'
                    staged.write_text(json.dumps({'version': 1, 'id': request['id'], 'ok': True,
                                                  'result': {'plugin_version': version}}))
                    staged.chmod(0o600)
                    staged.rename(responses / f'{request["id"]}.json')
                    path.unlink()
                time.sleep(plugin_poll_ms / 1000)
        threading.Thread(target=plugin, daemon=True).start()
        with (Path(tmp) / 'daemon.log').open('w') as logs:
            daemon = subprocess.Popen([str(binary), 'daemon'], env=env, stdout=logs, stderr=logs)
            mcp = None
            try:
                deadline = time.monotonic() + 20
                while subprocess.run([str(binary), 'doctor'], env=env, capture_output=True).returncode != 0:
                    assert daemon.poll() is None and time.monotonic() < deadline, 'Daemon did not start'
                    time.sleep(.1)
                mcp = subprocess.Popen([str(binary), 'stdio'], env=env, stdin=subprocess.PIPE,
                                       stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, encoding='utf-8', bufsize=1)
                assert mcp.stdin is not None and mcp.stdout is not None
                def call(i: int, method: str, params: dict) -> dict:
                    mcp.stdin.write(json.dumps({'jsonrpc': '2.0', 'id': i, 'method': method, 'params': params}) + '\n')
                    mcp.stdin.flush()
                    while True:
                        v = json.loads(mcp.stdout.readline())
                        if v.get('id') == i:
                            assert 'error' not in v and v['result'].get('isError') is not True, v
                            return v
                call(0, 'initialize', {'protocolVersion': '2025-06-18', 'capabilities': {},
                                       'clientInfo': {'name': 'bench', 'version': '0'}})
                status = {'name': 'lightroom_status', 'arguments': {}}
                for i in range(1, 6):  # warm-up
                    call(i, 'tools/call', status)
                samples = []
                for i in range(count):
                    start = time.perf_counter()
                    call(100 + i, 'tools/call', status)
                    samples.append((time.perf_counter() - start) * 1000)
                samples.sort()
                print(f'{count} lightroom_status round trips (MCP stdio -> daemon -> fake plug-in polling every '
                      f'{plugin_poll_ms:g} ms): median {samples[len(samples)//2]:.1f} ms, '
                      f'p95 {samples[int(len(samples)*.95)]:.1f} ms, min {samples[0]:.1f} ms')
            finally:
                stop.set()
                if mcp is not None and mcp.poll() is None:
                    mcp.kill(); mcp.wait(timeout=10)
                if daemon.poll() is None:
                    daemon.terminate(); daemon.wait(timeout=10)

def main() -> None:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--binary', type=Path, required=True)
    p.add_argument('--bench', type=int, metavar='N', help='measure N round trips instead of the smoke test')
    p.add_argument('--plugin-poll-ms', type=float, default=5,
                   help='fake plug-in scan interval for --bench (Lua active mode: 5; before this change: 20)')
    args = p.parse_args()
    if args.bench:
        bench(args.binary.resolve(), args.bench, args.plugin_poll_ms)
    else:
        smoke(args.binary.resolve())

if __name__ == '__main__':
    main()
