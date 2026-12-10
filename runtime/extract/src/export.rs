//! Port of export_station.py and export_pool.py of the Python extraction: write each station's songs, DJ lines, idents and ads (and
//! the shared ad and news pools) as Ogg Opus files, and stations.json, which lists them.
//!
//! The audio files are the ones the runtime layer builds (radio_runtime::Runtime::render), so the
//! two audio modes give the player byte-identical files. Files that already exist are skipped, so
//! an interrupted export resumes where it stopped. In runtime mode (write_audio false) only
//! stations.json is written.
use crate::catalog::{Entry, MVal};
use crate::defs::{ClipRef, Defs};
use crate::pyjson::{self, hex, round};
use crate::util::{load_json, log, write_atomic};
use radio_runtime::{Result, Runtime, Src};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub struct Exporter<'a> {
    pub rt: &'a Runtime,
    pub cat: HashMap<u64, &'a Entry>,
    pub out: &'a Path,
    pub write_audio: bool,
}

fn path_of(out: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(out.to_path_buf(), |p, s| p.join(s))
}

/// The channel mapping family in an Ogg Opus file's OpusHead (0 = mono/stereo, 1 = several streams).
fn opus_mapping_family(head: &[u8]) -> Option<u8> {
    let head = &head[..head.len().min(512)];
    let i = memchr::memmem::find(head, b"OpusHead")?;
    head.get(i + 18).copied()
}

impl Exporter<'_> {
    fn write(&self, path: &Path, src: Src) -> Result<()> {
        let bytes = self.rt.render(src)?;
        crate::util::pace(bytes.len());
        write_atomic(path, &bytes)?;
        Ok(())
    }

    /// export_station.export_stream: a streamed container. An existing file is kept, unless it is a
    /// layered container that an older version wrote with two stereo layers in the two ears
    /// (mapping family 1); the fixed export is one stereo stream (family 0).
    fn export_stream(&self, off: u64, path: &Path, nch: usize) -> Result<()> {
        if path.exists() {
            if nch < 2 {
                return Ok(()); // one channel: nothing a layered export could have got wrong
            }
            let mut head = Vec::with_capacity(512);
            std::io::Read::read_to_end(&mut std::io::Read::take(fs::File::open(path)?, 512), &mut head)?;
            if opus_mapping_family(&head) != Some(1) {
                return Ok(());
            }
            let bytes = self.rt.render(Src::Stream(off))?;
            crate::util::pace(bytes.len());
            if opus_mapping_family(&bytes) == Some(1) {
                return Ok(()); // a genuine two-channel stream: already right
            }
            write_atomic(path, &bytes)?;
            return Ok(());
        }
        self.write(path, Src::Stream(off))
    }

    /// export_station.export_clips: numbered clip files in one folder.
    pub fn export_clips(
        &self,
        items: &[ClipRef],
        folder: &str,
        prefix: &str,
        tick: &mut dyn FnMut(&str),
    ) -> Result<Vec<Value>> {
        if self.write_audio {
            fs::create_dir_all(path_of(self.out, folder))?;
        }
        let mut out = Vec::new();
        for (k, &(off, si)) in items.iter().enumerate() {
            let c = self.cat[&off];
            let rel = format!("{folder}/{prefix}_{k:03}.opus");
            let p = path_of(self.out, &rel);
            let mut tag = None;
            let dur = match (si, c) {
                (None, Entry::Stream(s)) => {
                    if self.write_audio {
                        self.export_stream(off, &p, s.nch)?;
                    }
                    s.dur
                }
                (Some(si), Entry::Bank(b)) => {
                    if self.write_audio && !p.exists() {
                        self.write(&p, Src::BankClip(off, si))?;
                    }
                    tag = crate::defs::line_tag(b.streams[si].id);
                    b.streams[si].dur
                }
                _ => return radio_runtime::error::bad(format!("{} is not the kind of container the station list says", hex(off))),
            };
            let src = match si {
                None => hex(off),
                Some(si) => format!("{}:{si}", hex(off)),
            };
            let hr = self.headroom(match si {
                None => Src::Stream(off),
                Some(si) => Src::BankClip(off, si),
            })?;
            let mut entry = json!({"file": rel, "dur": round(dur, 2), "src": src, "headroom": hr});
            if let Some((field, value)) = tag {
                entry[field] = json!(value);
            }
            out.push(entry);
            tick(&rel);
        }
        Ok(out)
    }

    /// How much quieter than its file the game plays a source, in hundredths of a dB (see
    /// radio_runtime::Runtime::headroom). The player turns it into the file's gain.
    fn headroom(&self, src: Src) -> Result<i16> {
        let hr = self.rt.headroom(src)?;
        crate::util::pace(4096);
        Ok(hr)
    }

    fn stream(&self, off: u64) -> Result<&crate::catalog::StreamEntry> {
        match self.cat.get(&off) {
            Some(Entry::Stream(s)) => Ok(s),
            _ => radio_runtime::error::bad(format!("{} is not a streamed container", hex(off))),
        }
    }

    /// export_station.main for every station: the audio and stations.json.
    pub fn stations(&self, defs: &Defs, progress: &mut dyn FnMut(f64, &str)) -> Result<()> {
        let man_path = self.out.join("stations.json");
        let mut manifest: Map<String, Value> = load_json(&man_path)
            .and_then(|v: Value| v.as_object().cloned())
            .unwrap_or_else(|| {
                let mut m = Map::new();
                m.insert("stations".into(), json!([]));
                m.insert("shared".into(), json!({}));
                m
            });
        // drop stations the grouping no longer has
        let known: std::collections::HashSet<&str> = defs.stations.iter().map(|d| d.slug.as_str()).collect();
        let mut done: Map<String, Value> = Map::new();
        if let Some(Value::Array(old)) = manifest.get("stations") {
            for s in old {
                if let Some(slug) = s.get("slug").and_then(Value::as_str) {
                    if known.contains(slug) {
                        done.insert(slug.into(), s.clone());
                    }
                }
            }
        }
        let todo = &defs.stations;
        let mut total: usize = todo
            .iter()
            .map(|st| {
                st.songs.len()
                    + st.clips.values().map(Vec::len).sum::<usize>()
                    + st.mixes.iter().flatten().map(|m| m.parts.len()).sum::<usize>()
            })
            .sum();
        // Always walk the ad pool: files that exist are skipped, missing ones are written again.
        total += defs.shared.ad.len();
        let mut count = 0usize;
        let mut tick = |rel: &str| {
            count += 1;
            if count % 10 == 0 || count == total {
                progress(count as f64 / total.max(1) as f64, &format!("{count} of {total} files · {rel}"));
            }
        };

        let ads = self.export_clips(&defs.shared.ad, "shared/ads", "ad", &mut tick)?;
        log(format!("shared ads {}", ads.len()));
        let shared = manifest.entry("shared").or_insert_with(|| json!({}));
        if !shared.is_object() {
            *shared = json!({});
        }
        shared.as_object_mut().unwrap().insert("ad".into(), Value::Array(ads));

        let order: HashMap<&str, usize> =
            defs.stations.iter().enumerate().map(|(i, s)| (s.slug.as_str(), i)).collect();
        for st in todo {
            let base = format!("stations/{}", st.slug);
            if self.write_audio {
                fs::create_dir_all(path_of(self.out, &format!("{base}/songs")))?;
            }
            let mut songs = Vec::new();
            for &off in &st.songs {
                let c = self.stream(off)?;
                let tid = c.trackid.map(|t| t as i64).unwrap_or(0);
                // a few songs carry no track ID
                let name = if tid != 0 { format!("track_{tid}_{off:x}") } else { format!("stream_{off:x}") };
                let rel = format!("{base}/songs/{name}.opus");
                if self.write_audio {
                    self.export_stream(off, &path_of(self.out, &rel), c.nch)?;
                }
                let mut dj: HashMap<&str, f64> = HashMap::new();
                for m in &c.markers {
                    if m.0 == "dj" {
                        if let MVal::Name(n) = &m.1 {
                            dj.insert(n, m.2 as f64 / 48000.0);
                        }
                    }
                }
                let energy: Vec<Value> = c
                    .markers
                    .iter()
                    .filter(|m| matches!(m.0.as_str(), "low" | "medium" | "high"))
                    .map(|m| json!([round(m.2 as f64 / 48000.0, 2), m.0]))
                    .collect();
                // round(dj.get('intro_start', 0), 2) stays the integer 0 when there is no marker.
                let at = |k: &str, default: Value| match dj.get(k) {
                    Some(&v) => json!(round(v, 2)),
                    None => default,
                };
                let dur = json!(round(c.dur, 2));
                songs.push(json!({
                    "file": rel, "trackid": tid, "dur": c.dur,
                    "intro": [at("intro_start", json!(0)), at("intro_end", json!(0))],
                    "outro": [at("outro_start", dur.clone()), at("outro_end", dur)],
                    "energy": energy, "src": hex(off), "headroom": self.headroom(Src::Stream(off))?,
                }));
                tick(&rel);
            }
            let mut clips = Map::new();
            for (k, v) in &st.clips {
                let list = self.export_clips(v, &format!("{base}/{k}"), k, &mut tick)?;
                clips.insert(k.clone(), Value::Array(list));
            }
            // Long mixes and shows the station plays at scheduled times (see defs::mixes)
            let mut mixes = Vec::new();
            for mx in st.mixes.iter().flatten() {
                let mut parts = Vec::new();
                let mut sum = 0.0;
                for &off in &mx.parts {
                    let c = self.stream(off)?;
                    let tid = c.trackid.map(|t| t as i64).unwrap_or(0);
                    let rel = if tid != 0 {
                        format!("{base}/mixes/mix_{tid}_{off:x}.opus")
                    } else {
                        format!("{base}/mixes/mix_{off:x}.opus")
                    };
                    if self.write_audio {
                        fs::create_dir_all(path_of(self.out, &format!("{base}/mixes")))?;
                        self.export_stream(off, &path_of(self.out, &rel), c.nch)?;
                    }
                    sum += c.dur;
                    let hr = self.headroom(Src::Stream(off))?;
                    parts.push(json!({"file": rel, "trackid": tid, "dur": c.dur, "src": hex(off), "headroom": hr}));
                    tick(&rel);
                }
                mixes.push(json!({"title": mx.title, "dur": round(sum, 2), "parts": parts}));
            }
            let mut entry = json!({
                "name": st.name, "slug": st.slug, "mode": st.mode, "archive": st.archive,
                "songs": songs, "clips": clips,
            });
            if !mixes.is_empty() {
                entry.as_object_mut().unwrap().insert("mixes".into(), Value::Array(mixes));
            }
            done.insert(st.slug.clone(), entry);
            let mut sorted: Vec<Value> = done.values().cloned().collect();
            sorted.sort_by_key(|s| order.get(s["slug"].as_str().unwrap_or("")).copied().unwrap_or(999));
            manifest.insert("stations".into(), Value::Array(sorted));
            write_manifest(&man_path, &manifest)?;
            let counts: Vec<String> = clips
                .iter()
                .map(|(k, v)| format!("{k}: {}", v.as_array().map_or(0, Vec::len)))
                .collect();
            log(format!("{} {} songs {{{}}}", st.slug, st.songs.len(), counts.join(", ")));
        }
        Ok(())
    }

    /// export_pool.main: a shared clip pool (a nested archive of streamed clips) into stations.json.
    pub fn pool(
        &self,
        cat_list: &[Entry],
        lo: u64,
        hi: u64,
        pool: &str,
        progress: &mut dyn FnMut(f64, &str),
    ) -> Result<Vec<Value>> {
        let mut offs: Vec<u64> = cat_list
            .iter()
            .filter(|c| matches!(c, Entry::Stream(_)) && (lo..hi).contains(&c.off()))
            .map(Entry::off)
            .collect();
        offs.sort();
        let items: Vec<ClipRef> = offs.into_iter().map(|o| (o, None)).collect();
        let n = items.len();
        let mut count = 0;
        let mut tick = |rel: &str| {
            count += 1;
            progress(count as f64 / n.max(1) as f64, &format!("{count} of {n} files · {rel}"));
        };
        let clips = self.export_clips(&items, &format!("shared/{pool}"), pool, &mut tick)?;
        let man_path = self.out.join("stations.json");
        let mut man: Map<String, Value> = load_json(&man_path)
            .and_then(|v: Value| v.as_object().cloned())
            .ok_or_else(|| radio_runtime::Error::Format("stations.json could not be read".into()))?;
        let shared = man.entry("shared").or_insert_with(|| json!({}));
        if !shared.is_object() {
            *shared = json!({});
        }
        shared.as_object_mut().unwrap().insert(pool.into(), Value::Array(clips.clone()));
        write_manifest(&man_path, &man)?;
        let mins: f64 = clips.iter().map(|c| c["dur"].as_f64().unwrap_or(0.0)).sum::<f64>() / 60.0;
        log(format!("{pool} {} clips {} min", clips.len(), pyjson::float_repr(round(mins, 1))));
        Ok(clips)
    }
}

fn write_manifest(path: &Path, man: &Map<String, Value>) -> std::io::Result<()> {
    let text = pyjson::dumps(&Value::Object(man.clone()), Some(1), true);
    write_atomic(path, text.as_bytes())
}
