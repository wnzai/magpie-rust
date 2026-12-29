"""Run with the path to the built magpie-rust binary."""
import base64
import json
import os
import subprocess
import sys
import tempfile
import threading
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

calls = []
custom = '--custom' in sys.argv


class Backend(BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers['Content-Length']))
        name = 'oauth' if 'codex' in self.path else self.server.name
        calls.append(name)
        limited = name == 'oauth' or (name == 'b' and calls.count('b') == 2)
        self.send_response(429 if limited else 200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Retry-After', '60')
        self.end_headers()
        self.wfile.write(json.dumps({'error': {'message': 'limited'}} if limited else {
            'id': name, 'object': 'response', 'output': [],
            'usage': {'input_tokens': 6, 'output_tokens': 2, 'total_tokens': 8}
        }).encode())


with tempfile.TemporaryDirectory() as home:
    env = {'HOME': home, 'PATH': os.environ['PATH']}
    binary = [sys.argv[1], '--home', home]

    def cli(*args):
        subprocess.run(binary + list(args), env=env, check=True)

    for name, weight in [('a', '1'), ('b', '3')]:
        server = ThreadingHTTPServer(('127.0.0.1', 0), Backend)
        server.name = name
        threading.Thread(target=server.serve_forever, daemon=True).start()
        cli('provider', 'add', name, '--protocol', 'openai-responses',
            '--base-url', f'http://127.0.0.1:{server.server_port}',
            '--api-key', 'dummy', '--models', 'm', '--weight', weight,
            '--quota-limit', ('16' if custom else '10') if name == 'a' else '1000')
    auth = os.path.join(home, 'mock.json')
    payload = base64.urlsafe_b64encode(b'{"exp":4102444800}').decode().rstrip('=')
    with open(auth, 'w') as f:
        json.dump({'tokens': {'access_token': f'e30.{payload}.mock', 'refresh_token': 'dummy',
                             'account_id': 'fake'}}, f)
    local = f'http://127.0.0.1:{server.server_port}'
    cli('auth', 'import', 'codex', '--from', auth, '--base-url', local + '/backend-api/codex',
        '--token-url', local + '/token')
    cli('group', 'add', 'subs', 'models=a/m,codex-oauth/gpt-5.3-codex', 'routing=reserve/accounts-first')
    for strategy, value in [('reserve/ceiling','0'),('reserve/ceiling','101'),('usage','50')]:
        invalid = binary + ['group','add','invalid','models=a/m,b/m','routing='+strategy,'--ceiling',value]
        assert subprocess.run(invalid, env=env, capture_output=True).returncode != 0
    cli('group', 'add', 'fill', 'models=a/m,b/m', 'routing=reserve/ceiling',
        *(['--ceiling', '50'] if custom else []))
    groups = json.loads(subprocess.check_output(binary + ['group','list','--json'], env=env))
    assert all(g['name'] != 'invalid' for g in groups)
    assert next(g for g in groups if g['name']=='fill')['reserve_ceiling'] == (50 if custom else 80)
    cli('group', 'add', 'keys', '--models', 'a/m,b/m', '--strategy', 'reserve/accounts-first')
    gateway = subprocess.Popen(binary + ['serve', '--listen', '127.0.0.1:0',
                               '--duplicate-window-ms', '0'], env=env, stderr=subprocess.PIPE)
    try:
        address = json.loads(gateway.stderr.readline())['address']
        for i, group in enumerate(['fill', 'fill', 'keys', 'keys', 'subs', 'subs']):
            request = urllib.request.Request(f'http://{address}/v1/responses',
                json.dumps({'model': 'group/' + group, 'input': str(i)}).encode(),
                {'Content-Type': 'application/json'})
            with urllib.request.urlopen(request, timeout=5) as response:
                assert response.status == 200
        assert calls == ['a', 'b', 'b', 'a', 'a', 'oauth', 'a', 'a'], calls
    finally:
        gateway.terminate()
        gateway.wait(timeout=5)
