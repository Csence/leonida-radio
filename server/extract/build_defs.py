"""Group catalogued AWC containers into stations using the nested RPF9 archive boundaries.

Each radio station in audio.rpf is its own nested archive: streamed songs (with trackid + dj markers),
short streamed clips, and one Opus speech bank of DJ lines.  Small archives that follow a station are
add-on packs (extra songs + their DJ lines) and are merged into it.  Talk-format archives (long segments
sharing a few trackids, no dj markers) become 'talk' stations that play their segments in order.

DJ line names are joaat hashes; recovered so far: dj_intro_NN, dj_outro_NN, dj_to_news_NN.

Usage: python -I build_defs.py <catalog2.json> <nested_rpf.json> <out defs.json>
"""
import sys, os, json, bisect
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from catalog import joaat

AD_ARCHIVE = 0x1effae000      # 215 stereo 25-70 s clips with no songs: shared advert pool
NAMES = {}
for base in ['dj_intro', 'dj_outro', 'dj_to_news']:
    for k in range(100):
        NAMES[joaat(f'{base}_{k:02d}') & 0x1fffffff] = base
CLIP_KEYS = ['dj_intro', 'dj_outro', 'dj_to_news', 'dj_general', 'dj_solo', 'ident', 'station_ad']

# Archives that start a station of their own even though they look like an add-on (small, no DJ, right
# after another station). Radio On-U (no DJ, 16 songs) sits right after Radio La Ola: its two archives
# (11 + 5 songs, track IDs 22xx and 41xx) were being merged into La Ola, whose own archive holds exactly
# La Ola's 25 credited songs.
OWN_STATION = {0x1eb2fe000}   # Radio On-U; the 5-song archive 0x1eeb58000 after it joins it

# Long single-track archives that are a whole station rather than a long-form mix. The Vault is a hidden
# station that plays one continuous 84-minute house mix (track ID 3201); its credited songs (XTC,
# Simulation, My Computer, Personal, Different Side, Baby...) are heard in it in credits order.
MIX_STATION = {0x150349000}   # The Vault

# Streams with no track ID (or in the long-form pile) that belong to a station. Each was identified by
# ear (research/tools transcripts); the evidence is noted. Offsets are container offsets in audio.rpf.
EXTRA_SONGS = {
    0x271631000: 'st_26c415000',  # Worldwide FM: an 8-min song in its own archive
    0x1ed4cc000: 'st_1eb2fe000',  # Radio On-U: two reggae tracks in its own archive, just over clip length
    0x1ed83b000: 'st_1eb2fe000',
    0x1d6f0c000: 'st_1d154c000',  # Fuck, Marry, Murder episode 14001 (opens with the show's intro)
    0x1d908a000: 'st_1d154c000',  # Fuck, Marry, Murder episode 14004
}
EXTRA_CLIPS = {
    0x164cf1000: ('st_160805000', 'dj_solo'),  # Emotion 98.3: Doug Van Dyke reads listener letters
    0x165b06000: ('st_160805000', 'dj_solo'),
}
# Long mixes and DJ sets a station plays at scheduled times, in play order. Each part is one stream.
MIXES = {
    'st_26c415000': [  # "You listen to Vice City's Worldwide FM, I'm Gilles Peterson"
        dict(title='Gilles Peterson mix', parts=[0x264d72000])],
    'st_1eb2fe000': [  # "...a reggae mix, that's our perfect recipe here on Radio On-U"
        dict(title='Radio On-U reggae mix', parts=[0x1e81b1000])],
    'st_18a5f8000': [  # "I'm in this ... with Michael Brun, we in a mix"; track ID 2409 is in the station's 24xx range
        dict(title='Michael Brun mix', parts=[0x187ed1000])],
    'st_235918000': [
        # DJ Stevie J live set ("...we invite Stevie... easy, Stevie"); VCRR's idents name him its DJ.
        # Four parts in one archive: set, crowd, set, set.
        dict(title='DJ Stevie J live set', parts=[0x132fbb000, 0x1364c0000, 0x136b58000, 0x13a763000]),
        # Bodega the DJ: 100-min mix of his credited songs (Rake It Up, Outside, GASS...) plus his
        # "Ooh, bodega!" drops. Not named on air; credited next to DJ Stevie J, so placed on VCRR.
        dict(title='Bodega the DJ mix', parts=[0x1327ce000, 0x132a38000, 0x12c3ac000]),
    ],
}
MIX_OFFS = {o for v in MIXES.values() for m in v for o in m['parts']}


def has_dj(c):
    return any(m[0] == 'dj' for m in c['markers'])


def main(cat_path, nested_path, out_path, cat=None):
    nested = sorted(json.load(open(nested_path)))
    cat = sorted(cat if cat is not None else json.load(open(cat_path)), key=lambda c: c['off'])
    offs = [c['off'] for c in cat]
    offs_set = set(offs)

    def arch(i):
        a = nested[i][0]; b = nested[i + 1][0] if i + 1 < len(nested) else 1 << 42
        return cat[bisect.bisect_left(offs, a):bisect.bisect_left(offs, b)]

    ads = [[c['off'], None] for i, n in enumerate(nested) if n[0] == AD_ARCHIVE
           for c in arch(i) if c['kind'] == 'stream']

    infos = []
    for i in range(len(nested)):
        A = arch(i)
        songs = [c for c in A if c['kind'] == 'stream' and c.get('trackid') is not None]
        if not songs:
            continue
        clips = {k: [] for k in CLIP_KEYS}
        for c in A:
            if c['kind'] == 'bank':
                for si, s in enumerate(c['streams']):
                    if s['dur'] < 0.8 or s['prof'].get('stereo'):
                        continue
                    clips[NAMES.get(s['id'], 'dj_general')].append([c['off'], si])
            elif c.get('trackid') is None:
                if not c['prof']['stereo']:
                    clips['dj_solo'].append([c['off'], None])
                elif c['dur'] < 25:
                    clips['ident'].append([c['off'], None])
                elif c['dur'] < 200:
                    clips['station_ad'].append([c['off'], None])
        tids = {int(s['trackid']) for s in songs}
        marked = sum(1 for s in songs if has_dj(s))
        talk = marked == 0 and (len(tids) <= 3 and len(songs) >= 6 or min(tids) >= 10000)
        longform = marked == 0 and not talk and all(s['dur'] > 1200 for s in songs)
        infos.append(dict(i=i, off=nested[i][0], songs=songs, clips=clips, tids=tids, marked=marked,
                          talk=talk, longform=longform))

    stations, talk_shows, longform, seen, deferred = [], [], [], set(), []
    for info in infos:
        songs = []
        for s in info['songs']:
            key = (int(s['trackid']), round(s['dur']))
            if key in seen:      # identical track stored twice (e.g. two copies of a long mix)
                print('  duplicate skipped:', hex(s['off']), key)
                continue
            seen.add(key); songs.append(s)
        if not songs:
            continue
        if info['longform'] and info['off'] in MIX_STATION:
            stations.append(dict(slug=f"st_{info['off']:x}", archive=hex(info['off']), mode='music',
                                 songs=[s['off'] for s in songs], clips=info['clips'], _last=info['i'],
                                 _prefixes={t // 100 for t in info['tids']}))
            continue
        if info['longform']:
            longform += [s for s in songs if s['off'] not in MIX_OFFS]; continue
        if info['talk'] and min(info['tids']) >= 10000:
            talk_shows.append((info, songs)); continue
        small = (not info['talk'] and not info['clips']['ident'] and not info['clips']['dj_solo'] and len(songs) <= 20
                 and info['off'] not in OWN_STATION)
        prev = stations[-1] if stations and stations[-1]['mode'] == 'music' else None
        if small and not (prev and info['i'] - prev['_last'] <= 3) and len(songs) <= 5 and not any(info['clips'].values()):
            deferred.append((info, songs)); continue   # tiny add-on far from its station: place by track ID later
        if small and prev is not None and info['i'] - prev['_last'] <= 3:
            prev['_prefixes'] |= {t // 100 for t in info['tids']}
            prev['songs'] += [s['off'] for s in songs]
            for k, v in info['clips'].items():
                prev['clips'][k] += v
            prev['archive'] += ',' + hex(info['off']); prev['_last'] = info['i']
            continue
        mode = 'talk' if info['talk'] else 'music'
        stations.append(dict(slug=f"st_{info['off']:x}", archive=hex(info['off']), mode=mode,
                             songs=[s['off'] for s in songs], clips=info['clips'], _last=info['i'],
                             _prefixes={t // 100 for t in info['tids']}))
    for info, songs in deferred:
        # attach to the one music station whose track IDs share the same hundreds prefix
        pref = {t // 100 for t in info['tids']}
        cands = [s for s in stations if s['mode'] == 'music' and pref & s['_prefixes']]
        if len(cands) == 1:
            cands[0]['songs'] += [s['off'] for s in songs]; cands[0]['archive'] += ',' + hex(info['off'])
        else:
            stations.append(dict(slug=f"st_{info['off']:x}", archive=hex(info['off']), mode='music',
                                 songs=[s['off'] for s in songs], clips=info['clips'], _last=info['i'],
                                 _prefixes=pref))
    if talk_shows:
        st = dict(slug=f"st_{talk_shows[0][0]['off']:x}", archive=','.join(hex(t[0]['off']) for t in talk_shows),
                  mode='talk', songs=[s['off'] for _, ss in talk_shows for s in ss], clips={k: [] for k in CLIP_KEYS})
        for t, _ in talk_shows:
            for k, v in t['clips'].items():
                st['clips'][k] += v
        stations.append(st)
    if longform:
        stations.append(dict(slug='st_longform', archive='various', mode='talk',
                             songs=[s['off'] for s in longform], clips={k: [] for k in CLIP_KEYS}))
    by_slug = {s['slug']: s for s in stations}
    for off, slug in EXTRA_SONGS.items():
        if slug in by_slug and off in offs_set:
            by_slug[slug]['songs'].append(off)
    for off, (slug, kind) in EXTRA_CLIPS.items():
        if slug in by_slug and off in offs_set:
            by_slug[slug]['clips'][kind].append([off, None])
    for slug, mixes in MIXES.items():
        if slug in by_slug:
            by_slug[slug]['mixes'] = [dict(title=m['title'], parts=[o for o in m['parts'] if o in offs_set])
                                      for m in mixes]
    stations = [s for s in stations if s['songs'] or s.get('mixes')]   # an emptied long-form pile goes away
    m = t = 0
    for s in stations:
        s.pop('_last', None); s.pop('_prefixes', None)
        if s['slug'] == 'st_longform':
            s['name'] = 'Long-form mixes'
        elif s['mode'] == 'talk':
            t += 1; s['name'] = f'Talk {t:02d}'
        else:
            m += 1; s['name'] = f'Station {m:02d}'
    json.dump(dict(shared=dict(ad=ads), stations=stations), open(out_path, 'w'), indent=1)
    total = 0
    for s in stations:
        total += len(s['songs'])
        print(f"{s['name']:16s} {s['slug']:14s} {s['mode']:5s} {len(s['songs']):3d} songs",
              {k: len(v) for k, v in s['clips'].items() if v})
    print('songs placed', total, '| shared ads', len(ads))


if __name__ == '__main__':
    main(*sys.argv[1:4])
