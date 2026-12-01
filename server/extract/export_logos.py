"""Export radio station logos from data/ttdb/ui/ttdb_ui.ttpf into radio/logos/.

The texture indices were found by eye from contact sheets made with ttdb_textures.py (texture names
are hashed). They are specific to this build of the pack.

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
    'st_113d74000': 6411,  # AfroBank FM
    'st_11cea9000': 8953,  # Back Country Radio
    'st_1238d0000': 1017,  # Circoloco Records Radio
    'st_13b66d000': 443,   # Cocoteo FM
    'st_142c16000': 1612,  # Dirty South Classics
    'st_160805000': 7353,  # Emotion 98.3
    'st_16d431000': 2225,  # Flash FM
    'st_18184a000': 1542,  # Gloriana Blues Radio
    'st_18a5f8000': 464,   # The Sniper of La Perle (Kodak Black cover; found by matching a screenshot)
    'st_19296d000': 9751,  # Honey FM
    'st_1ac875000': 8512,  # Kaleidoscope FM
    'st_1b3219000': 7046,  # Leonida Jazz Radio
    'st_1dec2e000': 539,   # Radio La Ola
    'st_1eb2fe000': 7543,  # Radio On-U
    'st_1f8e04000': 448,   # Stockyard FM
    'st_202996000': 5722,  # Symphony FM
    'st_20bc8f000': 6233,  # The Chamber 106.6
    'st_218379000': 706,   # The Wipe
    'st_222587000': 274,   # V-Rock
    'st_235918000': 8277,  # Vice City Rap Radio
    'st_24b045000': 7349,  # Vice City FM
    'st_25fd5b000': 1053,  # WKTT Talk Radio
    'st_26c415000': 2426,  # Worldwide FM
    'st_1d154c000': 9243,  # Drunk Kings (N.O.R.E. & DJ EFN)
}

# Podcast covers, keyed by show id in podcasts.json. Shows not listed get a generated tile.
PODCASTS = {
    'drunk-kings': 9243,
    'final-act': 1409,
    'safe-trap': 5504,
    'fuck-marry-murder': 2411,
    'vice-city-history': 8031,  # "Vice City True Stories"; matched by theme, not confirmed
}

# Station or show logos with no matching station folder yet.
EXTRA = {
    'bodega_the_dj': 9093,
    'early_af': 3511,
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
