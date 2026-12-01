"""Find every AWC container ('ADAT' header) in audio.rpf.

Usage: python -I scan_awc.py <audio.rpf> <out awc_index.json>
Each row: [offset, stream count, flags, data offset, end, {chunk tag: count}].
"""
import mmap, struct, sys, json, collections


def main(path, out, progress=None):
    f = open(path, 'rb'); m = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
    size = len(m)
    res = []; pos = 0; align = collections.Counter(); next_report = 0
    while True:
        p = m.find(b'ADAT', pos)
        if progress and (p < 0 or p >= next_report):
            done = size if p < 0 else p
            progress(done / size, f'{done / 1e9:.1f} of {size / 1e9:.1f} GB, {len(res)} containers')
            next_report = done + (256 << 20)
        if p < 0: break
        pos = p + 4
        ver, flags, n, doff = struct.unpack_from('<HHII', m, p+4)
        if ver != 1 or n == 0 or n > 100000: continue
        align[p & 0xfff] += 1
        o = p + 16
        if flags & 1: o += 2*n  # chunk index table (u16 per stream)
        try:
            ids = struct.unpack_from('<%dI' % n, m, o); o += 4*n
            total_chunks = sum(i >> 29 for i in ids)
            chunks = struct.unpack_from('<%dQ' % total_chunks, m, o)
        except struct.error:  # a false 'ADAT' hit near the end of the file
            continue
        end = 0; tags = collections.Counter()
        for c in chunks:
            tag = c >> 56; size_ = (c >> 28) & 0xfffffff; off = c & 0xfffffff
            tags[tag] += 1; end = max(end, off + size_)
        res.append([p, n, flags, doff, end, {hex(k): v for k, v in tags.items()}])
    json.dump(res, open(out, 'w'))
    print(len(res), 'awc; alignment', align.most_common(5))
    return res


if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2])
