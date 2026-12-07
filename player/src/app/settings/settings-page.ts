import {
  ChangeDetectionStrategy,
  Component,
  computed,
  effect,
  inject,
  output,
  signal,
  untracked,
} from '@angular/core';
import { AudioMode, JobError, LibraryService } from '../setup/library.service';

/**
 * The Settings tab: how the player gets the audio (extracted files, or the Rust runtime layer reading the game files),
 * and the game folder. Saved in radio.config.json next to RadioPlayer.exe.
 */
@Component({
  selector: 'app-settings-page',
  changeDetection: ChangeDetectionStrategy.OnPush,
  templateUrl: './settings-page.html',
  styleUrl: './settings-page.scss',
})
export class SettingsPage {
  protected readonly lib = inject(LibraryService);
  /** Asks the app to show the Radio tab, where the setup screen prepares the library for the new mode. */
  readonly openRadio = output<void>();

  protected readonly saved = computed(() => this.lib.settings());
  protected readonly mode = signal<AudioMode>('extract');
  protected readonly gameDir = signal('');
  protected readonly error = signal<JobError | null>(null);
  protected readonly done = signal(false);

  protected readonly runtime = computed(() => this.saved()?.runtime ?? null);
  protected readonly running = computed(() => this.lib.phase() === 'extracting');
  protected readonly dirty = computed(() => {
    const s = this.saved();
    return !!s && (s.audioMode !== this.mode() || s.gameDir !== this.gameDir().trim());
  });
  /** After saving: the library isn't ready for the saved mode yet. */
  protected readonly needsSetup = computed(() => {
    const p = this.lib.phase();
    return p === 'missing' || p === 'failed';
  });

  constructor() {
    // Start the form from the saved settings, and again whenever they're saved (here or on the setup screen).
    effect(() => {
      const s = this.saved();
      if (!s) return;
      untracked(() => {
        this.mode.set(s.audioMode);
        this.gameDir.set(s.gameDir);
      });
    });
    if (!this.lib.settings()) this.lib.check();
  }

  protected pick(mode: AudioMode) {
    this.mode.set(mode);
    this.done.set(false);
  }

  protected setDir(e: Event) {
    this.gameDir.set((e.target as HTMLInputElement).value);
    this.done.set(false);
  }

  protected reset() {
    const s = this.saved();
    if (!s) return;
    this.mode.set(s.audioMode);
    this.gameDir.set(s.gameDir);
    this.error.set(null);
  }

  protected async save(e: Event) {
    e.preventDefault();
    this.error.set(null);
    this.done.set(false);
    const err = await this.lib.saveSettings({
      audioMode: this.mode(),
      gameDir: this.gameDir().trim(),
    });
    this.error.set(err);
    this.done.set(!err);
  }
}
