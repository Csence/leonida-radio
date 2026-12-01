import { Injectable, signal } from '@angular/core';

/** One of the game files the extraction reads (server/extract/extract_all.py GAME_FILES). */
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

/** What's extracted already (server/extract/extract_all.py check_library). */
export interface LibraryCheck {
  complete: boolean;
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
  startedAt: number | null;
  finishedAt: number | null;
}

interface Status {
  library: LibraryCheck;
  gameDir: string;
  game: GameCheck | null;
  job: Job;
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
    const s = (await res.json()) as Status;
    this.library.set(s.library);
    this.game.set(s.game);
    this.job.set(s.job);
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
        this.refused.set(body.error ?? { code: 'failed', message: `The server answered ${res.status}.` });
        if (this.phase() === 'failed') this.phase.set('missing');
      }
    } catch {
      this.refused.set({
        code: 'offline',
        message: 'The radio player could not be reached. Is RadioPlayer.exe still running? Closing its window stops it.',
      });
    } finally {
      this.busy.set(false);
    }
  }

  async cancel() {
    this.busy.set(true);
    try {
      await fetch('/api/cancel', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' });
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
