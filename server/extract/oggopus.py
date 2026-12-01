"""Minimal Ogg Opus writer + Opus self-delimiting packet conversion (RFC 6716 / RFC 7845)."""
import struct
import zlib

_CRC = []
for i in range(256):
    r = i << 24
    for _ in range(8):
        r = ((r << 1) ^ 0x04C11DB7) if r & 0x80000000 else (r << 1)
    _CRC.append(r & 0xFFFFFFFF)


def _crc_slow(data):
    """Ogg's CRC-32 (poly 0x04C11DB7, not reflected, init 0, no final xor), byte by byte."""
    c = 0
    for b in data:
        c = ((c << 8) & 0xFFFFFFFF) ^ _CRC[((c >> 24) & 0xFF) ^ b]
    return c


# The same CRC computed by zlib in C: zlib's CRC-32 is the bit-reflected form of the same polynomial,
# so reflect every input byte, run it with a zero register and no final xor, and reflect the result.
_REV8 = bytes(int(f'{i:08b}'[::-1], 2) for i in range(256))


def _crc(data):
    r = zlib.crc32(bytes(data).translate(_REV8), 0xFFFFFFFF) ^ 0xFFFFFFFF
    return int(f'{r:032b}'[::-1], 2)


def _enc_len(n):
    if n < 252:
        return bytes([n])
    a = 252 + (n & 3)
    return bytes([a, (n - a) >> 2])


def _dec_len(p, i):
    a = p[i]
    if a < 252:
        return a, i + 1
    return a + 4 * p[i + 1], i + 2


def self_delimit(p):
    """Convert a standard Opus packet to self-delimited framing (for all but the last stream)."""
    toc = p[0]
    code = toc & 3
    if code == 0:
        return bytes([toc]) + _enc_len(len(p) - 1) + p[1:]
    if code == 1:
        return bytes([toc]) + _enc_len((len(p) - 1) // 2) + p[1:]
    if code == 2:
        n1, j = _dec_len(p, 1)
        last = len(p) - j - n1
        return p[:j] + _enc_len(last) + p[j:]
    # code 3
    fc = p[1]
    vbr, pad, m = fc & 0x80, fc & 0x40, fc & 0x3F
    j = 2
    padlen = 0
    if pad:
        while True:
            b = p[j]; j += 1
            padlen += 254 if b == 255 else b
            if b != 255:
                break
    if vbr:
        sizes = []
        for _ in range(m - 1):
            n, j = _dec_len(p, j); sizes.append(n)
        last = len(p) - j - padlen - sum(sizes)
        return p[:j] + _enc_len(last) + p[j:]
    one = (len(p) - j - padlen) // m
    return p[:j] + _enc_len(one) + p[j:]


class OggOpusWriter:
    def __init__(self, fh, channels, streams, coupled, mapping, family, pre_skip=0, rate=48000, serial=0x52414449):
        self.fh, self.serial, self.seq = fh, serial, 0
        head = b'OpusHead' + struct.pack('<BBHIhB', 1, channels, pre_skip, rate, 0, family)
        if family != 0:
            head += struct.pack('<BB', streams, coupled) + bytes(mapping)
        self._page([head], 0, 0x02)
        tags = b'OpusTags' + struct.pack('<I', 7) + b'awc2ogg' + struct.pack('<I', 0)
        self._page([tags], 0, 0)
        self.pending, self.granule = [], 0

    def _page(self, packets, granule, flags):
        lacing = b''
        for pk in packets:
            n = len(pk)
            lacing += b'\xff' * (n // 255) + bytes([n % 255])
        hdr = struct.pack('<4sBBqIIIB', b'OggS', 0, flags, granule, self.serial, self.seq, 0, len(lacing)) + lacing
        body = b''.join(packets)
        crc = _crc(hdr + body)
        hdr = hdr[:22] + struct.pack('<I', crc) + hdr[26:]
        self.fh.write(hdr + body)
        self.seq += 1

    def add(self, packet, samples):
        self.pending.append(packet)
        self.granule += samples
        if len(self.pending) >= 50:
            self._page(self.pending, self.granule, 0)
            self.pending = []

    def close(self, final_granule=None):
        g = self.granule if final_granule is None else min(self.granule, final_granule)
        self._page(self.pending, g, 0x04)
        self.pending = []


def frame_samples(toc_packet):
    """Samples (48 kHz) in an Opus packet."""
    toc = toc_packet[0]
    cfg = toc >> 3
    if cfg < 12:
        fs = [480, 960, 1920, 2880][cfg & 3]
    elif cfg < 16:
        fs = [480, 960][cfg & 1]
    else:
        fs = [120, 240, 480, 960][cfg & 3]
    code = toc & 3
    n = 1 if code == 0 else 2 if code in (1, 2) else (toc_packet[1] & 0x3F)
    return fs * n


def read_packets(path):
    """Audio packets of an Ogg Opus file (OpusHead and OpusTags left out)."""
    data = open(path, 'rb').read()
    packets, cur, p = [], b'', 0
    while p + 27 <= len(data):
        if data[p:p + 4] != b'OggS':
            raise ValueError(f'{path}: bad Ogg page at {p}')
        nseg = data[p + 26]
        lacing = data[p + 27:p + 27 + nseg]
        q = p + 27 + nseg
        for L in lacing:
            cur += data[q:q + L]; q += L
            if L < 255:
                packets.append(cur); cur = b''
        p = q
    return packets[2:]
