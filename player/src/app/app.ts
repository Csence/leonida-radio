import { ChangeDetectionStrategy, Component, effect, inject } from '@angular/core';
import { NowPlaying } from './radio/now-playing';
import { RadioSelector } from './radio/radio-selector';
import { RadioService } from './radio/radio.service';
import { LibraryService } from './setup/library.service';
import { SetupScreen } from './setup/setup-screen';

@Component({
  selector: 'app-root',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [RadioSelector, NowPlaying, SetupScreen],
  templateUrl: './app.html',
  styleUrl: './app.scss',
})
export class App {
  protected readonly radio = inject(RadioService);
  protected readonly library = inject(LibraryService);

  constructor() {
    // Load the stations once the server says the extracted files are there.
    effect(() => {
      if (this.library.phase() === 'ready') this.radio.start();
    });
  }
}
