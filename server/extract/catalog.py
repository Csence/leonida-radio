"""Catalog all streamed AWC containers: stereo/mono, true duration, markers decoded."""
import sys, os, json, struct
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import awcstream

def joaat(s):
    h = 0
    for c in s.lower().encode():
        h = (h + c) & 0xffffffff; h = (h + (h << 10)) & 0xffffffff; h ^= h >> 6
    h = (h + (h << 3)) & 0xffffffff; h ^= h >> 11; h = (h + (h << 15)) & 0xffffffff
    return h

NAMES = {joaat(w): w for w in ['trackid', 'dj', 'beat', 'rockout', 'tempo', 'intro', 'outro', 'start', 'end',
         'intro_start', 'intro_end', 'outro_start', 'outro_end', 'high', 'low', 'medium', 'region']}

def markers(f, h):
    out = []
    for s in h['streams'][1:]:
        for t, o, z in s['chunks']:
            if t != 0xbd: continue
            f.seek(h['off'] + o); b = f.read(z)
            for i in range(0, z - 15, 16):
                nm, val, pos, _ = struct.unpack_from('<IIIf', b, i)
                fval = struct.unpack('<f', struct.pack('<I', val))[0]
                out.append([NAMES.get(nm, hex(nm)), NAMES.get(val, val), pos, fval])
    return out

def main(rpf, idx_path, out_path):
    idx = json.load(open(idx_path))
    f = open(rpf, 'rb'); res = []
    for e in idx:
        if e[2] != 0xff25: continue
        h = awcstream.read_container(f, e[0])
        c = h['chans']
        # first packet TOC of channel 0
        dstart = h['off'] + h['data'][0]
        f.seek(dstart); B = f.read(0x1000)
        nch = len(c)
        ents = [struct.unpack_from('<i', B, i * 0x18 + 4)[0] for i in range(nch)]
        hdr = (nch * 0x18 + 4 * sum(ents) + 0x7ff) & ~0x7ff
        f.seek(dstart + hdr); P = f.read(4)
        toc = P[2]
        stereo = bool(toc & 4)
        samples = c[0]['samples'] // (2 if stereo else 1)
        names = [s['id'] for s in h['streams'][1:]]
        mk = markers(f, h)
        tid = next((m[3] for m in mk if m[0] == 'trackid'), None)
        res.append(dict(off=e[0], nch=nch, stereo=stereo, toc=toc, dur=round(samples / c[0]['rate'], 2),
                        ids=names, trackid=tid, markers=mk, size=h['data'][1]))
    json.dump(res, open(out_path, 'w'))
    print(len(res), 'containers;', sum(1 for r in res if r['trackid'] is not None), 'with trackid')

if __name__ == '__main__':
    main(*sys.argv[1:4])
