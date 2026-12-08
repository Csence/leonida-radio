//! The station credits (find_credits and parse_credits.py of the Python extraction): the radio section of the
//! game's credits, an RBF0 file stored as raw DEFLATE in data.rpf, parsed into
//! station -> hosts + songs (title, artist, writers, publisher, label).
use crate::util::inflate;
use serde_json::{json, Map, Value};

/// The credits file inside data.rpf (raw DEFLATE), in the supported build.
const CREDITS_OFFSET: usize = 0x987000;
const LIMIT: usize = 64 << 20;

const KEYS: [&str; 10] =
    ["Text", "Title", "Name1", "Name2", "Name3", "Lines", "Item", "type", "RBF0", "uiCreditsPageData"];

/// Inflate the credits file out of data.rpf: at its known offset, else by scanning for it.
pub fn find(data: &[u8], progress: &mut dyn FnMut(f64, &str)) -> Option<Vec<Value>> {
    let at = |pos: usize| data.get(pos..data.len().min(pos + LIMIT)).unwrap_or(&[]);
    if let Some(z) = inflate(at(CREDITS_OFFSET), false, None) {
        if z.eof && memchr::memmem::find(&z.data, b"RADIO HOSTS").is_some() {
            return Some(parse(&z.data));
        }
    }
    // Different build: walk the archive at 16-byte steps and try each position as a DEFLATE stream.
    let size = data.len();
    let mut pos = if data.starts_with(b"9FPR") {
        u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize
    } else {
        0
    } & !15;
    while pos < size {
        if pos % (4 << 20) < 16 {
            progress(
                pos as f64 / size as f64,
                &format!("searching data.rpf, {:.0} of {:.0} MB", pos as f64 / 1e6, size as f64 / 1e6),
            );
        }
        let head = &data[pos..size.min(pos + 4096)];
        if let Some(h) = inflate(head, false, Some(1 << 16)) {
            if h.data.starts_with(b"RBF0") {
                // like zlib's decompress without an eof check: whatever inflates, or nothing on an error
                let raw = inflate(at(pos), false, None).map(|z| z.data).unwrap_or_default();
                if memchr::memmem::find(&raw, b"RADIO HOSTS").is_some()
                    && memchr::memmem::find(&raw, b"uiCreditsLineHeader2").is_some()
                {
                    return Some(parse(&raw));
                }
            }
        }
        pos += 16;
    }
    None
}

/// Runs of 2 or more bytes in [\x20-\x7e\xc2-\xf4\x80-\xbf], decoded as UTF-8 with replacement.
fn tokens(raw: &[u8]) -> Vec<String> {
    let ok = |b: u8| matches!(b, 0x20..=0x7e | 0x80..=0xbf | 0xc2..=0xf4);
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        if !ok(raw[i]) {
            i += 1;
            continue;
        }
        let j = raw[i..].iter().position(|&b| !ok(b)).map_or(raw.len(), |n| i + n);
        if j - i >= 2 {
            out.push(String::from_utf8_lossy(&raw[i..j]).into_owned());
        }
        i = j;
    }
    out
}

struct Song {
    title: String,
    lines: Vec<String>,
}

struct Station {
    station: String,
    hosts: Vec<String>,
    imaging: Vec<String>,
    songs: Vec<Song>,
    other: Map<String, Value>,
}

/// Credits RBF bytes -> [{station, hosts, imaging, songs: [{title, artist, ...}], other}].
pub fn parse(raw: &[u8]) -> Vec<Value> {
    let t: Vec<String> = tokens(raw).into_iter().filter(|x| !KEYS.contains(&x.as_str())).collect();
    let mut stations: Vec<Station> = Vec::new();
    let mut sub: Option<String> = None;
    let mut has_song = false;
    let mut i = 0;
    while i < t.len() {
        let x = t[i].as_str();
        let nxt = t.get(i + 1).cloned().unwrap_or_default();
        let cur = stations.last_mut();
        if x == "uiCreditsLineHeader2" {
            stations.push(Station {
                station: nxt,
                hosts: vec![],
                imaging: vec![],
                songs: vec![],
                other: Map::new(),
            });
            sub = None;
            has_song = false;
            i += 2;
            continue;
        }
        let Some(cur) = cur else {
            i += 1;
            continue;
        };
        if x == "uiCreditsLineHeader3" {
            sub = Some(nxt);
            has_song = false;
            i += 2;
            continue;
        }
        if x == "uiCreditsLineJobTitle" && sub.as_deref() == Some("SONGS") {
            cur.songs.push(Song { title: nxt, lines: vec![] });
            has_song = true;
            i += 2;
            continue;
        }
        if x == "uiCreditsLineMultiName" {
            // gather values until the next element token
            let mut j = i + 1;
            let mut vals = Vec::new();
            while j < t.len() && !t[j].starts_with("uiCredits") {
                vals.push(t[j].clone());
                j += 1;
            }
            match sub.as_deref() {
                Some("SONGS") if has_song => cur.songs.last_mut().unwrap().lines.push(vals.join(", ")),
                Some("RADIO HOSTS") => cur.hosts.extend(vals),
                Some("IMAGING VOICE") => cur.imaging.extend(vals),
                Some(s) if !s.is_empty() => {
                    let e = cur.other.entry(s.to_string()).or_insert_with(|| json!([]));
                    e.as_array_mut().unwrap().extend(vals.into_iter().map(Value::String));
                }
                _ => {}
            }
            i = j;
            continue;
        }
        i += 1;
    }
    // keep only sections that look like radio stations (have songs or hosts)
    stations
        .into_iter()
        .filter(|s| !s.songs.is_empty() || !s.hosts.is_empty())
        .map(|s| {
            let songs: Vec<Value> = s
                .songs
                .into_iter()
                .map(|so| {
                    let l = &so.lines;
                    // l[len('Published by '):] for the first l that starts with 'Published by'
                    let first = |pre: &str| {
                        l.iter()
                            .find(|x| x.starts_with(pre))
                            .map(|x| x.chars().skip(pre.len() + 1).collect::<String>())
                            .unwrap_or_default()
                    };
                    let mut m = Map::new();
                    m.insert("title".into(), json!(so.title));
                    m.insert("artist".into(), json!(l.first().cloned().unwrap_or_default()));
                    let writers = l
                        .iter()
                        .skip(1)
                        .find(|x| x.starts_with('('))
                        .map(|x| x.trim_matches(|c| c == '(' || c == ')').to_string())
                        .unwrap_or_default();
                    m.insert("writers".into(), json!(writers));
                    m.insert("publisher".into(), json!(first("Published by")));
                    m.insert("label".into(), json!(first("Courtesy of")));
                    let extra: Vec<&String> = l
                        .iter()
                        .skip(1)
                        .filter(|x| {
                            !(x.starts_with('(') || x.starts_with("Published by") || x.starts_with("Courtesy of"))
                        })
                        .collect();
                    if !extra.is_empty() {
                        m.insert("extra".into(), json!(extra));
                    }
                    Value::Object(m)
                })
                .collect();
            json!({"station": s.station, "hosts": s.hosts, "imaging": s.imaging, "songs": songs, "other": s.other})
        })
        .collect()
}
