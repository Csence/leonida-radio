"""Extract everything the radio player needs from your own copy of the game, in one go.

Usage (from source; the exe takes the same arguments after --extract):
  python server/main.py --extract --game <game folder> [--library <folder>] [--mode extract|runtime] [--json] [--ignore-version]
  python server/main.py --extract --check                     report what's extracted, as JSON
  python server/main.py --extract --check-game <game folder>  report which game files are found

Reads three files from the game folder (see GAME_FILES) and writes into the library folder:
  stations/, shared/, podcasts/, logos/*.png, stations.json, podcasts.json, track_titles.json,
  data/credits_radio.json
plus cached scans in data/ so a re-run only redoes what's missing. The hand-made files that ship with
the player (station names, the podcast list, the logo index) are read from the content folder.

--mode runtime prepares the library for playing from the game files instead: the same scans,
stations.json, credits, titles, logos and podcast index, but no audio files. The server then builds
each audio file from audio.rpf when the player asks for it, through the Rust runtime layer
(audio_runtime.py), so about 5 GB less is written. The game folder has to stay where it is.

With --json every progress update is printed as one line: '@@' followed by a JSON object, which is
what the server reads to drive the player's progress bar. Other lines are plain log output.

Exit codes: 0 done, 1 failed, 2 game files not found, 3 different game version, 4 not enough disk space.
"""
import argparse
import json
import os
import shutil
import sys
import time
import traceback
import zlib

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)

# The three game files the extraction reads, with their sizes in the build this was made for.
# Archive offsets, texture numbers and the station keys in the JSON files all belong to that build.
GAME_FILES = [
    {'path': 'audio.rpf', 'size': 28543454672,
     'what': 'Radio audio: songs, DJ lines, idents, adverts, news and talk shows'},
    {'path': 'data.rpf', 'size': 481544304,
     'what': 'Game credits and text: each station\'s song list and hosts, and the song titles'},
    {'path': 'data/ttdb/ui/ttdb_ui.ttpf', 'size': 845115648,
     'what': 'UI textures: station logos and podcast covers'},
]
NEWS_POOL = ('0x1c6261000', '0x1d0f84000')   # Weasel News bulletins, a nested archive in audio.rpf
CREDITS_OFFSET = 0x987000                      # the credits file inside data.rpf (raw DEFLATE)
FULL_EXPORT_BYTES = 6 * 10**9                  # ~4.9 GB of audio + ~0.2 GB of scans, with margin
RESUME_BYTES = 1 * 10**9
RUNTIME_BYTES = 5 * 10**8                      # runtime mode: the scans, the manifests and the logos only

# How the player gets the audio (radio.config.json "audioMode"):
#   extract  copy it out of the game into the library (plays without the game files)
#   runtime  build each file from audio.rpf when it's played (the game has to stay installed)
AUDIO_MODES = ('extract', 'runtime')

EXIT_FAILED, EXIT_GAME_MISSING, EXIT_VERSION, EXIT_DISK = 1, 2, 3, 4


class ExtractError(Exception):
    def __init__(self, code, message, exit_code=EXIT_FAILED, details=None):
        super().__init__(message)
        self.code, self.exit_code, self.details = code, exit_code, details


# ---- checks ------------------------------------------------------------------------------------

def check_game(game_dir):
    """Which game files are in game_dir, and whether their sizes match the supported build."""
    files = []
    for g in GAME_FILES:
        p = os.path.join(game_dir or '', *g['path'].split('/'))
        found = bool(game_dir) and os.path.isfile(p)
        size = os.path.getsize(p) if found else None
        files.append({'path': g['path'], 'what': g['what'], 'found': found, 'size': size,
                      'expectedSize': g['size'], 'sizeOk': found and size == g['size']})
    return {
        'dir': game_dir or '',
        'dirExists': bool(game_dir) and os.path.isdir(game_dir),
        'files': files,
        'allFound': all(f['found'] for f in files),
        'versionOk': all(f['sizeOk'] for f in files),
    }


def _load(path, default=None):
    try:
        with open(path, encoding='utf-8') as f:
            return json.load(f)
    except (OSError, ValueError):
        return default


def content_file(library, content, *rel):
    """A hand-made file: the library's copy if the extraction wrote one (podcasts.json), else the shipped one."""
    p = os.path.join(library, *rel)
    return p if os.path.isfile(p) else os.path.join(content, *rel)


def runtime_problem(root, game_dir):
    """Why audio can't be played from the game files right now, as {'code', 'message'}, or None."""
    import audio_runtime
    if not audio_runtime.load():
        return {'code': 'runtime_unavailable', 'message': audio_runtime.load_error()}
    audio = os.path.join(game_dir or '', 'audio.rpf')
    if not game_dir or not os.path.isfile(audio):
        where = f' in {game_dir}' if game_dir else ''
        return {'code': 'game_missing',
                'message': f'Playing from the game files needs the game: audio.rpf was not found{where}.'}
    state = _load(os.path.join(root, 'data', 'extract_state.json'), {}).get('source')
    if state is not None:
        same = state == _fingerprint(game_dir)
    else:   # no record of what was scanned: accept only the supported build
        same = os.path.getsize(audio) == GAME_FILES[0]['size']
    if not same:
        return {'code': 'game_changed',
                'message': 'audio.rpf has changed since the radio was prepared (the game was updated or reinstalled). '
                           'Prepare it again so the player finds the audio in the new file.'}
    return None


def check_library(root, content, mode='extract', game_dir=None):
    """Is everything the player needs already extracted? Lists what's missing.

    Required: stations.json covering every station in station_names.json, every audio file it lists,
    the podcast episode files and data/credits_radio.json. Logos and track_titles.json are optional
    (the player draws a tile without a logo, and shows track numbers without titles), so they're
    reported when missing but don't make the library incomplete.

    In runtime mode the audio files aren't needed on disk. Instead the podcast index must be there,
    and the game's audio.rpf must be found and be the file the library was prepared from ("problem").
    """
    runtime = mode == 'runtime'
    missing, optional_missing, total = [], [], 0

    def need(rel, required=True):
        nonlocal total
        total += 1
        if not os.path.isfile(os.path.join(root, *rel.split('/'))):
            (missing if required else optional_missing).append(rel)

    manifest = _load(os.path.join(root, 'stations.json'))
    has_manifest = isinstance(manifest, dict) and 'stations' in manifest
    if not has_manifest:
        missing.append('stations.json')
    else:
        have = {s['slug'] for s in manifest['stations']}
        names = _load(os.path.join(content, 'station_names.json'), {})
        for slug in sorted(k for k in names if not k.startswith('_')):
            if slug not in have:
                missing.append(f'stations/{slug}/ (station not in stations.json)')
        for pool in ('ad', 'news'):
            if not manifest.get('shared', {}).get(pool):
                missing.append(f'shared/{pool} (pool not in stations.json)')
        for st in ([] if runtime else manifest['stations']):
            for s in st['songs']:
                need(s['file'])
            for clips in st['clips'].values():
                for c in clips:
                    need(c['file'])
            for mx in st.get('mixes', []):
                for p in mx['parts']:
                    need(p['file'])
        for clips in ([] if runtime else manifest.get('shared', {}).values()):
            for c in clips:
                need(c['file'])

    pods = _load(content_file(root, content, 'podcasts.json'), {})
    for show in pods.get('shows', []):
        for ep in show['episodes']:
            if runtime:
                total += 1
                if not (ep.get('file') and 'dur' in ep and 'chapters' in ep):
                    missing.append(f"podcasts/{show['id']}/{ep['id']} (episode not indexed)")
            else:
                need(ep.get('file') or f"podcasts/{show['id']}/{ep['id']}.opus")
    need('data/credits_radio.json')
    need('track_titles.json', required=False)
    for rel in _load(os.path.join(content, 'logos', 'logos.json'), {}).values():
        need(rel, required=False)

    problem = runtime_problem(root, game_dir) if runtime else None
    return {
        'mode': mode,
        'complete': not missing and not problem,
        'problem': problem,
        'hasManifest': has_manifest,
        'total': total,
        'missingCount': len(missing),
        'missing': missing[:25],
        'optionalMissing': optional_missing[:25],
    }


# ---- progress ----------------------------------------------------------------------------------

STEPS = [
    # key, label, weight (share of the run time, measured on a full run from a hard disk)
    ('check', 'Checking game files', 1),
    ('nested', 'Finding the station archives in audio.rpf', 20),
    ('awc', 'Finding audio containers in audio.rpf', 24),
    ('catalog', 'Reading every audio container', 30),
    ('defs', 'Grouping containers into stations', 1),
    ('stations', 'Exporting songs, DJ lines, idents and ads', 18),
    ('news', 'Exporting the news bulletins', 1),
    ('credits', 'Reading the station credits and song titles from data.rpf', 1),
    ('logos', 'Exporting station logos', 1),
    ('podcasts', 'Joining podcast episodes', 3),
]


# Runtime mode writes no audio, so these steps only index and take moments.
RUNTIME_STEPS = {
    'stations': ('Indexing songs, DJ lines, idents and ads', 1),
    'news': ('Indexing the news bulletins', 1),
    'podcasts': ('Indexing podcast episodes', 1),
}


def steps_for(mode):
    if mode != 'runtime':
        return STEPS
    return [(k, *RUNTIME_STEPS.get(k, (label, w))) for k, label, w in STEPS]


class Reporter:
    def __init__(self, as_json, mode='extract'):
        self.as_json = as_json
        self.steps = steps_for(mode)
        self.total = sum(w for _, _, w in self.steps)
        self.done_weight = 0
        self.index = -1
        self.last = self.last_print = 0.0
        self.t0 = time.time()

    def emit(self, obj):
        if self.as_json:
            sys.stdout.write('@@' + json.dumps(obj) + '\n')
            sys.stdout.flush()

    def start(self, i):
        if self.index >= 0:
            self.done_weight += self.steps[self.index][2]
        self.index = i
        key, label, _ = self.steps[i]
        if not self.as_json:
            print(f'\n[{i + 1}/{len(self.steps)}] {label}', flush=True)
        self.update(0, '', force=True)

    def update(self, frac, detail='', force=False):
        now = time.time()
        if not force and now - self.last < 0.25:
            return
        self.last = now
        key, label, w = self.steps[self.index]
        frac = max(0.0, min(1.0, frac))
        pct = (self.done_weight + w * frac) / self.total
        self.emit({'type': 'progress', 'step': key, 'stepIndex': self.index, 'stepCount': len(self.steps),
                   'label': label, 'stepPct': round(frac, 4), 'pct': round(pct, 4), 'detail': detail,
                   'elapsed': round(now - self.t0, 1)})
        if not self.as_json and detail and (force or now - self.last_print >= 2):
            self.last_print = now
            print(f'  {pct:6.1%}  {detail}', flush=True)

    def skip(self, why):
        self.update(1, why, force=True)


# ---- steps -------------------------------------------------------------------------------------

def _atomic(path, fn):
    """Run fn(tmp_path) and move the result into place, so a cancelled run never leaves a half-written cache."""
    tmp = path + '.part'
    fn(tmp)
    os.replace(tmp, path)


def _importable(module):
    import importlib.util
    return importlib.util.find_spec(module) is not None


def _fingerprint(game):
    p = os.path.join(game, 'audio.rpf')
    st = os.stat(p)
    return {'audio.rpf': [st.st_size, int(st.st_mtime)]}


def find_credits(data_rpf, progress=None):
    """Inflate the credits file out of data.rpf: at its known offset, else by scanning for it."""
    import parse_credits

    def inflate_at(f, pos, limit=64 << 20):
        f.seek(pos)
        d = zlib.decompressobj(-15)
        out = d.decompress(f.read(limit))
        return out if d.eof else None

    with open(data_rpf, 'rb') as f:
        try:
            raw = inflate_at(f, CREDITS_OFFSET)
        except zlib.error:
            raw = None
        if raw and b'RADIO HOSTS' in raw:
            return parse_credits.parse(raw)
        # Different build: walk the archive at 16-byte steps and try each position as a DEFLATE stream.
        size = os.path.getsize(data_rpf)
        f.seek(0)
        mv = memoryview(f.read())
        pos = (int.from_bytes(mv[4:8], 'little') if bytes(mv[:4]) == b'9FPR' else 0) & ~15
        while pos < size:
            if progress and pos % (4 << 20) < 16:
                progress(pos / size, f'searching data.rpf, {pos / 1e6:.0f} of {size / 1e6:.0f} MB')
            d = zlib.decompressobj(-15)
            try:
                head = d.decompress(mv[pos:pos + 4096], 1 << 16)
            except zlib.error:
                pos += 16
                continue
            if head.startswith(b'RBF0'):
                try:
                    raw = zlib.decompressobj(-15).decompress(mv[pos:pos + (64 << 20)])
                except zlib.error:
                    raw = b''
                if b'RADIO HOSTS' in raw and b'uiCreditsLineHeader2' in raw:
                    return parse_credits.parse(raw)
            pos += 16
    raise ExtractError('credits_not_found', 'The station credits were not found in data.rpf.')


def run(game, out, content, as_json=False, ignore_version=False, mode='extract'):
    runtime = mode == 'runtime'
    rep = Reporter(as_json, mode)
    data_dir = os.path.join(out, 'data')
    audio = os.path.join(game, 'audio.rpf')

    # 1. Python packages, game files, version and disk space
    rep.start(0)
    missing_pkgs = [name for mod, name in (('numpy', 'numpy'), ('PIL', 'Pillow')) if not _importable(mod)]
    if missing_pkgs:
        raise ExtractError('python_packages_missing',
                           f'The extraction needs these Python packages: {", ".join(missing_pkgs)}. Install them with '
                           '"pip install numpy Pillow", or use the built RadioPlayer.exe, which includes them.', EXIT_FAILED)
    if runtime:
        import audio_runtime
        if not audio_runtime.load():
            raise ExtractError('runtime_unavailable', audio_runtime.load_error())
    g = check_game(game)
    if not g['dirExists']:
        raise ExtractError('game_dir_not_found', f'The game folder was not found: {game}', EXIT_GAME_MISSING, g)
    if not g['allFound']:
        names = ', '.join(f['path'] for f in g['files'] if not f['found'])
        raise ExtractError('game_files_missing', f'Game files not found in {game}: {names}', EXIT_GAME_MISSING, g)
    if not g['versionOk'] and not ignore_version:
        names = ', '.join(f['path'] for f in g['files'] if not f['sizeOk'])
        raise ExtractError('version_mismatch',
                           f'These game files are from a different game version than the one this player supports: {names}. '
                           'Station names, logos and podcasts are matched to that version, so the result would be incomplete.',
                           EXIT_VERSION, g)
    os.makedirs(data_dir, exist_ok=True)
    free = shutil.disk_usage(out).free
    if runtime:
        need = RUNTIME_BYTES
    else:
        need = RESUME_BYTES if os.path.exists(os.path.join(out, 'stations.json')) else FULL_EXPORT_BYTES
    if free < need:
        raise ExtractError('disk_space', f'Not enough free disk space in {out}: {free / 1e9:.1f} GB free, '
                           f'about {need / 1e9:.0f} GB needed.', EXIT_DISK, {'free': free, 'needed': need})
    rep.update(1, 'All game files found', force=True)

    # Cached scans are reused only if audio.rpf is the same file they were made from.
    state_path = os.path.join(data_dir, 'extract_state.json')
    fp = _fingerprint(game)
    cache_ok = _load(state_path, {}).get('source') == fp
    paths = {k: os.path.join(data_dir, n) for k, n in
             [('nested', 'nested_rpf.json'), ('awc', 'awc_index.json'), ('catalog', 'catalog2.json'),
              ('defs', 'defs.json'), ('credits', 'credits_radio.json')]}

    def cached(key):
        return cache_ok and os.path.isfile(paths[key])

    # 2-4. scans of audio.rpf
    import scan_nested, scan_awc, catalog2
    for i, key, fn in [(1, 'nested', lambda tmp: scan_nested.main(audio, tmp, rep.update)),
                       (2, 'awc', lambda tmp: scan_awc.main(audio, tmp, rep.update)),
                       (3, 'catalog', lambda tmp: catalog2.main(audio, paths['awc'], tmp, rep.update))]:
        rep.start(i)
        if cached(key):
            rep.skip('Already scanned')
            continue
        # Everything after a rescan is rebuilt too: drop the later scans before recording the new source.
        for later in ('nested', 'awc', 'catalog')[i:]:
            if os.path.exists(paths[later]):
                os.remove(paths[later])
        cache_ok = False
        _atomic(paths[key], fn)
        with open(state_path, 'w') as f:   # so a cancelled run keeps the scans that finished
            json.dump({'source': fp}, f)

    # 5. stations
    rep.start(4)
    rep.update(0.1, 'Loading the catalog', force=True)
    cat_list = _load(paths['catalog'])
    if cat_list is None:
        raise ExtractError('catalog_unreadable', 'data/catalog2.json could not be read. Delete the data folder and try again.')
    if not any(c.get('kind') == 'stream' for c in cat_list):
        raise ExtractError('no_audio', 'No radio audio was found in audio.rpf. Check that it is the game\'s own audio.rpf.')
    import build_defs
    _atomic(paths['defs'], lambda tmp: build_defs.main(None, paths['nested'], tmp, cat=cat_list))
    rep.update(1, 'Stations grouped', force=True)

    # 6. audio export
    import export_station
    rep.start(5)
    cat = {c['off']: c for c in cat_list}
    export_station.main(audio, None, paths['defs'], out, progress=rep.update, cat=cat, write_audio=not runtime)

    # 7. news
    import export_pool
    rep.start(6)
    export_pool.main(audio, NEWS_POOL[0], NEWS_POOL[1], 'news', out, progress=rep.update, cat_list=cat_list,
                     write_audio=not runtime)
    del cat, cat_list

    # 8. credits and song titles
    rep.start(7)
    titles_path = os.path.join(out, 'track_titles.json')
    if os.path.isfile(paths['credits']) and os.path.isfile(titles_path):
        rep.skip('Already extracted')
    else:
        data_rpf = os.path.join(game, 'data.rpf')
        if not os.path.isfile(paths['credits']):
            credits = find_credits(data_rpf, rep.update)

            def write_credits(tmp):
                with open(tmp, 'w', encoding='utf-8') as f:
                    json.dump(credits, f, indent=1, ensure_ascii=False)
            _atomic(paths['credits'], write_credits)
            rep.update(0.5, f'{len(credits)} stations in the credits', force=True)
        if not os.path.isfile(titles_path):
            import parse_titles
            found = parse_titles.find_titles(data_rpf, rep.update)
            if found:
                def write_titles(tmp):
                    with open(tmp, 'w', encoding='utf-8', newline='\n') as f:
                        json.dump(found, f, indent=1, ensure_ascii=False)
                _atomic(titles_path, write_titles)
                rep.update(1, f'{len(found)} song titles', force=True)
            else:
                # Optional: without it the player shows track numbers (and the shipped by-ear titles).
                print('song titles not found in data.rpf')
                rep.update(1, 'Song titles not found', force=True)

    # 9. logos (content/logos/logos.json says which; only the images are written)
    rep.start(8)
    wanted = _load(os.path.join(content, 'logos', 'logos.json'), {})
    if wanted and all(os.path.isfile(os.path.join(out, *rel.split('/'))) for rel in wanted.values()):
        rep.skip('Already exported')
    else:
        import export_logos
        export_logos.main(os.path.join(game, 'data', 'ttdb', 'ui', 'ttdb_ui.ttpf'), out, rep.update, write_index=False)

    # 10. podcasts
    rep.start(9)
    import build_podcasts
    samples_of = None
    if runtime:
        # The episode files aren't written: count each part's samples from audio.rpf for the chapter times.
        import audio_runtime
        arc = audio_runtime.Archive(audio)
        src_of = runtime_sources(_load(os.path.join(out, 'stations.json'), {}))

        def samples_of(seg):
            if seg not in src_of:
                raise ExtractError('podcast_segment_unknown', f'A podcast part is not in stations.json: {seg}')
            return arc.samples(src_of[seg])
    build_podcasts.main(out, content_file(out, content, 'podcasts.json'), rep.update,
                        cfg_out=os.path.join(out, 'podcasts.json'), samples_of=samples_of)

    lib = check_library(out, content, mode, game)
    rep.done_weight = rep.total
    rep.emit({'type': 'done', 'pct': 1, 'elapsed': round(time.time() - rep.t0, 1), 'library': lib})
    if not as_json:
        print(f"\nDone in {(time.time() - rep.t0) / 60:.1f} min. "
              + ('Everything the player needs is there.' if lib['complete'] else f"Still missing: {lib['missing']}"))
    return lib


def runtime_sources(manifest):
    """Every audio file stations.json lists -> where its audio is in audio.rpf (its "src")."""
    out = {}
    for st in manifest.get('stations', []):
        for s in st['songs']:
            out[s['file']] = s['src']
        for clips in st['clips'].values():
            for c in clips:
                out[c['file']] = c['src']
        for mx in st.get('mixes', []):
            for p in mx['parts']:
                out[p['file']] = p['src']
    for clips in manifest.get('shared', {}).values():
        for c in clips:
            out[c['file']] = c['src']
    return out


def _exit_when_process_ends(pid):
    """Stop at once when the server process ends (the player's window was closed).

    Waits on the process handle rather than reading a pipe from the server: on Windows, a thread
    blocked reading a pipe makes DLL loading in other threads hang (numpy's import did).
    """
    import threading
    if os.name == 'nt':
        import ctypes
        from ctypes import wintypes
        k32 = ctypes.WinDLL('kernel32', use_last_error=True)
        k32.OpenProcess.restype = wintypes.HANDLE
        k32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        k32.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
        handle = k32.OpenProcess(0x00100000, False, pid)   # SYNCHRONIZE
        if not handle:
            return

        def wait():
            k32.WaitForSingleObject(handle, 0xFFFFFFFF)     # INFINITE
            os._exit(130)
    else:
        def wait():
            while os.getppid() == pid:
                time.sleep(2)
            os._exit(130)
    threading.Thread(target=wait, daemon=True).start()


def main(argv=None, library=None, content=None, mode='extract', game=None):
    """Command line of the extraction. library, content, mode and game are the defaults (server/main.py passes the
    saved settings)."""
    try:   # piped output defaults to the ANSI code page and block buffering; progress needs neither
        sys.stdout.reconfigure(encoding='utf-8', errors='replace', line_buffering=True)
        sys.stderr.reconfigure(encoding='utf-8', errors='replace')
    except (AttributeError, ValueError):
        pass
    ap = argparse.ArgumentParser(prog='extract', description=__doc__.split('\n')[0])
    ap.add_argument('--game', default=game, help='the game folder (holds audio.rpf, data.rpf and data/ttdb)')
    ap.add_argument('--library', default=library, help='the folder to extract into')
    ap.add_argument('--content', default=content, help="the folder with the player's own JSON files")
    ap.add_argument('--json', action='store_true', help='print progress as @@{json} lines')
    ap.add_argument('--ignore-version', action='store_true', help='extract even if the game files are a different version')
    ap.add_argument('--mode', choices=AUDIO_MODES, default=mode if mode in AUDIO_MODES else 'extract',
                    help='extract: write the audio files; runtime: prepare for playing from the game files')
    ap.add_argument('--check', action='store_true', help='print what is extracted, as JSON, and exit')
    ap.add_argument('--check-game', metavar='DIR', help='print which game files are in DIR, as JSON, and exit')
    ap.add_argument('--parent-pid', type=int, help=argparse.SUPPRESS)
    a = ap.parse_args(argv)
    if a.check_game:
        print(json.dumps(check_game(os.path.abspath(a.check_game)), indent=1))
        return 0
    if not a.library or not a.content:
        ap.error('--library and --content are required')
    out, content = os.path.abspath(a.library), os.path.abspath(a.content)
    if a.check:
        print(json.dumps(check_library(out, content, a.mode, os.path.abspath(a.game) if a.game else None), indent=1))
        return 0
    if not a.game:
        ap.error('--game is required: the folder that holds audio.rpf')
    if a.parent_pid:
        _exit_when_process_ends(a.parent_pid)
    try:
        lib = run(os.path.abspath(a.game), out, content, a.json, a.ignore_version, a.mode)
        return 0 if lib['complete'] else EXIT_FAILED
    except ExtractError as e:
        if a.json:
            sys.stdout.write('@@' + json.dumps({'type': 'error', 'code': e.code, 'message': str(e), 'details': e.details}) + '\n')
        else:
            print('\nERROR:', e, file=sys.stderr)
        return e.exit_code
    except Exception as e:  # noqa: BLE001 - report anything else as a failed run
        tb = traceback.format_exc()
        if a.json:
            sys.stdout.write(tb)
            sys.stdout.write('@@' + json.dumps({'type': 'error', 'code': 'failed', 'message': f'{type(e).__name__}: {e}'}) + '\n')
        else:
            print(tb, file=sys.stderr)
        return EXIT_FAILED


if __name__ == '__main__':
    sys.exit(main())
