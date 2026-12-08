//! Every AWC container in offset order, streamed or bank, with its length, an Opus mode profile and
//! its markers: catalog2.py and catalog.py's markers() of the Python extraction it replaced (in the git history).
//!
//! Opus TOC config 0-11 = SILK, 12-15 = hybrid (speech-leaning), 16-31 = CELT (music-leaning).
use crate::pyjson::{self, round};
use crate::scan::AwcRow;
use radio_runtime::awc::{self, Header};
use radio_runtime::error::{u16_at, u32_at};
use radio_runtime::{Result, Source};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

pub fn joaat(s: &str) -> u32 {
    let mut h: u32 = 0;
    for c in s.to_lowercase().bytes() {
        h = h.wrapping_add(c as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// catalog.NAMES: the marker names and values whose hashes are known.
fn names() -> &'static HashMap<u32, &'static str> {
    static N: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    N.get_or_init(|| {
        [
            "trackid", "dj", "beat", "rockout", "tempo", "intro", "outro", "start", "end",
            "intro_start", "intro_end", "outro_start", "outro_end", "high", "low", "medium", "region",
        ]
        .into_iter()
        .map(|w| (joaat(w), w))
        .collect()
    })
}

/// A marker value: a known name, or the raw number.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum MVal {
    Name(String),
    Num(u64),
}

/// [name (or hex of its hash), value (name or number), position in samples, value as float32].
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Marker(
    pub String,
    pub MVal,
    pub u64,
    #[serde(deserialize_with = "nan_as_null")] pub f64,
);

fn nan_as_null<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    Ok(Option::<f64>::deserialize(d)?.unwrap_or(f64::NAN))
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Prof {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub silk: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub hyb: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub celt: Option<f64>,
    pub stereo: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct StreamEntry {
    pub off: u64,
    pub kind: String,
    pub nch: usize,
    pub dur: f64,
    pub ids: Vec<u32>,
    pub prof: Prof,
    pub trackid: Option<f64>,
    pub markers: Vec<Marker>,
    pub end: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BankStream {
    pub id: u32,
    pub dur: f64,
    pub codec: u8,
    pub prof: Prof,
    pub data: [u64; 2],
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BankEntry {
    pub off: u64,
    pub kind: String,
    pub flags: u16,
    pub n: usize,
    pub end: u64,
    pub streams: Vec<BankStream>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BadEntry {
    pub off: u64,
    pub kind: String,
    pub err: String,
}

/// One catalog2.json entry; the "kind" field says which ("stream", "bank" or "bad").
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum Entry {
    Stream(StreamEntry),
    Bank(BankEntry),
    Bad(BadEntry),
}

impl Entry {
    pub fn off(&self) -> u64 {
        match self {
            Entry::Stream(e) => e.off,
            Entry::Bank(e) => e.off,
            Entry::Bad(e) => e.off,
        }
    }
    pub fn stream(&self) -> Option<&StreamEntry> {
        match self {
            Entry::Stream(e) => Some(e),
            _ => None,
        }
    }
}

fn toc_profile(packets: &[Vec<u8>]) -> Prof {
    let (mut silk, mut hyb, mut celt, mut st) = (0usize, 0usize, 0usize, 0usize);
    for p in packets {
        let t = p.first().copied().unwrap_or(0);
        let cfg = t >> 3;
        if cfg < 12 {
            silk += 1;
        } else if cfg < 16 {
            hyb += 1;
        } else {
            celt += 1;
        }
        st += (t & 4 != 0) as usize;
    }
    let n = packets.len().max(1);
    let r = |x: usize| Some(round(x as f64 / n as f64, 3));
    Prof { silk: r(silk), hyb: r(hyb), celt: r(celt), stereo: st > n / 2 }
}

/// catalog2.bank_packets: a packed list of length-prefixed packets.
fn bank_packets(buf: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    // Errors only past the end of buf, which the loop condition rules out.
    let _ = awc::page_packets(buf, 0, buf.len(), &mut out);
    out
}

/// catalog.markers: the 0xbd chunks of every stream after the first.
fn markers(src: &Source, off: u64, h: &Header) -> Result<Vec<Marker>> {
    let names = names();
    let mut out = Vec::new();
    for s in &h.streams[1..] {
        for c in &s.chunks {
            if c.tag != 0xbd {
                continue;
            }
            let b = src.read_at(off + c.off as u64, c.size)?;
            crate::util::pace(b.len());
            let mut i = 0;
            while i + 15 < c.size {
                let nm = u32_at(&b, i)?;
                let val = u32_at(&b, i + 4)?;
                let pos = u32_at(&b, i + 8)?;
                out.push(Marker(
                    names.get(&nm).map(|s| s.to_string()).unwrap_or_else(|| pyjson::hex(nm as u64)),
                    match names.get(&val) {
                        Some(s) => MVal::Name(s.to_string()),
                        None => MVal::Num(val as u64),
                    },
                    pos as u64,
                    f32::from_bits(val) as f64,
                ));
                i += 16;
            }
        }
    }
    Ok(out)
}

pub fn build(src: &Source, idx: &[AwcRow], progress: &mut dyn FnMut(f64, &str)) -> Result<Vec<Entry>> {
    let mut res = Vec::new();
    for (k, e) in idx.iter().enumerate() {
        if k % 50 == 0 {
            progress(k as f64 / idx.len() as f64, &format!("{k} of {} containers", idx.len()));
        }
        let off = e.0;
        let b = awc::header_bytes(src, off)?;
        crate::util::pace(b.len());
        // awc.parse_header returns None for these: the container is left out.
        let ver = u16_at(&b, 4)?;
        let n = u32_at(&b, 8)?;
        if &b[..4] != b"ADAT" || ver != 1 || n == 0 || n >= 50000 {
            continue;
        }
        let h = match awc::parse_header(&b) {
            Ok(h) => h,
            Err(ex) => {
                res.push(Entry::Bad(BadEntry { off, kind: "bad".into(), err: ex.to_string() }));
                continue;
            }
        };
        let s0 = &h.streams[0];
        if e.2 == 0xff25 || (s0.id == 0 && s0.chunks.iter().any(|c| c.tag == 0x48)) {
            res.push(Entry::Stream(stream_entry(src, off)?));
        } else {
            res.push(Entry::Bank(bank_entry(src, off, &h)?));
        }
    }
    Ok(res)
}

fn stream_entry(src: &Source, off: u64) -> Result<StreamEntry> {
    let h = awc::read_streamed(src, off)?;
    let c = &h.channels;
    let pk0 = if h.data.size < 6_000_000 {
        crate::util::pace(h.data.size);
        awc::channel_packets(src, &h)?.swap_remove(0)
    } else {
        // long: sample channel 0 of the first block only
        let b = src.read_at(off + h.data.off as u64, h.block_size.min(h.data.size))?;
        crate::util::pace(b.len());
        let ne = u32_at(&b, 4)? as i32;
        let mut sum: i64 = 0;
        for i in 0..c.len() {
            sum += u32_at(&b, i * 0x18 + 4)? as i32 as i64;
        }
        let hdr = ((c.len() as i64 * 0x18 + 4 * sum + 0x7ff) & !0x7ff).max(0) as usize;
        let lo = hdr.min(b.len());
        let hi = (hdr as i64 + ne as i64 * 0x800).clamp(lo as i64, b.len() as i64) as usize;
        bank_packets(&b[lo..hi])
    };
    let prof = toc_profile(&pk0);
    let samples = c[0].samples / if prof.stereo { 2 } else { 1 };
    let mk = markers(src, off, &h.header)?;
    let trackid = mk.iter().find(|m| m.0 == "trackid").map(|m| m.3);
    Ok(StreamEntry {
        off,
        kind: "stream".into(),
        nch: c.len(),
        dur: round(samples as f64 / c[0].rate as f64, 2),
        ids: h.header.streams[1..].iter().map(|s| s.id).collect(),
        prof,
        trackid,
        markers: mk,
        end: off + (h.data.off + h.data.size) as u64,
    })
}

fn bank_entry(src: &Source, off: u64, h: &Header) -> Result<BankEntry> {
    let b = src.read_at(off, h.end)?;
    crate::util::pace(b.len());
    let mut streams = Vec::new();
    for (si, s) in h.streams.iter().enumerate() {
        let (Some(fmt), Some(data)) = (s.chunk(0x76), s.chunk(0x55)) else {
            continue;
        };
        let fo = fmt.off;
        let mut samp = u32_at(&b, fo)?;
        let rate = u16_at(&b, fo + 8)?;
        let codec = *b.get(fo + 0x1c).unwrap_or(&0);
        let (d0, dz) = (data.off, data.size);
        let prof = if si < 24 {
            let lo = d0.min(b.len());
            let hi = (d0 + dz).min(b.len());
            toc_profile(&bank_packets(&b[lo..hi]))
        } else {
            let p0 = if dz > 2 { *b.get(d0 + 2).unwrap_or(&0) } else { 0 };
            Prof { silk: None, hyb: None, celt: None, stereo: p0 & 4 != 0 }
        };
        if prof.stereo {
            samp /= 2;
        }
        streams.push(BankStream {
            id: s.id,
            dur: round(samp as f64 / rate.max(1) as f64, 3),
            codec,
            prof,
            data: [d0 as u64, dz as u64],
        });
    }
    Ok(BankEntry {
        off,
        kind: "bank".into(),
        flags: h.flags,
        n: streams.len(),
        end: off + h.end as u64,
        streams,
    })
}

/// catalog2.json as Python writes it (one line, ", " and ": " separators).
pub fn to_json(cat: &[Entry]) -> String {
    let mut out = String::from("[");
    for (i, e) in cat.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(&pyjson::dumps(&serde_json::to_value(e).unwrap(), None, true));
    }
    out.push(']');
    out
}

pub fn from_json(text: &[u8]) -> serde_json::Result<Vec<Entry>> {
    serde_json::from_slice(text)
}
