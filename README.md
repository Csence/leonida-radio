# Leonida Radio Player

A player for the in-game radio of **Grand Theft Auto VI**, running in your browser on your own PC. Use it to listen to the stations outside the game:

- **Music stations** play as they do in the game. DJs talk over song intros and outros, and there are idents, ad breaks and Weasel News bulletins.
- **Talk stations and podcasts** play their shows episode by episode.

**This repository contains no game content.** It has no audio or images from the game, and no game text. The only data taken from the game is factual: station names, song titles and track IDs. The player only works with your own copy of the game. The first time you start it, it asks for your game folder and how to use it: **extract** the audio once (about 5 GB, then the game isn't needed), or **play from the game files**, where a small Rust runtime layer reads each song from the game while you listen. You can switch later on the **Settings** tab.

> This is an unofficial fan project. It is not affiliated with or endorsed by Rockstar Games or Take-Two Interactive. All game content belongs to its owners. Don't share the extracted files.

## What you need

| | |
|---|---|
| **The game** | An installed copy of GTA VI whose files you can read on a PC: the **Xbox Series X\|S** build with the file sizes listed under [Game files needed](#game-files-needed). |
| **Windows 10 or 11, 64-bit** | `RadioPlayer.exe` is a Windows program. |
| **About 6 GB of free space** | For the extracted audio, next to `RadioPlayer.exe`. Playing from the game files needs about 0.5 GB instead. The setup checks this before it starts. |
| **A Chromium-based browser or Firefox** | The player runs in your browser. The audio is Ogg Opus. |

**Nothing else to install.** Python, numpy, Pillow and the built player are all inside `RadioPlayer.exe`. You don't need Python, Node.js or a virtual environment.

## Game files needed

The extraction reads three files from the game folder and doesn't change them:

| File in the game folder | Size | What's taken from it |
|---|---|---|
| `audio.rpf` | 28.5 GB | All radio audio: songs, DJ lines, idents, adverts, Weasel News, talk shows and podcasts |
| `data.rpf` | 482 MB | The game credits, for each station's song list and hosts, and the song titles |
| `data/ttdb/ui/ttdb_ui.ttpf` | 845 MB | UI textures, for the station logos and podcast covers |

**The game folder** is the folder that holds `audio.rpf`, next to `game_scarlett_master.exe`.

**Game version.** The extraction is matched to one build of the game. It locates content by its exact position in the archives: station names, logos and podcast episodes. So it checks the three files' sizes first:
- **Sizes differ:** the player says so and stops. You can still choose **Extract anyway**, but expect missing names, logos or podcasts.
- **Supported sizes:** `audio.rpf` 28,543,454,672 bytes, `data.rpf` 481,544,304 bytes, `ttdb_ui.ttpf` 845,115,648 bytes.

## Quick start

1. **Download** `RadioPlayer.exe` from this repository's [Releases](../../releases) page.
2. **Put it in a folder of its own** with about 6 GB free, for example `D:\Radio\`. The extracted audio goes into a `library` folder next to it.
3. **Double-click it.** A console window opens with the player's address, and the player opens in your browser.
4. **The first time,** the player shows that nothing is set up yet:
   - Choose how the player gets the audio: **Extract the audio** or **Play from the game files** (see [Extracted or from the game files](#extracted-or-from-the-game-files)).
   - Type your game folder (the one that holds `audio.rpf`) and choose **Extract** (or **Set up**).
   - A progress bar shows each step, how far along it is and the time left.
   - It takes about 10–20 minutes, mostly reading the 28 GB `audio.rpf` from disk three times, so an SSD makes it faster.
   - When it's done, the radio starts.
5. **To stop the player,** close the console window. That also stops an extraction that's running; start the exe again and choose **Resume** to carry on.

**Later runs:** double-click the exe. Everything is already extracted, so the radio plays at once. The game folder is remembered in `radio.config.json` next to the exe.

**After updating to a new version,** run the extraction once more so you get anything it adds, such as a newly decodable logo. Existing files are kept, so only what's new is written. It also repairs The Vault's mix, which older versions exported with music in one ear and crowd noise in the other:

```powershell
RadioPlayer.exe --extract --game "D:\Games\GTA VI"
```

**Options**, for a shortcut or the command line:

```powershell
RadioPlayer.exe --game "D:\Games\GTA VI"     # fill in the game folder (remembered)
RadioPlayer.exe --library "E:\RadioLibrary"  # keep the extracted audio somewhere else (remembered)
RadioPlayer.exe --port 8770 --no-browser
```

**If it's already running,** double-clicking it again just opens the player in your browser.

**Windows SmartScreen or your antivirus may warn about the exe**, because it isn't code-signed. It's built from this repository by `.github/workflows/release.yml`, and you can [build it yourself](#building-the-exe).

## Extracted or from the game files

The player can get the audio in two ways. Pick one on the setup screen; change it any time on the **Settings** tab. It's saved as `audioMode` in `radio.config.json`.

| | **Extract the audio** (default) | **Play from the game files** |
|---|---|---|
| **What's written** | All the audio as Ogg Opus files, about 5 GB | The scans, station index, credits and logos, about 0.2 GB |
| **First setup** | 10–20 minutes | About the same: `audio.rpf` is still scanned once. Only writing the audio is skipped |
| **While you listen** | The files are read from the library | The runtime layer builds each file from `audio.rpf` in memory, usually in a fraction of a second. Most of that is reading from disk |
| **The game** | Not needed afterwards | Must stay installed in the same folder. If it's updated, the player asks you to set it up again |
| **The sound** | The game's own Opus packets | The same: the files built are byte-for-byte the extracted ones |

**The runtime layer** is a small library written in Rust, `radio_runtime.dll`, built into `RadioPlayer.exe`. It reads the Opus packets for the file the player asks for from `audio.rpf` and wraps them in an Ogg file, exactly as the extraction does, without decoding or re-encoding anything. The server keeps the last few hundred MB of built files in memory, so seeking in a podcast doesn't rebuild it. See [Playing from the game files](docs/TECHNICAL.md#playing-from-the-game-files).

**Switching.**
- **From extracted to the game files:** an extracted library already has everything the runtime layer needs, so the radio keeps playing at once. You can then delete the `stations`, `shared` and `podcasts` folders in the library to free the space.
- **From the game files to extracted:** the setup screen offers **Extract**, which writes the audio files.

## How extraction works

**When the player opens**, it asks the server whether everything it needs is extracted. It doesn't look at the game files when everything is there.

| What the server finds | What the player does |
|---|---|
| Everything is extracted | Plays at once. |
| Nothing is extracted yet | Asks for the game folder and offers **Extract**. |
| Some files are missing (deleted, or an interrupted run) | Says how many and which, and offers **Resume**. Files that already exist are kept, so only the missing ones are written. You can also choose **Play what's there**. |
| The extraction is running | Shows the progress bar, even after a reload or in another tab. |

**Errors the player handles:**

| Error | What the player shows |
|---|---|
| Game folder not found | Says so. Check the path. |
| Game files not found | Lists the three files with ✓ or ✗. Points out what's missing in that folder. |
| Different game version | Shows which file sizes don't match, and offers **Extract anyway**. |
| Not enough disk space | How much is free and how much is needed. |
| The extraction fails | The error and the end of the log. Fix the cause and choose **Resume**. |
| The server isn't running (the console window was closed) | Tells you to start `RadioPlayer.exe` again, with a **Try again** button. |

**Cancelling** keeps everything written so far, and the next run carries on from there.

### The steps

The extraction is `server/extract/extract_all.py`. The player runs it in the background, but you can also run it on its own:

```powershell
RadioPlayer.exe --extract --game "D:\Games\GTA VI"
RadioPlayer.exe --extract --check                           # what's extracted, as JSON
RadioPlayer.exe --extract --check-game "D:\Games\GTA VI"   # which game files are found
```

The paths in the table are in the library folder.

| # | Step | Reads | Writes |
|---|---|---|---|
| 1 | Check the game files, their version and the free disk space | game folder | |
| 2 | Find the nested archives in `audio.rpf` (each station is one) | `audio.rpf` | `data/nested_rpf.json` |
| 3 | Find every audio container | `audio.rpf` | `data/awc_index.json` |
| 4 | Read every container: length, mono or stereo, song markers | `audio.rpf` | `data/catalog2.json` |
| 5 | Group the containers into stations | `data/` | `data/defs.json` |
| 6 | Export songs, DJ lines, idents, ads and scheduled mixes as Ogg Opus | `audio.rpf` | `stations/` (including each station's `mixes/`), `shared/ads/`, `stations.json` |
| 7 | Export the Weasel News bulletins | `audio.rpf` | `shared/news/` |
| 8 | Read the station credits and the song titles | `data.rpf` | `data/credits_radio.json`, `track_titles.json` |
| 9 | Export the station logos and podcast covers | `ttdb_ui.ttpf` | `logos/*.png` |
| 10 | Join talk segments into podcast episodes | `stations/` | `podcasts/`, `podcasts.json` |

**Speed and resuming.**
- **Scans 2–4 are cached in `data/`.** They're rerun only when `audio.rpf` changes.
- **Steps 6–10 skip files that already exist.** A second run only fills gaps.
- **No re-encoding.** The game stores its audio as Opus, so the packets are copied into standard Ogg Opus files. The audio is bit-for-bit the game's own.

**Requirements.**
- **Nothing is decrypted.** The archives' file tables are encrypted, but the audio, the credits, the song titles and the texture pack aren't. They're read directly by their position.
- **Dependencies:** the extraction needs only numpy and Pillow, both inside the exe. The server uses just the Python standard library, plus the Rust runtime layer when playing from the game files. That layer uses only Rust's standard library.

## Using the player

**The selector** is the strip at the top:
- **Radio / On Demand switch:**
  - **Radio** has the music stations, and the talk stations that have shows or idents.
  - **On Demand** has the podcasts, and the talk archives that have neither shows nor idents.
- **Under the strip:** each station's genre and hosts.

**Keys:**

| Key | Action |
|---|---|
| ← → or the mouse wheel | Move along the stations. A station tunes in once you stop on it. |
| ↑ ↓ | Switch between Radio and On Demand. |
| Enter or click | Tune in now. |
| M | Mute (radio off). |

**Now playing** shows:
- **What's on:** the item and its progress. On a song, the DJ talk-over windows are marked on the progress bar.
- **Controls:** Skip, volume, and **Live**.
- **Live** (on by default): all stations run on one shared clock, as in the game. Tuning away and back lands you further into the programme.
- **Station list:** a song list from the game credits, or a talk station's shows.

**Podcasts** resume where you left them. Click the progress bar to seek.

**Settings** is the second tab at the top:
- **Where the audio comes from:** extracted files, or the game files through the runtime layer. It also shows whether the runtime layer loaded.
- **Game folder:** where the game is installed.
- **Library folder:** where the player keeps its files. Start the player with `--library` to change it.
- **Save** applies the change at once. If the library isn't ready for the new choice, the page says so and **Set it up** or **Extract** opens the setup screen.

## What's in this repository

| Path | What it is |
|---|---|
| `player/` | The player, an Angular app. Builds into `build/web/`. |
| `server/main.py` | The program's entry point: starts the server and opens the browser, or runs the extraction with `--extract`. |
| `server/radio_server.py` | Local web server: serves the player and the audio (from the library, or built by the runtime layer), runs the extraction (`/api/status`, `/api/extract`, `/api/progress`, `/api/cancel`) and saves the settings (`/api/settings`). Listens on 127.0.0.1 only. |
| `server/paths.py` | Where the player, the shipped content, the library and the settings are, in the exe and from source. |
| `server/extract/` | The extraction: `extract_all.py` runs the steps; the other files read the game's formats and export them. See [docs/TECHNICAL.md](docs/TECHNICAL.md). |
| `runtime/` | The runtime audio layer, in Rust: builds audio files from `audio.rpf` on request (`src/`), and `check_against_library.py`, which checks them against an extracted library. `server/extract/audio_runtime.py` loads it. |
| `content/` | The player's own data, built into the exe: station names (`station_names.json`), genres and hosts (`station_info.json`), credits links (`station_credits.json`), song titles confirmed by ear (`track_titles.json`, used until the extraction has written the game's own), the podcast episode list (`podcasts.json`), the programming rules (`radio_rules.json`) and which logo goes with which station (`logos/logos.json`). |
| `build.ps1` | Builds `dist/RadioPlayer.exe`. |
| `requirements.txt` | What the build needs: PyInstaller, numpy, Pillow. |
| `.github/workflows/release.yml` | Builds the exe on GitHub and attaches it to releases. |
| `.github/ISSUE_TEMPLATE/` | The issue forms: bug report, feature request and finding. |
| `docs/` | `TECHNICAL.md` (how the formats and the radio work) and `ISSUES.md` (how to write an issue). |
| `CONTRIBUTING.md` | How to set up, test and send a change. |
| `LICENSE`, `THIRD_PARTY_NOTICES.md` | The MIT license, and the licenses of the code adapted from other projects. |

**Created on your machine and ignored by git** (see `.gitignore`):
- `library/`: the extracted audio, logos, scans and credits
- `build/`, `dist/`: the player build, the build tools and the exe
- `runtime/target/`: the Rust build
- `radio.config.json`: your settings

## Building the exe

You need **Node.js 22.22+, 24.15+ or 26+** (what Angular 22 supports), **Python 3.12+** and **Rust** ([rustup.rs](https://rustup.rs/), stable, MSVC) to build. Only the build needs them; people who run the exe don't.

```powershell
powershell -ExecutionPolicy Bypass -File build.ps1
```

It does four things:
1. **Builds the player** into `build/web/` (`npm ci`, then `ng build`).
2. **Builds the runtime layer** into `runtime/target/release/radio_runtime.dll` (`cargo build --release`).
3. **Sets up the build tools** in `build/venv`: PyInstaller, numpy and Pillow from `requirements.txt`.
4. **Packs everything into `dist/RadioPlayer.exe`** with PyInstaller: Python, the server, the extraction, the runtime layer, the built player, `content/`, `LICENSE` and `THIRD_PARTY_NOTICES.md`.

Options: `-Python <path>` picks the Python to build with, and `-SkipPlayer` reuses `build/web/`.

**Releases.** Pushing a tag like `v1.0.0` makes the GitHub workflow build the exe and attach it to a release. Don't commit the exe.

## Developing

Run from source without building the exe. This needs Python with numpy and Pillow (`pip install -r requirements.txt`) and Node.js.

```powershell
npm --prefix player run build    # once, so the server has build/web to serve
cargo build --release --manifest-path runtime/Cargo.toml   # only for playing from the game files
python server/main.py --no-browser
```

```powershell
npm --prefix player start
```

Then open <http://localhost:4200>:
- **The Angular dev server** reloads on every change.
- **Its proxy** sends `/api` and the data paths to the Python server on port 8770 (see `player/proxy.conf.json`).

From source, `library/` and `radio.config.json` are in the repository folder.

| File in `player/src/app/` | What it does |
|---|---|
| `setup/library.service.ts` | Asks the server what's extracted, starts the extraction, polls its progress |
| `setup/setup-screen.*` | The setup screen: extract or play from the game files, missing files, game folder, progress bar, errors |
| `settings/settings-page.*` | The Settings tab: audio mode and game folder |
| `radio/radio.service.ts` | The engine: loads the data files and runs the programme (music, DJ talk-over, ads, news), talk shows, podcasts and Live mode |
| `radio/radio-selector.*` | The selector strip |
| `radio/station-tile.*` | Tile artwork: the extracted logo, or a generated card |
| `radio/now-playing.*` | Now playing, progress, Skip, volume, Live, and the station's song or show list |
| `radio/radio.models.ts` | Types for the data files |

**How it all works:** [docs/TECHNICAL.md](docs/TECHNICAL.md) covers the archive and audio formats, how the game schedules its radio, and how the player reproduces it.

## Known gaps

- **A few songs have no title.** The game's text table gives a title and artist for 843 track IDs, which covers almost every song. The tracks it doesn't name show their track number.
- **Scheduled mixes run on a reconstructed timetable.** The game plays each station's mixes and DJ sets at set times, but the timetable for them hasn't been decoded. The player gives each such station a slot every 6 hours, set by `mixSchedule` in `radio_rules.json`, and each slot plays the station's next mix. See [Scheduled mixes](docs/TECHNICAL.md#scheduled-mixes).

## License

The code in this repository is released under the [MIT License](LICENSE). It covers only the code here, not any game content: the audio, logos and text you extract belong to their owners.

**Third-party code.** The BCPack decoder (`server/extract/bcpack.py` and its two table files) is adapted from [bcpack-rs](https://github.com/Ahmet-Dedeler/bcpack-rs) by Ahmet Dedeler, which uses rANS tables and decoder logic from Microsoft's [silicon-rans](https://github.com/microsoft/silicon-rans). Both are MIT-licensed. Their license texts are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
