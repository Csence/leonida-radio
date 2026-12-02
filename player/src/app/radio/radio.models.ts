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
 * radio_rules.json: the programming rules, in the shape the game's scheduler uses. After each item
 * the row for the previous category gives the options for the next; each option's weight is
 * multiplied by its conditions.
 */
export type Category = 'MUSIC' | 'IDENT' | 'DJ_BANTER' | 'ADVERT' | 'TO_NEWS' | 'NEWS' | 'WEATHER';

export interface RuleCondition {
  /** timeSince: minutes since cat last played; countSince: items since; prevIs: previous item was cat; inBreak: ads so far in this break. */
  type: 'timeSince' | 'countSince' | 'prevIs' | 'inBreak';
  cat?: Category;
  /** [[x, y], ...], linear between points and flat beyond the ends. */
  curve?: [number, number][];
  yes?: number;
  no?: number;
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
  transitions: Partial<Record<Category, { cat: Category; weight?: number; conditions?: RuleCondition[] }[]>>;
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
