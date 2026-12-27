"""Every setting must change something: finds those that are saved but that nothing reads."""
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# These only store, print or edit settings.
ONLY_STORE = {'src/config.rs', 'src/config/vr.rs', 'src/bin/smalltalkai_ctl.rs', 'src/admin.rs'}
# The Settings window itself acts on these.
IN_THE_WINDOW = {'read_on_open', 'setup_done', 'transcript_format'}

files = subprocess.run(['git', 'ls-files', '--cached', '--others', '--exclude-standard'], cwd=ROOT, capture_output=True, text=True, check=True).stdout
code = ''
for name in files.splitlines():
    path = ROOT / name
    skipped = name in ONLY_STORE or 'test' in name.lower() or name.startswith(('settings/', 'vendor/'))
    if path.suffix in {'.rs', '.kt', '.java', '.ahk'} and not skipped and path.exists():
        code += path.read_text('utf8', errors='replace')
config = (ROOT / 'src/config.rs').read_text('utf8').split('\nmod tests')[0]
config += (ROOT / 'src/config/vr.rs').read_text('utf8')

unread, owner, count = [], '', 0
for line in config.splitlines():
    if found := re.match(r'pub struct (\w+)', line):
        owner = found[1]
    elif found := re.match(r'    pub (\w+): ', line):
        name, count = found[1], count + 1
        read = re.search(rf'\.{name}\b|["\']{name}["\']', code)
        # Or by a function of the settings that is not the one that checks or resets them.
        checked = config.split('pub fn validate(&self)')[0]
        if not read and name not in IN_THE_WINDOW and not re.search(rf'self\s*\.{name}\b', checked):
            unread.append(f'{owner}.{name}')
assert count > 100, f'only {count} settings found'
assert not unread, f'nothing reads these settings: {", ".join(unread)}'
print(f'PASS all {count} settings are read')
