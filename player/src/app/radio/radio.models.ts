export type Window = [number, number];

export interface Clip {
  file: string;
  dur: number;
  src: string;
}

export interface Song {
  file: string;
  trackid: number;
  dur: number;
  intro: Window;
  outro: Window;
  energy: [number, string][];
  src: string;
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
  parts: { file: string; dur: number; trackid: number; src: string }[];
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
   */
  type: 'const' | 'secondsSince' | 'runLength' | 'playerStation' | 'hourOfDay';
  cat?: Category;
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

/** podcasts.json (server/extract/build_podcasts.py fills in the episode files): talk segments joined into whole episodes. */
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
