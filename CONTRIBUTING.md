# Contributing

Thanks for helping with Leonida Radio Player. Bug reports, fixes, confirmed song titles and research into the game's formats are all welcome.

## The one rule: no game content

**This repository contains no game content, and it has to stay that way.** Every user extracts their own files from their own copy of the game. Please don't add any of these to an issue, a pull request or a commit:

- **Audio:** songs, DJ lines, idents, ads, news, talk shows or podcasts, in any format, even short clips
- **Images:** logos, covers, textures or screenshots of them
- **Text from the game:** lyrics, transcripts of dialogue, or text tables
- **Game files** or anything cut out of them: `.rpf`, `.awc`, `.ttpf`, or raw byte dumps of their contents
- **Your `library/` folder** or any part of it

**What's fine** is factual information about the content: station names, song titles and artists, track IDs, offsets, sizes, counts, and descriptions of file formats. That's what `content/` and `docs/TECHNICAL.md` hold.

`.gitignore` already keeps `library/`, `research/`, `build/`, `dist/` and `radio.config.json` out of git. Don't force-add them.

## Reporting a bug

[Open an issue](../../issues/new/choose) and pick the **Bug report** form. [docs/ISSUES.md](docs/ISSUES.md) explains how to write a good one. In short, include:

- **What happened** and what you expected
- **The version** of `RadioPlayer.exe`, or the commit if you run from source
- **Your game files:** the output of `RadioPlayer.exe --extract --check-game "<game folder>"`. It shows which files were found and whether their sizes match the supported build.
- **For an extraction problem:** the error and the end of the log the player shows. Remove your user name from paths if you like.
- **For a playback problem:** the browser and its version, the station, and what was playing

Don't attach extracted files. If a specific track is wrong, give its station folder and track ID instead (for example `st_26c415000` and the track number the player shows).

## Setting up

The [Developing](README.md#developing) section of the README covers running from source. In short, you need **Python 3.12+** (no packages), **Node.js 22.22+, 24.15+ or 26+** and **Rust** for the extraction and the runtime layer:

```powershell
cargo build --release --manifest-path runtime/Cargo.toml
npm --prefix player ci
npm --prefix player run build
python server/main.py --no-browser
```

```powershell
npm --prefix player start
```

Then open <http://localhost:4200>. To try the extraction, you need a copy of the game (see [Game files needed](README.md#game-files-needed)).

**Read [docs/TECHNICAL.md](docs/TECHNICAL.md) before changing the extraction or the radio engine.** It explains the archive and audio formats, how the game schedules its radio, and how the player reproduces it.

## Making changes

### The player (`player/`)

- **Format with Prettier** before committing: run `npx prettier --write "src/**/*.{ts,html,scss}"` in `player/`. The settings are in `player/.prettierrc` and `player/.editorconfig`.
- **Keep the radio logic in `radio/radio.service.ts`** and the components for display, as they are now.
- **Check all three screens:** the setup screen (rename your `library/` folder to see it), the radio itself and the Settings tab.

### The server (`server/`) and the extraction (`runtime/extract/`)

- **Dependencies stay small.** The server uses only the Python standard library. The runtime layer (`runtime/src/`) uses only Rust's standard library. The extraction uses a few small crates: `serde_json`, `serde`, `indexmap`, `flate2` and `memchr`. Everything is packed into `RadioPlayer.exe`, so each new dependency makes the download bigger. Ask in an issue first if you think one is needed, and add its license to `THIRD_PARTY_NOTICES.md`.
- **Never change the game files.** The extraction only reads from the game folder.
- **Keep extraction resumable.** Steps that write files should skip files that already exist, and write to a `.part` file before renaming, so an interrupted run can carry on.
- **Keep the progress output working.** With `--json`, progress lines start with `@@` and the server reads them to drive the progress bar. Keep the exit codes documented at the top of `runtime/extract/src/main.rs`.
- **No re-encoding.** Audio is copied from the game's Opus packets as it is.
- **Both audio modes write the same bytes.** The extraction writes each audio file with the runtime layer's own code (`Runtime::render`), so they can't drift apart. If you change how audio is built, run `python -I runtime/check_against_library.py <game folder> <library>` against a library extracted before the change.
- **Go easy on hard disks while testing.** A full run reads `audio.rpf` (28 GB) and writes about 5 GB. Add `--max-mbps 20` to slow it down, and extract into a library on another drive if you can.
- **Code from another project.** Keep its license header, and add its name, the commit you took it from and its license text to `THIRD_PARTY_NOTICES.md`.

### Game versions

The extraction is matched to one build of the game and finds some content by its exact position in the archives. The supported file sizes are in `GAME_FILES`, in both `runtime/extract/src/main.rs` and `server/library.py`.

If a game update changes those files, a pull request that supports the new build is very welcome. Please:

- **Keep the current build working**, or explain in the pull request why it can't be.
- **List what you checked** on the new build: stations, logos, podcasts, credits.
- **Update the sizes** in the README's [Game files needed](README.md#game-files-needed) section.

### Content (`content/`)

These hand-made JSON files are built into the exe. The exception is `runtime_index.json`: it is generated with `radio_extract make-index`, so don't edit it by hand.

- **Song titles (`track_titles.json`):** add a title only when you've confirmed it by ear and it appears in that station's credits. Key it by track ID, or for a song stored without one (track ID 0) by `src:` and its offset in `audio.rpf` from `stations.json` (`"src:0x1ed83b000"`), with `title`, `artist` and `source` (how you confirmed it, for example `"lyrics"`). Say in the pull request how you matched it, but don't paste the lyrics.
- **Station names, info and credits links:** say where the information comes from (the game credits, an ident, an official source).
- **Song lines (`dj_track_cues.json`):** generated by `research/tools/dj_track_cues.py` from the lines' names in the game (`dj_intro_<song>_NN`, `dj_outro_<song>_NN`). To correct one, say which `src` it is, which song it's about, and how you checked it. Don't paste what the DJ says.
- **Podcasts (`podcasts.json`):** if you change an episode's parts or their order, describe how you checked it.

### Docs

If your change affects how something works or how people use it, update `README.md` or `docs/TECHNICAL.md` in the same pull request. Both are written in short, plain sentences with bold lead-ins and tables. Please keep to that style.

## Testing

There are no automated tests yet. Before you open a pull request:

1. **Build the player** with `npm --prefix player run build`, with no errors.
2. **Run it from source** and play a music station, a talk station and a podcast.
3. **If you changed the Rust part,** run `cargo test --release` in `runtime/`. For the runtime layer, also run `check_against_library.py` (above), and play a station with **Play from the game files** chosen in Settings.
4. **If you changed the extraction,** run it into a fresh library folder (`--library <empty folder>`), then run it again to check that it resumes and skips what's done. `--extract --check` should report everything as extracted.
5. **If you changed the build,** run `build.ps1` and start `dist/RadioPlayer.exe`.

GitHub Actions also builds the exe on every pull request. The build must pass, and you can download the result from the run's artifacts.

## Pull requests

- **One change per pull request.** Small pull requests are easier to review.
- **Describe what changed and why,** and how you tested it. Mention the game build you tested with.
- **Don't commit** the exe, `build/`, `dist/`, `library/`, `research/` or `radio.config.json`.
- **Write commit messages** that say what the commit does, in the imperative: "Add logo for The Vault", "Fix resume after cancel".

## Releases

Releases are made by the maintainer. Pushing a version tag like `v1.2.0` makes the GitHub workflow build `RadioPlayer.exe` and attach it to the release.

## License

By contributing, you agree that your contributions are released under the [MIT License](LICENSE), like the rest of the code in this repository.

## A note on the project

This is an unofficial fan project, not affiliated with or endorsed by Rockstar Games or Take-Two Interactive. All game content belongs to its owners.
