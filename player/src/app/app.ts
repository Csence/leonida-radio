import { ChangeDetectionStrategy, Component, effect, inject, signal } from '@angular/core';
import { NowPlaying } from './radio/now-playing';
import { RadioSelector } from './radio/radio-selector';
import { RadioService } from './radio/radio.service';
import { SettingsPage } from './settings/settings-page';
import { LibraryService } from './setup/library.service';
import { SetupScreen } from './setup/setup-screen';

type Tab = 'radio' | 'settings';

@Component({
  selector: 'app-root',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [RadioSelector, NowPlaying, SetupScreen, SettingsPage],
  templateUrl: './app.html',
  styleUrl: './app.scss',
})
export class App {
  protected readonly radio = inject(RadioService);
  protected readonly library = inject(LibraryService);
  protected readonly tab = signal<Tab>('radio');
  protected readonly tabs: { id: Tab; label: string }[] = [
    { id: 'radio', label: 'Radio' },
    { id: 'settings', label: 'Settings' },
  ];

  constructor() {
    // Load the stations once the server says the extracted files are there, and again when the library has just been
    // set up again (from Settings, for example, to tag the weather lines).
    let was = this.library.phase();
    effect(() => {
      const phase = this.library.phase();
      if (phase === 'ready') {
        if (was === 'extracting') this.radio.reload();
        this.radio.start();
      }
      if (phase !== 'checking') was = phase;
    });
  }

  /** Arrow keys move between the tabs (the tab pattern: one tab stop, arrows inside). */
  protected tabKey(e: KeyboardEvent, i: number) {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    e.preventDefault();
    e.stopPropagation();
    const next =
      this.tabs[(i + (e.key === 'ArrowRight' ? 1 : this.tabs.length - 1)) % this.tabs.length];
    this.tab.set(next.id);
    document.getElementById('tab-' + next.id)?.focus();
  }
}
