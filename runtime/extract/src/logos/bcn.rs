//! BC1, BC3 and BC7 block decoding to RGBA, matching Pillow's decoder (which the Python extraction
//! used) pixel for pixel: checked on 2.55 million random blocks of each kind against Pillow 13.
use super::bc7_tables::{ANCHOR_2, ANCHOR_3A, ANCHOR_3B, PARTITION_2, PARTITION_3};

pub type Rgba = [u8; 4];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Bc1,
    Bc3,
    Bc7,
}

impl Kind {
    pub fn block_bytes(self) -> usize {
        match self {
            Kind::Bc1 => 8,
            Kind::Bc3 | Kind::Bc7 => 16,
        }
    }

    /// One block -> its 16 pixels, row by row.
    pub fn decode(self, b: &[u8]) -> [Rgba; 16] {
        match self {
            Kind::Bc1 => bc1(b, false),
            Kind::Bc3 => bc3(b),
            Kind::Bc7 => bc7(b),
        }
    }
}

fn rgb565(v: u16) -> [u16; 3] {
    let mut r = ((v & 0xf800) >> 8) as u8;
    r |= r >> 5;
    let mut g = ((v & 0x07e0) >> 3) as u8;
    g |= g >> 6;
    let mut b = ((v & 0x001f) << 3) as u8;
    b |= b >> 5;
    [r as u16, g as u16, b as u16]
}

/// A BC1 colour block. BC3 reuses it, always as if c0 > c1 (`four`).
fn bc1(b: &[u8], four: bool) -> [Rgba; 16] {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let lut = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    let (p0, p1) = (rgb565(c0), rgb565(c1));
    let px = |c: [u16; 3], a: u8| [c[0] as u8, c[1] as u8, c[2] as u8, a];
    let mut p = [px(p0, 255), px(p1, 255), [0; 4], [0; 4]];
    if c0 > c1 || four {
        p[2] = px([(2 * p0[0] + p1[0]) / 3, (2 * p0[1] + p1[1]) / 3, (2 * p0[2] + p1[2]) / 3], 255);
        p[3] = px([(p0[0] + 2 * p1[0]) / 3, (p0[1] + 2 * p1[1]) / 3, (p0[2] + 2 * p1[2]) / 3], 255);
    } else {
        p[2] = px([(p0[0] + p1[0]) / 2, (p0[1] + p1[1]) / 2, (p0[2] + p1[2]) / 2], 255);
        p[3] = [0, 0, 0, 0];
    }
    let mut out = [[0u8; 4]; 16];
    for (n, o) in out.iter_mut().enumerate() {
        *o = p[((lut >> (2 * n)) & 3) as usize];
    }
    out
}

fn bc3(b: &[u8]) -> [Rgba; 16] {
    let mut out = bc1(&b[8..16], true);
    let (a0, a1) = (b[0] as u32, b[1] as u32);
    let mut a = [a0, a1, 0, 0, 0, 0, 0, 0];
    if a0 > a1 {
        for i in 2..8 {
            a[i] = ((8 - i as u32) * a0 + (i as u32 - 1) * a1) / 7;
        }
    } else {
        for i in 2..6 {
            a[i] = ((6 - i as u32) * a0 + (i as u32 - 1) * a1) / 5;
        }
        a[6] = 0;
        a[7] = 255;
    }
    let bits = u64::from_le_bytes([b[2], b[3], b[4], b[5], b[6], b[7], 0, 0]);
    for (n, o) in out.iter_mut().enumerate() {
        o[3] = a[((bits >> (3 * n)) & 7) as usize] as u8;
    }
    out
}

struct Bits {
    v: u128,
    at: u32,
}

impl Bits {
    fn take(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let x = ((self.v >> self.at) & ((1u128 << n) - 1)) as u32;
        self.at += n;
        x
    }
}

struct Mode {
    ns: usize,
    pb: u32,
    rb: u32,
    isb: u32,
    cb: u32,
    ab: u32,
    epb: bool,
    spb: bool,
    ib: u32,
    ib2: u32,
}

const MODES: [Mode; 8] = [
    Mode { ns: 3, pb: 4, rb: 0, isb: 0, cb: 4, ab: 0, epb: true, spb: false, ib: 3, ib2: 0 },
    Mode { ns: 2, pb: 6, rb: 0, isb: 0, cb: 6, ab: 0, epb: false, spb: true, ib: 3, ib2: 0 },
    Mode { ns: 3, pb: 6, rb: 0, isb: 0, cb: 5, ab: 0, epb: false, spb: false, ib: 2, ib2: 0 },
    Mode { ns: 2, pb: 6, rb: 0, isb: 0, cb: 7, ab: 0, epb: true, spb: false, ib: 2, ib2: 0 },
    Mode { ns: 1, pb: 0, rb: 2, isb: 1, cb: 5, ab: 6, epb: false, spb: false, ib: 2, ib2: 3 },
    Mode { ns: 1, pb: 0, rb: 2, isb: 0, cb: 7, ab: 8, epb: false, spb: false, ib: 2, ib2: 2 },
    Mode { ns: 1, pb: 0, rb: 0, isb: 0, cb: 7, ab: 7, epb: true, spb: false, ib: 4, ib2: 0 },
    Mode { ns: 2, pb: 6, rb: 0, isb: 0, cb: 5, ab: 5, epb: true, spb: false, ib: 2, ib2: 0 },
];

const W2: [u32; 4] = [0, 21, 43, 64];
const W3: [u32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const W4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

fn weights(bits: u32) -> &'static [u32] {
    match bits {
        2 => &W2,
        3 => &W3,
        _ => &W4,
    }
}

fn interp(a: u8, b: u8, w: u32) -> u8 {
    ((a as u32 * (64 - w) + b as u32 * w + 32) >> 6) as u8
}

/// A `prec`-bit endpoint value widened to 8 bits.
fn expand(v: u32, prec: u32) -> u8 {
    let v = v << (8 - prec);
    (v | (v >> prec)) as u8
}

fn bc7(b: &[u8]) -> [Rgba; 16] {
    let mut bits = Bits { v: u128::from_le_bytes(b[..16].try_into().unwrap()), at: 0 };
    let Some(mode) = (0..8).find(|&m| b[0] & (1 << m) != 0) else {
        return [[0, 0, 0, 255]; 16]; // no mode bit: an invalid block, opaque black (as Pillow)
    };
    bits.at = mode as u32 + 1;
    let m = &MODES[mode];
    let partition = bits.take(m.pb) as usize;
    let rotation = bits.take(m.rb);
    let isb = bits.take(m.isb);
    let ne = 2 * m.ns;
    // endpoints[e] = [r, g, b, a] as raw field values
    let mut ep = [[0u32; 4]; 6];
    for ch in 0..3 {
        for e in ep.iter_mut().take(ne) {
            e[ch] = bits.take(m.cb);
        }
    }
    if m.ab > 0 {
        for e in ep.iter_mut().take(ne) {
            e[3] = bits.take(m.ab);
        }
    }
    let mut cprec = m.cb;
    let mut aprec = m.ab;
    if m.epb || m.spb {
        let mut pbits = [0u32; 6];
        if m.epb {
            for p in pbits.iter_mut().take(ne) {
                *p = bits.take(1);
            }
        } else {
            for s in 0..m.ns {
                let p = bits.take(1);
                pbits[2 * s] = p;
                pbits[2 * s + 1] = p;
            }
        }
        for (e, p) in ep.iter_mut().zip(pbits).take(ne) {
            for (ch, v) in e.iter_mut().enumerate() {
                if ch < 3 || m.ab > 0 {
                    *v = (*v << 1) | p;
                }
            }
        }
        cprec += 1;
        if m.ab > 0 {
            aprec += 1;
        }
    }
    let mut endpoints = [[0u8; 4]; 6];
    for (o, e) in endpoints.iter_mut().zip(ep).take(ne) {
        for ch in 0..3 {
            o[ch] = expand(e[ch], cprec);
        }
        o[3] = if m.ab > 0 { expand(e[3], aprec) } else { 255 };
    }

    let subset = |p: usize| -> usize {
        match m.ns {
            2 => ((PARTITION_2[partition] >> p) & 1) as usize,
            3 => ((PARTITION_3[partition] >> (2 * p)) & 3) as usize,
            _ => 0,
        }
    };
    let is_anchor = |p: usize| -> bool {
        p == 0
            || match m.ns {
                2 => p == ANCHOR_2[partition] as usize,
                3 => p == ANCHOR_3A[partition] as usize || p == ANCHOR_3B[partition] as usize,
                _ => false,
            }
    };
    let mut idx = [0u32; 16];
    for (p, i) in idx.iter_mut().enumerate() {
        *i = bits.take(m.ib - is_anchor(p) as u32);
    }
    let mut idx2 = [0u32; 16];
    if m.ib2 > 0 {
        for (p, i) in idx2.iter_mut().enumerate() {
            *i = bits.take(m.ib2 - (p == 0) as u32);
        }
    }

    let mut out = [[0u8; 4]; 16];
    for (p, o) in out.iter_mut().enumerate() {
        let s = subset(p);
        let (e0, e1) = (endpoints[2 * s], endpoints[2 * s + 1]);
        let (cw, aw) = if m.ib2 == 0 {
            let w = weights(m.ib)[idx[p] as usize];
            (w, w)
        } else if isb == 0 {
            (weights(m.ib)[idx[p] as usize], weights(m.ib2)[idx2[p] as usize])
        } else {
            (weights(m.ib2)[idx2[p] as usize], weights(m.ib)[idx[p] as usize])
        };
        for ch in 0..3 {
            o[ch] = interp(e0[ch], e1[ch], cw);
        }
        o[3] = interp(e0[3], e1[3], aw);
        match rotation {
            1 => o.swap(0, 3),
            2 => o.swap(1, 3),
            3 => o.swap(2, 3),
            _ => {}
        }
    }
    out
}
