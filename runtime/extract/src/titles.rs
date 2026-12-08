//! The radio text table in data.rpf: song title and artist for every track ID (parse_titles.py of
//! the Python extraction it replaced (in the git history)).
//!
//! The game's text tables are PRD0 resources stored as zlib pages (a 2-byte zlib header, at any
//! offset). The radio table is two pages: a 64 KB hash map, then a pool of NUL-separated UTF-8
//! strings.
//!
//!   hash map page   'PRD0' (stored as '0DRP') at 0x10; from 0x60, groups of 16 control bytes
//!                   (0x80 = empty slot, else the low 7 bits of the key) and 16 entries of 16 bytes:
//!                   u32 key, u32 0, u64 value. Value low byte 1: the string is number value >> 24
//!                   in the pool. Other low bytes (4) point elsewhere and aren't used here.
//!   keys            joaat('<track id>S') = song title, joaat('<track id>A') = artist.
//!
//! The table is repeated once per language. The first copy is English, and that's the one read.
use crate::catalog::joaat;
use crate::util::inflate;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// The English radio table's hash-map page in data.rpf (this build).
const TITLES_OFFSET: usize = 0x1C1C010;
const MAX_TRACK_ID: u32 = 99999;
/// A table with fewer titled track IDs isn't the radio table.
const MIN_TITLES: usize = 500;

/// One zlib stream at pos: (data, end position), or None.
fn inflate_at(buf: &[u8], pos: usize) -> Option<(Vec<u8>, usize)> {
    let input = buf.get(pos..buf.len().min(pos + (1 << 20)))?;
    let z = inflate(input, true, None)?;
    z.eof.then(|| (z.data, pos + z.consumed))
}

/// Hash-map page + string pool -> {key hash: string}.
fn parse(keypage: &[u8], pool: &[u8]) -> HashMap<u32, String> {
    let mut table = HashMap::new();
    if keypage.get(0x10..0x14) != Some(b"0DRP") {
        return table;
    }
    let strings: Vec<&[u8]> = pool.split(|&b| b == 0).collect();
    let mut k = 0x60;
    while k + 272 <= keypage.len() {
        let ctrl = &keypage[k..k + 16];
        if ctrl.iter().any(|&c| c > 0x80) {
            break;
        }
        for (j, &c) in ctrl.iter().enumerate() {
            if c == 0x80 {
                continue;
            }
            let e = k + 16 + 16 * j;
            let w = |o: usize| u32::from_le_bytes(keypage[e + o..e + o + 4].try_into().unwrap()) as u64;
            let key = w(0) as u32;
            let value = w(12) << 32 | w(8);
            let n = (value >> 24) as usize;
            if value & 0xff == 1 && n < strings.len() {
                table.insert(key, String::from_utf8_lossy(strings[n]).into_owned());
            }
        }
        k += 272;
    }
    table
}

/// {key hash: string} -> {'<track id>': {'title', 'artist'}} for every track ID with a title.
fn titles(table: &HashMap<u32, String>) -> Map<String, Value> {
    let mut out = Map::new();
    for tid in 1..=MAX_TRACK_ID {
        if let Some(t) = table.get(&joaat(&format!("{tid}S"))).filter(|t| !t.is_empty()) {
            let artist = table.get(&joaat(&format!("{tid}A"))).cloned().unwrap_or_default();
            out.insert(tid.to_string(), json!({"title": t, "artist": artist}));
        }
    }
    out
}

/// The titles of the table whose hash-map page starts at pos (its string pool is the next page).
fn table_at(buf: &[u8], pos: usize) -> Map<String, Value> {
    let Some((keypage, end)) = inflate_at(buf, pos) else {
        return Map::new();
    };
    if keypage.get(0x10..0x14) != Some(b"0DRP") {
        return Map::new();
    }
    let Some((pool, _)) = inflate_at(buf, (end + 15) & !15) else {
        return Map::new();
    };
    titles(&parse(&keypage, &pool))
}

/// Song titles from data.rpf: at the known offset, else the first page that holds the radio table.
pub fn find(buf: &[u8], progress: &mut dyn FnMut(f64, &str)) -> Map<String, Value> {
    let found = table_at(buf, TITLES_OFFSET);
    if found.len() >= MIN_TITLES {
        return found;
    }
    // Different build: try every zlib stream that inflates to a PRD0 hash-map page.
    let size = buf.len();
    for pos in memchr::memchr_iter(0x78, buf) {
        if !matches!(buf.get(pos + 1), Some(0x01 | 0x5e | 0x9c | 0xda)) {
            continue;
        }
        if pos % (4 << 20) < 64 {
            progress(
                pos as f64 / size as f64,
                &format!("searching data.rpf, {:.0} of {:.0} MB", pos as f64 / 1e6, size as f64 / 1e6),
            );
        }
        let Some(head) = inflate(&buf[pos..size.min(pos + 4096)], true, Some(0x20)) else {
            continue;
        };
        if head.data.get(0x10..0x14) == Some(b"0DRP") {
            let found = table_at(buf, pos);
            if found.len() >= MIN_TITLES {
                return found;
            }
        }
    }
    Map::new()
}
