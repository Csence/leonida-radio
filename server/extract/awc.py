import struct
def parse_header(m, p, layout_extra=True):
    """Parse an RPF9-era AWC header at offset p. Returns dict or None."""
    magic, ver, flags, n, doff = struct.unpack_from('<4sHHII', m, p)
    if magic != b'ADAT' or ver != 1 or not (0 < n < 50000): return None
    o = p + 16
    total_size = None
    if flags & 0x40:
        total_size = struct.unpack_from('<I', m, o)[0]; o += 4
    idx = None
    if flags & 1:
        idx = struct.unpack_from('<%dH' % n, m, o); o += 2*n
    extra = None; hashes = None
    if flags & 0x20 and layout_extra:
        extra = struct.unpack_from('<I', m, o)[0]; o += 4
        hashes = struct.unpack_from('<%dI' % n, m, o); o += 4*n
    raw = struct.unpack_from('<%dI' % n, m, o); o += 4*n
    streams = []
    total = sum(r >> 29 for r in raw)
    chunks = struct.unpack_from('<%dQ' % total, m, o); o += 8*total
    ci = 0
    for i, r in enumerate(raw):
        cnt = r >> 29; cl = []
        for c in chunks[ci:ci+cnt]:
            cl.append((c >> 56, c & 0xfffffff, (c >> 28) & 0xfffffff))  # tag, off, size
        ci += cnt
        streams.append({'id': r & 0x1fffffff, 'hash32': hashes[i] if hashes else None, 'chunks': cl})
    end = max((off+sz for s in streams for (t,off,sz) in s['chunks']), default=0)
    return {'off': p, 'flags': flags, 'n': n, 'doff': doff, 'hdr_end': o-p, 'extra': extra, 'streams': streams, 'end': end}
