# bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
# Source: https://github.com/Ahmet-Dedeler/bcpack-rs
# SPDX-License-Identifier: MIT OR Apache-2.0
# If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.
"""Decoder for BCPack BC7 chunks, the Xbox Series texture compression (pure Python).

Adapted for leonida-radio from bcpack-rs (commit c23cf5c). The multi-lane rANS decoder is upstream's
python/bcpack.py unchanged: a port of the `decoder` module of Microsoft's MIT-licensed silicon-rans
mdu_minirans.v, with its exact tables in bcpack_tables.py. The BC7 block rebuild is a port of
upstream's src/bc7.rs, with its tables in bcpack_bc7_tables.py. Only BC7 (chunk codec 0x1C) is
supported: the station logos that aren't in zlib chunks are BC7.

It's slow (a 64 KB chunk takes seconds), but the logos need only a few chunks. It was checked byte for
byte against bcpack-rs on every BC7 chunk of ttdb_ui.ttpf.

  decode_bc7(chunk_bytes, unpacked_len) -> BC7 blocks in stream order (the stored Gfx10 tile order)
"""
from __future__ import annotations

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python -I leaves the script dir off the path
from bcpack_tables import BASE_TABLE, FREQ_TABLE, RF_TABLE, RN_TABLE, RS_TABLE  # noqa: E402
from bcpack_bc7_tables import CONTROL, DICTIONARY  # noqa: E402

L = 1 << 24
LEGAL = (L, L >> 8, L >> 16)
FEED_WINDOW = 8

IDLE, HDR0, HDR1, HDR2, PROC, DRAIN = range(6)


class BCPackError(Exception):
    pass


# ---------------------------------------------------------------------------
# Model (mdu_minirans.v inverse / forward paths)
# ---------------------------------------------------------------------------
class Model:
    def __init__(self, eab, q):
        self.eab, self.q = eab, q
        self.base = BASE_TABLE[eab][q]
        self.freq = FREQ_TABLE[eab][q]
        self.rf = RF_TABLE[eab][q]
        self.rs = RS_TABLE[eab][q]
        self.rn = RN_TABLE[eab][q]
        self.nseg = eab + 2           # segment k is enabled iff eab >= k - 1

    def inverse(self, cf):
        """Symbol for the low 16 state bits: comparator chain, then reciprocal divide."""
        b = self.base
        seg = 0
        for k in range(self.nseg - 1, 0, -1):
            if cf >= b[k]:
                seg = k
                break
        base_x = 0 if seg == 0 else 1 << (seg - 1)
        dist = ((cf - b[seg]) + self.rn[seg]) & 0xFFFF
        steps = (((dist * self.rf[seg]) & 0xFFFFFFFF) >> 15 >> self.rs[seg]) & 0x1FF
        return (base_x + steps) & 0x1FF

    def forward(self, sym):
        """(freq, cumulative freq) of sym; slot 0 is reserved (cf 0 -> f-1, 1)."""
        if sym < 0 or sym >= 512:
            raise ValueError("rANS symbol %d out of range (must be 0..511)" % sym)
        seg = sym.bit_length()
        st = 0 if seg == 0 else 1 << (seg - 1)
        fa = self.freq[seg]
        cfa = (self.base[seg] + fa * (sym - st)) & 0xFFFF
        if cfa == 0:
            return (fa - 1) & 0xFFFF, 1
        return fa, cfa


_MODELS = {}


def model(eab, q):
    m = _MODELS.get((eab, q))
    if m is None:
        m = _MODELS[(eab, q)] = Model(eab, q)
    return m


# ---------------------------------------------------------------------------
# Cycle-level multi-lane decoder
# ---------------------------------------------------------------------------
class Lane:
    __slots__ = ("idx", "ab", "target", "state", "ib", "ib_full", "sym", "sym_full", "in_rem",
                 "out_rem", "p0", "p1", "hdr3", "flush", "q", "eab", "model", "done", "go",
                 "stall", "syms", "nbytes", "final", "frags")

    def __init__(self, idx, ab, target):
        self.idx, self.ab, self.target = idx, ab, target
        self.state = IDLE
        self.ib = 0
        self.ib_full = False
        self.sym = 0
        self.sym_full = False
        self.in_rem = self.out_rem = 0
        self.p0 = self.p1 = 0
        self.hdr3 = self.flush = False
        self.q = self.eab = 0
        self.model = None
        self.done = False
        self.go = True
        self.stall = False
        self.syms = []
        self.nbytes = 0
        self.final = None
        self.frags = []        # (header byte, payload budget)

    def need_byte(self):
        if self.ib_full:
            return False
        if self.state in (HDR0, HDR1, HDR2):
            return True
        return self.state == PROC and self.in_rem > 0

    def forward_state(self, x, sym):
        f, cf = self.model.forward(sym)
        return (f * (x >> 16) + (x & 0xFFFF) - cf) & 0xFFFFFFFF


def decode_lanes(data, alphabet_bits, targets, window=FEED_WINDOW, source=None):
    """Run the lanes over one shared byte stream.

    data: the chunk bytes (trailing zero padding allowed). source: optional
    callable(lane_index) -> next byte, used by the synthetic encoder to learn
    the interleave order (then `data` is ignored and the order is recorded).
    Returns dict(syms, consumed, cycles, lanes, order). Raises BCPackError
    unless every lane finished with a legal end state.
    """
    n = len(alphabet_bits)
    if n == 0 or n > 16:
        raise BCPackError("lane count %d not in 1..=16" % n)
    if len(targets) != n:
        raise BCPackError("targets length %d != lane count %d" % (len(targets), n))
    for i, ab in enumerate(alphabet_bits):
        if not (0 <= ab <= 8):
            raise BCPackError("lane %d: alphabet_bits %d not in 0..=8" % (i, ab))
    for i, t in enumerate(targets):
        if t <= 0:
            raise BCPackError("lane %d: bad symbol count %d" % (i, t))
    lanes = [Lane(i, alphabet_bits[i], targets[i]) for i in range(n)]
    slots = [False] * n
    pos = 0
    end = len(data) if source is None else 1 << 62
    order = []
    cycle = 0
    max_cycles = 64 * (sum(targets) + (len(data) if source is None else 0)) + 1000
    last_prog, last_change = None, 0
    while cycle < max_cycles:
        # phase 0: forward update, byte feed (lane order, <= window per clock), symbol hand-off
        served = 0
        for ln in lanes:
            sym_ready = not slots[ln.idx]
            blocked_out = ln.sym_full and not sym_ready
            need = ln.need_byte()
            req = need and not blocked_out
            valid = False
            byte = 0
            if req and served < window and pos < end:
                if source is None:
                    byte = data[pos]
                    valid = True
                else:
                    b = source(ln.idx)
                    if b is not None:
                        byte = b
                        valid = True
                        order.append(ln.idx)
            ln.stall = (need and not valid) or blocked_out
            if ln.stall:
                continue
            if ln.state in (PROC, DRAIN):
                ln.p0 = ln.forward_state(ln.p1, ln.sym) if ln.sym_full else ln.p1
            if valid:
                ln.ib = byte
                pos += 1
                served += 1
                ln.nbytes += 1
                ln.ib_full = True
            if ln.sym_full:
                slots[ln.idx] = True
                ln.syms.append(ln.sym)
                ln.sym_full = False
        # phase 1: header FSM, renormalisation, symbol decode
        for ln in lanes:
            if ln.stall:
                continue
            st = ln.state
            if st == IDLE:
                if ln.go:
                    ln.go = False
                    ln.state = HDR0
                    ln.out_rem = ln.target
                    ln.p0 = ln.p1 = 0
            elif st == HDR0:
                if ln.ib_full:
                    b = ln.ib
                    ln.ib_full = False
                    ln.in_rem = 0
                    ln.state = HDR1
                    ln.q = b & 15
                    ln.hdr3 = bool(b & 0x20)
                    ln.flush = bool(b & 0x10)
                    e = ln.ab - (b >> 6)
                    if e < 0:
                        e &= 15
                    ln.eab = e if e < 10 else 9
                    ln.frags.append([b, None])
                    if ln.eab > 8:
                        raise BCPackError("lane %d: header selects alphabet index %d" % (ln.idx, ln.eab))
            elif st == HDR1:
                if ln.ib_full:
                    ln.ib_full = False
                    ln.model = model(ln.eab, ln.q)
                    if ln.hdr3:
                        ln.in_rem = ln.ib
                        ln.state = HDR2
                    else:
                        ln.in_rem = ln.ib + 1
                        ln.state = PROC
                        ln.frags[-1][1] = ln.in_rem
            elif st == HDR2:
                if ln.ib_full:
                    ln.ib_full = False
                    ln.in_rem = ((ln.ib << 8) | (ln.in_rem & 0xFF)) + 257
                    ln.frags[-1][1] = ln.in_rem
                    ln.state = PROC
            else:  # PROC or DRAIN
                will = st == PROC and ln.p0 < L and ln.in_rem > 0 and ln.ib_full
                x = (((ln.p0 & 0xFFFFFF) << 8) | ln.ib) if will else ln.p0
                nsf = x > L and ln.out_rem > 0
                new_out = ln.out_rem - 1 if nsf else ln.out_rem
                ln.p1 = x
                ln.out_rem = new_out
                if nsf:
                    ln.sym = ln.model.inverse(x & 0xFFFF)
                ln.sym_full = nsf
                if st == PROC:
                    if will:
                        ln.in_rem -= 1
                        ln.ib_full = False
                    if ln.in_rem == 0:
                        if new_out > 0:
                            if x == L:
                                ln.state = HDR0
                                if ln.flush:
                                    ln.p1 = 0
                            else:
                                ln.state = DRAIN
                        else:
                            ln.done = True
                            ln.state = IDLE
                            ln.final = ln.forward_state(x, ln.sym) if nsf else x
                elif x <= L:
                    if new_out > 0:
                        ln.state = HDR0
                        if ln.flush:
                            ln.p0 = ln.p1 = 0
                    else:
                        ln.done = True
                        ln.state = IDLE
                        ln.final = ln.forward_state(x, ln.sym) if nsf else x
        # lockstep symbol vector: released when every still-active lane has a symbol
        active = [i for i in range(n) if not (lanes[i].done and not lanes[i].sym_full and not slots[i])]
        if any(slots) and all(slots[i] for i in active):
            slots = [False] * n
        cycle += 1
        if all(ln.done and not ln.sym_full for ln in lanes):
            bad = [ln.idx for ln in lanes if ln.final not in LEGAL]
            if bad:
                raise BCPackError("lanes %s ended in an illegal state" % bad)
            return dict(syms=[ln.syms for ln in lanes], consumed=pos, cycles=cycle, order=order,
                        lanes=[dict(nbytes=ln.nbytes, final=ln.final, frags=ln.frags) for ln in lanes])
        prog = (pos, sum(len(ln.syms) for ln in lanes), sum(ln.state for ln in lanes))
        if prog != last_prog:
            last_prog, last_change = prog, cycle
        elif cycle - last_change > 64:
            raise BCPackError("no progress (stream truncated or not BCPack BC1) at byte %d" % pos)
    raise BCPackError("cycle limit reached")


# ---------------------------------------------------------------------------
# BC7 block rebuild (port of bcpack-rs src/bc7.rs and the helpers of src/format.rs)
# ---------------------------------------------------------------------------
BC7_ALPHABET_BITS = (3, 3, 7, 7, 7, 7, 7, 6, 6, 4, 5, 7, 7, 7, 7, 4)

SUBSETS = (3, 2, 3, 2, 1, 1, 1, 2)
CHANNEL_BITS = ((4, 4, 4, 0), (6, 6, 6, 0), (5, 5, 5, 0), (7, 7, 7, 0),
                (5, 5, 5, 6), (7, 7, 7, 8), (7, 7, 7, 7), (5, 5, 5, 5))
INDEX_BITS = ((3, 0), (3, 0), (2, 0), (2, 0), (3, 2), (2, 2), (4, 0), (2, 0))
PARTITION_BITS = (4, 6, 6, 6, 0, 0, 0, 6)
ANCHOR_2 = (15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8,
            2, 2, 8, 8, 2, 2, 15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2,
            2, 15, 15, 15, 15, 15, 2, 2, 15)
ANCHOR_3A = (3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, 3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5,
             15, 15, 8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15, 3, 15, 5, 5, 5, 8, 5, 10, 5,
             10, 8, 13, 15, 12, 3, 3)
ANCHOR_3B = (15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, 15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6,
             10, 15, 15, 10, 8, 15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, 15, 3, 15, 15, 15,
             15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8)
INDEX_LANES = ((11, 12, 13, 14), (6, 7, 8, 10))
DICTIONARY_SIZE = 255


def interleave(even, odd):
    out = 0
    for k in range(4):
        out |= ((even >> k) & 1) << (2 * k)
        out |= ((odd >> k) & 1) << (2 * k + 1)
    return out


def deinterleave(b):
    even = odd = 0
    for k in range(4):
        even |= ((b >> (2 * k)) & 1) << k
        odd |= ((b >> (2 * k + 1)) & 1) << k
    return even, odd


def unzigzag(v):
    return -((v + 1) >> 1) if v & 1 else v >> 1


def residual(v, bits):
    return unzigzag(v) & ((1 << bits) - 1)


def references(d, x):
    """(endpoint reference, index reference) from the two reference lane codes."""
    return (x + unzigzag(d)) & 0xFF, x


def source(i, r):
    """Where reference r of block i points: ('zero', 0), ('block', j) or ('dict', k)."""
    if r == 0:
        return ('zero', 0)
    if r <= i:
        return ('block', i - r)
    return ('dict', r - i - 1)


class Control:
    __slots__ = ('mode', 'partition', 'rotation', 'index_selection')

    def __init__(self, mode, partition, rotation, index_selection):
        self.mode, self.partition, self.rotation, self.index_selection = mode, partition, rotation, index_selection

    def subsets(self):
        return SUBSETS[self.mode]

    def has_pbits(self):
        return self.mode in (0, 1, 3, 6, 7)

    def precision(self):
        """Bits of the state's R, G, B, A fields: a p-bit widens red, a rotation swaps alpha's width."""
        p = list(CHANNEL_BITS[self.mode])
        if self.rotation != 0:
            r = self.rotation - 1
            p[3], p[r] = p[r], p[3]
        elif self.has_pbits():
            p[0] += 1
        return p

    def anchors(self):
        part = self.partition & 63
        s = self.subsets()
        if s == 2:
            return 1 | 1 << ANCHOR_2[part]
        if s == 3:
            return 1 | 1 << ANCHOR_3A[part] | 1 << ANCHOR_3B[part]
        return 1


def control_code(e, o):
    return (o & 15) << 5 | (e & 31)


def _tables():
    control = [None] * 512
    for e, o, mode, partition, rotation, sel in CONTROL:
        code = control_code(e, o)
        if control[code] is not None:
            raise ValueError('bc7: control code (%d, %d) twice' % (e, o))
        control[code] = Control(mode, partition, rotation, sel)
    if len(DICTIONARY) != DICTIONARY_SIZE:
        raise ValueError('bc7: %d dictionary entries, need 255' % len(DICTIONARY))
    dictionary = []
    for subsets, ep, ep_bits, ix, ix_bits in DICTIONARY:
        st = (subsets or 0, [ep[0:8], ep[8:16], ep[16:24]], [ix[0:16], ix[16:32]])
        known = (subsets is not None, [ep_bits[0:8], ep_bits[8:16], ep_bits[16:24]], [ix_bits[0:16], ix_bits[16:32]])
        dictionary.append((st, known))
    return control, dictionary


_CONTROL, _DICTIONARY = _tables()
# A block state is (subsets, endpoints [3][8], indices [2][16]); unknown masks are (ep [3], ix [2]).
_ZERO_STATE = (0, [[0] * 8 for _ in range(3)], [[0] * 16 for _ in range(2)])
_ZERO_UNK = ([0, 0, 0], [0, 0])


def endpoint_lane(subsets, row, ch):
    """The lane with the endpoint residuals of subset `row`, channel `ch`, if any."""
    if row in (0, 1) and ch == 3 and subsets == 3:
        return None
    if row == 0:
        return 2 + ch
    if row == 1:
        return 6 + ch
    if row == 2:
        if ch == 0:
            return 10
        if ch == 1 and subsets == 3:
            return 5
        if ch == 2 and subsets == 3:
            return 9
    return None


def index_pair(sym, row):
    """The two pixel residuals (left, right) of one index symbol of row `row`."""
    even, odd = deinterleave(sym & 0xFF)
    return (odd, even) if row < 3 else (even, odd)


def channel_order(rotation):
    o = [0, 1, 2, 3]
    if rotation != 0:
        r = rotation - 1
        o[3], o[r] = o[r], o[3]
    return o


def pack(c, st):
    """A block state as 16 BC7 bytes."""
    mode = c.mode
    subsets = c.subsets()
    prec = c.precision()
    v = 0
    at = 0

    def put(value, n):
        nonlocal v, at
        if n > 0 and at < 128:
            v |= (value & ((1 << n) - 1)) << at
        at += n

    put(1 << mode, mode + 1)
    put(c.partition, PARTITION_BITS[mode])
    if mode in (4, 5):
        put(c.rotation, 2)
    if mode == 4:
        put(c.index_selection, 1)
    ep = st[1]

    def field(row, col, p):
        return ep[row][col] >> (8 - p)

    for ch in channel_order(c.rotation):
        p = prec[ch]
        if p == 0:
            continue
        drop = 1 if (ch == 0 and c.has_pbits()) else 0  # red's lowest bit is the p-bit, written later
        for e in range(2 * subsets):
            put(field(e // 2, 2 * ch + e % 2, p) >> drop, p - drop)
    if mode == 1:
        for row in range(subsets):  # one shared p-bit per subset
            put(field(row, 0, prec[0]) & 1, 1)
    elif c.has_pbits():
        for e in range(2 * subsets):
            put(field(e // 2, e % 2, prec[0]) & 1, 1)
    anchors = c.anchors()
    bits = INDEX_BITS[mode]

    def put_set(s):
        b = bits[s]
        for p, ix in enumerate(st[2][s]):
            put(ix >> (4 - b), b - ((anchors >> p) & 1))

    if mode == 4:
        put_set(1)
        put_set(0)
    elif mode == 5:
        put_set(0)
        put_set(1)
    else:
        put_set(0)
    return (v & ((1 << 128) - 1)).to_bytes(16, 'little')


def apply(c, lanes, i, er, er_known, er_unk, xr, xr_known, xr_unk, unk):
    """Block i's residuals applied to its two reference states: the new state."""
    subsets = c.subsets()
    prec = c.precision()
    ep = [[0] * 8 for _ in range(3)]
    ix = [[0] * 16 for _ in range(2)]
    common = min(subsets, er[0])
    subsets_unknown = er_known is not None and not er_known[0]
    for ch, p in enumerate(prec):
        if p == 0:
            continue
        mask = 0xFF >> (8 - p)
        for row in range(subsets):
            frm = row if row < common else 0
            lane = endpoint_lane(subsets, row, ch)
            for e in range(2):
                col = 2 * ch + e
                res = residual(lanes[lane][2 * i + e], p) if lane is not None else 0
                base = er[1][frm][col] >> (8 - p)
                ep[row][col] = (((base + res) & 0xFF & mask) << (8 - p)) & 0xFF
                if er_known is not None:
                    bad = er_known[1][frm][col] < p or (subsets_unknown and row > 0)
                else:
                    bad = (er_unk[0][frm] >> col) & 1 != 0
                if bad:
                    unk[0][row] |= 1 << col
    bits = INDEX_BITS[c.mode]
    for s in range(2):
        b = bits[s]
        if b == 0:
            continue
        for row, lane in enumerate(INDEX_LANES[s]):
            for half in range(2):
                left, right = index_pair(lanes[lane][2 * i + half], row)
                for h, code in enumerate((left, right)):
                    p = 4 * row + 2 * half + h
                    res = residual(code, b)
                    base = xr[2][s][p] >> (4 - b)
                    ix[s][p] = (((base + res) & 0xFF) & (0xF >> (4 - b))) << (4 - b)
                    if xr_known is not None:
                        bad = xr_known[2][s][p] < b
                    else:
                        bad = (xr_unk[1][s] >> p) & 1 != 0
                    if bad:
                        unk[1][s] |= 1 << p
    return (subsets, ep, ix)


def assemble_bc7(lanes, n):
    """Lane symbols of a BC7 chunk -> (n BC7 blocks as bytes, number of unfitted blocks)."""
    out = bytearray(n * 16)
    hist = [(_ZERO_STATE, _ZERO_UNK)] * 256
    unfitted = 0
    l0, l1, l15 = lanes[0], lanes[1], lanes[15]
    for i in range(n):
        er_i, xr_i = references(interleave(l0[2 * i], l0[2 * i + 1]), interleave(l1[2 * i], l1[2 * i + 1]))
        c = _CONTROL[control_code(l15[2 * i], l15[2 * i + 1])]
        if c is None:
            # Unknown header: nothing can be written, and later blocks that refer to it are unknown too.
            unfitted += 1
            hist[i & 255] = (_ZERO_STATE, ([0xFF] * 3, [0xFFFF] * 2))
            continue

        def pick(src):
            kind, j = src
            if kind == 'zero':
                return _ZERO_STATE, None, _ZERO_UNK
            if kind == 'block':
                st, u = hist[j & 255]
                return st, None, u
            st, known = _DICTIONARY[j]
            return st, known, _ZERO_UNK

        e, ek, eu = pick(source(i, er_i))
        x, xk, xu = pick(source(i, xr_i))
        unk = ([0, 0, 0], [0, 0])
        st = apply(c, lanes, i, e, ek, eu, x, xk, xu, unk)
        if unk != ([0, 0, 0], [0, 0]):
            unfitted += 1
        out[i * 16:i * 16 + 16] = pack(c, st)
        hist[i & 255] = (st, unk)
    return bytes(out), unfitted


def decode_bc7(chunk, unpacked_len):
    """BCPack BC7 chunk bytes (trailing zero padding allowed) -> BC7 blocks in stream order.

    Raises BCPackError if the stream doesn't decode, or if any block depends on a table value the
    format research hasn't determined, since that block would come out wrong."""
    if unpacked_len % 16:
        raise BCPackError('unpacked length %d is not a whole number of BC7 blocks' % unpacked_len)
    n = unpacked_len // 16
    r = decode_lanes(chunk, BC7_ALPHABET_BITS, [2 * n] * 16)
    if any(chunk[r['consumed']:]):
        raise BCPackError('non-zero bytes after the end of the stream (%d of %d consumed)'
                          % (r['consumed'], len(chunk)))
    blocks, unfitted = assemble_bc7(r['syms'], n)
    if unfitted:
        raise BCPackError('%d blocks depend on undetermined BC7 table values' % unfitted)
    return blocks
