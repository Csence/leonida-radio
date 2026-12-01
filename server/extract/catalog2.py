"""Full catalog of every AWC container (streamed + banked) in offset order, with an Opus mode profile.

Opus TOC config 0-11 = SILK, 12-15 = hybrid (speech-leaning), 16-31 = CELT (music-leaning)."""
import sys, os, json, struct
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import awc, awcstream
from catalog import markers


def toc_profile(packets):
    silk = hyb = celt = st = 0
    for p in packets:
        cfg = p[0] >> 3
        if cfg < 12: silk += 1
        elif cfg < 16: hyb += 1
        else: celt += 1
        st += bool(p[0] & 4)
    n = max(1, len(packets))
    return dict(silk=round(silk / n, 3), hyb=round(hyb / n, 3), celt=round(celt / n, 3), stereo=st > n // 2)


def bank_packets(buf):
    out, p = [], 0
    while p < len(buf) - 2:
        L = struct.unpack_from('<H', buf, p)[0]
        if L == 0:
            p = (p // 0x800 + 1) * 0x800; continue
        out.append(buf[p + 2:p + 2 + L]); p += 2 + L
    return out


def main(rpf, idx_path, out_path, progress=None):
    idx = json.load(open(idx_path))
    f = open(rpf, 'rb'); res = []
    for k, e in enumerate(idx):
        off = e[0]
        f.seek(off); b = f.read(4096)
        n, doff = struct.unpack_from('<II', b, 8)
        if doff + 4096 > len(b):
            f.seek(off); b = f.read(doff + 4096)
        try:
            h = awc.parse_header(b, 0)
        except Exception as ex:
            res.append(dict(off=off, kind='bad', err=str(ex))); continue
        if h is None:
            continue
        if e[2] == 0xff25 or (h['streams'][0]['id'] == 0 and any(c[0] == 0x48 for c in h['streams'][0]['chunks'])):
            h = awcstream.read_container(f, off)
            c = h['chans']
            pk = awcstream.channel_packets(f, h) if h['data'][1] < 6_000_000 else None
            if pk is None:  # long: sample first block only
                dstart = h['off'] + h['data'][0]
                f.seek(dstart); B = f.read(min(h['bs'], h['data'][1]))
                ne = struct.unpack_from('<i', B, 4)[0]
                hdr = (len(c) * 0x18 + 4 * sum(struct.unpack_from('<i', B, i * 0x18 + 4)[0] for i in range(len(c))) + 0x7ff) & ~0x7ff
                pk = [bank_packets(B[hdr:hdr + ne * 0x800])]
            prof = toc_profile(pk[0])
            samples = c[0]['samples'] // (2 if prof['stereo'] else 1)
            mk = markers(f, h)
            res.append(dict(off=off, kind='stream', nch=len(c), dur=round(samples / c[0]['rate'], 2),
                            ids=[s['id'] for s in h['streams'][1:]], prof=prof,
                            trackid=next((m[3] for m in mk if m[0] == 'trackid'), None), markers=mk,
                            end=off + h['data'][0] + h['data'][1]))
        else:
            streams = []
            end = off + h['end']
            f.seek(off); B = f.read(h['end'])
            for si, s in enumerate(h['streams']):
                ck = {t: (o, z) for t, o, z in s['chunks']}
                if 0x76 not in ck or 0x55 not in ck:
                    continue
                fo = ck[0x76][0]
                samp = struct.unpack_from('<I', B, fo)[0]
                rate = struct.unpack_from('<H', B, fo + 8)[0]
                codec = B[fo + 0x1c]
                do, dz = ck[0x55]
                prof = toc_profile(bank_packets(B[do:do + dz])) if si < 24 else None
                if prof is None:
                    p0 = B[do + 2] if dz > 2 else 0
                    prof = dict(stereo=bool(p0 & 4))
                if prof['stereo']: samp //= 2
                streams.append(dict(id=s['id'], dur=round(samp / max(rate, 1), 3), codec=codec, prof=prof,
                                    data=[do, dz]))
            res.append(dict(off=off, kind='bank', flags=h['flags'], n=len(streams), end=end, streams=streams))
        if k % 500 == 0:
            print(k, len(res), flush=True)
        if progress and k % 50 == 0:
            progress(k / len(idx), f'{k} of {len(idx)} containers')
    json.dump(res, open(out_path, 'w'))
    print('done', len(res))


if __name__ == '__main__':
    main(*sys.argv[1:4])
