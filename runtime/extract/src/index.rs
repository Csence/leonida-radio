//! The station index that ships with the player: content/runtime_index.json.
//!
//! In runtime mode the library needs only stations.json (where each song, DJ line, ident, ad and
//! news clip is in audio.rpf, with its length and markers). Working that out takes a read of the
//! whole 28.5 GB audio.rpf and of every audio container in it, but for the supported build the
//! answer is always the same. So the player ships it, and a first run in runtime mode checks it
//! against the user's audio.rpf with a few dozen small reads instead of scanning the file.
//!
//! The file holds no audio and no game text: offsets, lengths, marker times and track numbers, under
//! the generic station names the extraction gives ("Station 01"). Credits, song titles and logos are
//! still read from the user's own game files.
//!
//!   {"_about": "...", "audioRpfSize": <size of the audio.rpf it was made from>, "manifest": <stations.json>}
//!
//! `radio_extract make-index <library> <file>` writes it from a library that a full run prepared.
//! Make it again whenever the grouping (defs.rs) or the stations.json layout (export.rs) changes.
use crate::util::{load_json, Fail};
use crate::{parse_src, pyjson, runtime_sources, NEWS_POOL};
use radio_runtime::{awc, Source, Src};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;

pub const FILE: &str = "runtime_index.json";

/// How many containers the check reads (about 4 KB each).
const CHECKS: usize = 48;

const ABOUT: &str = "Where each station's audio is in the supported build's audio.rpf: stations.json as \
                     radio_extract --mode runtime writes it. Made with radio_extract make-index; see \
                     runtime/extract/src/index.rs.";

/// The shipped manifest, if content/ has one made from an audio.rpf of this size.
pub fn load(content: &Path, audio_size: u64) -> Option<Value> {
    let v: Value = load_json(&content.join(FILE))?;
    if v["audioRpfSize"].as_u64() != Some(audio_size) {
        return None;
    }
    let m = v.get("manifest")?;
    (m["stations"].is_array() && m["shared"].is_object()).then(|| m.clone())
}

/// Why the manifest doesn't fit this audio.rpf and these content files, or None when it does.
pub fn check(src: &Source, manifest: &Value, content: &Path, progress: &mut dyn FnMut(f64, &str)) -> Option<String> {
    // Every station the player lists, and both shared pools.
    let have: HashSet<&str> = manifest["stations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s["slug"].as_str())
        .collect();
    let names: serde_json::Map<String, Value> = load_json(&content.join("station_names.json")).unwrap_or_default();
    if let Some(slug) = names.keys().find(|k| !k.starts_with('_') && !have.contains(k.as_str())) {
        return Some(format!("it has no station {slug}"));
    }
    for pool in ["ad", "news"] {
        if manifest["shared"][pool].as_array().is_none_or(Vec::is_empty) {
            return Some(format!("it has no {pool} pool"));
        }
    }

    // A sample of the containers it points at, spread over the whole file, one of them news.
    let mut all: Vec<Src> = Vec::new();
    for s in runtime_sources(manifest).values() {
        match parse_src(s) {
            Some(p) => all.push(p),
            None => return Some(format!("it has a bad source {s:?}")),
        }
    }
    let off = |s: &Src| match *s {
        Src::Stream(o) | Src::BankClip(o, _) => o,
    };
    all.sort_by_key(|s| (off(s), matches!(s, Src::BankClip(..))));
    all.dedup_by_key(|s| off(s));
    if all.is_empty() {
        return Some("it lists no audio".into());
    }
    let mut pick: Vec<Src> = (0..CHECKS).map(|i| all[i * (all.len() - 1) / (CHECKS - 1)]).collect();
    if let Some(news) = all.iter().find(|s| (NEWS_POOL.0..NEWS_POOL.1).contains(&off(s))) {
        pick.push(*news);
    }
    pick.sort_by_key(off);
    pick.dedup_by_key(|s| off(s));
    for (k, s) in pick.iter().enumerate() {
        progress(k as f64 / pick.len() as f64, &format!("Checking the shipped station index: {} of {}", k + 1, pick.len()));
        let ok = match *s {
            Src::Stream(o) => awc::read_streamed(src, o).is_ok_and(|h| !h.channels.is_empty()),
            Src::BankClip(o, clip) => awc::header_bytes(src, o)
                .and_then(|b| awc::parse_header(&b))
                .is_ok_and(|h| clip < h.streams.len()),
        };
        crate::util::pace(4096);
        if !ok {
            return Some(format!("there is no audio container at {}", pyjson::hex(off(s))));
        }
    }
    None
}

/// make-index: content/runtime_index.json from a library prepared by a full run.
pub fn make(library: &Path, out: &Path) -> Result<(), Fail> {
    let manifest: Value = load_json(&library.join("stations.json"))
        .ok_or_else(|| Fail::failed(format!("{} has no readable stations.json", library.display())))?;
    let state: Value = load_json(&library.join("data").join("extract_state.json")).unwrap_or(Value::Null);
    let size = state["source"]["audio.rpf"][0]
        .as_u64()
        .ok_or_else(|| Fail::failed("data/extract_state.json does not say which audio.rpf the library was made from"))?;
    let srcs = runtime_sources(&manifest);
    if srcs.is_empty() || srcs.values().any(|s| parse_src(s).is_none()) {
        return Err(Fail::failed("stations.json has no audio sources: prepare the library with this version first"));
    }
    let v = json!({"_about": ABOUT, "audioRpfSize": size, "manifest": manifest});
    crate::util::write_atomic(out, pyjson::dumps(&v, None, true).as_bytes())?;
    crate::util::log(format!("{} audio files -> {}", srcs.len(), out.display()));
    Ok(())
}
