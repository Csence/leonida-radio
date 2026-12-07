"""What the server checks about the game folder and the library. The extraction itself is the Rust
program radio_extract (runtime/extract); this is the part the server needs while it runs.

  check_game(dir)                       which game files are there, and whether they're the supported build
  check_library(root, content, mode)    is everything the player needs extracted? (and what's missing)
  runtime_problem(root, game_dir)       why audio can't be played from the game files right now, or None
  runtime_sources(manifest)             every audio file in stations.json -> where it is in audio.rpf
"""
import json
import os

# The three game files the extraction reads, with their sizes in the build this was made for.
# Archive offsets, texture numbers and the station keys in the JSON files all belong to that build.
# radio_extract has the same list (GAME_FILES in runtime/extract/src/main.rs).
GAME_FILES = [
    {'path': 'audio.rpf', 'size': 28543454672,
     'what': 'Radio audio: songs, DJ lines, idents, adverts, news and talk shows'},
    {'path': 'data.rpf', 'size': 481544304,
     'what': 'Game credits and text: each station\'s song list and hosts, and the song titles'},
    {'path': 'data/ttdb/ui/ttdb_ui.ttpf', 'size': 845115648,
     'what': 'UI textures: station logos and podcast covers'},
]

# How the player gets the audio (radio.config.json "audioMode"):
#   extract  copy it out of the game into the library (plays without the game files)
#   runtime  build each file from audio.rpf when it's played (the game has to stay installed)
AUDIO_MODES = ('extract', 'runtime')

# radio_extract's exit codes
EXIT_FAILED, EXIT_GAME_MISSING, EXIT_VERSION, EXIT_DISK = 1, 2, 3, 4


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


def load(path, default=None):
    """A JSON file, or default when it's missing or unreadable."""
    try:
        with open(path, encoding='utf-8') as f:
            return json.load(f)
    except (OSError, ValueError):
        return default


def content_file(library, content, *rel):
    """A hand-made file: the library's copy if the extraction wrote one (podcasts.json), else the shipped one."""
    p = os.path.join(library, *rel)
    return p if os.path.isfile(p) else os.path.join(content, *rel)


def fingerprint(game):
    """audio.rpf's size and modification time, as radio_extract records them in data/extract_state.json."""
    st = os.stat(os.path.join(game, 'audio.rpf'))
    return {'audio.rpf': [st.st_size, int(st.st_mtime)]}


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
    state = load(os.path.join(root, 'data', 'extract_state.json'), {}).get('source')
    if state is not None:
        same = state == fingerprint(game_dir)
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

    manifest = load(os.path.join(root, 'stations.json'))
    has_manifest = isinstance(manifest, dict) and 'stations' in manifest
    if not has_manifest:
        missing.append('stations.json')
    else:
        have = {s['slug'] for s in manifest['stations']}
        names = load(os.path.join(content, 'station_names.json'), {})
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

    pods = load(content_file(root, content, 'podcasts.json'), {})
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
    for rel in load(os.path.join(content, 'logos', 'logos.json'), {}).values():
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


def incomplete_error(lib):
    """The error the server reports when radio_extract finished but the library still lacks something."""
    if lib.get('problem'):
        return dict(lib['problem'])
    shown = ', '.join(lib['missing'][:5]) + (' ...' if lib['missingCount'] > 5 else '')
    return {'code': 'incomplete', 'message': f"The extraction finished, but {lib['missingCount']} things the player "
                                             f"needs are still missing: {shown}"}
