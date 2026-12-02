"""Read the radio text table out of data.rpf: song title and artist for every track ID.

The game's text tables are PRD0 resources stored as zlib pages (a 2-byte zlib header, at any offset).
The radio table is two pages: a 64 KB hash map, then a pool of NUL-separated UTF-8 strings.

  hash map page   'PRD0' (stored as '0DRP') at 0x10; from 0x60, groups of 16 control bytes
                  (0x80 = empty slot, else the low 7 bits of the key) and 16 entries of 16 bytes:
                  u32 key, u32 0, u64 value. Value low byte 1: the string is number value >> 24
                  in the pool. Other low bytes (4) point elsewhere and aren't used here.
  keys            joaat('<track id>S') = song title, joaat('<track id>A') = artist.

The table is repeated once per language. The first copy is English, and that's the one read.

  python -I parse_titles.py <game>\\data.rpf <out.json>
"""
import json
import mmap
import os
import re
import struct
import sys
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python -I leaves the script dir off the path
from catalog import joaat  # noqa: E402

TITLES_OFFSET = 0x1C1C010   # the English radio table's hash-map page in data.rpf (this build)
MAX_TRACK_ID = 99999
MIN_TITLES = 500            # a table with fewer titled track IDs isn't the radio table


def inflate(buf, pos, limit=1 << 20):
    """Inflate one zlib stream at pos. Returns (data, end position) or (None, pos)."""
    d = zlib.decompressobj()
    try:
        out = d.decompress(buf[pos:pos + limit])
    except zlib.error:
        return None, pos
    if not d.eof:
        return None, pos
    return out, pos + min(limit, len(buf) - pos) - len(d.unused_data)


def parse(keypage, pool):
    """Hash-map page + string pool -> {key hash: string}."""
    if keypage[0x10:0x14] != b'0DRP':
        return {}
    strings = pool.split(b'\0')
    table = {}
    k = 0x60
    while k + 272 <= len(keypage):
        ctrl = keypage[k:k + 16]
        if any(c > 0x80 for c in ctrl):
            break
        for j, c in enumerate(ctrl):
            if c == 0x80:
                continue
            key, _, v0, v1 = struct.unpack_from('<IIII', keypage, k + 16 + 16 * j)
            value = v1 << 32 | v0
            n = value >> 24
            if value & 0xFF == 1 and n < len(strings):
                table[key] = strings[n].decode('utf-8', 'replace')
        k += 272
    return table


def titles(table):
    """{key hash: string} -> {'<track id>': {'title', 'artist'}} for every track ID with a title."""
    out = {}
    for tid in range(1, MAX_TRACK_ID + 1):
        t = table.get(joaat(f'{tid}S'))
        if t:
            out[str(tid)] = {'title': t, 'artist': table.get(joaat(f'{tid}A'), '')}
    return out


def table_at(buf, pos):
    """The titles of the table whose hash-map page starts at pos (its string pool is the next page)."""
    keypage, end = inflate(buf, pos)
    if not keypage or keypage[0x10:0x14] != b'0DRP':
        return {}
    pool, _ = inflate(buf, (end + 15) & ~15)
    if pool is None:
        return {}
    return titles(parse(keypage, pool))


def find_titles(data_rpf, progress=None):
    """Song titles from data.rpf: at the known offset, else the first page that holds the radio table."""
    with open(data_rpf, 'rb') as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as buf:
        found = table_at(buf, TITLES_OFFSET)
        if len(found) >= MIN_TITLES:
            return found
        # Different build: try every zlib stream that inflates to a PRD0 hash-map page.
        size = len(buf)
        for m in re.finditer(rb'\x78[\x01\x5e\x9c\xda]', buf):
            pos = m.start()
            if progress and pos % (4 << 20) < 64:
                progress(pos / size, f'searching data.rpf, {pos / 1e6:.0f} of {size / 1e6:.0f} MB')
            d = zlib.decompressobj()
            try:
                head = d.decompress(buf[pos:pos + 4096], 0x20)
            except zlib.error:
                continue
            if head[0x10:0x14] == b'0DRP':
                found = table_at(buf, pos)
                if len(found) >= MIN_TITLES:
                    return found
    return {}


def main(data_rpf, out_path):
    found = find_titles(data_rpf)
    with open(out_path, 'w', encoding='utf-8', newline='\n') as f:
        json.dump(found, f, indent=1, ensure_ascii=False)
        f.write('\n')
    print(len(found), 'track titles')


if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2])
