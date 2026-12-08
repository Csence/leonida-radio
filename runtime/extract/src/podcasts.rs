//! Join each podcast episode's segments into one continuous Ogg Opus file (build_podcasts.py of
//! the Python extraction it replaced (in the git history)).
//!
//! Reads podcasts.json (the one shipped in content/, or the library's own copy once there is one):
//!   {"shows": [{"id", "name", "station", "episodes": [{"id", "title", "segments": [file, ...]}]}]}
//! Writes podcasts/<show id>/<episode id>.opus into the library, fills in each episode's "file",
//! "dur" and "chapters" (segment start times), and saves the result as the library's podcasts.json.
//!
//! The segments are already Opus, so their packets are copied as they are, with 0.6 s of silent
//! Opus frames between parts. Episodes whose file already exists and that already have "dur" and
//! "chapters" are skipped.
//!
//! In runtime mode (samples_of given) no file is written: the server joins the segments from
//! audio.rpf when the episode is played, and this only works out "dur" and "chapters", counting
//! each segment's samples through samples_of(segment path).
use crate::pyjson::{self, round};
use crate::util::{log, part_path, Fail};
use radio_runtime::ogg;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::Path;

const RATE: f64 = 48000.0;
/// 30 x 20 ms = 0.6 s between segments
const GAP_FRAMES: usize = 30;
/// One 20 ms stereo CELT frame of digital silence.
const SILENCE: [u8; 3] = [0xFC, 0xFF, 0xFE];

/// Audio packets of an Ogg Opus file (OpusHead and OpusTags left out): oggopus.read_packets.
fn read_packets(path: &Path) -> Result<Vec<Vec<u8>>, Fail> {
    let data = crate::util::read_paced(path)?;
    let mut packets = Vec::new();
    let mut cur = Vec::new();
    let mut p = 0;
    while p + 27 <= data.len() {
        if &data[p..p + 4] != b"OggS" {
            return Err(Fail::failed(format!("ValueError: {}: bad Ogg page at {p}", path.display())));
        }
        let nseg = data[p + 26] as usize;
        let lacing = &data[(p + 27).min(data.len())..(p + 27 + nseg).min(data.len())];
        let mut q = p + 27 + nseg;
        for &l in lacing {
            let l = l as usize;
            cur.extend_from_slice(&data[q.min(data.len())..(q + l).min(data.len())]);
            q += l;
            if l < 255 {
                packets.push(std::mem::take(&mut cur));
            }
        }
        p = q;
    }
    Ok(packets.into_iter().skip(2).collect())
}

/// str() of a JSON value as Python would print it in an f-string.
fn pystr(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

fn build_episode(root: &Path, segments: &[String], out_path: &Path) -> Result<(f64, Vec<Value>), Fail> {
    fs::create_dir_all(out_path.parent().unwrap())?;
    let mut w = ogg::Writer::new(2, 1, 1, &[], 0)?;
    let mut chapters = Vec::new();
    let mut samples: u64 = 0;
    for (k, seg) in segments.iter().enumerate() {
        let path = seg.split('/').fold(root.to_path_buf(), |p, s| p.join(s));
        if !path.exists() {
            return Err(Fail::failed(format!("FileNotFoundError: podcast segment missing: {seg}")));
        }
        if k > 0 {
            for _ in 0..GAP_FRAMES {
                w.add(SILENCE.to_vec(), 960)?;
                samples += 960;
            }
        }
        chapters.push(json!({"part": k + 1, "start": round(samples as f64 / RATE, 2), "src": seg}));
        for pk in read_packets(&path)? {
            let n = ogg::frame_samples(&pk)?;
            w.add(pk, n)?;
            samples += n;
        }
    }
    let tmp = part_path(out_path);
    fs::write(&tmp, w.finish()?)?;
    fs::rename(&tmp, out_path)?;
    Ok((round(samples as f64 / RATE, 2), chapters))
}

/// build_episode's "dur" and "chapters" without writing the file.
fn index_episode(
    segments: &[String],
    samples_of: &dyn Fn(&str) -> Result<u64, Fail>,
) -> Result<(f64, Vec<Value>), Fail> {
    let mut chapters = Vec::new();
    let mut samples: u64 = 0;
    for (k, seg) in segments.iter().enumerate() {
        if k > 0 {
            samples += (GAP_FRAMES * 960) as u64;
        }
        chapters.push(json!({"part": k + 1, "start": round(samples as f64 / RATE, 2), "src": seg}));
        samples += samples_of(seg)?;
    }
    Ok((round(samples as f64 / RATE, 2), chapters))
}

pub fn build(
    root: &Path,
    cfg_path: &Path,
    cfg_out: &Path,
    samples_of: Option<&dyn Fn(&str) -> Result<u64, Fail>>,
    progress: &mut dyn FnMut(f64, &str),
) -> Result<(), Fail> {
    let text = fs::read(cfg_path)?;
    let mut cfg: Value = serde_json::from_slice(&text)
        .map_err(|e| Fail::failed(format!("JSONDecodeError: {}: {e}", cfg_path.display())))?;
    let count: usize = cfg["shows"]
        .as_array()
        .map(|shows| shows.iter().map(|s| s["episodes"].as_array().map_or(0, Vec::len)).sum())
        .unwrap_or(0);
    let mut changed = false;
    let mut i = 0;
    let shows = cfg.get_mut("shows").and_then(Value::as_array_mut).map(std::mem::take).unwrap_or_default();
    let mut new_shows = Vec::with_capacity(shows.len());
    for mut show in shows {
        let (show_id, show_name) = (pystr(&show["id"]), pystr(&show["name"]));
        if let Some(eps) = show.get_mut("episodes").and_then(Value::as_array_mut) {
            for ep in eps.iter_mut() {
                let ep: &mut Map<String, Value> = ep.as_object_mut().ok_or_else(|| Fail::failed("an episode is not an object"))?;
                let out_rel = format!("podcasts/{show_id}/{}.opus", pystr(&ep["id"]));
                let out_path = out_rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s));
                progress(i as f64 / count as f64, &format!("{} of {count} · {show_name} / {}", i + 1, pystr(&ep["title"])));
                i += 1;
                let indexed = ep.get("file").and_then(Value::as_str) == Some(out_rel.as_str())
                    && ep.contains_key("dur")
                    && ep.contains_key("chapters");
                if indexed && (samples_of.is_some() || out_path.exists()) {
                    continue;
                }
                let segments: Vec<String> = ep["segments"]
                    .as_array()
                    .map(|a| a.iter().map(pystr).collect())
                    .unwrap_or_default();
                let (dur, chapters) = match samples_of {
                    Some(f) => index_episode(&segments, f)?,
                    None => build_episode(root, &segments, &out_path)?,
                };
                ep.insert("dur".into(), json!(dur));
                ep.insert("chapters".into(), Value::Array(chapters));
                ep.insert("file".into(), json!(out_rel));
                changed = true;
                log(format!(
                    "{show_name} / {}: {} parts, {:.1} min -> {out_rel}",
                    pystr(&ep["title"]),
                    segments.len(),
                    dur / 60.0
                ));
            }
        }
        new_shows.push(show);
    }
    if let Some(s) = cfg.get_mut("shows") {
        *s = Value::Array(new_shows);
    }
    if changed {
        let text = pyjson::dumps(&cfg, Some(1), false);
        crate::util::write_atomic(cfg_out, text.as_bytes())?;
    }
    progress(1.0, &format!("{count} episodes"));
    Ok(())
}
