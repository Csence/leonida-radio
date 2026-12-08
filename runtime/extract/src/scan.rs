//! One pass over audio.rpf that finds both what scan_nested.py and scan_awc.py of the Python
//! extraction found:
//!
//! * every nested RPF9 archive header ('9FPR' at a 4 KB boundary), written to nested_rpf.json as
//!   [offset, toc_size_field, field2, field3, hash];
//! * every AWC container ('ADAT' at any byte), written to awc_index.json as
//!   [offset, stream count, flags, data offset, end, {chunk tag: count}].
//!
//! The AWC rows reproduce scan_awc.py exactly, including what it gets wrong: it skips the u16 index
//! table (flag 0x1) but not the fields that flags 0x40 and 0x20 add, so for those containers its
//! "end" and tag counts are read from the wrong place, and a container whose misread chunk table
//! would run past the end of the file is left out. Only the offset and the flags are used later.
use crate::pyjson;
use indexmap::IndexMap;
use radio_runtime::Source;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One awc_index.json row.
#[derive(Serialize, Deserialize, Clone)]
pub struct AwcRow(
    pub u64,
    pub u32,
    pub u16,
    pub u32,
    pub u64,
    pub IndexMap<String, u32>,
);

pub type NestedRow = [u64; 5];

pub struct Scan {
    pub nested: Vec<NestedRow>,
    pub awc: Vec<AwcRow>,
}

const CHUNK: usize = 64 << 20; // a multiple of 4 KB, so pages line up with the file's

fn le32(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes(b[p..p + 4].try_into().unwrap())
}

pub fn scan(src: &Source, progress: &mut dyn FnMut(f64, &str)) -> std::io::Result<Scan> {
    let size = src.len();
    let finder = memchr::memmem::Finder::new(b"ADAT");
    let mut nested = Vec::new();
    let mut awc = Vec::new();
    let mut base = 0u64;
    while base < size {
        // 3 bytes more, so an 'ADAT' that crosses into the next chunk is still found here.
        let buf = src.read_at(base, CHUNK + 3)?;
        crate::util::pace(buf.len());
        if buf.is_empty() {
            break;
        }
        let own = buf.len().min(CHUNK);
        // Nested archives: whole 4 KB pages only, like the numpy reshape.
        let mut p = 0;
        while p + 4096 <= own {
            if &buf[p..p + 4] == b"9FPR" {
                nested.push([
                    base + p as u64,
                    le32(&buf, p + 4) as u64,
                    le32(&buf, p + 8) as u64,
                    le32(&buf, p + 12) as u64,
                    le32(&buf, p + 16) as u64,
                ]);
            }
            p += 4096;
        }
        for q in finder.find_iter(&buf) {
            if q >= own {
                break;
            }
            if let Some(row) = awc_row(src, &buf, base, q)? {
                awc.push(row);
            }
        }
        base += own as u64;
        progress(
            base as f64 / size as f64,
            &format!(
                "{:.1} of {:.1} GB, {} containers",
                base as f64 / 1e9,
                size as f64 / 1e9,
                awc.len()
            ),
        );
    }
    Ok(Scan { nested, awc })
}

/// `len` bytes at file offset `abs`, from the chunk in memory when they are in it.
fn bytes_at(src: &Source, buf: &[u8], base: u64, abs: u64, len: usize) -> std::io::Result<Vec<u8>> {
    let rel = abs - base;
    if (rel as usize).saturating_add(len) <= buf.len() {
        let r = rel as usize;
        return Ok(buf[r..r + len].to_vec());
    }
    crate::util::pace(len);
    src.read_at(abs, len)
}

fn awc_row(src: &Source, buf: &[u8], base: u64, q: usize) -> std::io::Result<Option<AwcRow>> {
    let p = base + q as u64;
    let h = bytes_at(src, buf, base, p + 4, 12)?;
    if h.len() < 12 {
        return Ok(None);
    }
    let ver = u16::from_le_bytes([h[0], h[1]]);
    let flags = u16::from_le_bytes([h[2], h[3]]);
    let n = le32(&h, 4);
    let doff = le32(&h, 8);
    if ver != 1 || n == 0 || n > 100_000 {
        return Ok(None);
    }
    let mut o = p + 16;
    if flags & 1 != 0 {
        o += 2 * n as u64;
    }
    let ids = bytes_at(src, buf, base, o, 4 * n as usize)?;
    if ids.len() < 4 * n as usize {
        return Ok(None); // a false 'ADAT' hit near the end of the file
    }
    o += 4 * n as u64;
    let total: usize = ids.chunks_exact(4).map(|c| (le32(c, 0) >> 29) as usize).sum();
    let chunks = bytes_at(src, buf, base, o, 8 * total)?;
    if chunks.len() < 8 * total {
        return Ok(None);
    }
    let mut end = 0u64;
    let mut tags: IndexMap<String, u32> = IndexMap::new();
    for c in chunks.chunks_exact(8) {
        let c = u64::from_le_bytes(c.try_into().unwrap());
        let tag = c >> 56;
        let sz = (c >> 28) & 0xfff_ffff;
        let off = c & 0xfff_ffff;
        *tags.entry(pyjson::hex(tag)).or_insert(0) += 1;
        end = end.max(off + sz);
    }
    Ok(Some(AwcRow(p, n, flags, doff, end, tags)))
}

pub fn nested_json(rows: &[NestedRow]) -> String {
    pyjson::dumps(&serde_json::to_value(rows).unwrap(), None, true)
}

pub fn awc_json(rows: &[AwcRow]) -> String {
    let v: Value = serde_json::to_value(rows).unwrap();
    pyjson::dumps(&v, None, true)
}
