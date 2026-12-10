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

// ---- titles the radio table leaves out ------------------------------------------------------------

/// The game's general text table in data.rpf (this build): mission lines, item names and so on, one PRD0
/// resource with its strings inside. It also holds `<track id>S` / `<track id>A` for a few radio tracks
/// that the radio table doesn't name.
const GAME_TEXT_OFFSET: usize = 0x19BE010;
/// A virtual address in a PRD0 resource: 0x50000000 + offset in the resource.
const VIRTUAL_BASE: u64 = 0x5000_0000;

/// {key: value} and the strings of a PRD0 text table that keeps its strings inside the resource, read
/// through the table's descriptor (header +0x38): entry bytes in the high half of +0x20, the entries at
/// +0x28, the strings at +0x38.
fn inline_table(buf: &[u8], pos: usize) -> Option<(HashMap<u32, u64>, Vec<Vec<u8>>)> {
    let (page, _) = inflate_at_large(buf, pos)?;
    if page.get(0x10..0x14) != Some(b"0DRP") {
        return None;
    }
    let u64_at = |o: usize| page.get(o..o + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));
    let desc = u64_at(0x38)?.checked_sub(VIRTUAL_BASE)? as usize;
    let entry_bytes = (u64_at(desc + 0x20)? >> 32) as usize;
    let entries = u64_at(desc + 0x28)?.checked_sub(VIRTUAL_BASE)? as usize;
    let pool = u64_at(desc + 0x38)?.checked_sub(VIRTUAL_BASE)? as usize;
    if entries + entry_bytes > page.len() || pool >= page.len() {
        return None;
    }
    let mut map = HashMap::new();
    for e in (entries..entries + entry_bytes).step_by(16) {
        let key = u32::from_le_bytes(page[e..e + 4].try_into().unwrap());
        let value = u64::from_le_bytes(page[e + 8..e + 16].try_into().unwrap());
        if value != 0 {
            map.insert(key, value);
        }
    }
    let strings = page[pool..].split(|&b| b == 0).map(|s| s.to_vec()).collect();
    Some((map, strings))
}

/// One zlib stream at pos, up to 16 MB.
fn inflate_at_large(buf: &[u8], pos: usize) -> Option<(Vec<u8>, usize)> {
    let input = buf.get(pos..buf.len().min(pos + (16 << 20)))?;
    let z = inflate(input, true, None)?;
    z.eof.then(|| (z.data, pos + z.consumed))
}

/// Letters and digits only, lower case: how titles are compared with the credits.
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Add the titles of tracks the radio table leaves out, from the game's general text table.
///
/// A title is taken only when it is one of the songs in the station credits. The table's string numbers
/// are sometimes one short (where exactly the count drifts isn't known), so of the string at the number
/// and the one after it, the one the credits name is used. The artist comes from the radio table when it
/// has one for the track, else from the general table when it matches the credits, else from the credits.
pub fn fill_from_game_text(buf: &[u8], credits: &[Value], found: &mut Map<String, Value>) -> usize {
    let Some((table, strings)) = inline_table(buf, GAME_TEXT_OFFSET) else {
        return 0;
    };
    let radio = radio_table(buf);
    let mut credited: HashMap<String, (String, String)> = HashMap::new();
    for st in credits {
        for s in st["songs"].as_array().into_iter().flatten() {
            let (t, a) = (s["title"].as_str().unwrap_or(""), s["artist"].as_str().unwrap_or(""));
            if !t.is_empty() {
                credited.entry(norm(t)).or_insert((t.to_string(), a.to_string()));
            }
        }
    }
    let string = |v: u64, d: usize| -> Option<String> {
        if v & 0xff != 1 {
            return None;
        }
        strings.get((v >> 24) as usize + d).map(|s| String::from_utf8_lossy(s).into_owned())
    };
    let mut added = 0;
    for tid in 1..=MAX_TRACK_ID {
        let id = tid.to_string();
        if found.contains_key(&id) {
            continue;
        }
        let Some(&v) = table.get(&joaat(&format!("{tid}S"))) else {
            continue;
        };
        let Some((title, credit_artist)) = (0..2)
            .filter_map(|d| string(v, d))
            .find_map(|t| credited.get(&norm(&t)).map(|(_, a)| (t, a.clone())))
        else {
            continue;
        };
        let artist = radio
            .get(&joaat(&format!("{tid}A")))
            .filter(|a| !a.is_empty())
            .cloned()
            .or_else(|| {
                let v = *table.get(&joaat(&format!("{tid}A")))?;
                (0..2).filter_map(|d| string(v, d)).find(|a| norm(a) == norm(&credit_artist))
            })
            .unwrap_or(credit_artist);
        found.insert(id, json!({"title": title, "artist": artist}));
        added += 1;
    }
    added
}

/// The radio table's {key hash: string} (artists included where the title is missing).
fn radio_table(buf: &[u8]) -> HashMap<u32, String> {
    let Some((keypage, end)) = inflate_at(buf, TITLES_OFFSET) else {
        return HashMap::new();
    };
    let Some((pool, _)) = inflate_at(buf, (end + 15) & !15) else {
        return HashMap::new();
    };
    parse(&keypage, &pool)
}
