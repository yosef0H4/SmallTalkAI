#!/usr/bin/env python3
"""Exercise real CLI/Settings shortcut transport with a private fake capture service.
No microphone, desktop, clipboard, keyboard injection or capture process is used.
"""
import json
import os
from pathlib import Path
import socketserver
import subprocess
import tempfile
import threading

from settings_api import Settings

ROOT = Path(__file__).resolve().parents[1]
TOKEN = 'isolated-shortcut-reminder-token'
commands = []


class CaptureFixture(socketserver.StreamRequestHandler):
    def handle(self):
        hello = json.loads(self.rfile.readline())
        assert hello == {'type': 'hello', 'protocol': 3, 'token': TOKEN}
        self.wfile.write(json.dumps({'type': 'hello_ack', 'protocol': 3, 'service_pid': os.getpid()}).encode() + b'\n')
        self.wfile.flush()
        request = json.loads(self.rfile.readline())
        commands.append(request['command']['name'])
        self.wfile.write(json.dumps({'type': 'response', 'request_id': request['request_id'], 'response': {'ok': True, 'message': 'fixture', 'values': {}, 'events': []}}).encode() + b'\n')
        self.wfile.flush()


def main():
    binary = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')) / 'debug'
    with tempfile.TemporaryDirectory(prefix='stt-shortcuts-') as temporary, socketserver.ThreadingTCPServer(('127.0.0.1', 0), CaptureFixture) as fixture:
        threading.Thread(target=fixture.serve_forever, daemon=True).start()
        folder = Path(temporary)
        state = folder / 'capture.json'
        state.write_text(json.dumps({'protocol': 3, 'pid': os.getpid(), 'address': f'127.0.0.1:{fixture.server_address[1]}', 'started_unix_ms': 0}))
        env = dict(os.environ, SMALLTALKAI_CONFIG=str(folder / 'config.json'), SMALLTALKAI_RUNTIME_ROOT=str(folder / 'runtime'), XDG_DATA_HOME=str(folder / 'data'), XDG_CONFIG_HOME=str(folder / 'config'), DBUS_SESSION_BUS_ADDRESS='unix:path=/unavailable-test-bus', WAYLAND_DISPLAY='unavailable-test-display')
        runtime = folder / 'runtime'
        runtime.mkdir()
        (runtime / 'linux-installation').touch()
        data = folder / 'data/smalltalkai'
        (data / 'state').mkdir(parents=True)
        (data / 'state/linux-capture-state.json').write_bytes(state.read_bytes())
        (data / 'linux-token').write_text(TOKEN)
        subprocess.run([str(binary / 'smalltalkai-linux'), 'show-shortcuts'], env=env, capture_output=True, text=True, check=True)
        for command in ['show-shortcuts', 'refresh-shortcuts']:
            result = subprocess.run([str(binary / 'smalltalkai-ctl'), '--state-file', str(state), '--token', TOKEN, command], env=env, capture_output=True, text=True, check=True)
            assert 'status\tok' in result.stdout, result.stdout
        try:
            with Settings(env, binary, state, TOKEN) as api:
                api('platform-action', action='show_shortcuts')
            assert commands == ['show_shortcuts', 'show_shortcuts', 'refresh_shortcuts', 'show_shortcuts'], commands
        finally:
            fixture.shutdown()
    print('PASS real shortcut CLI and Settings transport; no recording, cancellation or delivery commands')


if __name__ == '__main__':
    main()
