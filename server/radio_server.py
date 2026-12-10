"""Local web server for the radio player.

Serves the player and the extracted audio on http://127.0.0.1:<port> and adds a small API the
player uses to check for, and run, the extraction from the game files:

  GET  /api/status     what's extracted; when something is missing, which game files are found
  POST /api/extract    {"gameDir": "...", "ignoreVersion": false}: start the extraction
  GET  /api/progress   progress of the running (or last) extraction
  POST /api/cancel     stop the running extraction (it can be resumed later)
  GET  /api/settings   the saved settings (audio mode, game folder, weather city) and whether the runtime layer works
  POST /api/settings   {"audioMode": "extract" | "runtime", "gameDir": "...", "weatherCity": "..."}: change and save
                       them ("weatherCity": "" turns the weather off)
  GET  /api/weather    the weather in the saved city, which picks the DJs' weather lines (weather.py)

Audio modes (radio.config.json "audioMode"):
  extract   audio files are read from the library, where the extraction wrote them
  runtime   nothing is extracted: each audio file the player asks for is built in memory from the
            game's audio.rpf by the Rust runtime layer (runtime/, through audio_runtime.py),
            byte-identical to the extracted file, and kept in a small cache

Where requests are served from:
  /app/...   the built player (web/ in the exe, build/web from source)
  /content/... the shipped content only (the player merges its by-ear song titles with the game's own)
  anything else: the library (extracted audio, stations.json, logos), then the shipped content
             (station names, podcast list, rules, logo index)

Only listens on 127.0.0.1. Started by main.py.
"""
import collections
import io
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
import audio_runtime
import library
import weather

LOCAL_HOSTS = {'localhost', '127.0.0.1', '[::1]', '::1'}
LIBRARY = paths.DEFAULT_LIBRARY   # set by serve()


_config_cache = {'key': None, 'cfg': {}}


def load_config():
    """radio.config.json as a dict (a copy: change it and save_config it). Re-read only when the file changes."""
    try:
        st = os.stat(paths.CONFIG)
        key = (st.st_mtime_ns, st.st_size)
    except OSError:
        return {}
    if _config_cache['key'] != key:
        try:
            with open(paths.CONFIG, encoding='utf-8') as f:
                cfg = json.load(f)
        except (OSError, ValueError):
            cfg = {}
        _config_cache.update(key=key, cfg=cfg if isinstance(cfg, dict) else {})
    return dict(_config_cache['cfg'])


def save_config(cfg):
    try:
        with open(paths.CONFIG, 'w', encoding='utf-8') as f:
            json.dump(cfg, f, indent=2)
    except OSError as e:   # e.g. the exe sits in a read-only folder; the setting just isn't remembered
        sys.stderr.write(f'Could not save {paths.CONFIG}: {e}\n')
    _config_cache['key'] = None


def audio_mode(cfg=None):
    mode = (cfg if cfg is not None else load_config()).get('audioMode')
    return mode if mode in library.AUDIO_MODES else 'extract'


def settings_snapshot():
    cfg = load_config()
    lib = audio_runtime.load()
    return {
        'audioMode': audio_mode(cfg),
        'modeChosen': cfg.get('audioMode') in library.AUDIO_MODES,
        'gameDir': cfg.get('gameDir', ''),
        'libraryDir': LIBRARY,
        'runtime': {'available': lib is not None, 'version': audio_runtime.version(),
                    'error': None if lib else audio_runtime.load_error()},
        'weatherCity': cfg.get('weatherCity', ''),
        'weatherPlace': cfg.get('weatherPlace'),
    }


_tags_cache = {'key': None, 'tagged': False}


def weather_lines_tagged():
    """Whether the library's stations.json tags the DJ lines about the weather and the time of day (older versions
    didn't)."""
    p = os.path.join(LIBRARY, 'stations.json')
    try:
        key = (p, os.stat(p).st_mtime_ns)
    except OSError:
        return False
    if key != _tags_cache['key']:
        manifest = library.load(p, {})
        lines = [c for st in manifest.get('stations', []) for c in st.get('clips', {}).get('dj_general', [])]
        tagged = any(c.get('weather') for c in lines) and any(c.get('tod') for c in lines)
        _tags_cache.update(key=key, tagged=tagged)
    return _tags_cache['tagged']


def weather_snapshot():
    """What /api/weather answers: the saved place and its weather now, or why there is none."""
    place = load_config().get('weatherPlace')
    out = {'place': place, 'weather': None, 'error': None, 'linesTagged': weather_lines_tagged()}
    if place:
        try:
            out['weather'] = weather.current(place)
        except weather.WeatherError as e:
            out['error'] = {'code': 'weather_unavailable', 'message': str(e)}
    return out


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
        self.mode = None

    def running(self):
        with self.lock:
            return self.state == 'running'

    def snapshot(self):
        with self.lock:
            return {'state': self.state, 'progress': self.progress, 'error': self.error,
                    'log': list(self.log)[-20:], 'gameDir': self.game_dir, 'mode': self.mode,
                    'startedAt': self.started, 'finishedAt': self.finished}

    def start(self, game_dir, ignore_version, mode='extract'):
        with self.lock:
            if self.state == 'running':
                return False
            cmd = paths.worker_command('--game', game_dir, '--library', LIBRARY, '--content', paths.CONTENT,
                                       '--mode', mode, '--json', '--parent-pid', str(os.getpid()))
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
            self.started, self.finished, self.game_dir, self.mode = time.time(), None, game_dir, mode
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
        lib = None
        if code == 0:   # radio_extract finished: is everything the player needs there now?
            lib = library.check_library(LIBRARY, paths.CONTENT, self.mode, self.game_dir)
        with self.lock:
            if self.state == 'cancelled':
                pass
            elif code == 0 and lib['complete']:
                self.state = 'done'
            elif code == 0:
                self.state = 'failed'
                self.error = library.incomplete_error(lib)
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


class RuntimeAudio:
    """Audio files built from audio.rpf on request (runtime mode), with a cache of recent ones.

    The index maps every audio path in stations.json to its "src", and every podcast episode file to
    the srcs of its parts. It's rebuilt when stations.json or podcasts.json change. The cache matters
    for podcasts and mixes, which the player streams with many small Range requests.
    """
    CACHE_BYTES = 384 << 20

    def __init__(self):
        self.lock = threading.Lock()
        self.archive = None          # (game dir, audio_runtime.Archive)
        self.index, self.index_key = {}, None
        self.cache, self.cache_bytes = collections.OrderedDict(), 0
        self.building = {}           # path -> lock, so two requests for one file build it once

    def reset(self):
        """Forget everything (the mode or the game folder changed)."""
        with self.lock:
            self.archive = None
            self.index, self.index_key = {}, None
            self.cache.clear()
            self.cache_bytes = 0

    def _lookup(self, rel):
        stations = os.path.join(LIBRARY, 'stations.json')
        podcasts = library.content_file(LIBRARY, paths.CONTENT, 'podcasts.json')
        try:
            key = tuple((p, os.stat(p).st_mtime_ns) for p in (stations, podcasts))
        except OSError:
            return None
        with self.lock:
            if key != self.index_key:
                manifest = library.load(stations, {})
                index = library.runtime_sources(manifest)
                for show in library.load(podcasts, {}).get('shows', []):
                    for ep in show['episodes']:
                        segs = ep.get('segments') or []
                        if ep.get('file') and segs and all(s in index for s in segs):
                            index[ep['file']] = [index[s] for s in segs]
                self.index, self.index_key = index, key
            return self.index.get(rel)

    def _archive(self, game_dir):
        with self.lock:
            if self.archive and self.archive[0] == game_dir:
                return self.archive[1]
        problem = library.runtime_problem(LIBRARY, game_dir)
        if problem:
            raise audio_runtime.RuntimeError_(problem['message'])
        arc = audio_runtime.Archive(os.path.join(game_dir, 'audio.rpf'))
        with self.lock:
            self.archive = (game_dir, arc)
        return arc

    def get(self, rel, game_dir):
        """The bytes of library file rel, or None if it isn't an audio file the index knows."""
        src = self._lookup(rel)
        if src is None:
            return None
        with self.lock:
            if rel in self.cache:
                self.cache.move_to_end(rel)
                return self.cache[rel]
            building = self.building.setdefault(rel, threading.Lock())
        with building:
            with self.lock:
                if rel in self.cache:
                    return self.cache[rel]
            arc = self._archive(game_dir)
            data = arc.render_joined(src) if isinstance(src, list) else arc.render(src)
            with self.lock:
                self.building.pop(rel, None)
                if len(data) <= self.CACHE_BYTES // 2:
                    self.cache[rel] = data
                    self.cache_bytes += len(data)
                    while self.cache_bytes > self.CACHE_BYTES:
                        _, old = self.cache.popitem(last=False)
                        self.cache_bytes -= len(old)
            return data


RUNTIME = RuntimeAudio()


def url_parts(url_path):
    """The parts of a URL path, or None if it's malformed or tries to leave its folder."""
    p = unquote(urlparse(url_path).path)
    if '\\' in p or '\0' in p:
        return None
    parts = [x for x in posixpath.normpath('/' + p).split('/') if x]
    if any(x in ('.', '..') or ':' in x for x in parts):
        return None
    return parts


def library_rel(url_path):
    """A URL in the library ("stations/x/songs/y.opus"), or None for the player, the API or a bad path."""
    parts = url_parts(url_path)
    if not parts or parts[0] in ('app', 'api'):
        return None
    return '/'.join(parts)


def resolve(url_path):
    """URL path -> file on disk, or None. Never leaves the folder it belongs to."""
    parts = url_parts(url_path)
    if parts is None:
        return None
    if parts[:1] == ['app']:
        bases, parts = [paths.WEB], parts[1:]
    elif parts[:1] == ['content']:   # the shipped files only, even where the library has its own copy
        bases, parts = [paths.CONTENT], parts[1:]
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
        # Browsers ask for some files on their own (the favicon, and /.well-known/... such as Chrome
        # DevTools' com.chrome.devtools.json); a 404 for those isn't worth a line.
        if str(code).isdigit() and int(code) >= 400 and not self.path.startswith(('/favicon', '/.well-known/')):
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
        if path == '/api/settings':
            return self._json(settings_snapshot())
        if path == '/api/weather':
            return self._json(weather_snapshot())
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
        if path == '/api/settings':
            return self._settings()
        return self._json({'error': 'not found'}, 404)

    def _status(self):
        self._json(status())

    def _settings(self):
        body = self._body()
        if body is None:
            return self._json({'error': {'code': 'bad_request', 'message': 'Expected a JSON object.'}}, 400)
        cfg = load_config()
        new = dict(cfg)
        if 'audioMode' in body:
            if body['audioMode'] not in library.AUDIO_MODES:
                return self._json({'error': {'code': 'bad_request', 'message': 'Unknown audio mode.'}}, 400)
            new['audioMode'] = body['audioMode']
        if 'gameDir' in body:
            game_dir = str(body.get('gameDir') or '').strip().strip('"')
            new['gameDir'] = os.path.abspath(os.path.expanduser(game_dir)) if game_dir else ''
        if 'weatherCity' in body:
            city = ' '.join(str(body.get('weatherCity') or '').split())
            if not city:
                new.pop('weatherCity', None)
                new.pop('weatherPlace', None)
            elif city != cfg.get('weatherCity') or not cfg.get('weatherPlace'):
                try:
                    place = weather.find_place(city)
                except weather.WeatherError as e:
                    return self._json({'error': {'code': 'weather_unavailable', 'message': str(e)}}, 502)
                if not place:
                    return self._json({'error': {'code': 'city_not_found',
                                                 'message': f'No place called "{city}" was found. Check the spelling, '
                                                            'or try a nearby larger city.'}}, 400)
                new['weatherCity'], new['weatherPlace'] = city, place
        # The weather city can change while the extraction runs; the audio mode and the game folder can't.
        core_changed = any(new.get(k) != cfg.get(k) for k in ('audioMode', 'gameDir'))
        if new != cfg:
            if core_changed and JOB.running():
                return self._json({'error': {'code': 'busy', 'message': 'Settings can\'t change while the '
                                                                        'extraction is running.'}}, 409)
            if new.get('audioMode') == 'runtime' and cfg.get('audioMode') != 'runtime' and not audio_runtime.load():
                return self._json({'error': {'code': 'runtime_unavailable', 'message': audio_runtime.load_error()}}, 400)
            save_config(new)
            if core_changed:
                RUNTIME.reset()
        self._json({'settings': settings_snapshot(), 'status': status()})

    def _extract(self):
        body = self._body()
        if body is None:
            return self._json({'error': {'code': 'bad_request', 'message': 'Expected a JSON object.'}}, 400)
        game_dir = str(body.get('gameDir') or load_config().get('gameDir') or '').strip().strip('"')
        if not game_dir:
            return self._json({'error': {'code': 'game_dir_missing',
                                         'message': 'Enter the folder where the game is installed.'}}, 400)
        game_dir = os.path.abspath(os.path.expanduser(game_dir))
        game = library.check_game(game_dir)
        cfg = load_config()
        if body.get('audioMode') in library.AUDIO_MODES and not JOB.running():
            cfg['audioMode'] = body['audioMode']
        mode = audio_mode(cfg)
        if mode == 'runtime' and not audio_runtime.load():
            return self._json({'error': {'code': 'runtime_unavailable', 'message': audio_runtime.load_error()}}, 400)
        cfg['gameDir'] = game_dir
        save_config(cfg)
        RUNTIME.reset()   # the job may rescan audio.rpf and rewrite the manifests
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
        if not JOB.start(game_dir, bool(body.get('ignoreVersion')), mode):
            return self._json({'error': {'code': 'busy', 'message': 'An extraction is already running.'},
                               'job': JOB.snapshot()}, 409)
        return self._json({'job': JOB.snapshot()}, 202)

    # ---- static files, with byte ranges so the player can seek in podcasts ----
    def send_head(self):
        self._range_left = None
        if audio_mode() == 'runtime':
            rel = library_rel(self.path)
            if rel is not None:
                try:
                    data = RUNTIME.get(rel, load_config().get('gameDir', ''))
                except audio_runtime.RuntimeError_ as e:
                    sys.stderr.write(f'{rel}: {e}\n')
                    self.send_error(503, 'The audio could not be read from the game files', str(e))
                    return None
                if data is not None:
                    return self._send_ranged(io.BytesIO(data), len(data), 'audio/ogg')
        rng = self.headers.get('Range')
        path = self.translate_path(self.path)
        if not rng or not rng.startswith('bytes=') or ',' in rng or not os.path.isfile(path):
            return super().send_head()
        try:
            f = open(path, 'rb')
        except OSError:
            self.send_error(404)
            return None
        return self._send_ranged(f, os.fstat(f.fileno()).st_size, self.guess_type(path))

    def _send_ranged(self, f, size, ctype):
        """Answer with f (size bytes): the part the Range header asks for (206), else all of it (200)."""
        rng = self.headers.get('Range') or ''
        start = end = None
        if rng.startswith('bytes=') and ',' not in rng:
            a, _, b = rng[6:].partition('-')
            try:
                if a:
                    start, end = int(a), (int(b) if b else size - 1)
                else:
                    start, end = max(0, size - int(b)), size - 1
            except ValueError:
                start = end = None
        if start is None:
            self.send_response(200)
            self.send_header('Content-Type', ctype)
            self.send_header('Content-Length', str(size))
            if 'Range' in self.headers:
                self.send_header('Accept-Ranges', 'bytes')
            self.end_headers()
            return f
        end = min(end, size - 1)
        if start > end or start >= size:
            f.close()
            self.send_response(416)
            self.send_header('Content-Range', f'bytes */{size}')
            self.end_headers()
            return None
        self.send_response(206)
        self.send_header('Content-Type', ctype)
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
        # The player's page names its hashed bundles, and the data files (stations.json, radio_rules.json, ...) change
        # when the player is updated or the library set up again: always check them, so new ones are picked up at once.
        path = urlparse(self.path).path
        if path in ('/app/', '/app/index.html') or path.endswith('.json'):
            self.send_header('Cache-Control', 'no-cache')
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

    def handle_error(self, request, client_address):
        # The browser drops an audio request halfway whenever the listener switches station or seeks:
        # that's normal, not an error worth a traceback.
        if isinstance(sys.exc_info()[1], ConnectionError):
            return
        super().handle_error(request, client_address)


def make_server(port, library_dir):
    """Bind the server (raises OSError if the port is taken)."""
    global LIBRARY
    LIBRARY = os.path.abspath(library_dir)
    os.makedirs(LIBRARY, exist_ok=True)
    httpd = Server(('127.0.0.1', port), Handler)
    httpd.daemon_threads = True
    return httpd


def library_status():
    cfg = load_config()
    return library.check_library(LIBRARY, paths.CONTENT, audio_mode(cfg), cfg.get('gameDir', ''))


def status():
    """What /api/status answers: what's there for the current audio mode, and the game check if something isn't."""
    cfg = load_config()
    game_dir = cfg.get('gameDir', '')
    lib = library_status()
    out = {'library': lib, 'libraryDir': LIBRARY, 'gameDir': game_dir, 'game': None, 'job': JOB.snapshot(),
           'settings': settings_snapshot()}
    # Only look for the game when something is missing.
    if not lib['complete']:
        out['game'] = library.check_game(game_dir) if game_dir else None
    return out
