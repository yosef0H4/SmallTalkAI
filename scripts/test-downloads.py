"""Every model and runtime the app offers must still be downloadable, with the size and checksum it
expects. Needs the internet, downloads nothing, and is not part of check.py: run it before a release."""
import json
import sys
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

CATALOG = Path(__file__).resolve().parents[1] / 'assets/catalog'


class Stay(urllib.request.HTTPRedirectHandler):
    """Hugging Face gives the checksum in its own answer, before it sends us to the file."""
    def redirect_request(self, *_):
        return None


def ask(url, *handlers):
    request = urllib.request.Request(url, method='HEAD', headers={'User-Agent': 'download-check'})
    try:
        return urllib.request.build_opener(*handlers).open(request, timeout=30)
    except urllib.error.HTTPError as error:
        if handlers and error.code in (301, 302, 303, 307, 308):
            return error
        raise


def wrong(entry):
    url, name = entry['url'], entry.get('file') or entry.get('id') or entry['url']
    for last in (False, False, True):
        try:
            answer = ask(url, Stay) if 'huggingface.co' in url else ask(url)
            break
        except OSError as error:
            if last:
                return f'{name}: {error} {url}'
    head = answer.headers
    size = int(head.get('X-Linked-Size') or head.get('Content-Length') or 0)
    checksum = (head.get('X-Linked-ETag') or '').strip('"')
    if len(checksum) == 64 and entry.get('sha256') and checksum != entry['sha256']:
        return f'{name}: another file is there now {url}'
    if size and entry.get('bytes') and size != entry['bytes']:
        return f'{name}: {size} bytes instead of {entry["bytes"]} {url}'
    if size and entry.get('size_mb') and abs(size / 1e6 - entry['size_mb']) > max(2, entry['size_mb'] * 0.06):
        return f'{name}: {size / 1e6:.0f} MB instead of {entry["size_mb"]} {url}'
    return None


def entries(value):
    if isinstance(value, dict):
        if str(value.get('url', '')).startswith('http'):
            yield value
        value = list(value.values())
    if isinstance(value, list):
        for one in value:
            yield from entries(one)


found = {}
for file in sorted(CATALOG.glob('*.json')):
    for entry in entries(json.loads(file.read_text('utf8'))):
        found[entry['url']] = entry
assert len(found) > 100, f'only {len(found)} downloads found'
with ThreadPoolExecutor(12) as pool:
    mistakes = [mistake for mistake in pool.map(wrong, found.values()) if mistake]
print('\n'.join(mistakes))
if mistakes:
    sys.exit(f'FAIL {len(mistakes)} of {len(found)} downloads')
print(f'PASS all {len(found)} downloads')
