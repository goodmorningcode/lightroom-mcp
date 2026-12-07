#!/usr/bin/env python3
"""Exercise the built installer and real MCP protocol in an isolated macOS or Windows home.
Does not load Lightroom, touch the user's configuration, or modify photographs.
"""
import argparse
import contextlib
import json
import os
from pathlib import Path
import queue
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from types import SimpleNamespace

WINDOWS = os.name == 'nt'
if WINDOWS:
    import msvcrt
else:
    import fcntl


def temporary_home(prefix):
    # Short paths are required by macOS Unix domain sockets. A killed Windows
    # process may release its files a moment after it is gone.
    if WINDOWS:
        return tempfile.TemporaryDirectory(prefix=prefix, ignore_cleanup_errors=True)
    return tempfile.TemporaryDirectory(prefix=prefix, dir='/tmp')


def isolate(temp):
    """Return the environment of a throwaway user profile and the locations it implies."""
    home = Path(temp)
    env = {**os.environ, 'HOME': str(home), 'USERPROFILE': str(home)}
    if WINDOWS:
        roaming, local = home / 'AppData' / 'Roaming', home / 'AppData' / 'Local'
        roaming.mkdir(parents=True)
        local.mkdir(parents=True)
        env.update(APPDATA=str(roaming), LOCALAPPDATA=str(local))
        base, name, state = local / 'LightroomMCP', 'lightroom-mcp.exe', roaming / 'LightroomMCP'
    else:
        roaming = home / 'Library' / 'Application Support'
        base, name, state = roaming / 'LightroomMCP', 'lightroom-mcp', home / '.config' / 'lightroom-mcp'
    return env, SimpleNamespace(
        state=state, base=base, binary=base / 'bin' / name,
        plugin=roaming / 'Adobe' / 'Lightroom' / 'Modules' / 'LightroomMCP.lrplugin')


def run(binary, env, *arguments, timeout=60):
    return subprocess.run([str(binary), *arguments], env=env, stdin=subprocess.DEVNULL, capture_output=True,
                          encoding='utf-8', errors='replace', timeout=timeout)


def output(binary, env, *arguments):
    result = run(binary, env, *arguments)
    assert result.returncode == 0, f'{arguments} failed: {result.stderr}'
    return json.loads(result.stdout)  # Installation text on stdout would fail here.


@contextlib.contextmanager
def held_lock(path):
    """Hold daemon.lock exclusively, the way a running companion does."""
    path.touch(mode=0o600)
    with path.open('r+b') as handle:
        if WINDOWS:
            msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        try:
            yield
        finally:
            if WINDOWS:
                handle.seek(0)
                msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)


def lock_handle(path):
    """Take daemon.lock exclusively, the way a running companion does; return the open file."""
    path.touch(mode=0o600)
    handle = path.open('r+b')
    if WINDOWS:
        msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
    else:
        fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
    return handle


def unlock_handle(handle):
    if WINDOWS:
        handle.seek(0)
        msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
    handle.close()


def lock_is_free(path):
    if not path.exists():
        return True
    with path.open('r+b') as handle:
        try:
            if WINDOWS:
                msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
                handle.seek(0)
                msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
            else:
                fcntl.flock(handle, fcntl.LOCK_SH | fcntl.LOCK_NB)
                fcntl.flock(handle, fcntl.LOCK_UN)
            return True
        except OSError:
            return False


@contextlib.contextmanager
def old_companion(state, version='0.1.0', stoppable=False, job_states=()):
    """Emulate another release of the companion on this platform's local transport.

    It answers health checks with `version`. A `stoppable` one understands the
    `shutdown` request (as every release from 1.0.0 does): it replies, removes its
    socket and releases daemon.lock. Otherwise it rejects `shutdown` as an unknown
    method, like a release that predates it. `list_jobs` reports one job per
    entry of `job_states`.
    """
    stop = threading.Event()
    answered = []
    lock = lock_handle(state / 'daemon.lock')
    released = []

    def release():
        if not released:
            released.append(True)
            unlock_handle(lock)

    def reply_to(method):
        answered.append(method)
        if method == 'tool':
            return {'ok': True, 'result': {'jobs': [{'job_id': str(i), 'kind': 'export', 'state': state}
                                                    for i, state in enumerate(job_states)]}}
        if method != 'shutdown':
            return {'ok': True, 'result': {'version': version}}
        if not stoppable:
            return {'ok': False, 'error': {'code': 'UNKNOWN_METHOD', 'message': 'UNKNOWN_METHOD'}}
        stop.set()
        return {'ok': True, 'result': {'version': version, 'pid': 1, 'drained': True, 'abandoned_requests': 0}}

    if WINDOWS:
        requests, results = state / 'spool' / 'rpc-requests', state / 'spool' / 'rpc-results'

        def serve():
            while not stop.is_set():
                for request in requests.glob('*.json'):
                    try:
                        message = json.loads(request.read_text(encoding='utf-8'))
                        ident = message['id']
                        reply = reply_to(message.get('method'))
                        staged = results / f'.{ident}.tmp'
                        staged.write_text(json.dumps({'version': 1, 'id': ident, 'response': reply}))
                        os.replace(staged, results / f'{ident}.json')
                        request.unlink()
                    except (OSError, ValueError, KeyError):
                        pass  # The client withdraws its request once it has the answer.
                    if stop.is_set():
                        release()
                        break
                time.sleep(0.01)

        worker = threading.Thread(target=serve, daemon=True)
        worker.start()
        try:
            yield answered
        finally:
            stop.set()
            worker.join(timeout=10)
            release()
        return
    server = socket.socket(socket.AF_UNIX)
    path = state / 'daemon.sock'
    server.bind(str(path))
    server.listen()
    server.settimeout(0.1)

    def serve():
        while not stop.is_set():
            try:
                connection, _ = server.accept()
            except socket.timeout:
                continue
            with connection:
                try:
                    method = json.loads(connection.recv(8192)).get('method')
                except ValueError:
                    method = None
                connection.sendall((json.dumps(reply_to(method)) + '\n').encode())
        # Like the companion: the socket goes before the lock.
        server.close()
        with contextlib.suppress(FileNotFoundError):
            path.unlink()
        release()

    worker = threading.Thread(target=serve, daemon=True)
    worker.start()
    try:
        yield answered
    finally:
        stop.set()
        worker.join(timeout=10)
        release()


def check_upgrade_guards(binary):
    with temporary_home('lr-old-') as temp:
        env, where = isolate(temp)
        assert run(binary, env, 'init').returncode == 0
        config = (where.state / 'config.json').read_bytes()
        where.plugin.mkdir(parents=True)
        (where.plugin / 'Info.lua').write_text('old plugin sentinel')
        # An older idle companion that predates `shutdown` cannot be replaced automatically.
        with old_companion(where.state) as answered:
            for command in ('install', 'stdio', 'restart'):
                result = run(binary, env, command)
                assert result.returncode != 0 and 'older release' in result.stderr, result
            assert answered.count('shutdown') == 3, answered
        # An older companion still running an export is left alone (queued/paused jobs are fine).
        with old_companion(where.state, version='0.9.0', stoppable=True,
                           job_states=('queued', 'running', 'paused')) as answered:
            for command in ('install', 'stdio'):
                result = run(binary, env, command)
                assert result.returncode != 0 and 'still finishing an export or import' in result.stderr, result
                assert 'lightroom-mcp restart' in result.stderr, result
            assert 'shutdown' not in answered and 'tool' in answered, answered
        # A newer companion is never downgraded, and is not even asked about its jobs.
        with old_companion(where.state, version='9.9.9', stoppable=True) as answered:
            for command in ('install', 'stdio'):
                result = run(binary, env, command)
                assert result.returncode != 0 and 'older copy of Lightroom MCP' in result.stderr, result
                assert '@arc-photo/lightroom-mcp@latest' in result.stderr, result
            assert set(answered) == {'doctor'}, answered
        # An unparseable version is different, so it is not touched.
        with old_companion(where.state, version='unknown', stoppable=True) as answered:
            for command in ('install', 'stdio'):
                result = run(binary, env, command)
                assert result.returncode != 0 and 'different version of the Lightroom MCP companion' in result.stderr, result
            assert set(answered) == {'doctor'}, answered
        # A locked but unresponsive companion must not be replaced either.
        with held_lock(where.state / 'daemon.lock'):
            for command in ('install', 'stdio'):
                result = run(binary, env, command)
                assert result.returncode != 0 and 'not responding' in result.stderr, result
        assert (where.plugin / 'Info.lua').read_text() == 'old plugin sentinel'
        assert (where.state / 'config.json').read_bytes() == config
        assert not where.base.exists()
        print('PASS: busy-older, newer, unparseable, pre-shutdown and unresponsive companions are not replaced; '
          'plugin/config preserved')


def companion_version(binary):
    return run(binary, os.environ, '--version').stdout.split()[-1]


def check_lifecycle(binary):
    """stop/restart: fresh start, config reload, clean stop, and replacing another version."""
    version = companion_version(binary)
    with temporary_home('lr-life-') as temp:
        env, where = isolate(temp)
        lock = where.state / 'daemon.lock'
        try:
            stopped = output(binary, env, 'stop')
            assert stopped['stopped'] is False, stopped
            # restart with nothing running simply starts the companion (and the plugin).
            started = output(binary, env, 'restart')
            assert started['restarted'] is True and started['previous']['stopped'] is False, started
            assert started['version'] == version, started
            settings = json.loads((where.state / 'config.json').read_text(encoding='utf-8'))
            assert started['allowed_roots'] == settings['allowed_roots'], started
            assert (where.plugin / 'Paths.lua').is_file()
            assert output(binary, env, 'doctor')['pid'] == started['pid']
            # An edited allowed_roots takes effect on restart.
            photos = Path(temp) / 'Photos'
            photos.mkdir()
            config = where.state / 'config.json'
            settings['allowed_roots'] = [str(photos)]
            with config.open('r+', encoding='utf-8') as handle:  # Keeps the private mode.
                handle.write(json.dumps(settings))
                handle.truncate()
            restarted = output(binary, env, 'restart')
            assert restarted['previous']['stopped'] is True, restarted
            assert restarted['previous']['pid'] == started['pid'], restarted
            assert restarted['pid'] != started['pid'], restarted
            assert restarted['allowed_roots'] == [str(photos)], restarted
            # stop leaves nothing running; the next MCP session starts the companion again.
            stopped = output(binary, env, 'stop')
            assert stopped['stopped'] is True and stopped['pid'] == restarted['pid'], stopped
            assert stopped['drained'] is True, stopped
            assert lock_is_free(lock) and not (where.state / 'daemon.sock').exists()
            assert run(binary, env, 'doctor').returncode != 0
            assert output(binary, env, 'stop')['stopped'] is False
            client = Client(binary, env)
            try:
                client.initialize('after-stop')
                assert client.request(2, 'tools/call', {'name': 'list_jobs', 'arguments': {}}).get('isError') is not True
            finally:
                client.close()
            again = output(binary, env, 'doctor')
            assert again['pid'] != restarted['pid'] and again['allowed_roots'] == [str(photos)]
            assert output(binary, env, 'stop')['stopped'] is True
            # A plain client start replaces an older idle companion and then serves normally.
            # Two clients start at once: exactly one new companion, neither fails.
            with old_companion(where.state, version='0.9.0', stoppable=True,
                               job_states=('queued', 'completed')) as answered:
                racing = [Client(binary, env), Client(binary, env)]
                try:
                    for client in racing:
                        client.initialize('auto-upgrade')
                        jobs = client.request(2, 'tools/call', {'name': 'list_jobs', 'arguments': {}})
                        assert jobs.get('isError') is not True, jobs
                    notes = [''.join(client.stderr) for client in racing]
                    assert sum('Lightroom MCP updated from 0.9.0 to ' + version in n for n in notes) == 1, notes
                finally:
                    for client in racing:
                        client.close()
                assert answered.count('shutdown') == 1, answered
            doctor = output(binary, env, 'doctor')
            assert doctor['version'] == version and doctor['allowed_roots'] == [str(photos)], doctor
            assert output(binary, env, 'stop')['stopped'] is True
            # restart replaces a running companion of any other version, even a newer one.
            with old_companion(where.state, version='9.9.9', stoppable=True) as answered:
                upgraded = output(binary, env, 'restart')
                assert 'shutdown' in answered
            assert upgraded['previous'] == {'stopped': True, 'version': '9.9.9', 'pid': 1, 'drained': True,
                                            'abandoned_requests': 0}, upgraded
            assert upgraded['version'] == version and upgraded['allowed_roots'] == [str(photos)], upgraded
            assert output(binary, env, 'doctor')['pid'] == upgraded['pid']
            assert output(binary, env, 'stop')['stopped'] is True
            assert lock_is_free(lock)
            print('PASS: stop/restart: start from nothing, allowed_roots reload, clean stop, '
                  'restart after stop, automatic upgrade of an idle older companion by two racing clients, '
                  'and restart replacing a newer companion')
        finally:
            if sys.exc_info()[0] is not None:
                log = where.state / 'daemon.log'
                if log.exists():
                    print(log.read_text(encoding='utf-8', errors='replace'), file=sys.stderr)
            with contextlib.suppress(Exception):
                run(binary, env, 'stop')


class Client:
    """One MCP client process. Its output is read on threads: Windows cannot select() pipes."""

    def __init__(self, binary, env):
        self.process = subprocess.Popen([str(binary), 'stdio'], env=env, stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0)
        self.lines = queue.Queue()
        self.stderr = []
        self.readers = [threading.Thread(target=self._read_stdout, daemon=True),
                        threading.Thread(target=self._read_stderr, daemon=True)]
        for reader in self.readers:
            reader.start()

    def _read_stdout(self):
        for line in self.process.stdout:
            self.lines.put(line)
        self.lines.put(None)

    def _read_stderr(self):
        for line in self.process.stderr:
            self.stderr.append(line.decode('utf-8', 'replace'))

    def notify(self, method):
        self.process.stdin.write((json.dumps({'jsonrpc': '2.0', 'method': method}) + '\n').encode())
        self.process.stdin.flush()

    def request(self, ident, method, params=None):
        payload = {'jsonrpc': '2.0', 'id': ident, 'method': method}
        if params is not None:
            payload['params'] = params
        self.process.stdin.write((json.dumps(payload) + '\n').encode())
        self.process.stdin.flush()
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            try:
                line = self.lines.get(timeout=max(0.01, deadline - time.monotonic()))
            except queue.Empty:
                break
            if line is None:
                raise AssertionError(f'MCP exited early: {"".join(self.stderr)}')
            response = json.loads(line)  # Installation text on stdout would fail here.
            if response.get('id') == ident:
                assert 'error' not in response, response
                return response['result']
        raise AssertionError(f'MCP timed out: {method}: {"".join(self.stderr)}')

    def initialize(self, name):
        info = self.request(1, 'initialize', {
            'protocolVersion': '2025-06-18', 'capabilities': {},
            'clientInfo': {'name': name, 'version': '1.0.0'},
        })
        assert info['serverInfo']['name'] == 'lightroom-mcp'
        self.notify('notifications/initialized')

    def close(self):
        """End the session; the detached companion must not keep this client's pipes open."""
        self.process.stdin.close()
        self.process.wait(timeout=10)
        for reader in self.readers:
            reader.join(timeout=10)
            assert not reader.is_alive(), 'The companion inherited an MCP client pipe'

    def kill(self):
        if self.process.poll() is None:
            self.process.kill()
            self.process.wait()


def stop_companion(binary, env, where, pid):
    if WINDOWS:
        os.kill(pid, signal.SIGTERM)  # TerminateProcess: no console is shared with it.
        for _ in range(100):
            if run(binary, env, 'doctor').returncode != 0:
                return
            time.sleep(0.05)
    else:
        os.kill(pid, signal.SIGINT)
        for _ in range(100):
            if not (where.state / 'daemon.sock').exists():
                return
            time.sleep(0.05)
    raise AssertionError('Test companion did not shut down')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    check_upgrade_guards(binary)
    check_lifecycle(binary)
    expected = json.loads((Path(__file__).resolve().parents[1] / 'plugin/LightroomMCP.lrplugin/tools.json')
                          .read_text(encoding='utf-8'))
    with temporary_home('lr-') as temp:
        env, where = isolate(temp)
        clients = []
        daemon_pid = None
        try:
            # Two first-time clients race to install/start, then share one companion.
            for _ in range(2):
                clients.append(Client(binary, env))
            for client in clients:
                client.initialize('installer-smoke-test')
                tools = client.request(2, 'tools/list')['tools']
                assert {t['name'] for t in tools} == {t['name'] for t in expected}
                jobs = client.request(3, 'tools/call', {'name': 'list_jobs', 'arguments': {}})
                assert jobs.get('isError') is not True, jobs
            # No Lightroom here: a call that needs it fails fast instead of queueing for 90 s.
            started = time.monotonic()
            status = clients[0].request(4, 'tools/call', {'name': 'lightroom_status', 'arguments': {}})
            assert status.get('isError') is True and 'LIGHTROOM_NOT_CONNECTED' in json.dumps(status), status
            assert time.monotonic() - started < 20, time.monotonic() - started
            doctor = output(binary, env, 'doctor')
            assert doctor['lightroom'] == 'not connected' and doctor['pending_operations'] == 0, doctor
            daemon_pid = doctor['pid']
            assert Path(doctor['state_directory']) == where.state
            config = where.state / 'config.json'
            config_before = config.read_bytes()
            if not WINDOWS:
                assert config.stat().st_mode & 0o777 == 0o600
            # Automatic setup installed the plugin only; `install` adds the stable executable.
            assert (where.plugin / 'Paths.lua').is_file() and not where.base.exists()
            installed = output(binary, env, 'install')
            stable = Path(installed['binary'])
            assert stable == where.binary and Path(installed['plugin']) == where.plugin
            assert stable.is_file() and os.access(stable, os.X_OK)
            assert stable.read_bytes() == binary.read_bytes()
            mcp_config = json.loads(Path(installed['mcp_config']).read_text(encoding='utf-8'))
            assert Path(installed['mcp_config']) == where.base / 'mcp.json'
            assert mcp_config == {'mcpServers': {'lightroom-mcp': {'command': str(stable), 'args': ['stdio']}}}
            plugin = where.plugin
            assert not (plugin / 'UploadSelection.lua').exists()
            info = (plugin / 'Info.lua').read_text(encoding='utf-8')
            assert 'UploadSelection' not in info
            assert 'LrForceInitPlugin=true' in info and 'ConnectionStatus.lua' in info
            hint = json.loads((plugin / 'bridge-home.json').read_text(encoding='utf-8'))
            assert hint['state_directory'] == str(where.state)
            assert (plugin / 'tools.json').is_file() and (plugin / 'develop.json').is_file()
            assert output(binary, env, 'install') == installed
            assert config.read_bytes() == config_before
            assert not (where.state / 'plugin-backups').exists()
            assert not (where.state / 'binary-backups').exists()
            for client in clients:
                client.close()
            assert output(binary, env, 'doctor')['pid'] == daemon_pid
            # Client reconnect reuses the same daemon rather than starting another.
            reconnected = Client(stable, env)
            clients.append(reconnected)
            reconnected.initialize('reconnect-test')
            assert output(binary, env, 'doctor')['pid'] == daemon_pid
            # A different build of the same version replaces the stable executable while a
            # client still runs from it. Windows cannot overwrite a running image.
            variant = Path(temp) / 'variant' / stable.name
            variant.parent.mkdir()
            shutil.copy2(binary, variant)
            with variant.open('ab') as handle:
                handle.write(b'smoke-test-variant')
            assert output(variant, env, 'install') == installed
            assert stable.read_bytes() == variant.read_bytes()
            backups = list((where.state / 'binary-backups').iterdir())
            assert len(backups) == 1 and backups[0].read_bytes() == binary.read_bytes()
            assert len(reconnected.request(2, 'tools/list')['tools']) == len(expected)
            upgraded = Client(stable, env)
            clients.append(upgraded)
            upgraded.initialize('upgraded-test')
            assert output(stable, env, 'doctor')['pid'] == daemon_pid
            reconnected.close()
            upgraded.close()
            # Once nothing runs from a replaced executable, the next install leaves only the new one.
            # Windows may release the image of an exited process a moment later.
            for _ in range(20):
                assert output(variant, env, 'install') == installed
                if [entry.name for entry in stable.parent.iterdir()] == [stable.name]:
                    break
                time.sleep(0.25)
            else:
                raise AssertionError(f'Leftover files: {sorted(entry.name for entry in stable.parent.iterdir())}')
            assert not (where.state / 'plugin-backups').exists()
            assert output(stable, env, 'doctor')['pid'] == daemon_pid
            print(f'PASS: fresh concurrent setup, {len(tools)} MCP tools, tool calls, stable install, '
                  'repeat install, replacement of a running executable, private config, '
                  'daemon lifetime and reconnect')
        finally:
            if sys.exc_info()[0] is not None:
                log = where.state / 'daemon.log'
                if log.exists():
                    print(log.read_text(encoding='utf-8', errors='replace'), file=sys.stderr)
            for client in clients:
                client.kill()
            if daemon_pid is None:
                with contextlib.suppress(Exception):
                    daemon_pid = output(binary, env, 'doctor')['pid']
            if daemon_pid is not None:
                stop_companion(binary, env, where, daemon_pid)


if __name__ == '__main__':
    main()
