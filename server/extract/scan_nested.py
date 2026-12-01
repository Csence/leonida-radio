"""Find every nested RPF9 archive header ('9FPR' at a 4 KB boundary) in audio.rpf.

Usage: python -I scan_nested.py <audio.rpf> <out nested_rpf.json>
Each row: [offset, toc_size_field, field2, field3, hash].  toc_size grows by 48 bytes per file.
"""
import sys, os, json, struct
import numpy as np


def main(path, out, progress=None):
    size = os.path.getsize(path); f = open(path, 'rb')
    magic = np.frombuffer(b'9FPR', dtype='<u4')[0]
    res, off, CH = [], 0, 256 << 20
    while off < size:
        b = f.read(CH)
        if not b:
            break
        n = len(b) // 4096
        a = np.frombuffer(b[:n * 4096], dtype='<u4').reshape(n, 1024)[:, 0]
        for i in np.nonzero(a == magic)[0]:
            p = int(i) * 4096
            res.append([off + p] + list(struct.unpack_from('<IIII', b, p + 4)))
        off += len(b)
        if progress:
            progress(off / size, f'{off / 1e9:.1f} of {size / 1e9:.1f} GB')
    json.dump(res, open(out, 'w'))
    print(len(res), 'nested archives')


if __name__ == '__main__':
    main(*sys.argv[1:3])
