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
import { RadioService } from '../radio/radio.service';
import { AudioMode, JobError, LibraryService } from '../setup/library.service';

/**
 * The Settings tab: how the player gets the audio (extracted files, or the Rust runtime layer reading the game files),
 * the game folder, and the city whose weather the DJs' weather lines follow. Saved in radio.config.json next to
 * RadioPlayer.exe.
 */
@Component({
  selector: 'app-settings-page',
  changeDetection: ChangeDetectionStrategy.OnPush,
  templateUrl: './settings-page.html',
  styleUrl: './settings-page.scss',
})
export class SettingsPage {
  protected readonly lib = inject(LibraryService);
  protected readonly radio = inject(RadioService);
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

  // ---- weather ----
  protected readonly city = signal('');
  protected readonly cityError = signal<JobError | null>(null);
  protected readonly cityDone = signal(false);
  protected readonly cityBusy = signal(false);
  protected readonly cityDirty = computed(() => (this.saved()?.weatherCity ?? '') !== this.city().trim());
  /** The place the saved city was found as: "Zurich, Canton of Zurich, Switzerland". */
  protected readonly placeName = computed(() => {
    const p = this.saved()?.weatherPlace;
    return p ? [p.name, p.region, p.country].filter((x, i, a) => x && a.indexOf(x) === i).join(', ') : '';
  });
  /** What the DJs do with the weather now, in words. */
  protected readonly weatherEffect = computed(() => {
    const w = this.radio.weather();
    if (w && !w.linesTagged) return '';
    switch (this.radio.weatherLines()) {
      case 'good':
        return 'Now and then the DJs talk about the sunshine.';
      case 'bad':
        return 'Now and then the DJs talk about the rain.';
      default:
        return !w?.weather
          ? "The DJs leave the weather alone until it's known."
          : w.weather.sunny
            ? 'The DJs talk about the sunshine only between 9:00 and 15:59 local time, so not right now.'
            : 'Neither sunny nor rainy, so the DJs leave the weather alone.';
    }
  });

  constructor() {
    // Start the form from the saved settings, and again whenever they're saved (here or on the setup screen).
    effect(() => {
      const s = this.saved();
      if (!s) return;
      untracked(() => {
        this.mode.set(s.audioMode);
        this.gameDir.set(s.gameDir);
        this.city.set(s.weatherCity ?? '');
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

  protected setCity(e: Event) {
    this.city.set((e.target as HTMLInputElement).value);
    this.cityDone.set(false);
    this.cityError.set(null);
  }

  /** Save the city (or clear it), then fetch its weather at once. */
  protected async saveCity(e: Event, clear = false) {
    e.preventDefault();
    if (clear) this.city.set('');
    this.cityError.set(null);
    this.cityDone.set(false);
    this.cityBusy.set(true);
    try {
      const err = await this.lib.saveSettings({ weatherCity: this.city().trim() });
      this.cityError.set(err);
      this.cityDone.set(!err);
      if (!err) await this.radio.refreshWeather();
    } finally {
      this.cityBusy.set(false);
    }
  }

  /** Set the library up again so its stations.json tags the weather lines (quick: existing files are kept). */
  protected async updateLibrary() {
    await this.lib.extract();
    if (this.lib.phase() === 'extracting') this.openRadio.emit();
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
