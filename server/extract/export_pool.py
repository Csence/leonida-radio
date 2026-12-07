"""Export a shared clip pool (a nested archive of streamed clips) and add it to stations.json.

Usage: python -I server/extract/export_pool.py <audio.rpf> <archive offset hex> <end offset hex> <pool name> [out_dir]
Example (Weasel News, 130 bulletins): python -I server/extract/export_pool.py <game>\\audio.rpf 0x1c6261000 0x1d0f84000 news
Writes shared/<pool>/<pool>_NNN.opus and stations.json["shared"][<pool>].
"""
import sys, os, json
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from export_station import export_clips


def main(rpf, lo, hi, pool, out_dir='.', progress=None, cat_list=None, cat_path=None, write_audio=True):
    lo, hi = int(lo, 16), int(hi, 16)
    if cat_list is None:
        cat_list = json.load(open(cat_path or os.path.join(out_dir, 'data', 'catalog2.json')))
    cat = {c['off']: c for c in cat_list}
    items = [(c['off'], None) for c in sorted(cat_list, key=lambda c: c['off']) if lo <= c['off'] < hi and c['kind'] == 'stream']
    f = open(rpf, 'rb')
    count = [0]

    def tick(rel):
        count[0] += 1
        if progress:
            progress(count[0] / max(1, len(items)), f'{count[0]} of {len(items)} files · {rel}')

    clips = export_clips(f, cat, items, f'shared/{pool}', pool, out_dir, tick, write_audio)
    man_path = os.path.join(out_dir, 'stations.json')
    man = json.load(open(man_path))
    man.setdefault('shared', {})[pool] = clips
    json.dump(man, open(man_path + '.part', 'w'), indent=1)
    os.replace(man_path + '.part', man_path)
    print(pool, len(clips), 'clips', round(sum(c['dur'] for c in clips) / 60, 1), 'min')
    return clips


if __name__ == '__main__':
    main(*sys.argv[1:6])
