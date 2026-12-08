"""Check the runtime audio layer against an extracted library: every file it builds from audio.rpf
must be byte-identical to the file the extraction wrote.

radio_extract writes its audio files with the same Rust code, so a library it made matches by
construction. This check is for libraries made by an older version (the Python extraction), and for
changes to the audio code: run it against a library extracted before the change.

Usage (after `cargo build --release` in runtime/):
  python -I runtime/check_against_library.py <game folder> <library> [--every N] [--kind songs|clips|mixes|shared|podcasts]

--every N checks every Nth file of each kind (default: all of them). Exit code 0 when everything matches.
A library written by a version before the layered-mix fix holds The Vault's mix with two layers in
the two ears (Ogg mapping family 1); those files are reported separately, since re-extracting
rewrites them to what the runtime layer builds.
"""
import argparse
import json
import os
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), 'server'))
import audio_runtime  # noqa: E402


def family(data):
    i = data.find(b'OpusHead')
    return data[i + 18] if i >= 0 and len(data) > i + 18 else None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('game')
    ap.add_argument('library')
    ap.add_argument('--every', type=int, default=1)
    ap.add_argument('--kind', action='append')
    a = ap.parse_args()

    arc = audio_runtime.Archive(os.path.join(a.game, 'audio.rpf'))
    print('runtime layer', audio_runtime.version())
    man = json.load(open(os.path.join(a.library, 'stations.json'), encoding='utf-8'))
    groups = {'songs': [], 'clips': [], 'mixes': [], 'shared': []}
    for st in man['stations']:
        groups['songs'] += [(s['file'], s['src']) for s in st['songs']]
        for clips in st['clips'].values():
            groups['clips'] += [(c['file'], c['src']) for c in clips]
        for mx in st.get('mixes', []):
            groups['mixes'] += [(p['file'], p['src']) for p in mx['parts']]
    for clips in man.get('shared', {}).values():
        groups['shared'] += [(c['file'], c['src']) for c in clips]

    by_file = {f: s for g in groups.values() for f, s in g}
    pods = json.load(open(os.path.join(a.library, 'podcasts.json'), encoding='utf-8'))
    groups['podcasts'] = [(ep['file'], [by_file[s] for s in ep['segments']])
                          for show in pods['shows'] for ep in show['episodes'] if ep.get('file')]

    bad = old_layered = checked = 0
    nbytes = 0
    t0 = time.time()
    for kind, items in groups.items():
        if a.kind and kind not in a.kind:
            continue
        items = items[::a.every]
        k_bad = 0
        for rel, src in items:
            path = os.path.join(a.library, *rel.split('/'))
            if not os.path.isfile(path):
                print('  not extracted, skipped:', rel)
                continue
            want = open(path, 'rb').read()
            got = arc.render_joined(src) if kind == 'podcasts' else arc.render(src)
            checked += 1
            nbytes += len(got)
            if got == want:
                continue
            if family(want) == 1 and family(got) == 0:
                old_layered += 1
                print('  old layered export (re-extracting rewrites it):', rel)
                continue
            k_bad += 1
            print(f'  MISMATCH {rel} ({src}): {len(got)} bytes built, {len(want)} extracted')
        bad += k_bad
        print(f'{kind}: {len(items)} checked, {k_bad} different', flush=True)
    dt = time.time() - t0
    print(f'\n{checked} files, {nbytes / 1e9:.2f} GB built in {dt:.0f} s; {bad} different, {old_layered} old layered exports')
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
