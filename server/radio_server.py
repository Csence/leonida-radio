"""Local web server for the radio player.

Serves the player and the extracted audio on http://127.0.0.1:<port> and adds a small API the
player uses to check for, and run, the extraction from the game files:

  GET  /api/status     what's extracted; when something is missing, which game files are found
  POST /api/extract    {"gameDir": "...", "ignoreVersion": false}: start the extraction
  GET  /api/progress   progress of the running (or last) extraction
  POST /api/cancel     stop the running extraction (it can be resumed later)

Where requests are served from:
  /app/...   the built player (web/ in the exe, build/web from source)
  anything else: the library (extracted audio, stations.json, logos), then the shipped content
             (station names, podcast list, rules, logo index)

Only listens on 127.0.0.1. Started by main.py.
"""
import collections
import json
import os
import posixpath
import subprocess
import sys
import threading
import time
from http import HTTPStatus
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import unquote, urlparse

import paths
import extract_all

LOCAL_HOSTS = {'localhost', '127.0.0.1', '[::1]', '::1'}
LIBRARY = paths.DEFAULT_LIBRARY   # set by serve()


def load_config():
    try:
        with open(paths.CONFIG, encoding='utf-8') as f:
            cfg = json.load(f)
            return cfg if isinstance(cfg, dict) else {}
    except (OSError, ValueError):
        return {}


def save_config(cfg):
    try:
        with open(paths.CONFIG, 'w', encoding='utf-8') as f:
            json.dump(cfg, f, indent=2)
    except OSError as e:   # e.g. the exe sits in a read-only folder; the setting just isn't remembered
        sys.stderr.write(f'Could not save {paths.CONFIG}: {e}\n')


def kill_tree(proc):
    """Stop the extraction and anything it started (the exe runs as a launcher plus a child process)."""
    if proc.poll() is not None:
        return
    if os.name == 'nt':
        subprocess.run(['taskkill', '/T', '/F', '/PID', str(proc.pid)], capture_output=True,
                       creationflags=subprocess.CREATE_NO_WINDOW)
    else:
        proc.kill()


class Job:
    """The extraction child process and what it last reported."""

    def __init__(self):
        self.lock = threading.Lock()
        self.proc = None
        self.state = 'idle'          # idle | running | done | failed | cancelled
        self.progress = None
        self.error = None
        self.log = collections.deque(maxlen=60)
        self.started = None
        self.finished = None
        self.game_dir = None

    def snapshot(self):
        with self.lock:
            return {'state': self.state, 'progress': self.progress, 'error': self.error,
                    'log': list(self.log)[-20:], 'gameDir': self.game_dir,
                    'startedAt': self.started, 'finishedAt': self.finished}

    def start(self, game_dir, ignore_version):
        with self.lock:
            if self.state == 'running':
                return False
            cmd = paths.worker_command('--game', game_dir, '--library', LIBRARY, '--content', paths.CONTENT,
                                       '--json', '--parent-pid', str(os.getpid()))
            if ignore_version:
                cmd.append('--ignore-version')
            env = {**os.environ, 'PYTHONUNBUFFERED': '1', 'PYTHONIOENCODING': 'utf-8'}
            flags = subprocess.CREATE_NO_WINDOW if os.name == 'nt' else 0
            # The worker watches this process (--parent-pid) and stops if the server goes away.
            self.proc = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                         cwd=paths.HOME, env=env, text=True, encoding='utf-8', errors='replace',
                                         bufsize=1, creationflags=flags)
            self.state, self.progress, self.error = 'running', None, None
            self.log.clear()
            self.started, self.finished, self.game_dir = time.time(), None, game_dir
        threading.Thread(target=self._read, args=(self.proc,), daemon=True).start()
        return True

    def _read(self, proc):
        for line in proc.stdout:
            line = line.rstrip('\n')
            if line.startswith('@@'):
                try:
                    msg = json.loads(line[2:])
                except ValueError:
                    continue
                with self.lock:
                    if msg.get('type') == 'progress':
                        self.progress = msg
                    elif msg.get('type') == 'error':
                        self.error = msg
                    elif msg.get('type') == 'done':
                        self.progress = {**(self.progress or {}), 'pct': 1, 'stepPct': 1,
                                         'detail': 'Finished', 'elapsed': msg.get('elapsed')}
            elif line.strip():
                with self.lock:
                    self.log.append(line)
        code = proc.wait()
        with self.lock:
            if self.state == 'cancelled':
                pass
            elif code == 0:
                self.state = 'done'
            else:
                self.state = 'failed'
                if not self.error:
                    self.error = {'code': 'failed', 'message': f'The extraction stopped with exit code {code}.'}
            self.finished = time.time()

    def cancel(self):
        with self.lock:
            if self.state != 'running' or not self.proc:
                return False
            self.state = 'cancelled'
            self.error = {'code': 'cancelled', 'message': 'Extraction cancelled. Files written so far are kept, '
                                                          'so starting again carries on from there.'}
            proc = self.proc
        kill_tree(proc)
        return True

    def stop(self):
        if self.proc:
            kill_tree(self.proc)


JOB = Job()


def resolve(url_path):
    """URL path -> file on disk, or None. Never leaves the folder it belongs to."""
    p = unquote(urlparse(url_path).path)
    if '\\' in p or '\0' in p:
        return None
    parts = [x for x in posixpath.normpath('/' + p).split('/') if x]
    if any(x in ('.', '..') or ':' in x for x in parts):
        return None
    if parts[:1] == ['app']:
        bases, parts = [paths.WEB], parts[1:]
    else:
        bases = [LIBRARY, paths.CONTENT]
    first = None
    for base in bases:
        base = os.path.abspath(base)
        full = os.path.abspath(os.path.join(base, *parts))
        if os.path.commonpath([base, full]) != base:
            return None
        if os.path.exists(full):
            return full
        first = first or full
    return first


class Handler(SimpleHTTPRequestHandler):
    extensions_map = {**SimpleHTTPRequestHandler.extensions_map, '.opus': 'audio/ogg', '.json': 'application/json',
                      '.js': 'text/javascript', '.mjs': 'text/javascript'}

    def translate_path(self, path):
        return resolve(path) or os.path.join(paths.WEB, '__missing__')

    def list_directory(self, path):
        self.send_error(404)
        return None

    def log_message(self, fmt, *args):
        pass   # one line per audio file is too noisy; errors are logged in log_request

    def log_request(self, code='-', size='-'):
        if isinstance(code, HTTPStatus):
            code = code.value
        if str(code).isdigit() and int(code) >= 400 and not self.path.startswith('/favicon'):
            sys.stderr.write(f'{self.command} {self.path} -> {code}\n')

    # ---- api ----
    def _json(self, obj, status=200):
        body = json.dumps(obj).encode('utf-8')
        self.send_response(status)
        self.send_header('Content-Type', 'application/json; charset=utf-8')
        self.send_header('Content-Length', str(len(body)))
        self.send_header('Cache-Control', 'no-store')
        self.end_headers()
        self.wfile.write(body)

    def _local_request(self):
        """Refuse API writes from other web pages: the request must be JSON from a localhost origin."""
        origin = self.headers.get('Origin')
        if origin and (urlparse(origin).hostname or '') not in LOCAL_HOSTS:
            return False
        return (self.headers.get('Content-Type') or '').startswith('application/json')

    def _body(self):
        n = int(self.headers.get('Content-Length') or 0)
        if not n:
            return {}
        try:
            data = json.loads(self.rfile.read(min(n, 65536)))
        except ValueError:
            return None
        return data if isinstance(data, dict) else None

    def do_GET(self):
        path = urlparse(self.path).path
        if path in ('/', '/index.html'):
            self.send_response(302)
            self.send_header('Location', '/app/')
            self.end_headers()
            return None
        if path == '/api/status':
            return self._status()
        if path == '/api/progress':
            return self._json(JOB.snapshot())
        if path.startswith('/api/'):
            return self._json({'error': 'not found'}, 404)
        return super().do_GET()

    def do_POST(self):
        path = urlparse(self.path).path
        if not path.startswith('/api/'):
            return self._json({'error': 'not found'}, 404)
        if not self._local_request():
            return self._json({'error': {'code': 'forbidden', 'message': 'Requests must come from the local player.'}}, 403)
        if path == '/api/extract':
            return self._extract()
        if path == '/api/cancel':
            return self._json({'cancelled': JOB.cancel(), 'job': JOB.snapshot()})
        return self._json({'error': 'not found'}, 404)

    def _status(self):
        lib = extract_all.check_library(LIBRARY, paths.CONTENT)
        game_dir = load_config().get('gameDir', '')
        out = {'library': lib, 'libraryDir': LIBRARY, 'gameDir': game_dir, 'game': None, 'job': JOB.snapshot()}
        # Only look for the game when something is missing.
        if not lib['complete']:
            out['game'] = extract_all.check_game(game_dir) if game_dir else None
        self._json(out)

    def _extract(self):
        body = self._body()
        if body is None:
            return self._json({'error': {'code': 'bad_request', 'message': 'Expected a JSON object.'}}, 400)
        game_dir = str(body.get('gameDir') or load_config().get('gameDir') or '').strip().strip('"')
        if not game_dir:
            return self._json({'error': {'code': 'game_dir_missing',
                                         'message': 'Enter the folder where the game is installed.'}}, 400)
        game_dir = os.path.abspath(os.path.expanduser(game_dir))
        game = extract_all.check_game(game_dir)
        cfg = load_config()
        cfg['gameDir'] = game_dir
        save_config(cfg)
        if not game['dirExists']:
            return self._json({'error': {'code': 'game_dir_not_found', 'message': f'Folder not found: {game_dir}'},
                               'game': game}, 400)
        if not game['allFound']:
            names = ', '.join(f['path'] for f in game['files'] if not f['found'])
            return self._json({'error': {'code': 'game_files_missing',
                                         'message': f'These game files are not in {game_dir}: {names}'},
                               'game': game}, 400)
        if not game['versionOk'] and not body.get('ignoreVersion'):
            return self._json({'error': {'code': 'version_mismatch',
                                         'message': 'The game files are from a different game version than the one '
                                                    'this player was made for. The extraction may be incomplete.'},
                               'game': game}, 409)
        if not JOB.start(game_dir, bool(body.get('ignoreVersion'))):
            return self._json({'error': {'code': 'busy', 'message': 'An extraction is already running.'},
                               'job': JOB.snapshot()}, 409)
        return self._json({'job': JOB.snapshot()}, 202)

    # ---- static files, with byte ranges so the player can seek in podcasts ----
    def send_head(self):
        rng = self.headers.get('Range')
        path = self.translate_path(self.path)
        if not rng or not rng.startswith('bytes=') or ',' in rng or not os.path.isfile(path):
            return super().send_head()
        try:
            f = open(path, 'rb')
        except OSError:
            self.send_error(404)
            return None
        size = os.fstat(f.fileno()).st_size
        a, _, b = rng[6:].partition('-')
        try:
            if a:
                start, end = int(a), (int(b) if b else size - 1)
            else:
                start, end = max(0, size - int(b)), size - 1
        except ValueError:
            f.close()
            return super().send_head()
        end = min(end, size - 1)
        if start > end or start >= size:
            f.close()
            self.send_response(416)
            self.send_header('Content-Range', f'bytes */{size}')
            self.end_headers()
            return None
        self.send_response(206)
        self.send_header('Content-Type', self.guess_type(path))
        self.send_header('Content-Range', f'bytes {start}-{end}/{size}')
        self.send_header('Content-Length', str(end - start + 1))
        self.send_header('Accept-Ranges', 'bytes')
        self.end_headers()
        f.seek(start)
        self._range_left = end - start + 1
        return f

    def copyfile(self, source, outputfile):
        left = getattr(self, '_range_left', None)
        if left is None:
            return super().copyfile(source, outputfile)
        self._range_left = None
        while left > 0:
            buf = source.read(min(left, 1 << 16))
            if not buf:
                break
            outputfile.write(buf)
            left -= len(buf)

    def end_headers(self):
        if self.command == 'GET' and not self.path.startswith('/api/') and 'Range' not in self.headers:
            self.send_header('Accept-Ranges', 'bytes')
        super().end_headers()


class Server(ThreadingHTTPServer):
    # The default SO_REUSEADDR lets a second process bind the same port on Windows, so a second
    # launch would start another server instead of finding this one. Bind exclusively instead.
    allow_reuse_address = os.name != 'nt'

    def server_bind(self):
        import socket
        if os.name == 'nt' and hasattr(socket, 'SO_EXCLUSIVEADDRUSE'):
            self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
        super().server_bind()


def make_server(port, library):
    """Bind the server (raises OSError if the port is taken)."""
    global LIBRARY
    LIBRARY = os.path.abspath(library)
    os.makedirs(LIBRARY, exist_ok=True)
    httpd = Server(('127.0.0.1', port), Handler)
    httpd.daemon_threads = True
    return httpd


def library_status():
    return extract_all.check_library(LIBRARY, paths.CONTENT)
