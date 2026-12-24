"""Settings operations through the real `smalltalkai-ctl settings --stdio`, in a private profile."""
import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
NAME = 'smalltalkai-ctl.exe' if os.name == 'nt' else 'smalltalkai-ctl'


def bin_dir():
    return Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')) / 'debug'


def private(profile, **more):
    """An environment that sees none of the user's settings, models or desktop."""
    profile = Path(profile)
    env = dict(os.environ, SMALLTALKAI_CONFIG=str(profile / 'config.json'), SMALLTALKAI_RUNTIME_ROOT=str(profile / 'runtime'),
               SMALLTALKAI_READER_DATA=str(profile / 'reader'), XDG_DATA_HOME=str(profile / 'data'), LOCALAPPDATA=str(profile / 'data'))
    if os.name != 'nt':
        # Unsupported Wayland cannot inherit the real session's XWayland language.
        env.update(XDG_SESSION_TYPE='wayland', WAYLAND_DISPLAY='unavailable-test-display',
                   DBUS_SESSION_BUS_ADDRESS='unix:path=/unavailable-test-bus')
    env.update(more)
    return env


class Settings:
    """`with Settings(env) as api: api('set', changes={...})`. A refused operation raises RuntimeError."""

    def __init__(self, env, bins=None, state_file=None, token=None, cwd=ROOT, stderr=None):
        command = [str(Path(bins or bin_dir()) / NAME), 'settings', '--stdio']
        if state_file:
            command += ['--state-file', str(state_file), '--token-env', 'SMALLTALKAI_TEST_TOKEN']
            env = dict(env, SMALLTALKAI_TEST_TOKEN=token)
        self.process = subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=stderr, text=True, encoding='utf-8')

    def __call__(self, operation, **values):
        print(json.dumps({'operation': operation, 'input': values}), file=self.process.stdin, flush=True)
        answer = json.loads(self.process.stdout.readline())
        if not answer['ok']:
            raise RuntimeError(answer['error'])
        return answer['result']

    def refused(self, operation, reason='', **values):
        try:
            self(operation, **values)
        except RuntimeError as error:
            assert reason in str(error), error
            return str(error)
        raise AssertionError(f'{operation} was accepted: {values}')

    def close(self):
        self.process.stdin.close()
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()
