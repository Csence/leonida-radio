"""Export radio station logos from data/ttdb/ui/ttdb_ui.ttpf into radio/logos/.

The texture indices were found by eye from contact sheets made with ttdb_textures.py, or by matching
a screenshot with research/tools/find_logo.py (texture names are hashed). They are positions in the
pack's ETPF index and are specific to this build of the pack. Most logos are in zlib chunks; The
Vault's is BCPack BC7, decoded by bcpack.py.

Writes logos/<slug>.png for every station matched below, logos/podcasts/<show id>.png for podcast
covers, logos/extra/<name>.png for station logos not yet matched to an extracted station, and
logos/logos.json (slug, or "podcast:<show id>" -> file) for the player.

  python -I server\\extract\\export_logos.py <game>\\data\\ttdb\\ui\\ttdb_ui.ttpf .
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python -I leaves the script dir off the path
from ttdb_textures import Pack  # noqa: E402

STATIONS = {
    'st_113d74000': 6586,  # AfroBank FM
    'st_11cea9000': 9128,  # Back Country Radio
    'st_1238d0000': 1192,  # Circoloco Records Radio
    'st_13b66d000': 618,   # Cocoteo FM
    'st_142c16000': 1787,  # Dirty South Classics
    'st_150349000': 4381,  # The Vault (BCPack BC7; found by matching a screenshot)
    'st_160805000': 7528,  # Emotion 98.3
    'st_16d431000': 2400,  # Flash FM
    'st_18184a000': 1717,  # Gloriana Blues Radio
    'st_18a5f8000': 639,   # The Sniper of La Perle (Kodak Black cover; found by matching a screenshot)
    'st_19296d000': 9926,  # Honey FM
    'st_1ac875000': 8687,  # Kaleidoscope FM
    'st_1b3219000': 7221,  # Leonida Jazz Radio
    'st_1dec2e000': 714,   # Radio La Ola
    'st_1eb2fe000': 7718,  # Radio On-U
    'st_1f8e04000': 623,   # Stockyard FM
    'st_202996000': 5897,  # Symphony FM
    'st_20bc8f000': 6408,  # The Chamber 106.6
    'st_218379000': 881,   # The Wipe
    'st_222587000': 449,   # V-Rock
    'st_235918000': 8452,  # Vice City Rap Radio
    'st_24b045000': 7524,  # Vice City FM
    'st_25fd5b000': 1228,  # WKTT Talk Radio
    'st_26c415000': 2601,  # Worldwide FM
    'st_1d154c000': 9418,  # Drunk Kings (N.O.R.E. & DJ EFN)
}

# Podcast covers, keyed by show id in podcasts.json. Shows not listed get a generated tile.
PODCASTS = {
    'drunk-kings': 9418,
    'final-act': 1584,
    'safe-trap': 5679,
    'fuck-marry-murder': 2586,
    'vice-city-history': 8206,  # "Vice City True Stories"; matched by theme, not confirmed
}

# Station or show logos with no matching station folder yet.
EXTRA = {
    'bodega_the_dj': 9268,
    'early_af': 3686,
}


def main(pack_path, root, progress=None, write_index=True):
    pack = Pack(pack_path)
    out = os.path.join(root, 'logos')
    os.makedirs(os.path.join(out, 'extra'), exist_ok=True)
    index = {}
    os.makedirs(os.path.join(out, 'podcasts'), exist_ok=True)
    total = len(STATIONS) + len(PODCASTS) + len(EXTRA)
    done = 0
    for name, group, sub in [(STATIONS, 'stations', ''), (PODCASTS, 'podcasts', 'podcasts'), (EXTRA, 'extra', 'extra')]:
        for key, ti in name.items():
            done += 1
            if progress:
                progress(done / total, f'{done} of {total} logos')
            im = pack.image(pack.textures[ti])
            if im is None:
                print('not decodable:', key, ti)
                continue
            rel = '/'.join(filter(None, ['logos', sub, key + '.png']))
            im.save(os.path.join(root, *rel.split('/')))
            if group == 'stations':
                index[key] = rel
            elif group == 'podcasts':
                index['podcast:' + key] = rel
            print(rel, f'(texture {ti}, {im.width}x{im.height})')
    if write_index:
        with open(os.path.join(out, 'logos.json'), 'w', encoding='utf8', newline='\n') as f:
            json.dump(index, f, indent=2)
            f.write('\n')
    print(len(index), 'logos exported')
    return index


if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2])
