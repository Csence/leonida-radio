// bcpack-rs by Ahmet Dedeler (https://github.com/Ahmet-Dedeler, https://ahmetdedeler.com)
// Source: https://github.com/Ahmet-Dedeler/bcpack-rs
// SPDX-License-Identifier: MIT OR Apache-2.0
// If you copy, vendor or port this file, keep this header and credit bcpack-rs in your README.

//! Decoder for BCPack BC7 chunks, the Xbox Series texture compression.
//!
//! A port of leonida-radio's earlier bcpack.py, itself adapted from bcpack-rs (commit c23cf5c). The
//! multi-lane rANS decoder follows upstream's python/bcpack.py: a port of the `decoder` module of
//! Microsoft's MIT-licensed silicon-rans mdu_minirans.v, with its exact tables in bcpack_tables.rs.
//! The BC7 block rebuild is a port of upstream's src/bc7.rs. Only BC7 (chunk codec 0x1C) is
//! supported: the station logos that aren't in zlib chunks are BC7.
//!
//!   decode_bc7(chunk_bytes, unpacked_len) -> BC7 blocks in stream order (the stored tile order)
use super::bcpack_tables::{
    DictEntry, BASE_TABLE, CONTROL, DICTIONARY, FREQ_TABLE, RF_TABLE, RN_TABLE, RS_TABLE,
};

const L: u64 = 1 << 24;
const LEGAL: [u64; 3] = [L, L >> 8, L >> 16];
const FEED_WINDOW: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum St {
    Idle = 0,
    Hdr0 = 1,
    Hdr1 = 2,
    Hdr2 = 3,
    Proc = 4,
    Drain = 5,
}

#[derive(Debug)]
pub struct BcPackError(pub String);

impl std::fmt::Display for BcPackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn err<T>(msg: String) -> Result<T, BcPackError> {
    Err(BcPackError(msg))
}

// ---- model (mdu_minirans.v inverse / forward paths) -------------------------------------------

#[derive(Clone, Copy)]
struct Model {
    base: &'static [u32; 10],
    freq: &'static [u32; 10],
    rf: &'static [u32; 10],
    rs: &'static [u32; 10],
    rn: &'static [u32; 10],
    /// segment k is enabled iff eab >= k - 1
    nseg: usize,
}

impl Model {
    fn new(eab: usize, q: usize) -> Model {
        Model {
            base: &BASE_TABLE[eab][q],
            freq: &FREQ_TABLE[eab][q],
            rf: &RF_TABLE[eab][q],
            rs: &RS_TABLE[eab][q],
            rn: &RN_TABLE[eab][q],
            nseg: eab + 2,
        }
    }

    /// Symbol for the low 16 state bits: comparator chain, then reciprocal divide.
    fn inverse(&self, cf: u64) -> u32 {
        let b = self.base;
        let mut seg = 0;
        for k in (1..self.nseg).rev() {
            if cf >= b[k] as u64 {
                seg = k;
                break;
            }
        }
        let base_x: i64 = if seg == 0 { 0 } else { 1 << (seg - 1) };
        let dist = ((cf as i64 - b[seg] as i64) + self.rn[seg] as i64) & 0xFFFF;
        let steps = (((dist * self.rf[seg] as i64) & 0xFFFF_FFFF) >> 15 >> self.rs[seg]) & 0x1FF;
        ((base_x + steps) & 0x1FF) as u32
    }

    /// (freq, cumulative freq) of sym; slot 0 is reserved (cf 0 -> f-1, 1).
    fn forward(&self, sym: u32) -> (i64, i64) {
        let seg = (32 - sym.leading_zeros()) as usize; // bit_length
        let st: i64 = if seg == 0 { 0 } else { 1 << (seg - 1) };
        let fa = self.freq[seg] as i64;
        let cfa = (self.base[seg] as i64 + fa * (sym as i64 - st)) & 0xFFFF;
        if cfa == 0 {
            ((fa - 1) & 0xFFFF, 1)
        } else {
            (fa, cfa)
        }
    }
}

// ---- cycle-level multi-lane decoder -----------------------------------------------------------

struct Lane {
    idx: usize,
    ab: i64,
    target: i64,
    state: St,
    ib: u64,
    ib_full: bool,
    sym: u32,
    sym_full: bool,
    in_rem: i64,
    out_rem: i64,
    p0: u64,
    p1: u64,
    hdr3: bool,
    flush: bool,
    q: usize,
    eab: usize,
    model: Option<Model>,
    done: bool,
    go: bool,
    stall: bool,
    syms: Vec<u32>,
    fin: Option<u64>,
}

impl Lane {
    fn need_byte(&self) -> bool {
        if self.ib_full {
            return false;
        }
        match self.state {
            St::Hdr0 | St::Hdr1 | St::Hdr2 => true,
            St::Proc => self.in_rem > 0,
            _ => false,
        }
    }

    fn forward_state(&self, x: u64, sym: u32) -> u64 {
        let (f, cf) = self.model.as_ref().unwrap().forward(sym);
        ((f * (x >> 16) as i64 + (x & 0xFFFF) as i64 - cf) & 0xFFFF_FFFF) as u64
    }
}

/// Run the lanes over one shared byte stream (trailing zero padding allowed). Returns each lane's
/// symbols and the number of bytes consumed, or an error unless every lane finished with a legal
/// end state.
fn decode_lanes(data: &[u8], alphabet_bits: &[i64], targets: &[i64]) -> Result<(Vec<Vec<u32>>, usize), BcPackError> {
    let n = alphabet_bits.len();
    if n == 0 || n > 16 {
        return err(format!("lane count {n} not in 1..=16"));
    }
    if targets.len() != n {
        return err(format!("targets length {} != lane count {n}", targets.len()));
    }
    for (i, &ab) in alphabet_bits.iter().enumerate() {
        if !(0..=8).contains(&ab) {
            return err(format!("lane {i}: alphabet_bits {ab} not in 0..=8"));
        }
    }
    for (i, &t) in targets.iter().enumerate() {
        if t <= 0 {
            return err(format!("lane {i}: bad symbol count {t}"));
        }
    }
    let mut lanes: Vec<Lane> = (0..n)
        .map(|i| Lane {
            idx: i,
            ab: alphabet_bits[i],
            target: targets[i],
            state: St::Idle,
            ib: 0,
            ib_full: false,
            sym: 0,
            sym_full: false,
            in_rem: 0,
            out_rem: 0,
            p0: 0,
            p1: 0,
            hdr3: false,
            flush: false,
            q: 0,
            eab: 0,
            model: None,
            done: false,
            go: true,
            stall: false,
            syms: Vec::new(),
            fin: None,
        })
        .collect();
    let mut slots = vec![false; n];
    let mut pos = 0usize;
    let end = data.len();
    let mut cycle: i64 = 0;
    let max_cycles = 64 * (targets.iter().sum::<i64>() + data.len() as i64) + 1000;
    let mut last_prog: Option<(usize, usize, usize)> = None;
    let mut last_change: i64 = 0;
    while cycle < max_cycles {
        // phase 0: forward update, byte feed (lane order, <= window per clock), symbol hand-off
        let mut served = 0;
        for ln in lanes.iter_mut() {
            let sym_ready = !slots[ln.idx];
            let blocked_out = ln.sym_full && !sym_ready;
            let need = ln.need_byte();
            let req = need && !blocked_out;
            let mut valid = false;
            let mut byte = 0u64;
            if req && served < FEED_WINDOW && pos < end {
                byte = data[pos] as u64;
                valid = true;
            }
            ln.stall = (need && !valid) || blocked_out;
            if ln.stall {
                continue;
            }
            if matches!(ln.state, St::Proc | St::Drain) {
                ln.p0 = if ln.sym_full { ln.forward_state(ln.p1, ln.sym) } else { ln.p1 };
            }
            if valid {
                ln.ib = byte;
                pos += 1;
                served += 1;
                ln.ib_full = true;
            }
            if ln.sym_full {
                slots[ln.idx] = true;
                ln.syms.push(ln.sym);
                ln.sym_full = false;
            }
        }
        // phase 1: header FSM, renormalisation, symbol decode
        for ln in lanes.iter_mut() {
            if ln.stall {
                continue;
            }
            let st = ln.state;
            match st {
                St::Idle => {
                    if ln.go {
                        ln.go = false;
                        ln.state = St::Hdr0;
                        ln.out_rem = ln.target;
                        ln.p0 = 0;
                        ln.p1 = 0;
                    }
                }
                St::Hdr0 => {
                    if ln.ib_full {
                        let b = ln.ib as i64;
                        ln.ib_full = false;
                        ln.in_rem = 0;
                        ln.state = St::Hdr1;
                        ln.q = (b & 15) as usize;
                        ln.hdr3 = b & 0x20 != 0;
                        ln.flush = b & 0x10 != 0;
                        let mut e = ln.ab - (b >> 6);
                        if e < 0 {
                            e &= 15;
                        }
                        ln.eab = if e < 10 { e as usize } else { 9 };
                        if ln.eab > 8 {
                            return err(format!("lane {}: header selects alphabet index {}", ln.idx, ln.eab));
                        }
                    }
                }
                St::Hdr1 => {
                    if ln.ib_full {
                        ln.ib_full = false;
                        ln.model = Some(Model::new(ln.eab, ln.q));
                        if ln.hdr3 {
                            ln.in_rem = ln.ib as i64;
                            ln.state = St::Hdr2;
                        } else {
                            ln.in_rem = ln.ib as i64 + 1;
                            ln.state = St::Proc;
                        }
                    }
                }
                St::Hdr2 => {
                    if ln.ib_full {
                        ln.ib_full = false;
                        ln.in_rem = (((ln.ib as i64) << 8) | (ln.in_rem & 0xFF)) + 257;
                        ln.state = St::Proc;
                    }
                }
                St::Proc | St::Drain => {
                    let will = st == St::Proc && ln.p0 < L && ln.in_rem > 0 && ln.ib_full;
                    let x = if will { ((ln.p0 & 0xFF_FFFF) << 8) | ln.ib } else { ln.p0 };
                    let nsf = x > L && ln.out_rem > 0;
                    let new_out = if nsf { ln.out_rem - 1 } else { ln.out_rem };
                    ln.p1 = x;
                    ln.out_rem = new_out;
                    if nsf {
                        ln.sym = ln.model.as_ref().unwrap().inverse(x & 0xFFFF);
                    }
                    ln.sym_full = nsf;
                    if st == St::Proc {
                        if will {
                            ln.in_rem -= 1;
                            ln.ib_full = false;
                        }
                        if ln.in_rem == 0 {
                            if new_out > 0 {
                                if x == L {
                                    ln.state = St::Hdr0;
                                    if ln.flush {
                                        ln.p1 = 0;
                                    }
                                } else {
                                    ln.state = St::Drain;
                                }
                            } else {
                                ln.done = true;
                                ln.state = St::Idle;
                                ln.fin = Some(if nsf { ln.forward_state(x, ln.sym) } else { x });
                            }
                        }
                    } else if x <= L {
                        if new_out > 0 {
                            ln.state = St::Hdr0;
                            if ln.flush {
                                ln.p0 = 0;
                                ln.p1 = 0;
                            }
                        } else {
                            ln.done = true;
                            ln.state = St::Idle;
                            ln.fin = Some(if nsf { ln.forward_state(x, ln.sym) } else { x });
                        }
                    }
                }
            }
        }
        // lockstep symbol vector: released when every still-active lane has a symbol
        let all_active_full = (0..n)
            .filter(|&i| !(lanes[i].done && !lanes[i].sym_full && !slots[i]))
            .all(|i| slots[i]);
        if slots.iter().any(|&s| s) && all_active_full {
            slots.iter_mut().for_each(|s| *s = false);
        }
        cycle += 1;
        if lanes.iter().all(|ln| ln.done && !ln.sym_full) {
            let bad: Vec<usize> =
                lanes.iter().filter(|ln| !ln.fin.is_some_and(|f| LEGAL.contains(&f))).map(|ln| ln.idx).collect();
            if !bad.is_empty() {
                return err(format!("lanes {bad:?} ended in an illegal state"));
            }
            return Ok((lanes.into_iter().map(|ln| ln.syms).collect(), pos));
        }
        let prog = (
            pos,
            lanes.iter().map(|ln| ln.syms.len()).sum(),
            lanes.iter().map(|ln| ln.state as usize).sum(),
        );
        if Some(prog) != last_prog {
            last_prog = Some(prog);
            last_change = cycle;
        } else if cycle - last_change > 64 {
            return err(format!("no progress (stream truncated or not BCPack BC1) at byte {pos}"));
        }
    }
    err("cycle limit reached".into())
}

// ---- BC7 block rebuild (port of bcpack-rs src/bc7.rs and the helpers of src/format.rs) ---------

const BC7_ALPHABET_BITS: [i64; 16] = [3, 3, 7, 7, 7, 7, 7, 6, 6, 4, 5, 7, 7, 7, 7, 4];
const SUBSETS: [usize; 8] = [3, 2, 3, 2, 1, 1, 1, 2];
const CHANNEL_BITS: [[u32; 4]; 8] = [
    [4, 4, 4, 0],
    [6, 6, 6, 0],
    [5, 5, 5, 0],
    [7, 7, 7, 0],
    [5, 5, 5, 6],
    [7, 7, 7, 8],
    [7, 7, 7, 7],
    [5, 5, 5, 5],
];
const INDEX_BITS: [[u32; 2]; 8] = [[3, 0], [3, 0], [2, 0], [2, 0], [3, 2], [2, 2], [4, 0], [2, 0]];
const PARTITION_BITS: [u32; 8] = [4, 6, 6, 6, 0, 0, 0, 6];
const ANCHOR_2: [u32; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2,
    8, 8, 2, 2, 15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2, 2, 15, 15,
    15, 15, 15, 2, 2, 15,
];
const ANCHOR_3A: [u32; 64] = [
    3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, 3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5, 15,
    15, 8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15, 3, 15, 5, 5, 5, 8, 5, 10, 5, 10, 8, 13,
    15, 12, 3, 3,
];
const ANCHOR_3B: [u32; 64] = [
    15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, 15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6, 10,
    15, 15, 10, 8, 15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, 15, 3, 15, 15, 15, 15, 15, 15,
    15, 15, 15, 15, 3, 15, 15, 8,
];
const INDEX_LANES: [[usize; 4]; 2] = [[11, 12, 13, 14], [6, 7, 8, 10]];
const DICTIONARY_SIZE: usize = 255;

fn interleave(even: u32, odd: u32) -> u32 {
    let mut out = 0;
    for k in 0..4 {
        out |= ((even >> k) & 1) << (2 * k);
        out |= ((odd >> k) & 1) << (2 * k + 1);
    }
    out
}

fn deinterleave(b: u32) -> (u32, u32) {
    let (mut even, mut odd) = (0, 0);
    for k in 0..4 {
        even |= ((b >> (2 * k)) & 1) << k;
        odd |= ((b >> (2 * k + 1)) & 1) << k;
    }
    (even, odd)
}

fn unzigzag(v: u32) -> i64 {
    let v = v as i64;
    if v & 1 != 0 {
        -((v + 1) >> 1)
    } else {
        v >> 1
    }
}

fn residual(v: u32, bits: u32) -> i64 {
    unzigzag(v) & ((1 << bits) - 1)
}

/// (endpoint reference, index reference) from the two reference lane codes.
fn references(d: u32, x: u32) -> (u32, u32) {
    (((x as i64 + unzigzag(d)) & 0xFF) as u32, x)
}

enum Ref {
    Zero,
    Block(usize),
    Dict(usize),
}

/// Where reference r of block i points.
fn source(i: usize, r: u32) -> Ref {
    let r = r as usize;
    if r == 0 {
        Ref::Zero
    } else if r <= i {
        Ref::Block(i - r)
    } else {
        Ref::Dict(r - i - 1)
    }
}

#[derive(Clone, Copy)]
struct Control {
    mode: usize,
    partition: u32,
    rotation: u32,
    index_selection: u32,
}

impl Control {
    fn subsets(&self) -> usize {
        SUBSETS[self.mode]
    }

    fn has_pbits(&self) -> bool {
        matches!(self.mode, 0 | 1 | 3 | 6 | 7)
    }

    /// Bits of the state's R, G, B, A fields: a p-bit widens red, a rotation swaps alpha's width.
    fn precision(&self) -> [u32; 4] {
        let mut p = CHANNEL_BITS[self.mode];
        if self.rotation != 0 {
            p.swap(3, self.rotation as usize - 1);
        } else if self.has_pbits() {
            p[0] += 1;
        }
        p
    }

    fn anchors(&self) -> u32 {
        let part = (self.partition & 63) as usize;
        match self.subsets() {
            2 => 1 | 1 << ANCHOR_2[part],
            3 => 1 | 1 << ANCHOR_3A[part] | 1 << ANCHOR_3B[part],
            _ => 1,
        }
    }
}

fn control_code(e: u32, o: u32) -> usize {
    ((o & 15) << 5 | (e & 31)) as usize
}

/// A block state: subsets, endpoints [3][8] (8-bit, top-aligned), indices [2][16] (4-bit, top-aligned).
#[derive(Clone, Copy, PartialEq)]
struct State {
    subsets: usize,
    ep: [[u8; 8]; 3],
    ix: [[u8; 16]; 2],
}

const ZERO_STATE: State = State { subsets: 0, ep: [[0; 8]; 3], ix: [[0; 16]; 2] };

/// Bits of a state that aren't determined: endpoints (per subset, a bit per column) and indices.
#[derive(Clone, Copy, PartialEq)]
struct Unknown {
    ep: [u32; 3],
    ix: [u32; 2],
}

const ZERO_UNK: Unknown = Unknown { ep: [0; 3], ix: [0; 2] };

/// How many leading bits of a dictionary state's values are determined.
struct Known {
    subsets: bool,
    ep: [[u8; 8]; 3],
    ix: [[u8; 16]; 2],
}

fn controls() -> Result<Vec<Option<Control>>, BcPackError> {
    let mut control = vec![None; 512];
    for &[e, o, mode, partition, rotation, sel] in CONTROL.iter() {
        let code = control_code(e as u32, o as u32);
        if control[code].is_some() {
            return err(format!("bc7: control code ({e}, {o}) twice"));
        }
        control[code] = Some(Control {
            mode: mode as usize,
            partition: partition as u32,
            rotation: rotation as u32,
            index_selection: sel as u32,
        });
    }
    Ok(control)
}

fn dict_state(d: &DictEntry) -> (State, Known) {
    let mut st = ZERO_STATE;
    let mut known = Known { subsets: d.subsets.is_some(), ep: [[0; 8]; 3], ix: [[0; 16]; 2] };
    st.subsets = d.subsets.unwrap_or(0) as usize;
    for r in 0..3 {
        st.ep[r].copy_from_slice(&d.ep[8 * r..8 * r + 8]);
        known.ep[r].copy_from_slice(&d.ep_bits[8 * r..8 * r + 8]);
    }
    for s in 0..2 {
        st.ix[s].copy_from_slice(&d.ix[16 * s..16 * s + 16]);
        known.ix[s].copy_from_slice(&d.ix_bits[16 * s..16 * s + 16]);
    }
    (st, known)
}

/// The lane with the endpoint residuals of subset `row`, channel `ch`, if any.
fn endpoint_lane(subsets: usize, row: usize, ch: usize) -> Option<usize> {
    if row <= 1 && ch == 3 && subsets == 3 {
        return None;
    }
    match (row, ch) {
        (0, _) => Some(2 + ch),
        (1, _) => Some(6 + ch),
        (2, 0) => Some(10),
        (2, 1) if subsets == 3 => Some(5),
        (2, 2) if subsets == 3 => Some(9),
        _ => None,
    }
}

/// The two pixel residuals (left, right) of one index symbol of row `row`.
fn index_pair(sym: u32, row: usize) -> (u32, u32) {
    let (even, odd) = deinterleave(sym & 0xFF);
    if row < 3 {
        (odd, even)
    } else {
        (even, odd)
    }
}

fn channel_order(rotation: u32) -> [usize; 4] {
    let mut o = [0, 1, 2, 3];
    if rotation != 0 {
        o.swap(3, rotation as usize - 1);
    }
    o
}

/// A block state as 16 BC7 bytes.
fn pack(c: &Control, st: &State) -> [u8; 16] {
    let mode = c.mode;
    let subsets = c.subsets();
    let prec = c.precision();
    let mut v: u128 = 0;
    let mut at: u32 = 0;
    let mut put = |value: u64, n: u32| {
        if n > 0 && at < 128 {
            v |= ((value as u128) & ((1u128 << n) - 1)) << at;
        }
        at += n;
    };
    put(1 << mode, mode as u32 + 1);
    put(c.partition as u64, PARTITION_BITS[mode]);
    if mode == 4 || mode == 5 {
        put(c.rotation as u64, 2);
    }
    if mode == 4 {
        put(c.index_selection as u64, 1);
    }
    let field = |row: usize, col: usize, p: u32| (st.ep[row][col] >> (8 - p)) as u64;
    for ch in channel_order(c.rotation) {
        let p = prec[ch];
        if p == 0 {
            continue;
        }
        // red's lowest bit is the p-bit, written later
        let drop = if ch == 0 && c.has_pbits() { 1 } else { 0 };
        for e in 0..2 * subsets {
            put(field(e / 2, 2 * ch + e % 2, p) >> drop, p - drop);
        }
    }
    if mode == 1 {
        for row in 0..subsets {
            put(field(row, 0, prec[0]) & 1, 1); // one shared p-bit per subset
        }
    } else if c.has_pbits() {
        for e in 0..2 * subsets {
            put(field(e / 2, e % 2, prec[0]) & 1, 1);
        }
    }
    let anchors = c.anchors();
    let bits = INDEX_BITS[mode];
    let mut put_set = |s: usize| {
        let b = bits[s];
        for (p, &ix) in st.ix[s].iter().enumerate() {
            put((ix >> (4 - b)) as u64, b - ((anchors >> p) & 1));
        }
    };
    match mode {
        4 => {
            put_set(1);
            put_set(0);
        }
        5 => {
            put_set(0);
            put_set(1);
        }
        _ => put_set(0),
    }
    v.to_le_bytes()
}

/// A reference state, with what of it is known.
struct Pick<'a> {
    st: State,
    known: Option<&'a Known>,
    unk: Unknown,
}

/// Block i's residuals applied to its two reference states: the new state.
fn apply(c: &Control, lanes: &[Vec<u32>], i: usize, er: &Pick, xr: &Pick, unk: &mut Unknown) -> State {
    let subsets = c.subsets();
    let prec = c.precision();
    let mut st = State { subsets, ep: [[0; 8]; 3], ix: [[0; 16]; 2] };
    let common = subsets.min(er.st.subsets);
    let subsets_unknown = er.known.is_some_and(|k| !k.subsets);
    for (ch, &p) in prec.iter().enumerate() {
        if p == 0 {
            continue;
        }
        let mask: i64 = 0xFF >> (8 - p);
        for row in 0..subsets {
            let frm = if row < common { row } else { 0 };
            let lane = endpoint_lane(subsets, row, ch);
            for e in 0..2 {
                let col = 2 * ch + e;
                let res = lane.map_or(0, |l| residual(lanes[l][2 * i + e], p));
                let base = (er.st.ep[frm][col] >> (8 - p)) as i64;
                st.ep[row][col] = ((((base + res) & 0xFF & mask) << (8 - p)) & 0xFF) as u8;
                let bad = match er.known {
                    Some(k) => (k.ep[frm][col] as u32) < p || (subsets_unknown && row > 0),
                    None => (er.unk.ep[frm] >> col) & 1 != 0,
                };
                if bad {
                    unk.ep[row] |= 1 << col;
                }
            }
        }
    }
    let bits = INDEX_BITS[c.mode];
    for s in 0..2 {
        let b = bits[s];
        if b == 0 {
            continue;
        }
        for (row, &lane) in INDEX_LANES[s].iter().enumerate() {
            for half in 0..2 {
                let (left, right) = index_pair(lanes[lane][2 * i + half], row);
                for (h, code) in [left, right].into_iter().enumerate() {
                    let p = 4 * row + 2 * half + h;
                    let res = residual(code, b);
                    let base = (xr.st.ix[s][p] >> (4 - b)) as i64;
                    st.ix[s][p] = ((((base + res) & 0xFF) & (0xF >> (4 - b))) << (4 - b)) as u8;
                    let bad = match xr.known {
                        Some(k) => (k.ix[s][p] as u32) < b,
                        None => (xr.unk.ix[s] >> p) & 1 != 0,
                    };
                    if bad {
                        unk.ix[s] |= 1 << p;
                    }
                }
            }
        }
    }
    st
}

/// Lane symbols of a BC7 chunk -> (n BC7 blocks as bytes, number of unfitted blocks).
fn assemble_bc7(lanes: &[Vec<u32>], n: usize) -> Result<(Vec<u8>, usize), BcPackError> {
    let control = controls()?;
    if DICTIONARY.len() != DICTIONARY_SIZE {
        return err(format!("bc7: {} dictionary entries, need 255", DICTIONARY.len()));
    }
    let dictionary: Vec<(State, Known)> = DICTIONARY.iter().map(dict_state).collect();
    let mut out = vec![0u8; n * 16];
    let mut hist = vec![(ZERO_STATE, ZERO_UNK); 256];
    let mut unfitted = 0;
    let (l0, l1, l15) = (&lanes[0], &lanes[1], &lanes[15]);
    for i in 0..n {
        let (er_i, xr_i) = references(
            interleave(l0[2 * i], l0[2 * i + 1]),
            interleave(l1[2 * i], l1[2 * i + 1]),
        );
        let Some(c) = control[control_code(l15[2 * i], l15[2 * i + 1])] else {
            // Unknown header: nothing can be written, and later blocks that refer to it are unknown too.
            unfitted += 1;
            hist[i & 255] = (ZERO_STATE, Unknown { ep: [0xFF; 3], ix: [0xFFFF; 2] });
            continue;
        };
        let pick = |r: Ref| match r {
            Ref::Zero => Pick { st: ZERO_STATE, known: None, unk: ZERO_UNK },
            Ref::Block(j) => {
                let (st, unk) = hist[j & 255];
                Pick { st, known: None, unk }
            }
            Ref::Dict(k) => {
                let (st, known) = &dictionary[k];
                Pick { st: *st, known: Some(known), unk: ZERO_UNK }
            }
        };
        let e = pick(source(i, er_i));
        let x = pick(source(i, xr_i));
        let mut unk = ZERO_UNK;
        let st = apply(&c, lanes, i, &e, &x, &mut unk);
        if unk != ZERO_UNK {
            unfitted += 1;
        }
        out[i * 16..i * 16 + 16].copy_from_slice(&pack(&c, &st));
        hist[i & 255] = (st, unk);
    }
    Ok((out, unfitted))
}

/// BCPack BC7 chunk bytes (trailing zero padding allowed) -> BC7 blocks in stream order.
///
/// Fails if the stream doesn't decode, or if any block depends on a table value the format
/// research hasn't determined, since that block would come out wrong.
pub fn decode_bc7(chunk: &[u8], unpacked_len: usize) -> Result<Vec<u8>, BcPackError> {
    if unpacked_len % 16 != 0 {
        return err(format!("unpacked length {unpacked_len} is not a whole number of BC7 blocks"));
    }
    let n = unpacked_len / 16;
    let (syms, consumed) = decode_lanes(chunk, &BC7_ALPHABET_BITS, &[2 * n as i64; 16])?;
    if chunk[consumed..].iter().any(|&b| b != 0) {
        return err(format!(
            "non-zero bytes after the end of the stream ({consumed} of {} consumed)",
            chunk.len()
        ));
    }
    let (blocks, unfitted) = assemble_bc7(&syms, n)?;
    if unfitted > 0 {
        return err(format!("{unfitted} blocks depend on undetermined BC7 table values"));
    }
    Ok(blocks)
}
