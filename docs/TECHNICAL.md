# How it works

These are the technical notes behind the extraction and the player: how the game stores and schedules its radio, and how the player reproduces it. For setup and use, see the [README](../README.md).

## How the game stores radio

1. **`audio.rpf` is an RPF9 archive** (magic `RPF9`, written `9FPR` on disk).
   - Its file table (TOC) is encrypted, so file names aren't readable.
   - The files themselves aren't encrypted. Everything is carved straight out of the archive without decrypting anything.
2. **Nested archives.** `audio.rpf` holds 104 nested RPF9 archives (`server/extract/scan_nested.py` finds every 4 KB-aligned `9FPR` header). The TOC-size field in each header grows by exactly 48 bytes per file. **Each radio station is one nested archive** containing:
   - its songs (streamed AWC containers),
   - its short clips (idents, DJ solos, promos),
   - one speech bank holding its DJ lines.

   Small archives right after a station hold add-on songs and DJ lines for that station, and are merged into it (`server/extract/build_defs.py`).
3. **AWC containers.** This is GTA V's AWC layout (`server/extract/awc.py`, `server/extract/awcstream.py`) with three additions:
   - flag `0x20`: a u32 plus a table of full 32-bit name hashes, placed before the 29-bit ID table,
   - flag `0x40`: an extra u32 after the header,
   - codec `0x0b`: **Opus**.

   Audio packets are 20 ms (960-sample) Opus frames. Each frame has a u16 length prefix, and frames are packed into 2 KB pages.
   - Songs are single stereo-coded streams.
   - DJ lines are mono.

   `server/extract/oggopus.py` rewraps the packets into standard Ogg Opus without re-encoding, so the audio is bit-exact.
4. **Song markers (chunk `0xBD`).** These are what make the show work. Each song carries:
   - `trackid` (the track's ID number),
   - `dj` markers with values `intro_start` / `intro_end` and `outro_start` / `outro_end`. These are the windows where the DJ is allowed to talk over the music.
   - `beat` markers and `low` / `medium` / `high` energy markers.

   Marker names are joaat hashes, decoded by brute force.
5. **DJ line names** are joaat hashes too (`id = joaat(name) & 0x1FFFFFFF`). Recovered so far: `dj_intro_NN`, `dj_outro_NN`, `dj_to_news_NN`. The other lines in each bank use names not found yet, so they're grouped as `dj_general`.

### What the export writes

All in the library folder (`library\` next to `RadioPlayer.exe`).

| Path | Contents |
|---|---|
| `stations/st_<offset>/songs/track_<id>_<offset>.opus` | Songs, stereo Opus, named by the game's own track ID. Station folders are named after their archive's offset in `audio.rpf` |
| `stations/st_<offset>/dj_intro/` | DJ lines the game calls `dj_intro_NN`, made to be spoken over a song's intro |
| `stations/st_<offset>/dj_outro/` | `dj_outro_NN`, spoken over a song's outro |
| `stations/st_<offset>/dj_to_news/` | `dj_to_news_NN`, hand-offs to the news |
| `stations/st_<offset>/dj_general/` | The rest of the station's DJ speech bank (names not recovered) |
| `stations/st_<offset>/dj_solo/` | Longer mono DJ segments stored as streams |
| `stations/st_<offset>/ident/` | Short stereo clips (under 25 s): station idents, jingles, stingers |
| `stations/st_<offset>/station_ad/` | Longer stereo clips in the station's own archive (ads, promos) |
| `shared/ads/` | The shared advert pool: 215 stereo clips, 25–70 s, in an archive with no songs |
| `shared/news/` | 130 Weasel News bulletins (archive `0x1c6261000`) |
| `podcasts/<show>/<episode>.opus` | Talk-show episodes, joined from their segments |
| `logos/` | Station logos and podcast covers from the game's UI textures |
| `stations.json` | Manifest the player reads: song markers, clip lists, shared pools, source offsets |
| `track_titles.json` | Title and artist of each track ID, from the game's text table in `data.rpf` |

## How the game schedules radio

This was reverse-engineered from the game executable. Category names were recovered from their joaat hashes in the code.

**Categories.** Every station item belongs to a track list identified by a category hash:

| Hash | Category |
|---|---|
| `0x2BE42A81` | `RADIO_TRACK_CATEGORY_MUSIC` |
| `0x949F37D0` | `RADIO_TRACK_CATEGORY_ADVERT` |
| `0xF2E0DEB8` | `RADIO_TRACK_CATEGORY_NEWS` |
| `0xC72D510D` | `RADIO_TRACK_CATEGORY_WEATHER` |
| `0x68DCF72C` | `RADIO_TRACK_CATEGORY_DJ_BANTER` |
| `0xE6C6CA55` | `RADIO_TRACK_CATEGORY_MUSIC_BED` |

**Choosing the next item:**
1. If the station has a time schedule, the item scheduled for the current game time plays.
2. Otherwise, a queued override plays, for example one from a mission script.
3. Otherwise the next **category** is chosen:
   - A station nobody is listening to plays only **MUSIC**.
   - In **ad-break mode** the category is **ADVERT**. The flag is cleared as soon as a non-advert starts, so a break runs ad after ad until something else is picked.
   - Otherwise the station's **transition table** is used: it maps the previous category to a set of weighted options, and one is picked at random by weight.
4. If the chosen category has nothing to play, the fallback is **MUSIC**. A missing **WEATHER** falls back to **ADVERT**.
5. When **DJ_BANTER** is picked, a **MUSIC_BED** is picked to go under it.

**Weights.** Each option has a base weight and a list of **conditions** (21 types). Each condition returns a factor that multiplies the weight; a weight of 0 drops the option. Many factors come from a **curve** applied to a measured value:
- time since a category last played (a 16-entry history ring);
- time since an event tag, and whether it fired since tune-in;
- per-category counts;
- whether the previous or last item was category X;
- whether a category still has an unplayed track;
- whether this is the player's station;
- whether the player or their vehicle is in a given map area;
- the time of day and other world state;
- game flags.

**Inside a category**, the game continues through the list from the last item played, so a list plays through before anything repeats.

**Tune-in.** The first track after a station starts begins at a random point between **10% and 80%** of its length.

**What couldn't be recovered.** The per-station tables, weights and curves live in the audio metadata, in the encrypted part of the archives.

## How the player plays it

`programme()` in `player/src/app/radio/radio.service.ts` reimplements the engine above:
- **Next category:** a weighted pick from the previous category's row, with weights multiplied by curve-based conditions. Fallbacks work as in the game.
- **Within a category:** items play round-robin through a station-seeded shuffle.
- **Ad breaks:** they're counted, so a break's length depends on how many ads it has already played.
- **Tune-in:** the first song starts at a random 10–80%.

The values come from **`radio_rules.json`**, a reconstruction tuned to sound like the game's radio. Edit it to change how often ads, news, idents or banter play. In a 4-hour simulation this gives:
- **Ad breaks:** 1–4 ads every 10–20 minutes.
- **News:** a Weasel News bulletin every 25–40 minutes, led in by the DJ's "to the news" line. Only stations whose DJs have such lines carry news.
- **Idents and banter:** an ident every couple of songs and occasional DJ banter.

| Category | Clips |
|---|---|
| MUSIC | the station's songs |
| IDENT | `ident` |
| DJ_BANTER | `dj_solo` |
| ADVERT | shared ads plus the station's own ads |
| TO_NEWS | `dj_to_news` |
| NEWS | `shared/news` |
| WEATHER | none identified, so the advert fallback applies |

Songs get DJ lines over their intro and outro markers (`djIntroChance` and `djOutroChance` in the rules file), with the music ducked under the voice.

**Playback details:**
- Every item is normalised to about −15 dB. Songs vary by about 6 dB as stored, while clips are already near −15 dB.
- The ~1 s of silence stored at the start of each song is skipped.
- A song and its DJ lines are all decoded before the song starts.
- Starts, joins and skips get short fades, so there are no clicks.

Talk stations use `talkProgramme()`. A station with known shows rotates through their episodes (see [Podcasts](#podcasts)); one without plays its segments in track-ID order, with an ident between them now and then.

## Station names and song lists

- **`station_names.json`:** the display names, keyed by folder. They were found by transcribing each station's idents locally and checked against the game credits. Archive order is alphabetical by station name, and song counts match the credits.
- **`data/credits_radio.json`** (extracted): every station's credited songs (title, artist, writers, publisher, label) and hosts.
  - **Parsing:** `server/extract/parse_credits.py` parses it from the game's credits file.
  - **Where that file is:** file *data* in RPF9 archives is raw DEFLATE, and the credits are stored unencrypted, so they're inflated straight out of `data.rpf` at their offset, file table or not.
- **`station_credits.json`:** links each folder to its credits section. The now-playing panel shows the station's song list.
- **`track_titles.json`** (extracted): track ID → title and artist, from the game's own text table. The player shows these in place of the track number.
  - **Parsing:** `server/extract/parse_titles.py` reads it. The format is in its docstring.
  - **Where it is:** the game's text tables are PRD0 resources stored as zlib pages in `data.rpf`, each with a 2-byte zlib header, at any offset. Carving only raw DEFLATE at 16-byte steps misses them, which is why they were taken to be encrypted.
  - **Layout:** the radio table is a hash-map page (at file offset `0x1c1c010`) followed by a pool of strings. Its keys are joaat hashes of `<track id>S` (the title) and `<track id>A` (the artist).
  - **Languages:** the table appears once per language, and the first copy is English. For another game build, the reader scans for the first table that names at least 500 tracks.
  - **Coverage:** it names 843 track IDs, including talk show segments and Drunk Kings episodes.
  - **Checks:** it agrees with all three titles that had been confirmed by ear. Its titles also place folder `st_26c415000` as Worldwide FM: 37 of its 38 titled songs are in Worldwide FM's credits and in no other station's.
  - **Shipped fallback:** the shipped `content/track_titles.json` (the by-ear titles) is used only until the extraction has written the library's copy.
- **`station_info.json`:** each station's genre and hosts, keyed by folder.

## Podcasts

The talk segments are joined into whole episodes.

**Where shows play:**
- **Shows on a station:** a show whose `podcasts.json` entry has a `slug` plays **on that station**. The station rotates through its shows' episodes: episode 1 of each show, then episode 2, and so on. An ad break fills each "let's go to commercial" gap between parts, and an ident plays between episodes.
- **Standalone podcasts:** shows that don't air on a station are listed under **On Demand**.

**How episodes are put together:**
- **Grouping:** `podcasts.json` lists each show and its episodes, as ordered segment files. Episodes were grouped by their spoken intros and sign-offs, from transcripts of the start and end of every segment.
- **Joining:** `server/extract/build_podcasts.py` copies each episode's segments' Opus packets into one file, with 0.6 s of silent frames between parts, and records each episode's length and part start times in `podcasts.json`. No re-encoding.

**Shows:**
- **The Wipe:** Ask Dr. Nita (4 episodes), She Got Assets (4), El Otro Lado (2).
- **WKTT Talk Radio:** The Richard Bastion Show (2, plus short calls), Hit the Bricks (1).
- **Standalone podcasts:** Drunk Kings (5), Final Act (4), Safe Trap (3), Fuck, Marry, Murder (4), and an untitled Vice City history podcast (2).

**Order within an episode:** parts are joined in archive order, and where the transcripts show "let's go to commercial" followed by "welcome back", that order is confirmed. The middle parts of El Otro Lado episode 1 and Richard Bastion episode 1 aren't fully checked.

## Station logos

`server/extract/export_logos.py` exports the logos from the UI texture pack `data/ttdb/ui/ttdb_ui.ttpf`.
- **What it writes:** 256×256 station logos, podcast covers in `logos/podcasts/`, and in `logos/extra/` logos for stations that have no folder yet.
- **How they were found:** by eye, from contact sheets of every decodable texture. The Sniper of La Perle's cover (texture 639) and The Vault's logo (texture 4381) were found by matching a screenshot against every texture with `research/tools/find_logo.py`. The texture numbers are in `export_logos.py`.

To browse the textures yourself:

```powershell
python -I server\extract\ttdb_textures.py <game>\data\ttdb\ui\ttdb_ui.ttpf sheet <outdir> --min 256
```

**The pack format (`RDS5`):** the whole layout is in the docstring of `server/extract/ttdb_textures.py`.
- **Not encrypted.** A chunk table points at compressed chunks, each with a codec tag.
- **zlib chunks** (`0x20`) are about two thirds of the UI pack, and hold almost every logo.
- **BCPack chunks** hold the rest. BCPack is the Xbox Series texture compression, an rANS entropy coder over BC blocks, with one codec per format: `0x04` BC1, `0x0C` BC3, `0x10` BC4, `0x14` BC5, `0x1C` BC7.
  - `server/extract/bcpack.py` decodes BC7, adapted from [bcpack-rs](https://github.com/Ahmet-Dedeler/bcpack-rs). It matches bcpack-rs byte for byte on all 915 BC7 chunks of the UI pack.
  - The Vault's logo is the only logo that needs it. The other BCPack codecs aren't handled, and textures in them are skipped.
- **The texture index (`ETPF`)** starts at the offset in the header, `u32 @ 0x10` × 256. Each texture has a descriptor (size, format: BC1, BC3 or BC7, and offset in the unpacked data) and an 8-byte name hash. Texture numbers are positions in this index.
  - Before December 2026 the reader started 175 entries into the index, so older notes number textures 175 lower.
- **Chunk and texture offsets** are 4 KB pages. A chunk entry's page number is split: its low 2 bits are bits 30–31 of the first word.
  - Read this way, the reader matches the earlier one exactly on 3,750 of the 3,754 textures both could decode.
  - The two disagree on the other 4, none of them a logo, so the offset rule isn't fully understood for every texture.
- **Blocks are swizzled.** The bit pattern depends on the texture size. Patterns are worked out for 128, 256 and 512 squares; other sizes fall back to 4 KB tiles in row-major order.

## Research

Station names, podcast episodes and the few known song titles were worked out by transcribing the extracted audio locally (speech-to-text on idents, on the start and end of talk segments, and on song lyrics). Those tools and their transcripts aren't part of this repository: the transcripts are game dialogue and lyrics, and the results are already in `station_names.json`, `podcasts.json` and `track_titles.json`.

Two tools in `server/extract/` are useful for looking around beyond what the player needs:

| Tool | What it does |
|---|---|
| `server/extract/ttdb_textures.py` | Contact sheets and single textures from a TTDB pack |
| `server/extract/bcpack.py` | Decodes one BCPack BC7 chunk to BC7 blocks |
| `server/extract/catalog.py` | An older, streams-only version of the catalog (its joaat and marker helpers are still used) |

## Open questions

- **`dj_general`** lines aren't sub-categorised: time of day, generic chatter, weather and so on.
- **Weather and music beds.** No weather pool was found; weather seems to live inside the stations' own DJ clips. Some speechless pools may be the beds that play under DJ banter, but that isn't confirmed.
- **Talk station structure is partly guessed.** The Wipe and WKTT are archives of segments that share only 2–3 track IDs, grouped into episodes by transcript. The long single-track mixes all belong to stations (see Scheduled mixes in the research notes) and play in scheduled slots.
- **Coverage.** 904 of the 910 tracks that carry a track ID are exported. The other 6 are exact duplicates (same ID and length). Songs without `dj` markers play with no talkover.
- **Classification by shape.** Clips other than the named DJ lines were sorted by mono/stereo and length, and haven't been checked by ear.
