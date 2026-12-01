"""Read streamed (flags 0xff25) RPF9-era AWC containers carved from audio.rpf; codec 0x0b = Opus."""
import struct, sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import awc, oggopus


def read_container(f, off):
    f.seek(off); b = f.read(4096)
    n, doff = struct.unpack_from('<II', b, 8)
    if doff + 4096 > len(b):
        f.seek(off); b = f.read(doff + 4096)
    h = awc.parse_header(b, 0)
    h['off'] = off
    s0 = h['streams'][0]
    ck = {t: (o, z) for t, o, z in s0['chunks']}
    fo, fz = ck[0x48]
    bc, bs, nch = struct.unpack_from('<III', b, fo)
    chans = []
    for i in range(nch):
        cid, samp, hr, sr, codec, rnd, lp = struct.unpack_from('<IIHHBBH', b, fo + 12 + 16 * i)
        chans.append(dict(id=cid, samples=samp, rate=sr, codec=codec, headroom=hr))
    h.update(bc=bc, bs=bs, chans=chans, data=ck[0x55], ck=ck, raw=b)
    return h


def channel_packets(f, h):
    """Yield list of Opus packets per channel (all blocks concatenated)."""
    nch = len(h['chans'])
    out = [[] for _ in range(nch)]
    dstart, dsize = h['data']
    for blk in range(h['bc']):
        boff = h['off'] + dstart + blk * h['bs']
        f.seek(boff); B = f.read(min(h['bs'], dsize - blk * h['bs']))
        ents = []
        for c in range(nch):
            st, ne, skip, samp = struct.unpack_from('<iiii', B, c * 0x18)
            ents.append((ne, skip, samp))
        hdr = nch * 0x18 + 4 * sum(e[0] for e in ents)
        hdr = (hdr + 0x7ff) & ~0x7ff
        pos = hdr
        for c, (ne, skip, samp) in enumerate(ents):
            end = pos + ne * 0x800
            p = pos
            while p < end - 2:
                L = struct.unpack_from('<H', B, p)[0]
                if L == 0:
                    p = (p // 0x800 + 1) * 0x800  # page padding
                    continue
                out[c].append(B[p + 2:p + 2 + L])
                p += 2 + L
            pos = end
    return out


def write_ogg(path, packets_list, total_samples=None):
    """packets_list: per-channel packet lists. One list of stereo-coded packets -> stereo family 0.
    Several mono lists -> family 1 multistream (uncoupled)."""
    nch = len(packets_list)
    with open(path, 'wb') as fh:
        if nch == 1:
            stereo = any(p[0] & 4 for p in packets_list[0])
            w = oggopus.OggOpusWriter(fh, 2 if stereo else 1, 1, 1 if stereo else 0, [], 0)
        else:
            w = oggopus.OggOpusWriter(fh, nch, nch, 0, list(range(nch)), 1)
        n = min(len(p) for p in packets_list)
        for i in range(n):
            pk = [packets_list[c][i] for c in range(nch)]
            data = b''.join(oggopus.self_delimit(x) for x in pk[:-1]) + pk[-1]
            w.add(data, oggopus.frame_samples(pk[0]))
        w.close(total_samples)
