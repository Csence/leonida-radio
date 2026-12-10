import { Injectable, signal } from '@angular/core';

/** One of the game files the extraction reads (server/library.py GAME_FILES). */
export interface GameFile {
  path: string;
  what: string;
  found: boolean;
  size: number | null;
  expectedSize: number;
  sizeOk: boolean;
}

export interface GameCheck {
  dir: string;
  dirExists: boolean;
  files: GameFile[];
  allFound: boolean;
  versionOk: boolean;
}

/**
 * How the player gets the audio: copied out of the game into the library (extract), or built from the game's audio.rpf
 * whenever it's played, by the Rust runtime layer (runtime). Saved in radio.config.json.
 */
export type AudioMode = 'extract' | 'runtime';

/** Whether the Rust runtime layer (radio_runtime.dll) could be loaded. */
export interface RuntimeInfo {
  available: boolean;
  version: string | null;
  error: string | null;
}

/** The saved settings (server/radio_server.py settings_snapshot). */
export interface Settings {
  audioMode: AudioMode;
  /** False until the user has picked a mode (the setup screen then asks). */
  modeChosen: boolean;
  gameDir: string;
  libraryDir: string;
  runtime: RuntimeInfo;
  /** The city the DJs' weather lines follow, as typed ('' when none), and the place it was found as. */
  weatherCity: string;
  weatherPlace: { name: string; region: string; country: string; lat: number; lon: number } | null;
}

/** What's extracted already (server/library.py check_library). */
export interface LibraryCheck {
  mode: AudioMode;
  complete: boolean;
  /** Runtime mode: why the audio can't be read from the game files (game folder gone, game updated, ...). */
  problem: JobError | null;
  hasManifest: boolean;
  total: number;
  missingCount: number;
  missing: string[];
  optionalMissing: string[];
}

export interface JobProgress {
  step: string;
  stepIndex: number;
  stepCount: number;
  label: string;
  stepPct: number;
  pct: number;
  detail: string;
  elapsed: number;
}

export interface JobError {
  code: string;
  message: string;
  details?: unknown;
}

export interface Job {
  state: 'idle' | 'running' | 'done' | 'failed' | 'cancelled';
  progress: JobProgress | null;
  error: JobError | null;
  log: string[];
  gameDir: string | null;
  mode: AudioMode | null;
  startedAt: number | null;
  finishedAt: number | null;
}

interface Status {
  library: LibraryCheck;
  gameDir: string;
  game: GameCheck | null;
  job: Job;
  settings: Settings;
}

/**
 * checking: asking the server what's extracted · ready: everything's there, play ·
 * missing: files are missing, ask for the game folder · extracting: running, show progress ·
 * failed: the extraction stopped (error or cancelled) · offline: the server can't be reached.
 */
export type Phase = 'checking' | 'ready' | 'missing' | 'extracting' | 'failed' | 'offline';

const POLL_MS = 500;

/**
 * Checks with the radio server (server/radio_server.py) whether the audio has been extracted from the game, and runs the
 * extraction when it hasn't. If everything is extracted the game files aren't looked at.
 */
@Injectable({ providedIn: 'root' })
export class LibraryService {
  readonly phase = signal<Phase>('checking');
  readonly library = signal<LibraryCheck | null>(null);
  readonly game = signal<GameCheck | null>(null);
  readonly job = signal<Job | null>(null);
  /** Why the server refused to start the extraction (game files not found, other version, ...). */
  readonly refused = signal<JobError | null>(null);
  readonly gameDir = signal('');
  readonly busy = signal(false);
  readonly settings = signal<Settings | null>(null);

  private poller?: ReturnType<typeof setInterval>;

  constructor() {
    this.check();
  }

  /** Ask the server what's extracted, and move to the matching phase. */
  async check() {
    this.phase.set('checking');
    let res: Response;
    try {
      res = await fetch('/api/status', { cache: 'no-store' });
    } catch {
      this.phase.set('offline');
      return;
    }
    // Served by a plain static server (no extraction API): just try to play what's there.
    if (res.status === 404) {
      this.phase.set('ready');
      return;
    }
    if (!res.ok) {
      this.phase.set('offline');
      return;
    }
    this.apply((await res.json()) as Status);
  }

  /** Move to the phase a status answer calls for. */
  private apply(s: Status) {
    this.library.set(s.library);
    this.game.set(s.game);
    this.job.set(s.job);
    this.settings.set(s.settings);
    if (!this.gameDir()) this.gameDir.set(s.job.gameDir || s.gameDir || '');

    if (s.job.state === 'running') {
      this.phase.set('extracting');
      this.poll();
    } else if (s.library.complete) {
      this.phase.set('ready');
    } else if (s.job.state === 'failed' || s.job.state === 'cancelled') {
      this.phase.set('failed');
    } else {
      this.phase.set('missing');
    }
  }

  /**
   * Change and save settings. The answer carries the new status, so the phase follows at once: switching to runtime
   * mode on a library that isn't prepared for it, for example, goes to the setup screen. Returns the refusal, if any.
   */
  async saveSettings(
    patch: Partial<Pick<Settings, 'audioMode' | 'gameDir' | 'weatherCity'>>,
  ): Promise<JobError | null> {
    this.busy.set(true);
    try {
      const res = await fetch('/api/settings', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(patch),
      });
      const body = (await res.json()) as { settings?: Settings; status?: Status; error?: JobError };
      if (!res.ok || !body.status)
        return body.error ?? { code: 'failed', message: `The server answered ${res.status}.` };
      if (patch.gameDir !== undefined) this.gameDir.set(body.status.gameDir);
      this.refused.set(null);
      this.apply(body.status);
      return null;
    } catch {
      return {
        code: 'offline',
        message: 'The radio player could not be reached. Is RadioPlayer.exe still running?',
      };
    } finally {
      this.busy.set(false);
    }
  }

  /** Start (or resume) the extraction from the game folder in gameDir. */
  async extract(ignoreVersion = false) {
    this.busy.set(true);
    this.refused.set(null);
    try {
      const res = await fetch('/api/extract', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ gameDir: this.gameDir().trim(), ignoreVersion }),
      });
      const body = (await res.json()) as { job?: Job; error?: JobError; game?: GameCheck };
      if (body.game) this.game.set(body.game);
      if (res.status === 202 && body.job) {
        this.job.set(body.job);
        this.phase.set('extracting');
        this.poll();
      } else if (body.error?.code === 'busy') {
        this.phase.set('extracting');
        this.poll();
      } else {
        this.refused.set(
          body.error ?? { code: 'failed', message: `The server answered ${res.status}.` },
        );
        if (this.phase() === 'failed') this.phase.set('missing');
      }
    } catch {
      this.refused.set({
        code: 'offline',
        message:
          'The radio player could not be reached. Is RadioPlayer.exe still running? Closing its window stops it.',
      });
    } finally {
      this.busy.set(false);
    }
  }

  async cancel() {
    this.busy.set(true);
    try {
      await fetch('/api/cancel', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: '{}',
      });
    } catch {
      /* the next poll shows what happened */
    } finally {
      this.busy.set(false);
    }
  }

  /** Some files are missing but the station list is there: play what was extracted. */
  playAnyway() {
    this.stopPolling();
    this.phase.set('ready');
  }

  private poll() {
    this.stopPolling();
    let failures = 0;
    this.poller = setInterval(async () => {
      try {
        const res = await fetch('/api/progress', { cache: 'no-store' });
        if (!res.ok) throw new Error(String(res.status));
        failures = 0;
        const job = (await res.json()) as Job;
        this.job.set(job);
        if (job.state === 'running') return;
        this.stopPolling();
        if (job.state === 'done') await this.check();
        else this.phase.set('failed');
      } catch {
        if (++failures >= 6) {
          this.stopPolling();
          this.phase.set('offline');
        }
      }
    }, POLL_MS);
  }

  private stopPolling() {
    if (this.poller) clearInterval(this.poller);
    this.poller = undefined;
  }
}
