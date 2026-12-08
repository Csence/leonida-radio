import { ChangeDetectionStrategy, Component, computed, inject, signal } from '@angular/core';
import { AudioMode, LibraryService } from './library.service';

const clock = (s: number) => {
  s = Math.max(0, Math.round(s));
  const h = Math.floor(s / 3600),
    m = Math.floor((s % 3600) / 60),
    sec = s % 60;
  return h
    ? `${h}:${String(m).padStart(2, '0')}:${String(sec).padStart(2, '0')}`
    : `${m}:${String(sec).padStart(2, '0')}`;
};
const gb = (n: number | null) => (n == null ? '—' : `${(n / 1e9).toFixed(2)} GB`);

/**
 * Shown instead of the radio until the audio is extracted: says what's missing, asks for the game
 * folder, and shows the extraction's progress, or why it couldn't run.
 */
@Component({
  selector: 'app-setup-screen',
  changeDetection: ChangeDetectionStrategy.OnPush,
  templateUrl: './setup-screen.html',
  styleUrl: './setup-screen.scss',
})
export class SetupScreen {
  protected readonly lib = inject(LibraryService);
  protected readonly gb = gb;

  protected readonly progress = computed(() => this.lib.job()?.progress ?? null);
  protected readonly stepDots = computed(() =>
    Array.from({ length: this.progress()?.stepCount ?? 0 }, (_, i) => i),
  );
  protected readonly pct = computed(() => Math.round((this.progress()?.pct ?? 0) * 1000) / 10);
  protected readonly elapsed = computed(() => clock(this.progress()?.elapsed ?? 0));
  /**
   * Time left, extrapolated from the progress made while this page has been watching. Measured from
   * a baseline rather than from 0%, because a resumed run skips finished steps and jumps ahead at once.
   */
  private base: { job: number | null; elapsed: number; pct: number } | null = null;
  protected readonly eta = computed(() => {
    const p = this.progress();
    const job = this.lib.job()?.startedAt ?? null;
    if (!p || p.pct >= 1) return null;
    if (!this.base || this.base.job !== job || p.elapsed < this.base.elapsed) {
      this.base = { job, elapsed: p.elapsed, pct: p.pct };
      return null;
    }
    const dt = p.elapsed - this.base.elapsed,
      dp = p.pct - this.base.pct;
    if (dt < 10 || dp < 0.01) return null;
    return clock((dt * (1 - p.pct)) / dp);
  });

  /** The error to explain: a refused start, or the failed run. */
  protected readonly error = computed(() => this.lib.refused() ?? this.lib.job()?.error ?? null);
  protected readonly cancelled = computed(() => this.lib.job()?.state === 'cancelled');
  /** The game-file check to show: from the refused start, the failed run, or the status. */
  protected readonly gameFiles = computed(() => this.lib.game());
  protected readonly extractedBefore = computed(() => this.lib.job()?.state === 'done');

  /** The saved audio mode; the setup screen prepares the library for it. */
  protected readonly mode = computed<AudioMode>(() => this.lib.settings()?.audioMode ?? 'extract');
  protected readonly runtimeInfo = computed(() => this.lib.settings()?.runtime ?? null);
  /** Runtime mode: why the game files can't be read (folder gone, game updated, layer missing). */
  protected readonly problem = computed(() => this.lib.library()?.problem ?? null);
  protected readonly jobRuntime = computed(
    () => (this.lib.job()?.mode ?? this.mode()) === 'runtime',
  );
  protected readonly modeError = signal<string | null>(null);
  protected readonly submitLabel = computed(() => {
    const lib = this.lib.library();
    const resume = (lib?.hasManifest && lib.missingCount > 0) || this.cancelled();
    if (this.mode() === 'runtime') return resume ? 'Resume' : 'Set up';
    return lib?.hasManifest || this.cancelled() ? 'Resume' : 'Extract';
  });

  /** Picking a mode saves it at once, so the screen below reflects what that mode still needs. */
  protected async pickMode(mode: AudioMode) {
    this.modeError.set(null);
    const err = await this.lib.saveSettings({ audioMode: mode });
    if (err) this.modeError.set(err.message);
  }

  protected setDir(e: Event) {
    this.lib.gameDir.set((e.target as HTMLInputElement).value);
  }

  protected submit(e: Event) {
    e.preventDefault();
    if (this.lib.gameDir().trim()) this.lib.extract();
  }
}
