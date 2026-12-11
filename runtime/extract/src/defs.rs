//! Group the catalogued AWC containers into stations using the nested RPF9 archive boundaries
//! (build_defs.py of the Python extraction it replaced (in the git history)).
//!
//! Each radio station in audio.rpf is its own nested archive: streamed songs (with trackid + dj
//! markers), short streamed clips, and one Opus speech bank of DJ lines. Small archives that follow
//! a station are add-on packs (extra songs + their DJ lines) and are merged into it. Talk-format
//! archives (long segments sharing a few trackids, no dj markers) become 'talk' stations that play
//! their segments in order.
//!
//! DJ line names are joaat hashes; recovered so far: dj_intro_NN, dj_outro_NN, dj_to_news_NN, and
//! inside dj_general dj_weather_good_NN, dj_weather_bad_NN and dj_tod_morning/afternoon/evening_NN
//! (see line_tag), and dj_intro_<song>_NN / dj_outro_<song>_NN, the lines about each song, which
//! content/dj_track_cues.json lists (research/tools/dj_track_cues.py).
use crate::catalog::{joaat, Entry, StreamEntry};
use crate::pyjson::{self, hex, round0};
use crate::scan::NestedRow;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// The tag stations.json gives a DJ line the game says only in a certain situation, by its stream ID:
/// ("weather", "good" | "bad") for dj_weather_good_NN (sunshine and heat) and dj_weather_bad_NN (rain and
/// storms), ("tod", "morning" | "afternoon" | "evening") for dj_tod_<part of day>_NN. The game says them
/// over a song's intro or outro, in place of the usual line (radio_rules.json "djLines"). They stay in
/// dj_general, so no file is renamed; the player tells them apart by the tag.
pub fn line_tag(id: u32) -> Option<(&'static str, &'static str)> {
    static T: OnceLock<HashMap<u32, (&'static str, &'static str)>> = OnceLock::new();
    T.get_or_init(|| {
        [
            ("dj_weather_good", ("weather", "good")),
            ("dj_weather_bad", ("weather", "bad")),
            ("dj_tod_morning", ("tod", "morning")),
            ("dj_tod_afternoon", ("tod", "afternoon")),
            ("dj_tod_evening", ("tod", "evening")),
            ("dj_tod_night", ("tod", "night")),
        ]
        .into_iter()
        .flat_map(|(b, t)| (1..100).map(move |n| (joaat(&format!("{b}_{n:02}")) & 0x1fff_ffff, t)))
        .collect()
    })
    .get(&id)
    .copied()
}

/// 215 stereo 25-70 s clips with no songs: the shared advert pool.
const AD_ARCHIVE: u64 = 0x1effae000;
pub const CLIP_KEYS: [&str; 7] =
    ["dj_intro", "dj_outro", "dj_to_news", "dj_general", "dj_solo", "ident", "station_ad"];

// Archives that start a station of their own even though they look like an add-on (small, no DJ,
// right after another station). Radio On-U (no DJ, 16 songs) sits right after Radio La Ola: its two
// archives (11 + 5 songs, track IDs 22xx and 41xx) were being merged into La Ola, whose own archive
// holds exactly La Ola's 25 credited songs.
const OWN_STATION: [u64; 1] = [0x1eb2fe000]; // Radio On-U; the 5-song archive 0x1eeb58000 after it joins it

// Long single-track archives that are a whole station rather than a long-form mix. The Vault is a
// hidden station that plays one continuous 84-minute house mix (track ID 3201); its credited songs
// (XTC, Simulation, My Computer, Personal, Different Side, Baby...) are heard in it in credits order.
const MIX_STATION: [u64; 1] = [0x150349000]; // The Vault

// Streams with no track ID (or in the long-form pile) that belong to a station. Each was identified
// by ear (research/tools transcripts); the evidence is noted. Offsets are container offsets in
// audio.rpf.
const EXTRA_SONGS: [(u64, &str); 5] = [
    (0x271631000, "st_26c415000"), // Worldwide FM: an 8-min song in its own archive
    (0x1ed4cc000, "st_1eb2fe000"), // Radio On-U: two reggae tracks in its own archive, just over clip length
    (0x1ed83b000, "st_1eb2fe000"),
    (0x1d6f0c000, "st_1d154c000"), // Fuck, Marry, Murder episode 14001 (opens with the show's intro)
    (0x1d908a000, "st_1d154c000"), // Fuck, Marry, Murder episode 14004
];
const EXTRA_CLIPS: [(u64, &str, &str); 2] = [
    (0x164cf1000, "st_160805000", "dj_solo"), // Emotion 98.3: Doug Van Dyke reads listener letters
    (0x165b06000, "st_160805000", "dj_solo"),
];

/// Long mixes and DJ sets a station plays at scheduled times, in play order. Each part is one stream.
fn mixes() -> Vec<(&'static str, Vec<(&'static str, Vec<u64>)>)> {
    vec![
        // "You listen to Vice City's Worldwide FM, I'm Gilles Peterson"
        ("st_26c415000", vec![("Gilles Peterson mix", vec![0x264d72000])]),
        // "...a reggae mix, that's our perfect recipe here on Radio On-U"
        ("st_1eb2fe000", vec![("Radio On-U reggae mix", vec![0x1e81b1000])]),
        // "I'm in this ... with Michael Brun, we in a mix"; track ID 2409 is in the station's 24xx range
        ("st_18a5f8000", vec![("Michael Brun mix", vec![0x187ed1000])]),
        (
            "st_235918000",
            vec![
                // DJ Stevie J live set ("...we invite Stevie... easy, Stevie"); VCRR's idents name him
                // its DJ. Four parts in one archive: set, crowd, set, set.
                ("DJ Stevie J live set", vec![0x132fbb000, 0x1364c0000, 0x136b58000, 0x13a763000]),
                // Bodega the DJ: 100-min mix of his credited songs (Rake It Up, Outside, GASS...) plus
                // his "Ooh, bodega!" drops. Not named on air; credited next to DJ Stevie J, so placed
                // on VCRR.
                ("Bodega the DJ mix", vec![0x1327ce000, 0x132a38000, 0x12c3ac000]),
            ],
        ),
    ]
}

/// A clip: [container offset, bank clip index or null for a whole streamed container].
pub type ClipRef = (u64, Option<usize>);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Mix {
    pub title: String,
    pub parts: Vec<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct StationDef {
    pub slug: String,
    pub archive: String,
    pub mode: String,
    pub songs: Vec<u64>,
    pub clips: IndexMap<String, Vec<ClipRef>>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub mixes: Option<Vec<Mix>>,
    #[serde(default)]
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Shared {
    pub ad: Vec<ClipRef>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Defs {
    pub shared: Shared,
    pub stations: Vec<StationDef>,
}

impl Defs {
    /// defs.json as build_defs.py writes it (indent=1).
    pub fn to_json(&self) -> String {
        pyjson::dumps(&serde_json::to_value(self).unwrap(), Some(1), true)
    }
}

fn has_dj(c: &StreamEntry) -> bool {
    c.markers.iter().any(|m| m.0 == "dj")
}

fn empty_clips() -> IndexMap<String, Vec<ClipRef>> {
    CLIP_KEYS.iter().map(|k| (k.to_string(), Vec::new())).collect()
}

struct Info<'a> {
    i: usize,
    off: u64,
    songs: Vec<&'a StreamEntry>,
    clips: IndexMap<String, Vec<ClipRef>>,
    tids: HashSet<i64>,
    talk: bool,
    longform: bool,
}

/// A station while it is being built: the definition plus build_defs' _last and _prefixes.
struct Building {
    def: StationDef,
    last: usize,
    prefixes: HashSet<i64>,
}

fn station(off: u64, mode: &str, songs: Vec<u64>, clips: IndexMap<String, Vec<ClipRef>>) -> StationDef {
    StationDef {
        slug: format!("st_{off:x}"),
        archive: hex(off),
        mode: mode.into(),
        songs,
        clips,
        mixes: None,
        name: String::new(),
    }
}

fn prefixes(tids: &HashSet<i64>) -> HashSet<i64> {
    tids.iter().map(|t| t.div_euclid(100)).collect()
}

pub fn build(cat: &[Entry], nested: &[NestedRow], log: &mut dyn FnMut(String)) -> Defs {
    let dj_names: HashMap<u32, &str> = ["dj_intro", "dj_outro", "dj_to_news"]
        .iter()
        .flat_map(|b| (0..100).map(move |k| (joaat(&format!("{b}_{k:02}")) & 0x1fff_ffff, *b)))
        .collect();
    let mut nested = nested.to_vec();
    nested.sort();
    let mut cat: Vec<&Entry> = cat.iter().collect();
    cat.sort_by_key(|c| c.off());
    let offs: Vec<u64> = cat.iter().map(|c| c.off()).collect();
    let offs_set: HashSet<u64> = offs.iter().copied().collect();
    let arch = |i: usize| -> &[&Entry] {
        let a = nested[i][0];
        let b = if i + 1 < nested.len() { nested[i + 1][0] } else { 1 << 42 };
        &cat[offs.partition_point(|&o| o < a)..offs.partition_point(|&o| o < b)]
    };

    let mut ads = Vec::new();
    for (i, n) in nested.iter().enumerate() {
        if n[0] == AD_ARCHIVE {
            for c in arch(i) {
                if let Entry::Stream(s) = c {
                    ads.push((s.off, None));
                }
            }
        }
    }

    let mut infos = Vec::new();
    for i in 0..nested.len() {
        let a = arch(i);
        let songs: Vec<&StreamEntry> =
            a.iter().filter_map(|c| c.stream()).filter(|s| s.trackid.is_some()).collect();
        if songs.is_empty() {
            continue;
        }
        let mut clips = empty_clips();
        for c in a {
            match c {
                Entry::Bank(b) => {
                    for (si, s) in b.streams.iter().enumerate() {
                        if s.dur < 0.8 || s.prof.stereo {
                            continue;
                        }
                        let k = dj_names.get(&s.id).copied().unwrap_or("dj_general");
                        clips[k].push((b.off, Some(si)));
                    }
                }
                Entry::Stream(s) if s.trackid.is_none() => {
                    if !s.prof.stereo {
                        clips["dj_solo"].push((s.off, None));
                    } else if s.dur < 25.0 {
                        clips["ident"].push((s.off, None));
                    } else if s.dur < 200.0 {
                        clips["station_ad"].push((s.off, None));
                    }
                }
                _ => {}
            }
        }
        let tids: HashSet<i64> = songs.iter().map(|s| s.trackid.unwrap() as i64).collect();
        let marked = songs.iter().filter(|s| has_dj(s)).count();
        let min_tid = *tids.iter().min().unwrap();
        let talk = marked == 0 && ((tids.len() <= 3 && songs.len() >= 6) || min_tid >= 10000);
        let longform = marked == 0 && !talk && songs.iter().all(|s| s.dur > 1200.0);
        infos.push(Info { i, off: nested[i][0], songs, clips, tids, talk, longform });
    }

    let mix_offs: HashSet<u64> =
        mixes().into_iter().flat_map(|(_, v)| v.into_iter().flat_map(|(_, p)| p)).collect();
    let mut stations: Vec<Building> = Vec::new();
    let mut talk_shows: Vec<(&Info, Vec<&StreamEntry>)> = Vec::new();
    let mut longform: Vec<&StreamEntry> = Vec::new();
    // track ID -> lengths already placed. A stream with the same track ID and the same length (within 0.05 s) is
    // a second copy of the same audio and is left out. Rounding the length to whole seconds wasn't enough: some
    // different streams share a track ID and differ by a fraction of a second (a second version of a song, or the
    // segments of one show), and three of those were being dropped.
    let mut seen: HashMap<i64, Vec<f64>> = HashMap::new();
    let mut deferred: Vec<(&Info, Vec<&StreamEntry>)> = Vec::new();
    for info in &infos {
        let mut songs = Vec::new();
        for &s in &info.songs {
            let key = (s.trackid.unwrap() as i64, round0(s.dur));
            let lengths = seen.entry(key.0).or_default();
            if lengths.iter().any(|&d| (d - s.dur).abs() < 0.05) {
                // identical track stored twice (e.g. two copies of a long mix)
                log(format!("  duplicate skipped: {} {key:?}", hex(s.off)));
                continue;
            }
            lengths.push(s.dur);
            songs.push(s);
        }
        if songs.is_empty() {
            continue;
        }
        let song_offs = || songs.iter().map(|s| s.off).collect::<Vec<u64>>();
        if info.longform && MIX_STATION.contains(&info.off) {
            stations.push(Building {
                def: station(info.off, "music", song_offs(), info.clips.clone()),
                last: info.i,
                prefixes: prefixes(&info.tids),
            });
            continue;
        }
        if info.longform {
            longform.extend(songs.iter().filter(|s| !mix_offs.contains(&s.off)));
            continue;
        }
        let min_tid = *info.tids.iter().min().unwrap();
        if info.talk && min_tid >= 10000 {
            talk_shows.push((info, songs));
            continue;
        }
        let small = !info.talk
            && info.clips["ident"].is_empty()
            && info.clips["dj_solo"].is_empty()
            && songs.len() <= 20
            && !OWN_STATION.contains(&info.off);
        let prev_near = stations
            .last()
            .filter(|p| p.def.mode == "music")
            .is_some_and(|p| info.i - p.last <= 3);
        let any_clips = info.clips.values().any(|v| !v.is_empty());
        if small && !prev_near && songs.len() <= 5 && !any_clips {
            deferred.push((info, songs)); // tiny add-on far from its station: place by track ID later
            continue;
        }
        if small && prev_near {
            let prev = stations.last_mut().unwrap();
            prev.prefixes.extend(prefixes(&info.tids));
            prev.def.songs.extend(song_offs());
            for (k, v) in &info.clips {
                prev.def.clips[k].extend(v.iter().copied());
            }
            prev.def.archive += &format!(",{}", hex(info.off));
            prev.last = info.i;
            continue;
        }
        let mode = if info.talk { "talk" } else { "music" };
        stations.push(Building {
            def: station(info.off, mode, song_offs(), info.clips.clone()),
            last: info.i,
            prefixes: prefixes(&info.tids),
        });
    }
    for (info, songs) in deferred {
        // attach to the one music station whose track IDs share the same hundreds prefix
        let pref = prefixes(&info.tids);
        let cands: Vec<usize> = (0..stations.len())
            .filter(|&k| stations[k].def.mode == "music" && !pref.is_disjoint(&stations[k].prefixes))
            .collect();
        if cands.len() == 1 {
            let st = &mut stations[cands[0]].def;
            st.songs.extend(songs.iter().map(|s| s.off));
            st.archive += &format!(",{}", hex(info.off));
        } else {
            stations.push(Building {
                def: station(info.off, "music", songs.iter().map(|s| s.off).collect(), info.clips.clone()),
                last: info.i,
                prefixes: pref,
            });
        }
    }
    let mut stations: Vec<StationDef> = stations.into_iter().map(|b| b.def).collect();
    if !talk_shows.is_empty() {
        let mut st = station(
            talk_shows[0].0.off,
            "talk",
            talk_shows.iter().flat_map(|(_, ss)| ss.iter().map(|s| s.off)).collect(),
            empty_clips(),
        );
        st.archive = talk_shows.iter().map(|(t, _)| hex(t.off)).collect::<Vec<_>>().join(",");
        for (t, _) in &talk_shows {
            for (k, v) in &t.clips {
                st.clips[k].extend(v.iter().copied());
            }
        }
        stations.push(st);
    }
    if !longform.is_empty() {
        stations.push(StationDef {
            slug: "st_longform".into(),
            archive: "various".into(),
            mode: "talk".into(),
            songs: longform.iter().map(|s| s.off).collect(),
            clips: empty_clips(),
            mixes: None,
            name: String::new(),
        });
    }
    // by_slug in build_defs is a dict, so with two stations of one slug the later one wins.
    let by_slug = |stations: &mut Vec<StationDef>, slug: &str| stations.iter().rposition(|s| s.slug == slug);
    for (off, slug) in EXTRA_SONGS {
        if let Some(k) = by_slug(&mut stations, slug) {
            if offs_set.contains(&off) {
                stations[k].songs.push(off);
            }
        }
    }
    for (off, slug, kind) in EXTRA_CLIPS {
        if let Some(k) = by_slug(&mut stations, slug) {
            if offs_set.contains(&off) {
                stations[k].clips[kind].push((off, None));
            }
        }
    }
    for (slug, mx) in mixes() {
        if let Some(k) = by_slug(&mut stations, slug) {
            stations[k].mixes = Some(
                mx.into_iter()
                    .map(|(title, parts)| Mix {
                        title: title.into(),
                        parts: parts.into_iter().filter(|o| offs_set.contains(o)).collect(),
                    })
                    .collect(),
            );
        }
    }
    // an emptied long-form pile goes away
    stations.retain(|s| !s.songs.is_empty() || s.mixes.as_ref().is_some_and(|m| !m.is_empty()));
    let (mut m, mut t) = (0, 0);
    for s in &mut stations {
        s.name = if s.slug == "st_longform" {
            "Long-form mixes".into()
        } else if s.mode == "talk" {
            t += 1;
            format!("Talk {t:02}")
        } else {
            m += 1;
            format!("Station {m:02}")
        };
    }
    let mut total = 0;
    for s in &stations {
        total += s.songs.len();
        let counts: Vec<String> =
            s.clips.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}: {}", v.len())).collect();
        log(format!(
            "{:16} {:14} {:5} {:3} songs {{{}}}",
            s.name,
            s.slug,
            s.mode,
            s.songs.len(),
            counts.join(", ")
        ));
    }
    log(format!("songs placed {total} | shared ads {}", ads.len()));
    Defs { shared: Shared { ad: ads }, stations }
}
