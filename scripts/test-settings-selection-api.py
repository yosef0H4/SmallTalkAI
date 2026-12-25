#!/usr/bin/env python3
"""The settings file and its operations, through the real program in a private profile."""
import json
from pathlib import Path
import os
import tempfile

from settings_api import Settings, private


def main():
    with tempfile.TemporaryDirectory(prefix='smalltalkai-settings-') as temporary:
        folder = Path(temporary)
        file = folder / 'config.json'
        missing = str(folder / 'no-driver.json')
        with Settings(private(folder, VK_DRIVER_FILES=missing, VK_ICD_FILENAMES=missing)) as api:
            defaults = api('defaults')['config']
            speech = defaults['speech']
            assert defaults['general']['ui_language'] == 'auto'
            assert speech['selection_mode'] == 'follow_keyboard' and speech['single_model_filename'] is None
            assert speech['language_models'] == {} and speech['language_runtimes'] == {}
            # A program in target/ uses the engine that packaging has put in artifacts/, if there is one.
            engine = speech['runtime_dir']
            assert engine == '' or ('bundled-runtimes-' in engine and Path(engine).is_dir()), engine

            api('set', changes={'general.ui_language': 'ar', 'speech.language_models': {'en': None, 'ar': 'missing.gguf'}})
            saved = json.loads(file.read_text(encoding='utf-8'))
            assert saved['general']['ui_language'] == 'ar'
            assert api('state')['config']['speech']['language_models'] == {'en': None, 'ar': 'missing.gguf'}
            print('PASS defaults, and a change that is readable in config.json')

            before = file.read_bytes()
            api.refused('set', changes={'general.ui_theme': 'dark', 'general.ui_language': 'klingon'})
            api.refused('set', changes={'general.no_such_setting': True})
            api.refused('factory-reset')
            api.refused('no-such-operation')
            languages = api('keyboard-languages')
            if os.name != 'nt':
                assert languages['available'] is False and languages['languages'] == [], languages
            api('defaults')
            api('state')
            assert file.read_bytes() == before, 'a refused change or a look wrote the settings'
            print('PASS one wrong value refuses all of them, and looking never writes')

            # People edit the file by hand. A mistake is named and the file stays as it is.
            broken = before.replace(b'"ar"', b'"ar', 1)
            file.write_bytes(broken)
            assert 'line' in api.refused('set', changes={'general.ui_theme': 'dark'})
            assert file.read_bytes() == broken, 'a broken file was replaced'
            file.write_text('{"general": {"ui_theme": "dark"}}', encoding='utf-8')
            config = api('state')['config']
            assert config['general']['ui_theme'] == 'dark' and config['general']['ui_language'] == 'auto'
            print('PASS hand-edited files: a mistake is explained, and left out settings get their defaults')

            api('reset', keys=['general.ui_theme'])
            assert api('state')['config']['general']['ui_theme'] == defaults['general']['ui_theme']
            api('first-run')
            assert api('state')['config']['speech']['inference_device'] == 'cpu', 'no graphics driver is installed here'
            api('set', changes={'speech.inference_device': 'gpu'})
            api('first-run')
            assert api('state')['config']['speech']['inference_device'] == 'gpu', 'the first run replaced a choice'
            print('PASS reset, and a first run without a graphics driver that keeps later choices')


if __name__ == '__main__':
    main()
