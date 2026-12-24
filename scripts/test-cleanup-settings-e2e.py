#!/usr/bin/env python3
"""Text cleanup from Settings to a real local HTTP server."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import tempfile
import threading

from settings_api import Settings, private

ANSWER = 'Hello Jayson, this is an end-to-end test.'


class Provider(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        assert self.path == '/chat/completions'
        assert self.headers.get('Authorization') == 'Bearer settings-e2e-key'
        assert body['model'] == 'settings-e2e-model' and body['stream'] is False
        payload = json.dumps({'choices': [{'message': {'content': ANSWER}, 'finish_reason': 'stop'}]}).encode()
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


def main():
    provider = ThreadingHTTPServer(('127.0.0.1', 0), Provider)
    threading.Thread(target=provider.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory(prefix='smalltalkai-cleanup-e2e-') as folder:
        with Settings(private(folder, SMALLTALKAI_AI_API_KEY='settings-e2e-key')) as api:
            api('set', changes={'cleanup.base_url': f'http://127.0.0.1:{provider.server_port}', 'cleanup.model': 'settings-e2e-model'})
            result = api('cleanup-action', action='test', transcript='uh hello jason no sorry Jayson')
            assert result['result']['text'] == ANSWER, result
            assert 'settings-e2e-key' not in open(f'{folder}/config.json', encoding='utf-8').read()
    provider.shutdown()
    print('PASS: text cleanup through Settings and HTTP, with the key kept out of config.json')


if __name__ == '__main__':
    main()
