"""Read textures out of a TTDB texture pack (data/ttdb/*/*.ttpf, magic RDS5).

Layout, as worked out from ttdb_ui.ttpf:

  0x00  'RDS5'
  0x04  u32 chunk count N
  0x08  u32 total unpacked size
  0x18  N x 8-byte chunk entries:
          u32 a: bits 0-23  packed offset / 256
                 bits 24-29 codec: 0x20 = zlib; 0x04 / 0x1c / 0x10 = other (not handled; likely BCPack)
          u32 b: bits 0-17  unpacked offset / 16 KB
  0x18000  16-byte texture descriptors, until the first one that doesn't parse:
          u32 w0: bits 0-13 width-1, bits 14-27 height-1
          u32 w1: format (low 12 bits: 0x238/0x239 = BC1, 0x268/0x269 = BC3, 0x310/0x311/0x319 = BC7)
          u32 w2: bits 2-19 unpacked offset / 16 KB (as a 4 KB page number); bits 0-1 unknown
          u32 w3: 0

Texture data is unpacked as one address space. Single mip level. BCn blocks are stored in 4 KB tiles
(block-index bits, LSB first: y y x x y x y x for 16-byte blocks, x y y x x y x y x for 8-byte
blocks), and the tiles are laid out row-major.

Usage:
  python -I ttdb_textures.py <pack.ttpf> sheet <outdir> [--min 256]   contact sheets of every decodable texture
  python -I ttdb_textures.py <pack.ttpf> dump <outdir> <index> [...]  write chosen textures as PNG
"""
import bisect
import io
import os
import struct
import sys
import zlib

import numpy as np
from PIL import Image, ImageDraw

BC1 = {0x238, 0x239}
BC7 = {0x310, 0x311, 0x319}
BC3 = {0x268, 0x269}
DXGI = {'BC1': 71, 'BC3': 77, 'BC7': 98}


def _bits(pattern, n):
    """Block index -> (x, y) for a bit pattern like 'yyxxyxyxxxyy' (LSB first)."""
    idx = np.arange(n)
    xs = np.zeros(n, np.int64)
    ys = np.zeros(n, np.int64)
    xi = yi = 0
    for k, c in enumerate(pattern):
        bit = (idx >> k) & 1
        if c == 'x':
            xs |= bit << xi
            xi += 1
        else:
            ys |= bit << yi
            yi += 1
    return xs, ys


# 4 KB tile = 16x16 blocks of 16 bytes (BC3/BC7) or 32x16 blocks of 8 bytes (BC1).
SWIZZLE = {
    16: ('yyxxyxyx', 16, 16),
    8: ('xyyxxyxyx', 32, 16),
}

# Whole-texture patterns where the 4 KB-tile rule doesn't hold, found by searching every x/y bit
# assignment for the smoothest image. Keyed by (blocks wide, blocks high, bytes per block).
WHOLE = {
    (32, 32, 16): 'yyxxyxyxxy',          # 128x128 BC3/BC7
    (64, 64, 16): 'yyxxyxyxxxyy',        # 256x256 BC3/BC7
    (128, 128, 16): 'xyxyyxyxyxyxxy',    # 512x512 BC3/BC7
    (32, 32, 8): 'yxxyyxyxyx',           # 128x128 BC1
    (64, 64, 8): 'xyyxxyxyxxyy',         # 256x256 BC1
    (128, 128, 8): 'xyxxyyxyxyxyxy',     # 512x512 BC1
}


class Pack:
    def __init__(self, path):
        self.f = open(path, 'rb')
        hdr = self.f.read(0x18000)
        magic, n = struct.unpack_from('<4sI', hdr, 0)
        assert magic == b'RDS5', magic
        self.chunks = [struct.unpack_from('<II', hdr, 0x18 + i * 8) for i in range(n)]
        self.cstart = [(b & 0x3FFFF) * 16384 for a, b in self.chunks]
        self.cache = {}
        self.textures = []
        self.f.seek(0x18000)
        i = 0
        while True:
            w0, w1, w2, w3 = struct.unpack('<IIII', self.f.read(16))
            fmt = w1 & 0xFFF
            if w3 or fmt not in BC1 | BC3 | BC7 | {0x208, 0x209, 0x280, 0x281}:
                break
            self.textures.append(dict(i=i, w=(w0 & 0x3FFF) + 1, h=((w0 >> 14) & 0x3FFF) + 1, fmt=fmt, page=w2 & 0xFFFFC, lo=w2 & 3))
            i += 1

    def _chunk(self, i):
        if i in self.cache:
            return self.cache[i]
        a, b = self.chunks[i]
        codec = (a >> 24) & 0x3F
        off = (a & 0xFFFFFF) * 256
        end = (self.chunks[i + 1][0] & 0xFFFFFF) * 256 if i + 1 < len(self.chunks) and self.chunks[i + 1][0] else off + (4 << 20)
        out = None
        if codec == 0x20:
            self.f.seek(off)
            out = zlib.decompressobj(15).decompress(self.f.read(end - off))
        if len(self.cache) > 64:
            self.cache.clear()
        self.cache[i] = out
        return out

    def raw(self, t, n):
        u = t['page'] * 4096
        i = bisect.bisect_right(self.cstart, u) - 1
        pos = u - self.cstart[i]
        out = b''
        while len(out) < pos + n:
            c = self._chunk(i)
            if c is None:
                return None
            out += c
            i += 1
        return out[pos:pos + n]

    def image(self, t):
        if t['fmt'] in BC7:
            kind, bpe = 'BC7', 16
        elif t['fmt'] in BC3:
            kind, bpe = 'BC3', 16
        elif t['fmt'] in BC1:
            kind, bpe = 'BC1', 8
        else:
            return None
        bw, bh = t['w'] // 4, t['h'] // 4
        whole = WHOLE.get((bw, bh, bpe))
        if whole:
            n = bw * bh
            data = self.raw(t, n * bpe)
            if data is None:
                return None
            strip = np.asarray(_dds(kind, 4, 4 * n, data).convert('RGBA')).reshape(n, 4, 4, 4)
            xs, ys = _bits(whole, n)
            img = np.zeros((bh, 4, bw, 4, 4), np.uint8)
            img[ys, :, xs, :, :] = strip
            return Image.fromarray(img.reshape(t['h'], t['w'], 4), 'RGBA')
        pattern, tw, th = SWIZZLE[bpe]
        if bw % tw or bh % th:
            return None  # smaller than one 4 KB tile: layout not worked out yet
        n = bw * bh
        data = self.raw(t, n * bpe)
        if data is None:
            return None
        # decode every block in storage order into a 4-px-wide strip, then scatter the blocks
        strip = np.asarray(_dds(kind, 4, 4 * n, data).convert('RGBA')).reshape(n, 4, 4, 4)
        xs, ys = _bits(pattern, tw * th)
        tiles_x = bw // tw
        k = np.arange(n)
        tile, inner = k // (tw * th), k % (tw * th)
        bx = (tile % tiles_x) * tw + xs[inner]
        by = (tile // tiles_x) * th + ys[inner]
        img = np.zeros((bh, 4, bw, 4, 4), np.uint8)
        img[by, :, bx, :, :] = strip
        return Image.fromarray(img.reshape(t['h'], t['w'], 4), 'RGBA')


def _dds(kind, w, h, data):
    hdr = bytearray(128)
    struct.pack_into('<4sIIIIIII', hdr, 0, b'DDS ', 124, 0x1007, h, w, 0, 0, 1)
    struct.pack_into('<II4s', hdr, 76, 32, 4, b'DX10')
    struct.pack_into('<I', hdr, 108, 0x1000)
    return Image.open(io.BytesIO(bytes(hdr) + struct.pack('<IIIII', DXGI[kind], 3, 0, 1, 0) + data))


def sheet(pack, outdir, min_side=256, cell=96, cols=16, rows=12):
    os.makedirs(outdir, exist_ok=True)
    items = [t for t in pack.textures if min(t['w'], t['h']) >= min_side]
    per = cols * rows
    page = None
    count = 0
    index = []
    for t in items:
        try:
            im = pack.image(t)
        except Exception:
            im = None
        if im is None:
            continue
        if count % per == 0:
            if page:
                page.save(os.path.join(outdir, f'sheet_{count // per - 1:03d}.png'))
            page = Image.new('RGB', (cols * cell, rows * (cell + 12)), (60, 60, 60))
            draw = ImageDraw.Draw(page)
        slot = count % per
        x, y = (slot % cols) * cell, (slot // cols) * (cell + 12)
        th = im.copy()
        th.thumbnail((cell - 4, cell - 4))
        bg = Image.new('RGB', th.size, (60, 60, 60))
        bg.paste(th, mask=th.split()[3])
        page.paste(bg, (x + 2, y + 2))
        draw.text((x + 2, y + cell), str(t['i']), fill=(255, 255, 0))
        index.append(t['i'])
        count += 1
    if page:
        page.save(os.path.join(outdir, f'sheet_{(count - 1) // per:03d}.png'))
    print(count, 'textures on', (count + per - 1) // per, 'sheets')


def main():
    pack = Pack(sys.argv[1])
    cmd = sys.argv[2]
    if cmd == 'sheet':
        mn = int(sys.argv[sys.argv.index('--min') + 1]) if '--min' in sys.argv else 256
        sheet(pack, sys.argv[3], mn)
    elif cmd == 'dump':
        os.makedirs(sys.argv[3], exist_ok=True)
        for s in sys.argv[4:]:
            t = pack.textures[int(s)]
            im = pack.image(t)
            if im is None:
                print(s, 'not decodable')
                continue
            im.save(os.path.join(sys.argv[3], f'tex_{t["i"]:05d}.png'))
    else:
        print(__doc__)


if __name__ == '__main__':
    main()
