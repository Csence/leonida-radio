# How it works

These are the technical notes behind the extraction and the player: how the game stores and schedules its radio, and how the player reproduces it. For setup and use, see the [README](../README.md).

## How the game stores radio

1. **`audio.rpf` is an RPF9 archive** (magic `RPF9`, written `9FPR` on disk).
   - Its file table (TOC) is encrypted, so file names aren't readable.
   - The files themselves aren't encrypted. Everything is carved straight out of the archive without decrypting anything.
2. **Nested archives.** `audio.rpf` holds 104 nested RPF9 archives (`runtime/extract/src/scan.rs` finds every 4 KB-aligned `9FPR` header). The TOC-size field in each header grows by exactly 48 bytes per file. **Each radio station is one nested archive** containing:
   - its songs (streamed AWC containers),
   - its short clips (idents, DJ solos, promos),
   - one speech bank holding its DJ lines.

   Small archives right after a station hold add-on songs and DJ lines for that station, and are merged into it (`runtime/extract/src/defs.rs`).
3. **AWC containers.** This is GTA V's AWC layout (`runtime/src/awc.rs`) with three additions:
   - flag `0x20`: a u32 plus a table of full 32-bit name hashes, placed before the 29-bit ID table,
   - flag `0x40`: an extra u32 after the header,
   - codec `0x0b`: **Opus**.

   Audio packets are 20 ms (960-sample) Opus frames. Each frame has a u16 length prefix, and frames are packed into 2 KB pages.
   - Songs are single stereo-coded streams.
   - DJ lines are mono.

   `runtime/src/ogg.rs` rewraps the packets into standard Ogg Opus without re-encoding, so the audio is bit-exact.
4. **Song markers (chunk `0xBD`).** These are what make the show work. Each song carries:
   - `trackid` (the track's ID number),
   - `dj` markers with values `intro_start` / `intro_end` and `outro_start` / `outro_end`. These are the windows where the DJ is allowed to talk over the music.
   - `beat` markers and `low` / `medium` / `high` energy markers.

   Marker names are joaat hashes, decoded by brute force.
5. **DJ line names** are joaat hashes too (`id = joaat(name) & 0x1FFFFFFF`). Recovered so far: `dj_intro_NN`, `dj_outro_NN`, `dj_to_news_NN`. The other lines in each bank use names not found yet, so they're grouped as `dj_general`.

### What the export writes

All in the library folder (`library\` next to `RadioPlayer.exe`).

**Layered containers.** Most songs are one stereo channel, or two mono channels for left and right. A few club mixes (The Vault, and four of Vice City Rap Radio's mix parts) store three channels that are each a complete stereo stream: the music plus crowd and ambience layers for playing inside the club.
- **What's exported:** only the music layer, as one stereo stream.
- **How it's picked:** it's the loudest layer, with the lowest signed headroom in the container's channel table. Its headroom is about −1.1 dB, against +1.4 to +11.4 dB for the ambience layers.
- **The old bug:** earlier versions wrote layer 0 to the left ear and layer 1 to the right.
- **Repairing old libraries:** running the extraction again fixes such files. They're recognisable because they were written as two separate Opus streams (channel mapping family 1), where a correct export is one stereo stream. Only containers with more than one channel are checked, so a rerun stays fast.

| Path | Contents |
|---|---|
| `stations/st_<offset>/songs/track_<id>_<offset>.opus` | Songs, stereo Opus, named by the game's own track ID. Songs with no track ID are named `stream_<offset>.opus`. Station folders are named after their archive's offset in `audio.rpf` |
| `stations/st_<offset>/mixes/` | The station's scheduled mixes and DJ sets, one file per part (see [Scheduled mixes](#scheduled-mixes)) |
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

## Playing from the game files

In this mode (`"audioMode": "runtime"` in `radio.config.json`) the library has no audio files. The server builds each one from `audio.rpf` when the player asks for it, so the player's requests and the manifests are the same in both modes.

**Setting up** is `radio_extract --mode runtime`. It runs the same steps as an extraction, with three differences:
- **Steps 5 and 6** write `stations.json` but no audio files. Every entry already records where its audio is: `src` is the container's offset in `audio.rpf` (`"0x113d76000"`), or a bank's offset and the clip's index (`"0x116a32000:12"`).
- **Step 9** doesn't join podcast episodes. It works out each episode's `dur` and `chapters` by counting the samples of its parts through the runtime layer, which gives the same numbers as joining them.
- **The disk check** asks for 0.5 GB instead of 6 GB.

**The shipped station index.** For the supported build, steps 2 to 6 always give the same result, so the player ships it. `content/runtime_index.json` is the `stations.json` that runtime mode writes, plus the size of the `audio.rpf` it was made from. When the game files have the supported sizes, runtime mode checks this index instead of scanning all 28.5 GB of `audio.rpf`:
- **The check** reads 49 containers that the index points to, about 4 KB each. They are spread over the whole file, and one of them is a news clip. Each must parse as a streamed container, or as a bank that has that clip. The index must also list every station in `station_names.json` and both shared pools.
- **If it fits,** steps 2 to 6 are skipped. It writes `stations.json` and `data/extract_state.json`, then goes on with credits, logos and podcasts. A first setup takes seconds, most of it spent reading `data.rpf`.
- **If it doesn't,** for example after a game update that kept the same file size, it logs why and runs the full scan.
- **Making it:** run `radio_extract make-index <library> content/runtime_index.json` on a library that a full run prepared. Make it again when the grouping (`defs.rs`) or the layout of `stations.json` (`export.rs`) changes.

It holds offsets, lengths, marker times and track IDs under generic station names. It has no audio and no game text. Extract mode still scans, because it needs the catalog to export the audio.

**The runtime layer** is `runtime/src/`, a Rust library (`radio_runtime.dll`) that uses only the standard library. `server/audio_runtime.py` loads it with ctypes. The extraction (`runtime/extract/`) links the same crate and writes its audio files with `render` and `render_joined`, so the two modes can't drift apart. The code was ported from the Python extraction it replaced (in the git history):

| Rust | Python it was ported from | What it does |
|---|---|---|
| `awc.rs` `read_streamed`, `channel_packets` | `awcstream.read_container`, `channel_packets` | A streamed container's blocks, pages and packets, per channel |
| `awc.rs` `bank_clip_packets` | `catalog2.bank_packets`, `export_bank_stream` | One clip of a speech bank. Clips are numbered among the streams that have both a 0x76 and a 0x55 chunk, as in `catalog2.json` |
| `lib.rs` `render` | `export_station.export_stream`, `awcstream.write_ogg` | The music layer of layered containers, the first two channels, and mapping family 0 (mono or stereo) or 1 (two mono streams) |
| `lib.rs` `render_joined` | `build_podcasts.build_episode` | Podcast episodes: the parts with 0.6 s of silent frames between them |
| `ogg.rs` | `oggopus.py` | Ogg pages of 50 packets, the same serial number, tags and CRC, and self-delimited framing |

**The result is byte-identical.** `runtime/check_against_library.py` builds every file a library lists and compares it with the extracted one. Against a library made by the Python extraction, all 6,168 files match on the supported build (5.4 GB, built in about three minutes). Building a 4 MB song takes about 15 ms once its bytes are in the disk cache. The first time, reading from disk dominates: about 0.3 s for a 16 MB talk segment on the test machine.

**Serving.** For a library path in `stations.json`, or a podcast episode in `podcasts.json`, `radio_server.py` asks the runtime layer for the file and answers with it, Range requests included. The last 384 MB of built files stay in memory, because `<audio>` asks for a podcast in many small ranges. Reads go by offset (`seek_read`), so requests can be served at the same time.

**Safety checks.** The runtime layer reads `audio.rpf` at fixed offsets, so a different file would give garbage. The server only serves when `audio.rpf` has the size and modification time recorded in `data/extract_state.json` when it was scanned. Otherwise the setup screen says the game changed and offers to set up again. The same happens when the game folder can't be found, or the runtime layer can't be loaded.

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

### The real tables

The per-station tables, weights and curves are in the radio audio metadata, and they're **not encrypted**. They were decoded with REA, and the code that evaluates them was decompiled from the exe to pin down the meaning of each field.

**Where they are:**
- **The metadata files:** the first 48 MB of `audio.rpf` hold 13 audio metadata files, each stored as 64 KB zlib pages. Each file starts with a header: a u32 type, a u32 size and the magic `ea 88 5a 04`.
- **The radio file** starts at `0x74e000` (header type `0x56`).
- **The curves** are in the file at `0x37000` (header type `0x19`).

**How objects link:**
- **Each object** starts with its type byte and four `aa` bytes. The low 2 bits of the u32 at +1 are a flag.
- **The radio file has two tables** after its data:
  - a hash table: (name hash, offset) pairs, 86,715 of them
  - an ID table: (name hash, kind) pairs, 98,212 of them
- **References between objects** are indices into the ID table. ID → name hash → hash table → object. A kind of 256 means the object is in the curves file.

**What the objects are:**

| Type | Object | Layout |
|---|---|---|
| `0x10` | station | named `radio_<name>` (`radio_flash_fm`, `radio_vcrr`, …); its transition table at +0x18 |
| `0x1E` | transition table | default option set, count, then (previous category → option set) pairs |
| `0x1F` | option set | count at +5, then options: category, condition count, condition IDs |
| `0x1C` | track list (category) | named `RADIO_TRACK_CATEGORY_*` (MUSIC, MUSIC_NIGHT, MUSIC_DJ2, ADVERT, NEWS, IDENT, DJ_BANTER, TALK, …) |
| `0x13` | track | its track ID at +0x10. It's found by name at runtime, so no other object references it |

**Conditions** (evaluated in `0x1401cb910`). Each returns a factor, or −1 for "no value":

| Type | Factor |
|---|---|
| `0x21` | a constant |
| `0x24` | seconds since category X last finished → curve |
| `0x23` | a counter on category X's list → curve ("how many in a row"; see below) |
| `0x2c`, `0x2d`, `0x2e`, `0x29` | the current or previous item is X → yes/no factor |
| `0x28` | seconds since history item X → curve, or a constant if it never played |
| `0x26` | the player's station → yes/no |
| `0x27` | the hour of the day (0–24) → curve |
| `0x31`, `0x34`, `0x35`, `0xc5` | availability and world-state checks |
| `0x05` | a switch on a game variable that chooses between two conditions |

**Combining** (`0x1401cb630`, `0x1401cb460`):
1. An option's weight is the product of its conditions. Conditions flagged 1 multiply a **modifier** instead.
2. An option is kept only if at least one condition gave a value and its weight is above 0.
3. Every modifier that isn't 1 multiplies **all the other** options' weights.
4. One weighted random pick is made.

**Curves:**
- **Type `0x04`:** (min, max, n, n points). Linear, with x clamped to the first and last point and y not clamped.
- **Type `0x06`:** (min, max, n, n values). The value at floor(x), with x clamped to the table.

**The tables:** there are 20 in all, used by 143 station objects.
- **`0x2809`** is the **standard music-station table**, used by 9 stations.
- **12 per-station variants** each add a few categories of their own.
- **Several tables have a daily timetable** (condition `0x27`), switching to `RADIO_TRACK_CATEGORY_MUSIC_NIGHT` at night. Circoloco's, for example, switches at 21:00.
- **`0x2921` and `0x2986`** are the talk stations WKTT and The Wipe.
- **`0x27da`** is music only, alternating MUSIC and MUSIC_DJ2, with no ads or idents. It's used by Worldwide FM, Radio On-U, The Vault and most of the copies.

**Which station uses which table.** Each folder is linked to its station object in two independent ways, and the two agree wherever both apply:
- **By name.** The metadata files include a plain listing of `Core.RadioStation.<name>` names, and `joaat("radio_<name>")` is the station object's name hash. This names 21 of the stations.
- **Through the songs.**
  - A song's stream IDs (its channel IDs, 29-bit) are also entries in the ID table. So the sound objects that reference them can be followed up to the station: stream → `0x02` → `0x07` → `0x02`/`0x0c` → `0x0f` → `0x02` → `0x11` → station `0x10`.
  - Each folder resolves to its real station object, plus copies of it that are on the default table.
  - This also links Gloriana Blues Radio, whose object name isn't in the listing.

The resulting map is `stations` in `radio_rules.json`. The Sniper of La Perle is the only music station without a link, so it uses the standard table.

**Category names.** Three categories weren't in the code's own list. Their names were found by hashing one-, two- and three-word combinations of the radio words in the metadata's name listing:

| Hash | Name |
|---|---|
| `0x2bcbae7c` | `RADIO_TRACK_CATEGORY_DJ_BANTER_STORY` |
| `0xd4f555bd` | `RADIO_TRACK_CATEGORY_MUSIC_NIGHT` |
| `0x59afa5b6` | `RADIO_TRACK_CATEGORY_MUSIC_DJ2` |

A DJ banter story is allowed only 20–30 minutes after the last one, has a weight of ×1.5, and is always followed by music. The player plays the station's long DJ segments for it.

**The counter** (`0x23`). Its value is read from the track list's runtime state (+0x60). The code that writes that field wasn't found, but the data supports "how many in a row" over a total count:
- **The categories match.** In 52 of the 53 uses, the counter's category is the row's previous category. The one exception (Symphony FM's table) is a row copied from the standard table.
- **A total count can't work.** It would stop ads for good after the first break, because the ADVERT table falls to 0 after 2.
- **What's still unconfirmed** is only what resets the run. The player resets it whenever another category plays.

The decoding tools and the decoded tables are in `research/` (`research/tools/decode_rules.py`, `to_player_rules2.py`), which isn't part of the repository.

## How the player plays it

`programme()` in `player/src/app/radio/radio.service.ts` runs the game's algorithm above. **`radio_rules.json` holds the game's tables:** each station's own table (`stations` → `tables`), with the standard music-station table (`0x2809`) for the rest. They're converted with `research/tools/to_player_rules2.py`.
- **Next category:** the previous category's row (`start` before the first item). Each option's weight is the product of its conditions; modifiers scale the other options; then one weighted pick is made. An option whose category has nothing to play on the station is dropped. That includes the game categories the player has no clips for, which appear as `CAT_<hash>`.
- **Conditions:**
  - `const`
  - `secondsSince`: the game's curves, in seconds
  - `runLength`: items in a row, through a step table
  - `playerStation`: always "yes", since you're listening
  - `hourOfDay`: your local time. In Live mode it's taken from the shared station clock, so every station follows the same day.
- **News:** it uses the game's rule for when no fresh story is waiting, so it plays at most once an hour. The DJ's "to the news" line leads in where the station has one, and only stations with such lines carry news.
- **Within a category:** items play round-robin through a station-seeded shuffle.
- **Tune-in:** the first song starts at a random 10–80%.

**Stations differ.** Each station follows its own table:
- **Flash FM:** 3-ad breaks and 3 songs in a row.
- **Vice City Rap Radio and V-Rock:** 3 songs between breaks.
- **Symphony FM:** one piece at a time and 1-ad breaks.
- **Circoloco and Honey FM:** their night music lists.
- **Worldwide FM and Radio On-U:** music only.

What the standard table gives, simulated over 24 hours on three stations:
- **Songs:** at least 2 in a row before anything else. The MUSIC run's modifier is 0 for the first two songs, 1 after two, 2 after three.
- **Ad breaks:** exactly 2 ads and then an ident, every 11–18 minutes. An ad needs 8 minutes since the last one, and the weight rises to 3.0 at about 13 minutes.
- **Idents:** at least 5 minutes apart.
- **DJ banter:** from about 8.5 minutes after the last.
- **DJ banter stories** (`DJ_BANTER_STORY`, the long DJ segments): from 20 minutes after the last, about every 35–40 minutes.
- **News:** at most once an hour.

| Category | Clips |
|---|---|
| MUSIC, MUSIC_NIGHT, MUSIC_DJ2 | the station's songs. The night and second-DJ lists aren't separated in the extracted audio. |
| IDENT | `ident` |
| DJ_BANTER | `dj_general` lines over 6 s |
| DJ_BANTER_STORY | `dj_solo`, the long DJ segments |
| ADVERT | shared ads plus the station's own ads |
| NEWS | `shared/news`, after a `dj_to_news` line |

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
  - **Parsing:** `runtime/extract/src/credits.rs` parses it from the game's credits file.
  - **Where that file is:** file *data* in RPF9 archives is raw DEFLATE, and the credits are stored unencrypted, so they're inflated straight out of `data.rpf` at their offset, file table or not.
- **`station_credits.json`:** links each folder to its credits section. The now-playing panel shows the station's song list.
- **`track_titles.json`** (extracted): track ID → title and artist, from the game's own text table. The player shows these in place of the track number.
  - **Parsing:** `runtime/extract/src/titles.rs` reads it. The format is in its module comment.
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
- **Joining:** `runtime/extract/src/podcasts.rs` copies each episode's segments' Opus packets into one file, with 0.6 s of silent frames between parts, and records each episode's length and part start times in `podcasts.json`. No re-encoding.

**Shows:**
- **The Wipe:** Ask Dr. Nita (4 episodes), She Got Assets (4), El Otro Lado (2).
- **WKTT Talk Radio:** The Richard Bastion Show (3), Hit the Bricks (1).
- **Standalone podcasts:** Drunk Kings (5), Final Act (4), Safe Trap (3), Fuck, Marry, Murder (6), and the Vice City history podcast (2).

**Order within an episode:** parts are joined in archive order, and where the transcripts show "let's go to commercial" followed by "welcome back", that order is confirmed. The middle parts of El Otro Lado episode 1 and Richard Bastion episode 1 aren't fully checked.

## Scheduled mixes

Some stations play long mixes and DJ sets as single programmes, not as part of their song rotation.

- **Which ones:** `mixes()` in `runtime/extract/src/defs.rs` lists them by stream offset, with their titles and their parts in play order:
  - Worldwide FM: Gilles Peterson mix
  - Radio On-U: reggae mix
  - The Sniper of La Perle: Michael Brun mix
  - Vice City Rap Radio: DJ Stevie J live set (four parts) and Bodega the DJ mix (three parts). The Bodega mix isn't named on air. It's placed on this station because its credits sit next to DJ Stevie J's.
- **Where they're written:** each part is one Opus file in `stations/<slug>/mixes/`. `stations.json` lists them under `mixes`, with the title, the length and the file of each part. They aren't in the station's song list, so they're never shuffled into the music.
- **When they play:** the player (`programme()` in `radio.service.ts`) reads `mixSchedule` from `content/radio_rules.json`. The first slot falls `firstAfterMinutes` (40) into the programme clock, plus a per-station offset of up to one period. After that a slot falls every `everyHours` (6). A due slot plays the station's next mix, part by part, then an ident. Then the normal rotation carries on.
- **Not affected:** The Vault has no slots. Its one 84-minute track is in the normal rotation, and the player streams it rather than decoding it, because it's too long to hold in memory.
- **Not known:** the game's own timetable for these mixes. The 6-hour period is a reconstruction, not a value read from the game.

## Station logos

`runtime/extract/src/logos/mod.rs` exports the logos from the UI texture pack `data/ttdb/ui/ttdb_ui.ttpf`.
- **What it writes:** station logos at the texture's own size, podcast covers in `logos/podcasts/`, and in `logos/extra/` logos for stations that have no folder yet.
- **How they were found:** by eye, from contact sheets of every decodable texture. The Sniper of La Perle's cover (texture 639) and The Vault's logo (texture 4381) were found by matching a screenshot against every texture with `research/tools/find_logo.py`. The texture numbers are in `logos/mod.rs`.

To look at textures yourself, write them as PNG by number:

```powershell
runtime\target\release\radio_extract.exe dump-textures <game>\data\ttdb\ui\ttdb_ui.ttpf <outdir> 4381 639
```

**The pack format (`RDS5`):** the whole layout is in the module comment of `runtime/extract/src/logos/ttdb.rs`.
- **Not encrypted.** A chunk table points at compressed chunks, each with a codec tag.
- **zlib chunks** (`0x20`) are about two thirds of the UI pack, and hold almost every logo.
- **BCPack chunks** hold the rest. BCPack is the Xbox Series texture compression, an rANS entropy coder over BC blocks, with one codec per format: `0x04` BC1, `0x0C` BC3, `0x10` BC4, `0x14` BC5, `0x1C` BC7.
  - `runtime/extract/src/logos/bcpack.rs` decodes BC7, adapted from [bcpack-rs](https://github.com/Ahmet-Dedeler/bcpack-rs). Its Python predecessor matched bcpack-rs byte for byte on all 915 BC7 chunks of the UI pack, and the Rust port gives the same pixels on every logo.
  - The Vault's logo is in a BC7 BCPack chunk, so it's decoded. The other BCPack codecs aren't handled, and textures in them are skipped.
- **The texture index (`ETPF`)** starts at the offset in the header, `u32 @ 0x10` × 256. Each texture has a descriptor (size, format: BC1, BC3 or BC7, and offset in the unpacked data) and an 8-byte name hash. Texture numbers are positions in this index, counted from its first entry.
- **Chunk entries** are two u32 words each. The first holds the packed offset (in 256-byte units), the codec and bits of the unpacked offset. The second holds the rest of the unpacked offset, in 4 KB units. The exact bit layout is in the module comment of `logos/ttdb.rs`.
- **Blocks are swizzled.** Blocks are stored in 4 KB tiles, and the whole texture is laid out by a bit pattern that depends on its size. Patterns are worked out for 128, 256 and 512 squares. Other sizes use the 4 KB tile layout.

## Research

Station names, podcast episodes and the few known song titles were worked out by transcribing the extracted audio locally (speech-to-text on idents, on the start and end of talk segments, and on song lyrics). Those tools and their transcripts aren't part of this repository: the transcripts are game dialogue and lyrics, and the results are already in `station_names.json`, `podcasts.json` and `track_titles.json`.

`radio_extract dump-textures <pack.ttpf> <out dir> <texture number> ...` writes single textures from a TTDB pack as PNG, which is useful for looking around beyond what the player needs. The Python extraction this replaced (in the git history) also had `ttdb_textures.py`, which draws contact sheets of a whole pack.

## Open questions

- **`dj_general`** lines aren't sub-categorised: time of day, generic chatter, weather and so on.
- **Weather and music beds.** No weather pool was found; weather seems to live inside the stations' own DJ clips. Some speechless pools may be the beds that play under DJ banter, but that isn't confirmed.
- **Talk station structure is partly guessed.** The Wipe and WKTT are archives of segments that share only 2–3 track IDs, grouped into episodes by transcript.
- **Long-form streams.** Long streams that aren't assigned to a station, or to a mix above, are grouped into a `st_longform` folder. Their names and places in the game aren't known.
- **Coverage.** 904 of the 910 tracks that carry a track ID are exported. The other 6 are exact duplicates (same ID and length). Songs without `dj` markers play with no talkover.
- **Classification by shape.** Clips other than the named DJ lines were sorted by mono/stereo and length, and haven't been checked by ear.
