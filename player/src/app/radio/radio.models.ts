export type Window = [number, number];

export interface Clip {
  file: string;
  dur: number;
  src: string;
  /** A DJ line about the weather: "good" (sunshine, heat) or "bad" (rain, storms). */
  weather?: 'good' | 'bad';
  /** A DJ line about the time of day (dj_tod_morning_NN, ...). */
  tod?: 'morning' | 'afternoon' | 'evening' | 'night';
  /**
   * A DJ line about one of the station's songs (content/dj_track_cues.json): the game's dj_intro_<song>_NN, said over
   * the song's intro ("Here's <song>"), or dj_outro_<song>_NN, over its outro ("That was <song>"). Set when the
   * stations load.
   */
  cue?: TrackCue;
  /** How much quieter than its file the game plays it, in hundredths of a dB (the file is peak-normalised). */
  headroom?: number;
}

/** The song a DJ line is about, by track ID (0: a song the player can't tell), and when the DJ says it: over the
 *  song's intro (before) or its outro (after). */
export interface TrackCue {
  track: number;
  when: 'before' | 'after';
  /** The line's name in the game, without the _NN (dj_intro_lemon); absent when it was matched by transcript. */
  name?: string;
}

/** content/dj_track_cues.json: the DJ lines that name a song, by their `src`. */
export interface TrackCues {
  lines?: Record<string, TrackCue>;
}

/** The weather in the listener's city (GET /api/weather, server/weather.py): the two facts the game's DJs go by. */
export interface WeatherNow {
  place: { name: string; region: string; country: string; lat: number; lon: number } | null;
  weather: {
    code: number;
    label: string;
    isDay: boolean;
    temp: number | null;
    /** Rain, drizzle, snow, showers or thunder: the DJs talk about the rain. */
    rain: boolean;
    /** Clear or partly cloudy: the DJs talk about the sunshine, between 9:00 and 15:59 local time. */
    sunny: boolean;
    /** The city's offset from UTC, in seconds, for its local time. */
    utcOffset: number;
    time: string | null;
    stale?: boolean;
  } | null;
  error: { code: string; message: string } | null;
  /** Whether stations.json tags the weather and time-of-day lines (libraries set up by older versions don't). */
  linesTagged: boolean;
}

/** What the DJ talks about over a song's intro or outro: one option of the game's DJ line sets. */
export type DjLineKind = 'intro' | 'outro' | 'time' | 'weather' | 'song_intro' | 'song_outro' | string;

/** One option of a DJ line set (radio_rules.json djLines): a kind of line and the conditions that weigh it. */
export interface DjLineOption {
  line: DjLineKind;
  conditions: RuleCondition[];
}

export interface Song {
  file: string;
  trackid: number;
  dur: number;
  intro: Window;
  outro: Window;
  energy: [number, string][];
  src: string;
  /** How much quieter than its file the game plays it, in hundredths of a dB (the file is peak-normalised). */
  headroom?: number;
}

export interface Station {
  name: string;
  slug: string;
  mode: 'music' | 'talk';
  archive: string;
  songs: Song[];
  clips: Record<string, Clip[] | undefined>;
  /** Position in stations.json; seeds the station's programme. */
  index: number;
  /** Name from stations.json ("Station 01"), used when station_names.json has none. */
  defaultName: string;
  /** Logo image extracted from the game (logos/logos.json), if one was found for this station. */
  logo?: string;
  /** Genre and hosts (station_info.json). */
  info?: StationInfo;
  /** Talk shows that air on this station (podcasts.json entries with its slug). */
  shows?: Show[];
  /** Long mixes and DJ sets the station plays at scheduled times (stations.json "mixes"). */
  mixes?: Mix[];
}

/** A scheduled programme: one or more streams played back to back (e.g. a DJ set in parts). */
export interface Mix {
  title: string;
  dur: number;
  parts: { file: string; dur: number; trackid: number; src: string; headroom?: number }[];
}

export interface StationInfo {
  genre: string;
  /** role reads after the name: "as DJ Al", "as herself", "hosts The Nook". */
  hosts: { name: string; role?: string }[];
  note?: string;
}

export interface RadioData {
  stations: Station[];
  /** Shared clip pools: ad (adverts), news (Weasel News bulletins). */
  shared: { ad?: Clip[]; news?: Clip[] };
}

export interface TrackTitle {
  title: string;
  artist: string;
}

export type Item =
  | { type: 'song'; song: Song; intro: Clip | null; outro: Clip | null }
  | { type: 'dj' | 'ad' | 'ident' | 'to_news' | 'news' | 'weather'; clip: Clip }
  /** One part of a show episode on a talk station, played from the joined episode file. */
  | { type: 'part'; show: Show; ep: Episode; k: number; n: number; start: number; end: number };

/**
 * radio_rules.json: the game's programming rules (its standard music-station table). After each item
 * the row for the previous category gives the options for the next; each option's weight is the
 * product of its conditions, and 'modifier' conditions scale the other options instead.
 */
/**
 * The categories the player has clips for. Game categories it has none for appear in the rules as
 * CAT_<hash> and are always dropped, as the game drops a category with nothing to play.
 */
export type Category =
  | 'MUSIC'
  | 'MUSIC_NIGHT'
  | 'MUSIC_DJ2'
  | 'IDENT'
  | 'DJ_BANTER'
  | 'DJ_BANTER_STORY'
  | 'ADVERT'
  | 'TO_NEWS'
  | 'NEWS'
  | 'WEATHER'
  | (string & {});

export interface RuleCondition {
  /**
   * const: `value`. secondsSince: seconds since `cat` last finished, through `curve`. runLength: how
   * many items in a row (ending with the previous one) were `cat`, through `table`. playerStation:
   * `yes` (the player is always listening). hourOfDay: the local hour (0-24), through `curve`.
   * In DJ line sets also: secondsSinceLine: seconds since a `line` of that kind was said, through `curve` (`never`
   * before the first one). currentIs / nextIs: whether the song, or the item after it, is `cat` (`yes` or `no`).
   * unknown: a game condition the player can't evaluate (no value).
   */
  type:
    | 'const'
    | 'secondsSince'
    | 'runLength'
    | 'playerStation'
    | 'hourOfDay'
    | 'secondsSinceLine'
    | 'currentIs'
    | 'nextIs'
    | 'unknown';
  cat?: Category;
  line?: DjLineKind;
  never?: number;
  value?: number;
  /** [[x, y], ...], linear between points; x is clamped to the first and last point, y isn't. */
  curve?: [number, number][];
  /** Step table: the value at floor(x), with x clamped to the table. */
  table?: number[];
  yes?: number;
  no?: number;
  /** Scales every other option's weight instead of this option's. */
  modifier?: boolean;
}

export interface RuleOption {
  cat: Category;
  conditions: RuleCondition[];
}

export interface RadioRules {
  /** Without Live mode, the first song starts at a random point in this range (fractions). */
  tuneInStart?: [number, number];
  djIntroChance?: number;
  djOutroChance?: number;
  /** Station folders that never play adverts (hidden mix stations such as The Vault). */
  noAdverts?: string[];
  /**
   * When stations play their scheduled mixes: a slot every `everyHours` on the programme clock, the
   * first one `firstAfterMinutes` in (plus a per-station offset). Each slot plays the station's next mix.
   */
  mixSchedule?: { everyHours: number; firstAfterMinutes: number };
  /** Table used by stations not listed in `stations`. */
  defaultTable?: string;
  /** Station folder -> table id. */
  stations?: Record<string, string>;
  tables?: Record<string, RuleTable>;
  /** Per table id: what the DJ says over a song's intro and over its outro (the game's DJ line sets). */
  djLines?: Record<string, { intro?: DjLineOption[]; outro?: DjLineOption[] }>;
  /** A single table, for rules files without `tables`. */
  start?: RuleOption[];
  transitions?: Partial<Record<Category, RuleOption[]>>;
}

/** One transition table: options before the first item, and per previous category. */
export interface RuleTable {
  start?: RuleOption[];
  transitions: Partial<Record<Category, RuleOption[]>>;
}

/** Which list the selector shows: radio stations, or podcasts and long-form mixes. */
export type Band = 'radio' | 'demand';

/** podcasts.json (the extraction fills in the episode files): talk segments joined into whole episodes. */
export interface Chapter {
  part: number;
  start: number;
  src: string;
}

export interface Episode {
  id: string;
  title: string;
  /** One Opus file per episode; missing if the episode hasn't been built. */
  file?: string;
  dur: number;
  chapters: Chapter[];
  segments: string[];
}

export interface Show {
  id: string;
  name: string;
  host: string;
  /** The talk station it airs on, or "Podcast". */
  station: string;
  /** Folder of the station it airs on; standalone podcasts have none. */
  slug?: string;
  episodes: Episode[];
  logo?: string;
}

/** One tile in the selector: a station or a podcast show. id is the slug, or "podcast:<show id>". */
export interface Channel {
  id: string;
  name: string;
  logo?: string;
  /** Genre for stations, "Podcast" for shows. */
  genre?: string;
  /** Hosts written out: "Robyn as herself · Alex Consani as herself". */
  hosts?: string;
  station?: Station;
  show?: Show;
}
