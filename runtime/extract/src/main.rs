//! radio_extract: extract everything the radio player needs from your own copy of the game, in one go.
//!
//!   radio_extract --game <game folder> --library <folder> --content <content folder>
//!                 [--mode extract|runtime] [--json] [--ignore-version] [--max-mbps <MB/s>]
//!                 [--parent-pid <pid>]
//!   radio_extract dump-textures <pack.ttpf> <out dir> <texture number> [...]
//!   radio_extract make-index <library> <file>     content/runtime_index.json from a prepared library
//!
//! The server runs it (server/main.py --extract passes it the saved settings, and adds the library
//! check to its final "done" message). It reads three files from the game folder (see GAME_FILES)
//! and writes into the library folder: stations/, shared/, podcasts/, logos/*.png, stations.json,
//! podcasts.json, track_titles.json and data/credits_radio.json, plus cached scans in data/ so a
//! re-run only redoes what's missing. The hand-made files that ship with the player (the podcast
//! list, the logo index) are read from the content folder.
//!
//! --mode runtime prepares the library for playing from the game files instead: the same scans,
//! stations.json, credits, titles, logos and podcast index, but no audio files. The server then
//! builds each audio file from audio.rpf when the player asks for it, through the runtime layer
//! (the radio_runtime library this program shares its audio code with). For the supported build
//! the player ships that stations.json (content/runtime_index.json, see index.rs), so runtime mode
//! checks it with a few small reads instead of scanning all of audio.rpf (the scans run only if
//! the check fails).
//!
//! --max-mbps reads the game files at most that fast, with pauses in between, to go easy on a hard
//! disk (each read counts as at least 256 KB, so many small reads are slowed down too).
//!
//! With --json every progress update is printed as one line: '@@' followed by a JSON object, which
//! is what the server reads to drive the player's progress bar. Other lines are plain log output.
//!
//! Exit codes: 0 done, 1 failed, 2 game files not found, 3 different game version, 4 not enough
//! disk space, 130 the server process (--parent-pid) ended.
mod catalog;
mod credits;
mod defs;
mod export;
mod index;
mod logos;
mod podcasts;
mod pyjson;
mod scan;
mod titles;
mod util;

use radio_runtime::{Runtime, Source, Src};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};
use util::{load_json, log, write_atomic, Fail, EXIT_DISK, EXIT_FAILED, EXIT_GAME_MISSING, EXIT_VERSION};

/// The three game files the extraction reads, with their sizes in the build this was made for.
/// Archive offsets, texture numbers and the station keys in the JSON files all belong to that build.
/// (server/library.py has the same list for the setup screen.)
const GAME_FILES: [(&str, u64, &str); 3] = [
    ("audio.rpf", 28543454672, "Radio audio: songs, DJ lines, idents, adverts, news and talk shows"),
    ("data.rpf", 481544304, "Game credits and text: each station's song list and hosts, and the song titles"),
    ("data/ttdb/ui/ttdb_ui.ttpf", 845115648, "UI textures: station logos and podcast covers"),
];
/// Weasel News bulletins, a nested archive in audio.rpf
const NEWS_POOL: (u64, u64) = (0x1c6261000, 0x1d0f84000);
const FULL_EXPORT_BYTES: u64 = 6_000_000_000; // ~4.9 GB of audio + ~0.2 GB of scans, with margin
const RESUME_BYTES: u64 = 1_000_000_000;
const RUNTIME_BYTES: u64 = 500_000_000; // runtime mode: the scans, the manifests and the logos only

// ---- progress ----------------------------------------------------------------------------------

/// key, label, weight (share of the run time, measured on a full run from a hard disk)
const STEPS: [(&str, &str, u32); 9] = [
    ("check", "Checking game files", 1),
    ("scan", "Finding the station archives and audio containers in audio.rpf", 30),
    ("catalog", "Reading every audio container", 26),
    ("defs", "Grouping containers into stations", 1),
    ("stations", "Exporting songs, DJ lines, idents and ads", 30),
    ("news", "Exporting the news bulletins", 2),
    ("credits", "Reading the station credits and song titles from data.rpf", 1),
    ("logos", "Exporting station logos", 2),
    ("podcasts", "Joining podcast episodes", 3),
];

/// Runtime mode writes no audio, so these steps only index and take moments.
fn runtime_step(key: &str) -> Option<(&'static str, u32)> {
    match key {
        "stations" => Some(("Indexing songs, DJ lines, idents and ads", 1)),
        "news" => Some(("Indexing the news bulletins", 1)),
        "podcasts" => Some(("Indexing podcast episodes", 1)),
        _ => None,
    }
}

struct Reporter {
    as_json: bool,
    steps: Vec<(&'static str, &'static str, u32)>,
    total: u32,
    done_weight: u32,
    index: Option<usize>,
    last: Option<Instant>,
    last_print: Option<Instant>,
    t0: Instant,
}

impl Reporter {
    fn new(as_json: bool, runtime: bool) -> Reporter {
        let steps: Vec<_> = STEPS
            .iter()
            .map(|&(k, label, w)| match runtime_step(k).filter(|_| runtime) {
                Some((l, w)) => (k, l, w),
                None => (k, label, w),
            })
            .collect();
        let total = steps.iter().map(|s| s.2).sum();
        Reporter { as_json, steps, total, done_weight: 0, index: None, last: None, last_print: None, t0: Instant::now() }
    }

    fn emit(&self, obj: Value) {
        if self.as_json {
            log(format!("@@{}", pyjson::dumps(&obj, None, true)));
        }
    }

    fn start(&mut self, i: usize) {
        if let Some(prev) = self.index {
            self.done_weight += self.steps[prev].2;
        }
        self.index = Some(i);
        if !self.as_json {
            log(format!("\n[{}/{}] {}", i + 1, self.steps.len(), self.steps[i].1));
        }
        self.update(0.0, "", true);
    }

    fn update(&mut self, frac: f64, detail: &str, force: bool) {
        let now = Instant::now();
        if !force && self.last.is_some_and(|l| now.duration_since(l).as_secs_f64() < 0.25) {
            return;
        }
        self.last = Some(now);
        let i = self.index.unwrap_or(0);
        let (key, label, w) = self.steps[i];
        let frac = frac.clamp(0.0, 1.0);
        let pct = (self.done_weight as f64 + w as f64 * frac) / self.total as f64;
        let elapsed = now.duration_since(self.t0).as_secs_f64();
        self.emit(json!({
            "type": "progress", "step": key, "stepIndex": i, "stepCount": self.steps.len(),
            "label": label, "stepPct": pyjson::round(frac, 4), "pct": pyjson::round(pct, 4), "detail": detail,
            "elapsed": pyjson::round(elapsed, 1),
        }));
        if !self.as_json
            && !detail.is_empty()
            && (force || self.last_print.is_none_or(|l| now.duration_since(l).as_secs_f64() >= 2.0))
        {
            self.last_print = Some(now);
            log(format!("  {:5.1}%  {detail}", pct * 100.0));
        }
    }

    fn progress(&mut self) -> impl FnMut(f64, &str) + '_ {
        move |f, d| self.update(f, d, false)
    }

    fn skip(&mut self, why: &str) {
        self.update(1.0, why, true);
    }
}

// ---- checks ------------------------------------------------------------------------------------

fn game_path(game: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(game.to_path_buf(), |p, s| p.join(s))
}

/// Which game files are in game_dir, and whether their sizes match the supported build
/// (library.check_game).
fn check_game(game: &Path) -> Value {
    let files: Vec<Value> = GAME_FILES
        .iter()
        .map(|&(rel, expected, what)| {
            let size = fs::metadata(game_path(game, rel)).ok().filter(|m| m.is_file()).map(|m| m.len());
            json!({"path": rel, "what": what, "found": size.is_some(), "size": size,
                   "expectedSize": expected, "sizeOk": size == Some(expected)})
        })
        .collect();
    let all = |k: &str| files.iter().all(|f| f[k] == json!(true));
    let (found, size_ok) = (all("found"), all("sizeOk"));
    json!({
        "dir": game.to_string_lossy(), "dirExists": game.is_dir(), "files": files,
        "allFound": found, "versionOk": size_ok,
    })
}

/// Free bytes on the drive that holds `dir`, where the platform says.
#[cfg(windows)]
fn free_space(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    // SAFETY: a NUL-terminated path and three writable u64s.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
    (ok != 0).then_some(avail)
}

#[cfg(not(windows))]
fn free_space(_dir: &Path) -> Option<u64> {
    None // not checked: std has no portable call for it
}

/// Stop at once when the server process ends (the player's window was closed).
#[cfg(windows)]
fn exit_when_process_ends(pid: u32) {
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn WaitForSingleObject(handle: isize, ms: u32) -> u32;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    // SAFETY: plain Win32 calls; the handle stays open for the life of the process.
    let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if handle == 0 {
        return;
    }
    std::thread::spawn(move || {
        // SAFETY: a valid process handle, never closed.
        unsafe { WaitForSingleObject(handle, 0xFFFF_FFFF) };
        std::process::exit(130);
    });
}

#[cfg(unix)]
fn exit_when_process_ends(pid: u32) {
    std::thread::spawn(move || loop {
        if std::os::unix::process::parent_id() != pid {
            std::process::exit(130);
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    });
}

/// audio.rpf's size and modification time: cached scans are reused only for the same file.
fn fingerprint(game: &Path) -> Result<Value, Fail> {
    let m = fs::metadata(game.join("audio.rpf"))?;
    let mtime = match m.modified()?.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64), // int() truncates toward zero
    };
    Ok(json!({"audio.rpf": [m.len(), mtime]}))
}

/// A hand-made file: the library's copy if the extraction wrote one (podcasts.json), else the
/// shipped one.
fn content_file(library: &Path, content: &Path, rel: &str) -> PathBuf {
    let p = library.join(rel);
    if p.is_file() {
        p
    } else {
        content.join(rel)
    }
}

/// Every audio file stations.json lists -> where its audio is in audio.rpf (its "src").
fn runtime_sources(manifest: &Value) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut add = |c: &Value| {
        if let (Some(f), Some(s)) = (c["file"].as_str(), c["src"].as_str()) {
            out.insert(f.to_string(), s.to_string());
        }
    };
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    for st in list(&manifest["stations"]) {
        list(&st["songs"]).iter().for_each(&mut add);
        if let Some(clips) = st["clips"].as_object() {
            clips.values().flat_map(list).for_each(|c| add(&c));
        }
        for mx in list(&st["mixes"]) {
            list(&mx["parts"]).iter().for_each(&mut add);
        }
    }
    if let Some(shared) = manifest["shared"].as_object() {
        shared.values().flat_map(list).for_each(|c| add(&c));
    }
    out
}

/// "0x113d76000" or "0x116a32000:12".
fn parse_src(s: &str) -> Option<Src> {
    let (off, clip) = match s.split_once(':') {
        Some((o, c)) => (o, Some(c.parse::<usize>().ok()?)),
        None => (s, None),
    };
    let off = u64::from_str_radix(off.strip_prefix("0x")?, 16).ok()?;
    Some(match clip {
        Some(c) => Src::BankClip(off, c),
        None => Src::Stream(off),
    })
}

// ---- the run -----------------------------------------------------------------------------------

struct Args {
    game: PathBuf,
    out: PathBuf,
    content: PathBuf,
    as_json: bool,
    ignore_version: bool,
    runtime: bool,
}

fn write_json(path: &Path, v: &Value, indent: Option<usize>, ascii: bool) -> std::io::Result<()> {
    write_atomic(path, pyjson::dumps(v, indent, ascii).as_bytes())
}

fn run(a: &Args, rep: &mut Reporter) -> Result<(), Fail> {
    let (game, out, content) = (&a.game, &a.out, &a.content);
    let data_dir = out.join("data");
    let p_credits = data_dir.join("credits_radio.json");
    let audio = game.join("audio.rpf");

    // 1. game files, version and disk space
    rep.start(0);
    let g = check_game(game);
    let names = |k: &str| {
        let files = g["files"].as_array().unwrap();
        let bad: Vec<&str> = files.iter().filter(|f| f[k] != json!(true)).filter_map(|f| f["path"].as_str()).collect();
        bad.join(", ")
    };
    if g["dirExists"] != json!(true) {
        let msg = format!("The game folder was not found: {}", game.display());
        return Err(Fail::new("game_dir_not_found", msg, EXIT_GAME_MISSING).with_details(g));
    }
    if g["allFound"] != json!(true) {
        let msg = format!("Game files not found in {}: {}", game.display(), names("found"));
        return Err(Fail::new("game_files_missing", msg, EXIT_GAME_MISSING).with_details(g));
    }
    if g["versionOk"] != json!(true) && !a.ignore_version {
        let msg = format!(
            "These game files are from a different game version than the one this player supports: {}. \
             Station names, logos and podcasts are matched to that version, so the result would be incomplete.",
            names("sizeOk")
        );
        return Err(Fail::new("version_mismatch", msg, EXIT_VERSION).with_details(g));
    }
    fs::create_dir_all(&data_dir)?;
    let need = if a.runtime {
        RUNTIME_BYTES
    } else if out.join("stations.json").exists() {
        RESUME_BYTES
    } else {
        FULL_EXPORT_BYTES
    };
    if let Some(free) = free_space(out) {
        if free < need {
            let msg = format!(
                "Not enough free disk space in {}: {:.1} GB free, about {:.0} GB needed.",
                out.display(),
                free as f64 / 1e9,
                need as f64 / 1e9
            );
            return Err(Fail::new("disk_space", msg, EXIT_DISK).with_details(json!({"free": free, "needed": need})));
        }
    }
    rep.update(1.0, "All game files found", true);

    // Steps 2-6: where every station's audio is in audio.rpf (stations.json), and the audio itself
    // in extract mode. In runtime mode the shipped index usually has it already.
    let src = Source::open(&audio)?;
    let rt = Runtime::open(&audio)?;
    let fp = fingerprint(game)?;
    let shipped = if a.runtime && g["versionOk"] == json!(true) {
        index::load(content, src.len())
    } else {
        None
    };
    rep.start(1);
    let shipped = shipped.filter(|m| match index::check(&src, m, content, &mut rep.progress()) {
        None => true,
        Some(why) => {
            log(format!("The station index that ships with the player doesn't fit ({why}): scanning audio.rpf instead."));
            false
        }
    });
    match shipped {
        Some(manifest) => use_shipped(&data_dir, out, &fp, &manifest, rep)?,
        None => scan_and_export(a, rep, &src, &rt, &fp)?,
    }

    // 7. credits and song titles
    rep.start(6);
    let titles_path = out.join("track_titles.json");
    if p_credits.is_file() && titles_path.is_file() {
        rep.skip("Already extracted");
    } else {
        let data = util::read_paced(&game.join("data.rpf"))?;
        if !p_credits.is_file() {
            let credits = credits::find(&data, &mut rep.progress()).ok_or_else(|| {
                Fail::new("credits_not_found", "The station credits were not found in data.rpf.", EXIT_FAILED)
            })?;
            let n = credits.len();
            write_json(&p_credits, &Value::Array(credits), Some(1), false)?;
            rep.update(0.5, &format!("{n} stations in the credits"), true);
        }
        if !titles_path.is_file() {
            let mut found = titles::find(&data, &mut rep.progress());
            // a few tracks are named only in the game's general text table (checked against the credits)
            let credits: Vec<Value> = load_json(&p_credits).unwrap_or_default();
            let extra = titles::fill_from_game_text(&data, &credits, &mut found);
            if extra > 0 {
                log(format!("{extra} more song titles from the game's general text"));
            }
            if !found.is_empty() {
                let n = found.len();
                write_json(&titles_path, &Value::Object(found), Some(1), false)?;
                rep.update(1.0, &format!("{n} song titles"), true);
            } else {
                // Optional: without it the player shows track numbers (and the shipped by-ear titles).
                log("song titles not found in data.rpf");
                rep.update(1.0, "Song titles not found", true);
            }
        }
    }

    // 8. logos (content/logos/logos.json says which; only the images are written)
    rep.start(7);
    let wanted: serde_json::Map<String, Value> =
        load_json(&content.join("logos").join("logos.json")).unwrap_or_default();
    let have = |rel: &str| game_path(out, rel).is_file();
    if !wanted.is_empty() && wanted.values().all(|r| r.as_str().is_some_and(have)) {
        rep.skip("Already exported");
    } else {
        logos::export(&game_path(game, "data/ttdb/ui/ttdb_ui.ttpf"), out, &mut rep.progress())?;
    }

    // 9. podcasts
    rep.start(8);
    let cfg = content_file(out, content, "podcasts.json");
    let cfg_out = out.join("podcasts.json");
    if a.runtime {
        // The episode files aren't written: count each part's samples from audio.rpf for the chapter times.
        let manifest: Value = load_json(&out.join("stations.json")).unwrap_or(json!({}));
        let src_of = runtime_sources(&manifest);
        let samples_of = |seg: &str| -> Result<u64, Fail> {
            let src = src_of.get(seg).and_then(|s| parse_src(s)).ok_or_else(|| {
                let msg = format!("A podcast part is not in stations.json: {seg}");
                Fail::new("podcast_segment_unknown", msg, EXIT_FAILED)
            })?;
            let n = rt.samples(src)?;
            util::pace(0);
            Ok(n)
        };
        podcasts::build(out, &cfg, &cfg_out, Some(&samples_of), &mut rep.progress())?;
    } else {
        podcasts::build(out, &cfg, &cfg_out, None, &mut rep.progress())?;
    }

    rep.done_weight = rep.total;
    let elapsed = rep.t0.elapsed().as_secs_f64();
    rep.emit(json!({"type": "done", "pct": 1, "elapsed": pyjson::round(elapsed, 1)}));
    if !a.as_json {
        log(format!("\nDone in {:.1} min.", elapsed / 60.0));
    }
    Ok(())
}

/// Steps 2-6 the long way: scan audio.rpf (or reuse the cached scans), group the containers into
/// stations and write stations.json, and in extract mode the audio files.
fn scan_and_export(a: &Args, rep: &mut Reporter, src: &Source, rt: &Runtime, fp: &Value) -> Result<(), Fail> {
    let (out, data_dir) = (&a.out, a.out.join("data"));
    // Cached scans are reused only if audio.rpf is the same file they were made from.
    let state_path = data_dir.join("extract_state.json");
    let mut cache_ok = load_json::<Value>(&state_path).is_some_and(|s| s.get("source") == Some(fp));
    let p_nested = data_dir.join("nested_rpf.json");
    let p_awc = data_dir.join("awc_index.json");
    let p_catalog = data_dir.join("catalog2.json");
    let p_defs = data_dir.join("defs.json");
    // written after each scan, so a cancelled run keeps the scans that finished
    let record = || write_json(&state_path, &json!({"source": fp}), None, true);

    // 2. one pass over audio.rpf: the nested archives and the audio containers
    let mut awc_rows: Option<Vec<scan::AwcRow>> = None;
    let mut nested: Option<Vec<scan::NestedRow>> = None;
    if cache_ok && p_nested.is_file() && p_awc.is_file() {
        rep.skip("Already scanned");
    } else {
        // Everything after a rescan is rebuilt too: drop the later scans before recording the new source.
        for p in [&p_nested, &p_awc, &p_catalog] {
            if p.exists() {
                fs::remove_file(p)?;
            }
        }
        cache_ok = false;
        let s = scan::scan(src, &mut rep.progress())?;
        write_atomic(&p_nested, scan::nested_json(&s.nested).as_bytes())?;
        write_atomic(&p_awc, scan::awc_json(&s.awc).as_bytes())?;
        record()?;
        nested = Some(s.nested);
        awc_rows = Some(s.awc);
    }

    // 3. every container
    rep.start(2);
    let mut cat_list: Option<Vec<catalog::Entry>> = None;
    if cache_ok && p_catalog.is_file() {
        rep.skip("Already scanned");
    } else {
        let idx = match awc_rows.take() {
            Some(r) => r,
            None => load_json(&p_awc).ok_or_else(|| {
                Fail::failed("data/awc_index.json could not be read. Delete the data folder and try again.")
            })?,
        };
        let cat = catalog::build(src, &idx, &mut rep.progress())?;
        write_atomic(&p_catalog, catalog::to_json(&cat).as_bytes())?;
        record()?;
        cat_list = Some(cat);
    }

    // 4. stations
    rep.start(3);
    rep.update(0.1, "Loading the catalog", true);
    let cat_list = match cat_list {
        Some(c) => c,
        None => fs::read(&p_catalog).ok().and_then(|t| catalog::from_json(&t).ok()).ok_or_else(|| {
            Fail::new(
                "catalog_unreadable",
                "data/catalog2.json could not be read. Delete the data folder and try again.",
                EXIT_FAILED,
            )
        })?,
    };
    if !cat_list.iter().any(|c| matches!(c, catalog::Entry::Stream(_))) {
        return Err(Fail::new(
            "no_audio",
            "No radio audio was found in audio.rpf. Check that it is the game's own audio.rpf.",
            EXIT_FAILED,
        ));
    }
    let nested = match nested {
        Some(n) => n,
        None => load_json(&p_nested).ok_or_else(|| {
            Fail::failed("data/nested_rpf.json could not be read. Delete the data folder and try again.")
        })?,
    };
    let defs = defs::build(&cat_list, &nested, &mut |s| log(s));
    write_atomic(&p_defs, defs.to_json().as_bytes())?;
    rep.update(1.0, "Stations grouped", true);

    // 5. audio export
    let ex = export::Exporter {
        rt,
        cat: cat_list.iter().map(|c| (c.off(), c)).collect(),
        out,
        write_audio: !a.runtime,
    };
    rep.start(4);
    ex.stations(&defs, &mut rep.progress())?;

    // 6. news
    rep.start(5);
    ex.pool(&cat_list, NEWS_POOL.0, NEWS_POOL.1, "news", &mut rep.progress())?;
    Ok(())
}

/// Steps 2-6 from the shipped index (runtime mode): stations.json as a full run would write it.
fn use_shipped(data_dir: &Path, out: &Path, fp: &Value, manifest: &Value, rep: &mut Reporter) -> Result<(), Fail> {
    let state_path = data_dir.join("extract_state.json");
    if load_json::<Value>(&state_path).is_none_or(|s| s.get("source") != Some(fp)) {
        // Scans of another audio.rpf must not pass for this one's later (extract mode trusts them).
        for f in ["nested_rpf.json", "awc_index.json", "catalog2.json"] {
            let p = data_dir.join(f);
            if p.exists() {
                fs::remove_file(p)?;
            }
        }
    }
    write_json(&out.join("stations.json"), manifest, Some(1), true)?;
    // what library.runtime_problem compares audio.rpf with
    write_json(&state_path, &json!({"source": fp}), None, true)?;
    rep.skip("The station index that ships with the player fits this audio.rpf");
    for (i, why) in [(2, "Not needed"), (3, "Not needed"), (4, "Indexed"), (5, "Indexed")] {
        rep.start(i);
        rep.skip(&format!("{why}: from the shipped station index"));
    }
    Ok(())
}

const USAGE: &str = "usage: radio_extract --game <game folder> --library <folder> --content <content folder>
                     [--mode extract|runtime] [--json] [--ignore-version] [--max-mbps <MB/s>]
                     [--parent-pid <pid>]
       radio_extract dump-textures <pack.ttpf> <out dir> <texture number> [...]
       radio_extract make-index <library> <file>";

fn usage_error(msg: &str) -> i32 {
    eprintln!("{USAGE}\nradio_extract: error: {msg}");
    2
}

fn real_main() -> i32 {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(String::as_str) == Some("dump-textures") {
        if argv.len() < 4 {
            return usage_error("dump-textures needs a pack, a folder and texture numbers");
        }
        let Ok(idx) = argv[3..].iter().map(|s| s.parse()).collect::<Result<Vec<usize>, _>>() else {
            return usage_error("texture numbers are whole numbers");
        };
        return match logos::dump(Path::new(&argv[1]), Path::new(&argv[2]), &idx) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("ERROR: {}", e.message);
                e.exit
            }
        };
    }
    if argv.first().map(String::as_str) == Some("make-index") {
        if argv.len() != 3 {
            return usage_error("make-index needs a library folder and the file to write");
        }
        return match index::make(Path::new(&argv[1]), Path::new(&argv[2])) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("ERROR: {}", e.message);
                e.exit
            }
        };
    }
    let (mut game, mut library, mut content) = (None, None, None);
    let (mut as_json, mut ignore_version, mut mode, mut parent) = (false, false, "extract".to_string(), None);
    let mut it = argv.into_iter();
    while let Some(arg) = it.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = || inline.clone().or_else(|| it.next());
        match name.as_str() {
            "--game" => game = value(),
            "--library" => library = value(),
            "--content" => content = value(),
            "--mode" => mode = value().unwrap_or_default(),
            "--parent-pid" => parent = value().and_then(|v| v.parse::<u32>().ok()),
            "--max-mbps" => match value().and_then(|v| v.parse::<f64>().ok()) {
                Some(v) => util::set_read_limit(v),
                None => return usage_error("--max-mbps needs a number of MB/s"),
            },
            "--json" => as_json = true,
            "--ignore-version" => ignore_version = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return 0;
            }
            other => return usage_error(&format!("unrecognized argument: {other}")),
        }
    }
    if mode != "extract" && mode != "runtime" {
        return usage_error("--mode is extract or runtime");
    }
    let (Some(game), Some(library), Some(content)) = (game, library, content) else {
        return usage_error("--game, --library and --content are required");
    };
    if let Some(pid) = parent {
        exit_when_process_ends(pid);
    }
    let abs = |p: String| std::path::absolute(&p).unwrap_or_else(|_| PathBuf::from(p));
    let a = Args {
        game: abs(game),
        out: abs(library),
        content: abs(content),
        as_json,
        ignore_version,
        runtime: mode == "runtime",
    };
    let mut rep = Reporter::new(as_json, a.runtime);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&a, &mut rep))).unwrap_or_else(|p| {
        let msg = p
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_else(|| "unknown error".into());
        Err(Fail::failed(format!("internal error: {msg}")))
    });
    match result {
        Ok(()) => 0,
        Err(e) => {
            if as_json {
                let obj = json!({"type": "error", "code": e.code, "message": e.message, "details": e.details});
                log(format!("@@{}", pyjson::dumps(&obj, None, true)));
            } else {
                eprintln!("\nERROR: {}", e.message);
            }
            e.exit
        }
    }
}

fn main() {
    std::process::exit(real_main());
}
