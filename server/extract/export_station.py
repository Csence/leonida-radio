"""Export stations from audio.rpf to Ogg Opus files + stations.json for the local player.

Usage: python -I export_station.py <audio.rpf> <catalog2.json> <defs.json> <out_dir> [slug ...]

Writes <out_dir>/stations/<slug>/... and <out_dir>/shared/ads/..., then (re)writes <out_dir>/stations.json
covering every station whose folder has been exported.  File paths in the manifest are relative to <out_dir>.
Files that already exist are skipped, so an interrupted export can be resumed.
"""
import sys, os, json
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import awcstream, oggopus
from catalog2 import bank_packets


def is_stereo(packets, sample=200):
    """True if the channel's Opus packets are stereo-coded (TOC stereo bit)."""
    return all(p[0] & 4 for p in packets[:sample])


def music_layer(h):
    """Of several channels that are each a full stereo stream (club mixes such as The Vault: music,
    crowd and ambience layers), the music one: the loudest, i.e. the lowest signed headroom."""
    signed = [c['headroom'] - 0x10000 if c['headroom'] >= 0x8000 else c['headroom'] for c in h['chans']]
    return signed.index(min(signed))


def opus_mapping_family(path):
    """The channel mapping family in an Ogg Opus file's OpusHead (0 = mono/stereo, 1 = several streams)."""
    with open(path, 'rb') as fh:
        head = fh.read(512)
    i = head.find(b'OpusHead')
    return head[i + 18] if i >= 0 and len(head) > i + 18 else None


def export_stream(f, off, path, nch=None):
    h = None
    if os.path.exists(path):
        if nch is not None and nch < 2:
            return   # one channel: nothing a layered export could have got wrong
        # Keep it, unless it's a layered container written by an older version, which put two stereo
        # layers in the two ears (mapping family 1); the fixed export is one stereo stream (family 0).
        if opus_mapping_family(path) != 1:
            return
        h = awcstream.read_container(f, off)
        if len(h['chans']) < 2:
            return
    h = h or awcstream.read_container(f, off)
    pk = awcstream.channel_packets(f, h)
    layered = len(pk) > 1 and all(is_stereo(p) for p in pk)
    if os.path.exists(path) and not layered:
        return   # a genuine two-channel stream: already right
    if layered:
        pk = [pk[music_layer(h)]]   # separate stereo layers: keep the music, not left = layer 0, right = layer 1
    awcstream.write_ogg(path + '.part', pk[:2])
    os.replace(path + '.part', path)


def export_bank_stream(f, off, data, path):
    if os.path.exists(path):
        return
    do, dz = data
    f.seek(off + do); B = f.read(dz)
    awcstream.write_ogg(path + '.part', [bank_packets(B)])
    os.replace(path + '.part', path)


def export_clips(f, cat, items, folder, prefix, out_dir, tick=None, write_audio=True):
    """write_audio=False only lists the clips (runtime mode: the server builds them from audio.rpf)."""
    if write_audio:
        os.makedirs(os.path.join(out_dir, folder), exist_ok=True)
    out = []
    for k, (off, si) in enumerate(items):
        c = cat[off]
        rel = f'{folder}/{prefix}_{k:03d}.opus'
        p = os.path.join(out_dir, rel)
        if si is None:
            if write_audio:
                export_stream(f, off, p, c.get('nch'))
            dur = c['dur']
        else:
            s = c['streams'][si]
            if write_audio:
                export_bank_stream(f, off, s['data'], p)
            dur = s['dur']
        out.append(dict(file=rel, dur=round(dur, 2), src=hex(off) + ('' if si is None else f':{si}')))
        if tick:
            tick(rel)
    return out


def main(rpf, cat_path, def_path, out_dir, *slugs, progress=None, cat=None, write_audio=True):
    """write_audio=False writes stations.json only (runtime mode: no audio files on disk)."""
    if cat is None:
        cat = {c['off']: c for c in json.load(open(cat_path))}
    defs = json.load(open(def_path))
    f = open(rpf, 'rb')
    man_path = os.path.join(out_dir, 'stations.json')
    manifest = json.load(open(man_path)) if os.path.exists(man_path) else {'stations': [], 'shared': {}}
    known = {d['slug'] for d in defs['stations']}
    done = {s['slug']: s for s in manifest['stations'] if s['slug'] in known}   # drop stations the grouping no longer has
    todo = [st for st in defs['stations'] if not slugs or st['slug'] in slugs]

    total = sum(len(st['songs']) + sum(len(v) for v in st['clips'].values())
                + sum(len(m['parts']) for m in st.get('mixes', [])) for st in todo)
    # Always walk the ad pool: files that exist are skipped, missing ones are written again.
    need_ads = not slugs or 'ad' not in manifest.get('shared', {})
    if need_ads:
        total += len(defs['shared']['ad'])
    count = [0]

    def tick(rel):
        count[0] += 1
        if progress and (count[0] % 10 == 0 or count[0] == total):
            progress(count[0] / max(1, total), f'{count[0]} of {total} files · {rel}')

    if need_ads:
        manifest.setdefault('shared', {})['ad'] = export_clips(f, cat, defs['shared']['ad'], 'shared/ads', 'ad', out_dir, tick,
                                                               write_audio)
        print('shared ads', len(manifest['shared']['ad']), flush=True)

    for st in todo:
        base = f"stations/{st['slug']}"
        if write_audio:
            os.makedirs(os.path.join(out_dir, base, 'songs'), exist_ok=True)
        songs = []
        for off in st['songs']:
            c = cat[off]
            tid = int(c['trackid']) if c.get('trackid') is not None else 0
            name = f"track_{tid}_{off:x}" if tid else f"stream_{off:x}"   # a few songs carry no track ID
            rel = f'{base}/songs/{name}.opus'
            if write_audio:
                export_stream(f, off, os.path.join(out_dir, rel), c.get('nch'))
            dj = {m[1]: m[2] / 48000 for m in c['markers'] if m[0] == 'dj'}
            energy = [[round(m[2] / 48000, 2), m[0]] for m in c['markers'] if m[0] in ('low', 'medium', 'high')]
            songs.append(dict(file=rel, trackid=tid, dur=c['dur'],
                              intro=[round(dj.get('intro_start', 0), 2), round(dj.get('intro_end', 0), 2)],
                              outro=[round(dj.get('outro_start', c['dur']), 2), round(dj.get('outro_end', c['dur']), 2)],
                              energy=energy, src=hex(off)))
            tick(rel)
        clips = {k: export_clips(f, cat, v, f'{base}/{k}', k, out_dir, tick, write_audio) for k, v in st['clips'].items()}
        # Long mixes and shows the station plays at scheduled times (see build_defs.MIXES)
        mixes = []
        for mx in st.get('mixes', []):
            parts = []
            for off in mx['parts']:
                c = cat[off]
                tid = int(c['trackid']) if c.get('trackid') is not None else 0
                rel = f"{base}/mixes/mix_{tid}_{off:x}.opus" if tid else f"{base}/mixes/mix_{off:x}.opus"
                if write_audio:
                    os.makedirs(os.path.join(out_dir, base, 'mixes'), exist_ok=True)
                    export_stream(f, off, os.path.join(out_dir, rel), c.get('nch'))
                parts.append(dict(file=rel, trackid=tid, dur=c['dur'], src=hex(off)))
                tick(rel)
            mixes.append(dict(title=mx['title'], dur=round(sum(p['dur'] for p in parts), 2), parts=parts))
        done[st['slug']] = dict(name=st['name'], slug=st['slug'], mode=st.get('mode', 'music'), archive=st['archive'], songs=songs, clips=clips)
        if mixes:
            done[st['slug']]['mixes'] = mixes
        order = {s['slug']: i for i, s in enumerate(defs['stations'])}
        manifest['stations'] = sorted(done.values(), key=lambda s: order.get(s['slug'], 999))
        json.dump(manifest, open(man_path + '.part', 'w'), indent=1)
        os.replace(man_path + '.part', man_path)
        print(st['slug'], len(songs), 'songs', {k: len(v) for k, v in clips.items()}, flush=True)


if __name__ == '__main__':
    main(*sys.argv[1:])
