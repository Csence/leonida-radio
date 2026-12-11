import { Injectable, computed, effect, signal } from '@angular/core';
import {
  Category,
  Channel,
  Clip,
  DjLineOption,
  Episode,
  Item,
  RadioData,
  RadioRules,
  RuleCondition,
  RuleTable,
  Show,
  Station,
  StationInfo,
  TrackCues,
  TrackTitle,
  WeatherNow,
  Window,
} from './radio.models';

/**
 * The radio engine.
 *
 * Builds an endless GTA-style programme for each station from stations.json, following the game's
 * scheduler with the rules in radio_rules.json: music, idents, DJ banter, ad breaks, news. Songs
 * carry intro/outro "dj" windows from the game's own markers; DJ lines are dropped into them and the
 * music is ducked under the voice. Talk stations rotate through their shows' episodes, and
 * standalone podcasts play on demand. In Live mode every station runs on a shared clock, so tuning
 * away and back lands you further into the show.
 */

// Served by the radio server (server/radio_server.py): the library first, then the shipped content.
const ROOT = '/';

// How loud each file plays. The game's audio is peak-normalised when it's built (every file peaks near -1 dBFS), and
// each file's headroom (stations.json, hundredths of a dB) says how much quieter the game plays it, which keeps the
// mastered balance between songs, DJ lines, idents and ads. Libraries made before headroom was recorded fall back to
// measuring each file and evening them out around TARGET_DB.
const TARGET_DB = -15;
const headroomGain = (h: number) => Math.pow(10, -h / 2000);
// The radio's sum goes through the game's radio_compressor preset (the audio config metadata): -10 dB threshold,
// 2:1 ratio, 30 ms attack, 120 ms release. It levels songs and lets a DJ line push the music down a little.
const RADIO_COMPRESSOR = { threshold: -10, ratio: 2, attack: 0.03, release: 0.12 };
// How far the music dips under a DJ line (about -4.4 dB). The game's own dip wasn't found, so this is the player's
// choice: gentle, since the DJ lines are already mastered louder than the songs (lower headroom).
const DUCK_DEPTH = 0.6;
const CACHE_SIZE = 10; // decoded songs are ~90 MB each
const LIVE_EPOCH = Date.UTC(2026, 0, 1) / 1000;
const LIVE_LOOP = 12 * 3600;

const KIND: Record<string, string> = {
  dj: 'DJ',
  ad: 'Advert',
  ident: 'Station ident',
  to_news: 'DJ · to the news',
  news: 'Weasel News',
  weather: 'Weather',
};
/** Clip types that are speech, played on the voice bus. */
const VOICE = new Set(['dj', 'to_news']);
const CAT_ITEM = {
  IDENT: 'ident',
  DJ_BANTER: 'dj',
  DJ_BANTER_STORY: 'dj',
  ADVERT: 'ad',
  TO_NEWS: 'to_news',
  NEWS: 'news',
  WEATHER: 'weather',
} as const;
const DEFAULT_RULES: RadioRules = {
  tuneInStart: [0.1, 0.8],
  djIntroChance: 0.6,
  djOutroChance: 0.4,
  transitions: { MUSIC: [{ cat: 'MUSIC', conditions: [{ type: 'const', value: 1 }] }] },
};

function curveAt(pts: [number, number][] | undefined, x: number) {
  if (!pts || !pts.length) return 1;
  if (x <= pts[0][0]) return pts[0][1];
  for (let i = 1; i < pts.length; i++) {
    const [x1, y1] = pts[i - 1],
      [x2, y2] = pts[i];
    if (x <= x2) return y1 + ((y2 - y1) * (x - x1)) / Math.max(1e-9, x2 - x1);
  }
  return pts[pts.length - 1][1];
}
const PROGRESS_KEY = 'radio.podcastProgress';

/** Where each show was left off: { showId: { ep, t } }. */
type Progress = Record<string, { ep: string; t: number }>;
const loadProgress = (): Progress => {
  try {
    return JSON.parse(localStorage.getItem(PROGRESS_KEY) ?? '{}') as Progress;
  } catch {
    return {};
  }
};

function rng(seed: number) {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
}
type Rng = ReturnType<typeof rng>;
const pick = <T>(arr: T[], r: Rng): T => arr[Math.floor(r() * arr.length)];
const fileName = (f: string) => f.split('/').pop() ?? f;

// Every file an item needs (song + its DJ lines), so nothing is decoded after playback starts.
// Show parts stream through an <audio> element, so they have nothing to decode.
// Songs longer than this (one-track mix stations such as The Vault, 84 minutes) are streamed through
// an <audio> element too: decoded whole they would need gigabytes of memory.
const LONG_SONG = 20 * 60;
const isLongSong = (it: Item) => it.type === 'song' && it.song.dur > LONG_SONG;
const filesOf = (it: Item): string[] =>
  isLongSong(it)
    ? []
    : it.type === 'song'
      ? [it.song.file, it.intro?.file, it.outro?.file].filter((f): f is string => !!f)
      : it.type === 'part'
        ? []
        : [it.clip.file];
const durOf = (it: Item) => (it.type === 'song' ? it.song.dur : it.type === 'part' ? it.end - it.start : it.clip.dur);
/** How often the weather in the listener's city is asked for again (the server caches it for 20 minutes). */
const WEATHER_MS = 10 * 60 * 1000;

/** The part of the day a time-of-day line is about, by the local hour. The game's hour ranges are tuning values set at
 *  run time, so these are estimates. */
function partOfDay(hour: number): 'morning' | 'afternoon' | 'evening' | 'night' {
  return hour >= 5 && hour < 12 ? 'morning' : hour >= 12 && hour < 17 ? 'afternoon' : hour >= 17 && hour < 22 ? 'evening' : 'night';
}
/** DJ lines the game says only in a certain situation (weather, time of day, around the song they name) are tagged; the
 *  rest are plain. */
const plainLines = (pool: Clip[] | undefined) => pool?.filter((c) => !c.weather && !c.tod && !c.cue);

// A DJ line that fits inside a marker window: prefer lines that fill most of it.
const fitsWindow = (c: Clip, win: number) => win >= 2 && c.dur <= win + 0.3 && c.dur >= Math.min(2.5, win * 0.35);
function fitLine(pool: Clip[] | undefined, win: number, r: Rng): Clip | null {
  if (!pool || !pool.length || win < 2) return null;
  const fits = pool.filter((c) => fitsWindow(c, win));
  if (!fits.length) return null;
  fits.sort((a, b) => b.dur - a.dur);
  return pick(fits.slice(0, Math.max(4, Math.ceil(fits.length / 2))), r);
}

interface BufInfo {
  gain: number;
  lead: number;
}

@Injectable({ providedIn: 'root' })
export class RadioService {
  // ---- public state -------------------------------------------------------------------------
  readonly stations = signal<Station[]>([]);
  readonly status = signal('Loading stations…');
  readonly error = signal<string | null>(null);

  /**
   * Selector tiles per band. Radio: music and live talk stations. On Demand: podcasts, then talk
   * archives that aren't podcasts (long-form mixes). Talk stations whose every segment is part of a
   * podcast episode, and that have no idents of their own, are left out.
   */
  readonly channels = signal<Record<'radio' | 'demand', Channel[]>>({ radio: [], demand: [] });

  /** The station on air, or null when the radio is off (muted) or a podcast is playing. */
  readonly current = signal<Station | null>(null);
  /** The podcast playing, if any. Only one of current and show is ever set. */
  readonly show = signal<Show | null>(null);
  readonly episode = signal<Episode | null>(null);
  /** Channel id of what's on air: station slug, "podcast:<id>", or null. */
  readonly onAir = computed(() => this.current()?.slug ?? (this.show() ? 'podcast:' + this.show()!.id : null));
  readonly onAirName = computed(() => this.current()?.name ?? this.show()?.name ?? null);
  /** Podcast part boundaries as fractions of the episode, for the progress bar. */
  readonly chapters = computed(() => {
    const ep = this.episode();
    return ep ? ep.chapters.slice(1).map((c) => c.start / ep.dur) : [];
  });
  readonly tuning = signal(false);
  readonly kind = signal('Off air');
  readonly title = signal('');
  readonly detail = signal('');
  readonly duration = signal(0);
  readonly elapsed = signal(0);
  readonly windows = signal<Window[]>([]);
  readonly progress = computed(() => {
    const d = this.duration();
    return d ? Math.max(0, Math.min(1, this.elapsed() / d)) : 0;
  });

  readonly volume = signal(0.8);
  readonly live = signal(true);

  /** The weather in the listener's city (Settings), or null before the first answer. */
  readonly weather = signal<WeatherNow | null>(null);
  /** The current minute, so what depends on the time of day follows it. */
  private readonly minute = signal(Math.floor(Date.now() / 60000));
  /** Which weather line a DJ would say now (Settings shows it): the good kind, the bad kind, or none. */
  readonly weatherLines = computed<'good' | 'bad' | 'none'>(() => {
    this.minute();
    return this.weatherLineAt(Date.now() / 1000) ?? 'none';
  });

  /**
   * The weather line the game's DJ says at time t (seconds since 1970), as the game decides it (0x14245a1a0): a bad
   * one when it rains, a good one when it's sunny between 9:00 and 15:59 local time, otherwise none. The weather is
   * the listener's city's (Settings); without a city it's the game's own Vice City sunshine, on the listener's clock.
   */
  weatherLineAt(t: number): 'good' | 'bad' | null {
    const w = this.weather();
    if (!w) return null; // not asked yet: a sunny line shouldn't slip in before the answer
    let rain = false,
      sunny = true,
      hour = new Date(t * 1000).getHours();
    if (w.place) {
      if (!w.weather) return null; // the city's weather can't be fetched
      rain = w.weather.rain;
      sunny = w.weather.sunny;
      hour = new Date((t + w.weather.utcOffset) * 1000).getUTCHours();
    }
    if (rain) return 'bad';
    return sunny && hour >= 9 && hour <= 15 ? 'good' : null;
  }

  /** Credited song list per station slug (data/credits_radio.json via station_credits.json). */
  readonly credits = signal<Record<string, { songs: { title: string; artist: string }[]; hosts: string[] }>>({});

  // ---- audio graph and run state -----------------------------------------------------------
  private ctx?: AudioContext;
  private master!: GainNode;
  private musicGain!: GainNode;
  private voiceGain!: GainNode;
  private data?: RadioData;
  private trackTitles: Record<string, TrackTitle> = {};
  private rules: RadioRules = DEFAULT_RULES;
  private token = 0;
  private skipFlag = false;
  private active: { src: AudioBufferSourceNode; g: GainNode }[] = [];
  private readonly cache = new Map<string, Promise<AudioBuffer>>();
  private readonly info = new WeakMap<AudioBuffer, BufInfo>();
  private nowStart = 0;
  private audio?: HTMLAudioElement;
  /** Plays show parts on talk stations (episodes are too long to decode whole). */
  private talkAudio?: HTMLAudioElement;
  private talkPart: Extract<Item, { type: 'part' }> | null = null;
  private progressSaved = 0;

  constructor() {
    effect(() => {
      const v = this.volume();
      if (this.ctx) this.master.gain.setTargetAtTime(v, this.ctx.currentTime, 0.03);
    });
    setInterval(() => {
      const ep = this.episode();
      if (ep && this.audio) {
        const t = this.audio.currentTime;
        this.elapsed.set(t);
        const k = ep.chapters.filter((c) => c.start <= t + 0.01).length;
        this.detail.set(`${this.show()?.host} · part ${Math.max(1, k)} of ${ep.chapters.length}`);
        if (Date.now() - this.progressSaved > 5000) this.saveProgress();
      } else if (this.talkPart && this.talkAudio) {
        this.elapsed.set(this.talkAudio.currentTime - this.talkPart.start);
      } else if (this.ctx && this.duration()) this.elapsed.set(this.ctx.currentTime - this.nowStart);
      this.minute.set(Math.floor(Date.now() / 60000));
    }, 250);
    addEventListener('pagehide', () => this.saveProgress());
    this.refreshWeather();
    setInterval(() => this.refreshWeather(), WEATHER_MS);
  }

  /** Ask the server for the weather in the saved city (after the city changes, too). */
  async refreshWeather() {
    try {
      const res = await fetch('/api/weather', { cache: 'no-store' });
      if (res.ok) this.weather.set((await res.json()) as WeatherNow);
    } catch {
      // the server is gone: keep the last answer
    }
  }

  /**
   * A song's title and artist: by its track ID, or for a stream with no track ID (0) by its place in audio.rpf
   * (track_titles.json key "src:0x..."), so streams that share ID 0 can be told apart.
   */
  titleOf(s: { trackid: number; src: string }): TrackTitle | undefined {
    return (s.trackid ? this.trackTitles[s.trackid] : undefined) ?? this.trackTitles['src:' + s.src];
  }

  /** Load stations.json again, for example after the library was set up again. Playback carries on. */
  reload() {
    if (this.started) this.load();
  }

  // ---- loading ------------------------------------------------------------------------------
  private started = false;

  /** Load the stations. Called once the extracted files are known to be there (LibraryService). */
  start() {
    if (this.started) return;
    this.started = true;
    this.load();
  }

  private async load() {
    const json = <T>(path: string, fallback: T): Promise<T> =>
      fetch(ROOT + path, { cache: 'no-cache' }) // revalidate: they change with updates
        .then((r) => (r.ok ? (r.json() as Promise<T>) : fallback))
        .catch(() => fallback);
    try {
      const res = await fetch(ROOT + 'stations.json', { cache: 'no-cache' });
      if (!res.ok) throw new Error(`stations.json ${res.status}`);
      const data = (await res.json()) as RadioData;
      const [names, link, credits, titles, byEar, logos, podcasts, info, rules, cues] = await Promise.all([
        json<Record<string, string>>('station_names.json', {}),
        json<Record<string, string>>('station_credits.json', {}),
        json<{ station: string; songs: { title: string; artist: string }[]; hosts: string[] }[]>(
          'data/credits_radio.json',
          [],
        ),
        json<Record<string, TrackTitle>>('track_titles.json', {}),
        // the titles confirmed by ear that ship with the player, for tracks the game's text table doesn't name
        json<Record<string, TrackTitle>>('content/track_titles.json', {}),
        json<Record<string, string>>('logos/logos.json', {}),
        json<{ shows?: Show[] }>('podcasts.json', {}),
        json<{ stations?: Record<string, StationInfo> }>('station_info.json', {}),
        json<RadioRules | null>('radio_rules.json', null),
        // the DJ lines that name a song: matched to the songs by transcript (research/tools/dj_track_cues.py)
        json<TrackCues>('dj_track_cues.json', {}),
      ]);
      this.rules = rules?.tables || rules?.transitions ? rules : DEFAULT_RULES;
      data.shared ??= {};
      data.stations.forEach((st, i) => {
        st.index = i;
        for (const c of st.clips['dj_general'] ?? []) {
          const cue = cues.lines?.[c.src];
          if (cue) c.cue = cue;
        }
        st.defaultName = st.name;
        st.name = (names[st.slug] ?? '').trim() || st.name;
        if (logos[st.slug]) st.logo = ROOT + logos[st.slug];
        st.info = info.stations?.[st.slug];
      });
      const byName = Object.fromEntries(credits.map((c) => [c.station, c]));
      const cr: Record<string, { songs: { title: string; artist: string }[]; hosts: string[] }> = {};
      for (const [slug, cname] of Object.entries(link)) if (byName[cname]) cr[slug] = byName[cname];
      this.credits.set(cr);
      this.trackTitles = { ...byEar, ...titles };
      this.data = data;
      this.stations.set(data.stations);
      this.buildChannels(data.stations, podcasts.shows ?? [], logos);
      const { radio, demand } = this.channels();
      const podcastCount = demand.filter((c) => c.show).length;
      this.status.set(
        `${radio.length} stations · ${podcastCount} podcasts · ${(data.shared.ad ?? []).length} ads · ` +
          `${(data.shared.news ?? []).length} news bulletins`,
      );
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      this.error.set(`Could not load stations.json (${msg}). Is RadioPlayer.exe still running, and has the audio been extracted?`);
      this.status.set('');
    }
  }

  private buildChannels(stations: Station[], allShows: Show[], logos: Record<string, string>) {
    const shows = allShows
      .map((sh) => ({ ...sh, episodes: sh.episodes.filter((e) => e.file) }))
      .filter((sh) => sh.episodes.length);
    shows.forEach((sh) => {
      const logo = logos['podcast:' + sh.id];
      if (logo) sh.logo = ROOT + logo;
    });
    // Shows with a slug air on that station and play there; the rest are standalone podcasts.
    stations.forEach((st) => (st.shows = shows.filter((sh) => sh.slug === st.slug)));
    const podcasts = shows.filter((sh) => !sh.slug);
    const standalone = new Set(podcasts.flatMap((sh) => sh.episodes.flatMap((e) => e.segments)));
    const hostsText = (i?: StationInfo) =>
      (i?.hosts ?? []).map((h) => (h.role ? `${h.name} ${h.role}` : h.name)).join(' · ') + (i?.note ? ` (${i.note})` : '');
    const stationChannel = (st: Station): Channel => ({
      id: st.slug,
      name: st.name,
      logo: st.logo,
      genre: st.info?.genre,
      hosts: hostsText(st.info) || undefined,
      station: st,
    });
    const live = (st: Station) => st.mode === 'music' || !!st.shows?.length || (st.clips['ident'] ?? []).length > 0;
    // a talk folder made only of standalone podcasts (Talk 03) isn't a station
    const onlyPodcasts = (st: Station) => st.songs.length > 0 && st.songs.every((s) => standalone.has(s.file));
    this.channels.set({
      radio: stations.filter(live).map(stationChannel),
      demand: [
        ...podcasts.map(
          (sh): Channel => ({
            id: 'podcast:' + sh.id,
            name: sh.name,
            logo: sh.logo,
            genre: 'Podcast',
            hosts: sh.host,
            show: sh,
          }),
        ),
        ...stations.filter((st) => !live(st) && !onlyPodcasts(st)).map(stationChannel),
      ],
    });
  }

  // ---- public controls ----------------------------------------------------------------------
  /** Tune a selector tile: a station, or a podcast (resuming where it was left off). */
  playChannel(ch: Channel) {
    if (ch.station) this.tune(ch.station);
    else if (ch.show) this.playShow(ch.show);
  }

  async tune(st: Station) {
    if (this.current() === st) return;
    this.stopPodcast();
    this.ensureContext();
    this.current.set(st);
    this.setNow('Tuning', st.name, '', 0, 0);
    await this.ctx!.resume();
    if (this.current() !== st) return; // retuned or switched off meanwhile
    this.run(st).catch((e) => {
      console.error(e);
      this.tuning.set(false);
      if (this.current() === st) this.current.set(null); // allow a retry
      this.detail.set('Error: ' + (e instanceof Error ? e.message : e));
    });
  }

  /** Play an episode of a show. Without one, resume the episode the show was left on, at the same point. */
  async playShow(show: Show, ep?: Episode) {
    if (this.show() === show && (!ep || this.episode() === ep)) return;
    let start = 0;
    if (!ep) {
      const saved = loadProgress()[show.id];
      ep = show.episodes.find((e) => e.id === saved?.ep) ?? show.episodes[0];
      if (saved?.ep === ep.id) start = saved.t;
    }
    this.saveProgress();
    // stop the radio
    this.token++;
    if (this.ctx && this.active.length) this.stopAll();
    this.stopTalkPart();
    this.current.set(null);
    this.ensureContext();
    const audio = this.podcastAudio();
    this.show.set(show);
    this.episode.set(ep);
    this.tuning.set(true);
    const n = show.episodes.indexOf(ep) + 1;
    this.setNow(`Episode ${n} of ${show.episodes.length}`, ep.title, show.host, ep.dur, 0);
    audio.src = ROOT + ep.file;
    audio.currentTime = start > ep.dur - 5 ? 0 : start;
    await this.ctx!.resume();
    if (this.episode() !== ep) return;
    audio.play().catch((e) => {
      if (this.episode() !== ep) return;
      this.tuning.set(false);
      this.detail.set('Error: ' + (e instanceof Error ? e.message : e));
    });
  }

  /** Seek within the podcast episode (fraction 0-1). */
  seek(frac: number) {
    const ep = this.episode();
    if (ep && this.audio) this.audio.currentTime = Math.max(0, Math.min(1, frac)) * ep.dur;
  }

  /** Radio off: stops the programme, not just the volume. */
  off() {
    this.stopPodcast();
    this.stopTalkPart();
    this.token++;
    this.tuning.set(false);
    if (this.ctx && this.active.length) this.stopAll();
    this.current.set(null);
    this.setNow('Off air', '', '', 0, 0);
  }

  /** Browsers only start audio after a click or key press; the mouse wheel doesn't count. */
  canStartAudio() {
    return this.ctx?.state === 'running' || (navigator.userActivation?.hasBeenActive ?? true);
  }

  /** Radio: next item. Podcast: next part of the episode, then the next episode. */
  skip() {
    if (this.current()) this.skipFlag = true;
    const ep = this.episode();
    if (!ep || !this.audio) return;
    const next = ep.chapters.find((c) => c.start > this.audio!.currentTime + 1);
    if (next) this.audio.currentTime = next.start;
    else this.nextEpisode();
  }

  private nextEpisode() {
    const show = this.show(),
      ep = this.episode();
    if (!show || !ep) return;
    const next = show.episodes[show.episodes.indexOf(ep) + 1];
    if (next) {
      this.playShow(show, next);
      return;
    }
    // finished the last episode: start from the top next time
    this.audio?.pause();
    this.show.set(null);
    this.episode.set(null);
    const p = loadProgress();
    delete p[show.id];
    localStorage.setItem(PROGRESS_KEY, JSON.stringify(p));
    this.off();
  }

  private podcastAudio() {
    if (this.audio) return this.audio;
    const a = (this.audio = new Audio());
    a.preload = 'auto';
    // through the same master gain as the radio, so the volume slider works the same
    this.ctx!.createMediaElementSource(a).connect(this.master);
    a.addEventListener('playing', () => this.tuning.set(false));
    a.addEventListener('waiting', () => this.tuning.set(true));
    a.addEventListener('ended', () => this.nextEpisode());
    return a;
  }

  private stopPodcast() {
    if (!this.show()) return;
    this.saveProgress();
    this.audio?.pause();
    this.show.set(null);
    this.episode.set(null);
  }

  private saveProgress() {
    const show = this.show(),
      ep = this.episode();
    this.progressSaved = Date.now();
    if (!show || !ep || !this.audio) return;
    const p = loadProgress();
    p[show.id] = { ep: ep.id, t: Math.round(this.audio.currentTime) };
    localStorage.setItem(PROGRESS_KEY, JSON.stringify(p));
  }

  // ---- audio --------------------------------------------------------------------------------
  private ensureContext() {
    if (this.ctx) return;
    const ctx = (this.ctx = new AudioContext());
    this.master = ctx.createGain();
    this.master.connect(ctx.destination);
    this.master.gain.value = this.volume();
    // music and voice -> the radio compressor -> master
    const c = RADIO_COMPRESSOR,
      comp = ctx.createDynamicsCompressor();
    comp.threshold.value = c.threshold;
    comp.knee.value = 0;
    comp.ratio.value = c.ratio;
    comp.attack.value = c.attack;
    comp.release.value = c.release;
    // Web Audio adds make-up gain of (1 / gain at 0 dBFS) ^ 0.6 to its compressor; take it off again so the
    // compressor only lowers peaks, as the game's does
    const fullRangeDb = c.threshold - c.threshold / c.ratio,
      trim = ctx.createGain();
    trim.gain.value = Math.pow(10, (fullRangeDb * 0.6) / 20);
    comp.connect(trim);
    trim.connect(this.master);
    this.musicGain = ctx.createGain();
    this.musicGain.connect(comp);
    this.voiceGain = ctx.createGain();
    this.voiceGain.connect(comp);
  }

  // Loudness + lead-in analysis, done once per decoded buffer.
  private analyse(buf: AudioBuffer) {
    const d = buf.getChannelData(0),
      B = 19200; // 0.4 s blocks, gated like a loudness meter
    let sum = 0,
      n = 0;
    for (let i = 0; i + B <= d.length; i += B) {
      let s = 0;
      for (let j = i; j < i + B; j += 4) s += d[j] * d[j];
      const ms = s / (B / 4);
      if (ms > 1e-5) {
        sum += ms;
        n++;
      }
    }
    const db = n ? 10 * Math.log10(sum / n) : TARGET_DB;
    let lead = 0;
    while (lead < d.length && Math.abs(d[lead]) < 0.003) lead++;
    const gain = Math.min(2.5, Math.max(0.4, Math.pow(10, (TARGET_DB - db) / 20)));
    this.info.set(buf, { gain, lead: Math.max(0, lead / buf.sampleRate - 0.05) });
    return buf;
  }

  private buffer(file: string): Promise<AudioBuffer> {
    const url = ROOT + file;
    const hit = this.cache.get(url);
    if (hit) return hit;
    const p = fetch(url)
      .then((r) => {
        if (!r.ok) throw new Error(`${file} ${r.status}`);
        return r.arrayBuffer();
      })
      .then((b) => this.ctx!.decodeAudioData(b))
      .then((b) => this.analyse(b))
      .catch((e) => {
        this.cache.delete(url);
        throw e;
      });
    this.cache.set(url, p);
    if (this.cache.size > CACHE_SIZE) this.cache.delete(this.cache.keys().next().value!);
    return p;
  }

  private loadItem(it: Item) {
    return Promise.all(filesOf(it).map((f) => this.buffer(f)));
  }

  // Each source gets its own gain node: the game's level for the file (its headroom), or without one a measured,
  // evened-out level; a short fade-in when starting mid-file, to avoid clicks.
  private play(buf: AudioBuffer, bus: GainNode, when: number, offset = 0, headroom?: number) {
    const ctx = this.ctx!;
    const src = ctx.createBufferSource();
    src.buffer = buf;
    const measured = (this.info.get(buf) ?? { gain: 1 }).gain * (bus === this.voiceGain ? 1.15 : 1);
    const g = ctx.createGain(),
      level = headroom !== undefined ? headroomGain(headroom) : measured;
    src.connect(g);
    g.connect(bus);
    const at = Math.max(when, ctx.currentTime);
    g.gain.setValueAtTime(offset > 0.05 ? 0 : level, at);
    if (offset > 0.05) g.gain.linearRampToValueAtTime(level, at + 0.4);
    src.start(at, offset);
    this.active.push({ src, g });
    return src;
  }

  private stopAll(fade = 0.12) {
    const now = this.ctx!.currentTime;
    for (const { src, g } of this.active) {
      try {
        g.gain.cancelScheduledValues(now);
        g.gain.setValueAtTime(g.gain.value, now);
        g.gain.linearRampToValueAtTime(0, now + fade);
        src.stop(now + fade + 0.02);
      } catch {
        /* already stopped */
      }
    }
    this.active = [];
    const mg = this.musicGain.gain;
    mg.cancelScheduledValues(now);
    mg.setValueAtTime(mg.value, now);
    mg.linearRampToValueAtTime(1, now + fade);
  }

  // Resolves true at time t, false if the run was cancelled, 'skip' if the user skipped.
  private waitUntil(t: number, tok: number) {
    return new Promise<boolean | 'skip'>((res) => {
      const f = () => {
        if (tok !== this.token) return res(false);
        if (this.skipFlag) {
          this.skipFlag = false;
          return res('skip');
        }
        if (this.ctx!.currentTime >= t) return res(true);
        setTimeout(f, 50);
      };
      f();
    });
  }

  // Dips the music under a DJ line from t0 to t1. Both moves glide from wherever the gain is at the time
  // (setTargetAtTime), so a line right after another one, or a stopAll() ramp, never snaps the music back to full
  // first, and a line that starts soon after it's scheduled still gets a smooth dip.
  private duck(t0: number, t1: number, depth = DUCK_DEPTH) {
    const g = this.musicGain.gain,
      down = Math.max(this.ctx!.currentTime, t0 - 0.35);
    g.setTargetAtTime(depth, down, 0.1);
    g.setTargetAtTime(1, Math.max(down + 0.05, t1), 0.3);
  }

  // ---- programme ----------------------------------------------------------------------------
  // ---- Programming engine, rebuilt from the game's own scheduler (game_scarlett_master.exe) ----
  // After each item the game picks the next CATEGORY from the row for the previous category in the
  // station's transition table (0x1401cb460): every option's weight is the product of its conditions
  // (0x1401cb630, 0x1401cb910), 'modifier' conditions scale all the other options instead, and one
  // weighted random pick is made. radio_rules.json holds the game's standard music-station table,
  // decoded from the radio metadata in audio.rpf. Inside a category it continues through the list
  // from the last item played.
  //
  // Endless and deterministic for a station (seeded), so Live mode can resume mid-show.
  private *programme(st: Station, seed: number, startAt = Date.now() / 1000): Generator<Item, never> {
    if (st.mode === 'talk') return yield* this.talkProgramme(st, seed);
    const R = this.rules,
      r = rng(seed),
      C = st.clips;
    // the station's own transition table, or the game's standard music-station table
    const T: RuleTable = R.tables?.[R.stations?.[st.slug] ?? R.defaultTable ?? ''] ??
      (R.tables && R.defaultTable ? R.tables[R.defaultTable] : undefined) ?? {
        start: R.start,
        transitions: R.transitions ?? {},
      };
    // the game's music lists (day, night, second DJ): all play the station's songs
    const isMusic = (k: Category | null) => k === 'MUSIC' || k === 'MUSIC_NIGHT' || k === 'MUSIC_DJ2';
    // stations whose DJs hand over to the news carry it
    const hasNews = (C['dj_to_news'] ?? []).length > 0;
    const pools: Record<string, (Clip | Station['songs'][number])[]> = {
      MUSIC: st.songs,
      IDENT: C['ident'] ?? [],
      // the lines about the weather and the time of day are said over songs instead (djLines)
      DJ_BANTER: (plainLines(C['dj_general']) ?? []).filter((c) => c.dur > 6),
      DJ_BANTER_STORY: C['dj_solo'] ?? [],
      ADVERT: (R.noAdverts ?? []).includes(st.slug) ? [] : (this.data!.shared.ad ?? []).concat(C['station_ad'] ?? []),
      TO_NEWS: C['dj_to_news'] ?? [],
      NEWS: hasNews ? (this.data!.shared.news ?? []) : [],
      WEATHER: C['weather'] ?? [],
    };
    const mixes = st.mixes ?? [];
    // each list plays round-robin from a station-seeded shuffle, like the game continuing from the last item
    const order = {} as Record<string, (Clip | Station['songs'][number])[]>,
      pos = {} as Record<string, number>;
    for (const k of Object.keys(pools) as Category[]) {
      const a = pools[k].slice();
      for (let i = a.length - 1; i > 0; i--) {
        const j = Math.floor(r() * (i + 1));
        [a[i], a[j]] = [a[j], a[i]];
      }
      order[k] = a;
      pos[k] = 0;
    }
    const nextOf = (k: Category) => order[k][pos[k]++ % order[k].length];
    const avail = (k: Category) => (pools[isMusic(k) ? 'MUSIC' : k] ?? []).length > 0;
    const resolve = (k: Category): Category =>
      avail(k)
        ? k
        : k === 'WEATHER'
          ? avail('ADVERT')
            ? 'ADVERT'
            : 'MUSIC'
          : k === 'TO_NEWS'
            ? avail('NEWS')
              ? 'NEWS'
              : 'MUSIC'
            : 'MUSIC';
    // category -> when it last played: programme clock (s) and item count
    const last: Partial<Record<Category, { t: number; n: number }>> = {};
    // the station has been on air for a while: seed the history with a random phase per station
    for (const [k, mins, items] of [
      ['ADVERT', 14, 4],
      ['NEWS', 60, 15],
      ['DJ_BANTER', 12, 3],
      ['DJ_BANTER_STORY', 30, 8],
      ['IDENT', 6, 2],
      ['WEATHER', 40, 10],
    ] as [Category, number, number][])
      last[k] = { t: -r() * mins * 60, n: -Math.floor(r() * items) };
    let clock = 0,
      count = 0,
      prev: Category | null = null,
      run = 0; // how many items in a row were `prev`
    // the station's next mix, as show parts
    let mixIdx = 0;
    const nextMixParts = (): Item[] => {
      const mx = mixes[mixIdx++ % mixes.length];
      return mx.parts.map((p, k) => ({
        type: 'part',
        k,
        n: mx.parts.length,
        start: 0,
        end: p.dur,
        show: { id: st.slug, name: 'Scheduled mix', host: st.name, station: st.name, episodes: [] },
        ep: { id: `mix${mixIdx}-${k}`, title: mx.title, segments: [], file: p.file } as unknown as Episode,
      }));
    };
    // Scheduled mixes: like the game's station schedule (0x14245e740), a due slot plays ahead of the
    // normal rotation. Slots repeat every `everyHours`; each one plays the station's next mix.
    const every = (R.mixSchedule?.everyHours ?? 3) * 3600;
    let nextMix = (R.mixSchedule?.firstAfterMinutes ?? 40) * 60 + r() * every;
    // The next category: the station's transition table row for the previous one, one weighted pick (0x14245ddb0).
    const pickCat = (): Category => {
      const row = (prev && T.transitions[prev]) || T.start || T.transitions['MUSIC'] || [];
      const factor = (c: RuleCondition): number => {
        switch (c.type) {
          case 'const':
            return c.value ?? 1;
          case 'secondsSince': {
            const L = c.cat ? last[c.cat] : undefined;
            return curveAt(c.curve, L ? clock - L.t : clock + 3600);
          }
          case 'runLength': {
            const t = c.table ?? [];
            if (!t.length) return -1;
            const n = prev === c.cat ? run : 0;
            return t[Math.min(Math.max(Math.floor(n), 0), t.length - 1)];
          }
          case 'playerStation':
            return c.yes ?? 1;
          case 'hourOfDay': {
            const d = new Date((startAt + clock) * 1000);
            return curveAt(c.curve, d.getHours() + d.getMinutes() / 60 + d.getSeconds() / 3600);
          }
          default:
            return -1; // a condition the player doesn't know: no value, like the game's -1
        }
      };
      // weights and modifiers per option (0x1401cb630)
      const opts: { cat: Category; w: number; mod: number }[] = [];
      for (const o of row) {
        if (!avail(o.cat)) continue; // nothing to play in that category: the option is dropped
        let w = 1,
          mod = 1,
          applied = false;
        for (const c of o.conditions ?? []) {
          const f = factor(c);
          if (f === -1) continue;
          applied = true;
          if (c.modifier) mod *= f;
          else w *= f;
          if (w === 0) break;
        }
        if (applied && w > 0) opts.push({ cat: o.cat, w, mod });
      }
      // each option's modifier scales every other option (0x1401cb460), then one weighted pick
      for (const o of opts)
        if (o.mod !== 1) for (const p of opts) if (p !== o) p.w *= o.mod;
      let cat: Category = 'MUSIC';
      const total = opts.reduce((s, o) => s + o.w, 0);
      if (total > 0) {
        let x = r() * total;
        for (const o of opts)
          if ((x -= o.w) <= 0) {
            cat = o.cat;
            break;
          }
      }
      return resolve(cat);
    };

    // What the DJ says over a song's intro or outro, as the game decides it: one weighted pick among the options of the
    // station's DJ line set (radio_rules.json djLines; option sets 0x1f that the station object points to), then a
    // line of the picked kind that fits the window. A weather line the weather doesn't call for, or a time-of-day line
    // at night, means the DJ says nothing (0x14245a1a0 resolves to no line). `at` is the line's start on the
    // programme clock, `next` the category after the song (null: a scheduled mix).
    const djSet = R.djLines?.[R.stations?.[st.slug] ?? R.defaultTable ?? ''];
    const general = C['dj_general'] ?? [];
    const weatherLines = general.filter((c) => c.weather),
      todLines = general.filter((c) => c.tod);
    const lastLine: Record<string, number> = {}; // kind of line -> programme clock when one was last said
    const hourAt = (at: number) => {
      const d = new Date((startAt + at) * 1000);
      return d.getHours() + d.getMinutes() / 60 + d.getSeconds() / 3600;
    };
    // The lines about a song (dj_track_cues.json), by track ID: the game's dj_intro_<song>_NN and dj_outro_<song>_NN.
    const songLines = new Map<number, Clip[]>();
    for (const c of general)
      if (c.cue?.track) songLines.set(c.cue.track, [...(songLines.get(c.cue.track) ?? []), c]);
    const linesFor = (o: DjLineOption, at: number, win: number, song: Station['songs'][number]): Clip[] | null => {
      switch (o.line) {
        case 'intro':
          return C['dj_intro'] ?? null;
        case 'outro':
          return C['dj_outro'] ?? null;
        case 'song_intro':
        case 'song_outro': {
          // DJ_INTRO_<song> / DJ_OUTRO_<song> for the playing song (0x14245a1a0). When none of its lines fits (or it
          // has none), 0x142459e10 finds no variation and 0x1411b1900 retries with the option's follow-up context,
          // which 0x141f743c0 turns into the plain intro or outro context (set up in 0x145b7cd10)
          const intro = o.line === 'song_intro';
          const own = (song.trackid ? (songLines.get(song.trackid) ?? []) : []).filter(
            (c) => c.cue!.when === (intro ? 'before' : 'after'),
          );
          return own.some((c) => fitsWindow(c, win)) ? own : (C[intro ? 'dj_intro' : 'dj_outro'] ?? null);
        }
        case 'time': {
          if (!todLines.length) return null;
          const part = partOfDay(Math.floor(hourAt(at)));
          return todLines.filter((c) => c.tod === part);
        }
        case 'weather': {
          if (!weatherLines.length) return null;
          const k = this.weatherLineAt(startAt + at);
          return k ? weatherLines.filter((c) => c.weather === k) : [];
        }
        default:
          return null; // CTX_A69CD028: a context from the track's data the player can't resolve
      }
    };
    const talkOver = (
      which: 'intro' | 'outro',
      win: number,
      at: number,
      cur: Category,
      next: Category | null,
      song: Station['songs'][number],
    ) => {
      const set = djSet?.[which];
      if (!set) {
        // no DJ line set for this station: its plain line, or now and then another of its lines
        const pool = C['dj_' + which];
        return fitLine(pool, win, r) || (r() < (which === 'intro' ? 0.5 : 0.4) ? fitLine(plainLines(general), win, r) : null);
      }
      const factor = (c: RuleCondition): number => {
        switch (c.type) {
          case 'const':
            return c.value ?? 1;
          case 'secondsSinceLine': {
            const L = lastLine[c.line ?? ''];
            return L === undefined ? (c.never ?? 1) : curveAt(c.curve, at - L);
          }
          case 'currentIs':
            return cur === c.cat ? (c.yes ?? 1) : (c.no ?? 1);
          case 'nextIs':
            return next === c.cat ? (c.yes ?? 1) : (c.no ?? 1);
          case 'hourOfDay':
            return curveAt(c.curve, hourAt(at));
          default:
            return -1;
        }
      };
      const opts: { o: DjLineOption; pool: Clip[]; w: number; mod: number }[] = [];
      for (const o of set) {
        const pool = linesFor(o, at, win, song);
        // dropped: the station has no lines of that kind, or none fits this window (the windows are the player's own
        // limit). Kept: a weather or time-of-day kind that resolves to no line now; picking it means silence, as in
        // the game (0x142459d50 fails, so 0x1411b1900 sets up no line)
        if (!pool || (pool.length && !pool.some((c) => fitsWindow(c, win)))) continue;
        let w = 1,
          mod = 1,
          applied = false;
        for (const c of o.conditions ?? []) {
          const f = factor(c);
          if (f === -1) continue;
          applied = true;
          if (c.modifier) mod *= f;
          else w *= f;
          if (w === 0) break;
        }
        if (applied && w > 0) opts.push({ o, pool, w, mod });
      }
      for (const o of opts)
        if (o.mod !== 1) for (const p of opts) if (p !== o) p.w *= o.mod;
      const total = opts.reduce((sum, o) => sum + o.w, 0);
      if (total <= 0) return null;
      let x = r() * total,
        chosen = opts[opts.length - 1];
      for (const o of opts)
        if ((x -= o.w) <= 0) {
          chosen = o;
          break;
        }
      const line = fitLine(chosen.pool, win, r);
      if (line) lastLine[chosen.o.line] = at;
      return line;
    };

    let pending: Category | null = null; // the next category, when it was picked early (see the songs below)
    while (true) {
      if (mixes.length && clock >= nextMix) {
        for (const part of nextMixParts()) {
          yield part;
          clock += part.type === 'part' ? part.end : 0;
          count++;
        }
        nextMix += every;
        if (avail('IDENT')) {
          const id: Item = { type: 'ident', clip: nextOf('IDENT') as Clip };
          yield id;
          clock += durOf(id);
          count++;
          last['IDENT'] = { t: clock, n: count };
        }
        prev = 'IDENT';
        run = 1;
        pending = null;
        continue;
      }
      const cat = pending ?? pickCat();
      pending = null;
      // the DJ hands over to the news where the station has a line for it
      if (cat === 'NEWS' && avail('TO_NEWS')) {
        const hand: Item = { type: 'to_news', clip: nextOf('TO_NEWS') as Clip };
        yield hand;
        clock += durOf(hand);
        count++;
      }
      if (isMusic(cat)) {
        const s = nextOf('MUSIC') as Station['songs'][number];
        const begin = clock;
        let intro: Clip | null = null,
          outro: Clip | null = null;
        if (r() < (R.djIntroChance ?? 0.6))
          intro = talkOver('intro', s.intro[1] - s.intro[0], begin + s.intro[0], cat, null, s);
        clock += s.dur;
        count++;
        last[cat] = { t: clock, n: count };
        run = cat === prev ? run + 1 : 1;
        prev = cat;
        // what comes after the song decides whether the DJ talks over its outro (the game's outro conditions), so
        // the next category is picked now; a scheduled mix due next counts as none
        const mixDue = mixes.length > 0 && clock >= nextMix;
        if (!mixDue) pending = pickCat();
        if (r() < (R.djOutroChance ?? 0.4))
          outro = talkOver('outro', s.outro[1] - s.outro[0], begin + s.outro[0], cat, pending, s);
        yield { type: 'song', song: s, intro, outro };
        continue;
      }
      const item: Item = { type: CAT_ITEM[cat as keyof typeof CAT_ITEM] ?? 'dj', clip: nextOf(cat) as Clip };
      yield item;
      clock += durOf(item);
      count++;
      last[cat] = { t: clock, n: count };
      run = cat === prev ? run + 1 : 1;
      prev = cat;
    }
  }

  // Talk stations. When the station's shows are known (podcasts.json), it rotates through their
  // episodes: each part plays from the joined episode file, an ad break fills the "let's go to
  // commercial" gap between parts, and an ident plays between episodes. Otherwise its segments play
  // in order (by track ID, then storage order), with an ident between segments.
  private *talkProgramme(st: Station, seed: number): Generator<Item, never> {
    if (st.shows?.length) return yield* this.showProgramme(st, seed);
    const r = rng(seed),
      segs = st.songs.slice().sort((a, b) => a.trackid - b.trackid || parseInt(a.src) - parseInt(b.src));
    const idents = st.clips['ident'] ?? [];
    let i = Math.floor(r() * segs.length);
    while (true) {
      yield { type: 'song', song: segs[i % segs.length], intro: null, outro: null };
      if (idents.length && r() < 0.5) yield { type: 'ident', clip: pick(idents, r) };
      i++;
    }
  }

  private *showProgramme(st: Station, seed: number): Generator<Item, never> {
    const shows = st.shows!;
    const r = rng(seed),
      idents = st.clips['ident'] ?? [];
    const ads = (this.data!.shared.ad ?? []).concat(st.clips['station_ad'] ?? []);
    // round-robin across shows: episode 1 of each show, then episode 2 of each, ...
    const order: [Show, Episode][] = [];
    const most = Math.max(...shows.map((s) => s.episodes.length));
    for (let i = 0; i < most; i++) shows.forEach((s) => s.episodes[i] && order.push([s, s.episodes[i]]));
    for (let n = 0; ; n++) {
      const [show, ep] = order[n % order.length],
        ch = ep.chapters;
      for (let k = 0; k < ch.length; k++) {
        const start = ch[k].start,
          end = k + 1 < ch.length ? ch[k + 1].start - 0.3 : ep.dur;
        yield { type: 'part', show, ep, k, n: ch.length, start, end };
        if (k + 1 < ch.length && ads.length) {
          // commercial break between parts
          const m = 1 + Math.floor(r() * 2);
          for (let i = 0; i < m; i++) yield { type: 'ad', clip: pick(ads, r) };
        }
      }
      if (idents.length) yield { type: 'ident', clip: pick(idents, r) };
    }
  }

  /** The <audio> for show parts feeds the music bus, so volume and fades work as for songs. */
  private partAudio() {
    if (this.talkAudio) return this.talkAudio;
    const a = (this.talkAudio = new Audio());
    a.preload = 'auto';
    this.ctx!.createMediaElementSource(a).connect(this.musicGain);
    return a;
  }

  private stopTalkPart() {
    this.talkAudio?.pause();
    this.talkPart = null;
  }

  /** Plays one show part. Resolves false if the run was cancelled, true when the part ends or is skipped. */
  private async playPart(
    st: Station,
    it: Extract<Item, { type: 'part' }>,
    offset: number,
    tok: number,
    label?: [kind: string, title: string, what: string],
  ) {
    const a = this.partAudio();
    if (a.dataset['f'] !== it.ep.file) {
      a.src = ROOT + it.ep.file;
      a.dataset['f'] = it.ep.file;
      await new Promise<void>((res, rej) => {
        a.onloadedmetadata = () => res();
        a.onerror = () => rej(new Error('cannot load ' + it.ep.file));
      });
      if (tok !== this.token) return false;
    }
    a.currentTime = it.start + offset;
    await a.play();
    if (tok !== this.token) {
      a.pause();
      return false;
    }
    this.talkPart = it;
    this.tuning.set(false);
    const [kind, title, what] = label ?? [it.show.name, it.ep.title, `${it.show.host} · part ${it.k + 1} of ${it.n}`];
    this.setNow(kind, title, what, it.end - it.start, 0);
    this.elapsed.set(offset);
    return new Promise<boolean>((res) => {
      const f = () => {
        if (tok !== this.token) {
          if (this.talkPart === it) this.stopTalkPart();
          return res(false);
        }
        if (this.skipFlag) {
          this.skipFlag = false;
          this.stopTalkPart();
          return res(true);
        }
        if (a.ended || a.currentTime >= it.end) {
          this.stopTalkPart();
          return res(true);
        }
        setTimeout(f, 100);
      };
      f();
    });
  }

  private async run(st: Station) {
    const tok = ++this.token;
    const ctx = this.ctx!;
    if (this.active.length) this.stopAll();
    this.stopTalkPart();
    this.tuning.set(true);
    // when the programme's clock 0 is, so time-of-day rules follow the listener's clock
    const nowS = Date.now() / 1000;
    const startAt = this.live() ? nowS - ((nowS - LIVE_EPOCH) % LIVE_LOOP) : nowS;
    const gen = this.programme(st, 0x5eed + st.index * 7919, startAt);
    let item = gen.next().value,
      offset = 0;
    if (this.live()) {
      // the station has been on air since a fixed epoch
      let t = nowS - startAt;
      while (t > durOf(item)) {
        t -= durOf(item);
        item = gen.next().value;
      }
      offset = t;
    } else if (item.type === 'song') {
      // the game starts the first track at a random 10-80 % on tune-in
      const [a, b] = this.rules.tuneInStart ?? [0.1, 0.8];
      offset = item.song.dur * (a + Math.random() * (b - a));
    }
    let t = ctx.currentTime + 0.2;
    while (tok === this.token) {
      if (item.type === 'part' || isLongSong(item)) {
        if (this.active.length) await this.waitUntil(t, tok); // let the previous clip finish
        if (tok !== this.token) return;
        let ok: boolean;
        if (item.type === 'song') {
          // a one-track mix: stream it like a show part
          const s = item.song;
          const known = this.titleOf(s);
          const asPart = {
            type: 'part', k: 0, n: 1, start: 0, end: s.dur,
            show: { id: st.slug, name: st.name, host: '', station: st.name, episodes: [] },
            ep: { file: s.file, title: st.name },
          } as unknown as Extract<Item, { type: 'part' }>;
          const title = known ? `${known.title} — ${known.artist}` : st.name;
          ok = await this.playPart(st, asPart, offset, tok, ['Now playing', title, `one continuous ${Math.round(s.dur / 60)}-minute mix`]);
        } else if (item.type === 'part') ok = await this.playPart(st, item, offset, tok);
        else ok = true;
        if (!ok) return;
        t = ctx.currentTime + 0.15;
        offset = 0;
        item = gen.next().value;
        this.loadItem(item).catch(() => {});
        continue;
      }
      const [buf, ...lines] = await this.loadItem(item);
      if (tok !== this.token) return;
      this.tuning.set(false);
      t = Math.max(t, ctx.currentTime + 0.08); // never schedule in the past
      const lead = offset > 0 ? 0 : this.info.get(buf)!.lead; // skip the stored lead-in silence
      const startOff = offset + lead;
      const start = t - startOff; // ctx time of the file's 0:00 (markers are file-relative)
      const d = buf.duration;
      if (item.type === 'song') {
        const s = item.song;
        this.play(buf, this.musicGain, t, startOff, s.headroom);
        const talk: string[] = [];
        let li = 0;
        for (const [w, line, lab] of [
          [s.intro, item.intro, 'intro'],
          [s.outro, item.outro, 'outro'],
        ] as const) {
          if (!line) continue;
          const vb = lines[li++];
          // the game times a line to end where its window ends (where the vocals come in), and never to start
          // before the window does (0x1411b1900: start = max(end - length, window start))
          const at = Math.max(start + w[0], start + w[1] - vb.duration);
          if (at < ctx.currentTime + 0.3) continue; // window already passed (joined mid-song)
          this.play(vb, this.voiceGain, at, 0, line.headroom);
          this.duck(at, at + vb.duration);
          talk.push(
            lab + (line.weather ? ' (weather)' : line.tod ? ' (time of day)' : line.cue ? ' (about the song)' : ''),
          );
        }
        const known = this.titleOf(s);
        const title = known
          ? `${known.title} — ${known.artist}`
          : (st.mode === 'talk' ? 'Segment ' : 'Track ') + s.trackid;
        this.setNow('Now playing', title, talk.length ? 'DJ over the ' + talk.join(' and ') : '', d, start, [
          s.intro,
          s.outro,
        ]);
      } else {
        const c = item.clip;
        this.play(buf, VOICE.has(item.type) ? this.voiceGain : this.musicGain, t, startOff, c.headroom);
        const kind = KIND[item.type] ?? item.type;
        this.setNow(kind, item.type === 'news' ? 'Weasel News bulletin' : kind, fileName(c.file), d, start);
      }
      t = start + d + (item.type === 'song' ? 0.05 : 0.2);
      offset = 0;
      item = gen.next().value;
      this.loadItem(item).catch(() => {}); // prefetch the whole next item now
      const w = await this.waitUntil(t - 1.5, tok);
      if (w === false) return;
      if (w === 'skip') {
        this.stopAll();
        t = ctx.currentTime + 0.2;
      }
    }
  }

  private setNow(kind: string, title: string, detail: string, dur: number, start: number, windows: Window[] = []) {
    this.kind.set(kind);
    this.title.set(title);
    this.detail.set(detail);
    this.duration.set(dur);
    this.nowStart = start;
    this.elapsed.set(this.ctx && dur ? this.ctx.currentTime - start : 0);
    this.windows.set(dur ? windows : []);
  }
}
