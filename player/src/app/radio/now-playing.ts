import { ChangeDetectionStrategy, Component, computed, inject } from '@angular/core';
import { RadioService } from './radio.service';

const fmt = (t: number) => {
  t = Math.max(0, t | 0);
  return ((t / 60) | 0) + ':' + String(t % 60).padStart(2, '0');
};

/** What's on air: cover, item kind and title, progress with the DJ talk-over windows, and the controls. */
@Component({
  selector: 'app-now-playing',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="head">
      <div class="art" [class.empty]="!logo()">
        @if (logo(); as src) {
          <img [src]="src" alt="" />
        } @else {
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M4 9h16v10H4z M8 9l9-4" />
            <circle cx="9" cy="14" r="2.2" />
            <path d="M14 12.5h3 M14 15.5h3" />
          </svg>
        }
        @if (playing()) {
          <span class="eq" aria-hidden="true"><i></i><i></i><i></i></span>
        }
      </div>

      <div class="meta">
        <div class="kind">
          <span class="dot" [class.on]="playing()" [class.wait]="radio.tuning()" aria-hidden="true"></span>
          @if (radio.onAirName(); as name) {
            <span class="station">{{ name }}</span><span class="sep">·</span>
          }
          <span>{{ radio.tuning() ? 'Tuning…' : radio.kind() }}</span>
        </div>
        <div class="title" [title]="song()">{{ song() }}</div>
        @if (artist()) {
          <div class="artist">{{ artist() }}</div>
        }
        @if (radio.detail(); as d) {
          <div class="detail" [class.dj]="d.startsWith('DJ')" [class.error]="d.startsWith('Error')">
            @if (d.startsWith('DJ')) {
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <rect x="9" y="3" width="6" height="11" rx="3" />
                <path d="M6 11a6 6 0 0 0 12 0 M12 17v4" />
              </svg>
            }
            {{ d }}
          </div>
        }
      </div>
    </div>

    <div class="progress">
      <div class="bar" aria-hidden="true" [class.seekable]="radio.episode()" (click)="seek($event)">
        @for (w of windowsPct(); track $index) {
          <i [style.left.%]="w[0]" [style.width.%]="w[1]"></i>
        }
        @for (c of radio.chapters(); track $index) {
          <u [style.left.%]="c * 100"></u>
        }
        <b [style.width.%]="radio.progress() * 100"></b>
      </div>
      <div class="times">
        <span>{{ elapsed() }}</span>
        @if (windowsPct().length) {
          <span class="legend"><i></i>DJ talk</span>
        }
        <span>{{ total() }}</span>
      </div>
    </div>

    <div class="controls">
      <button type="button" class="skip" (click)="radio.skip()" [disabled]="!radio.onAir()">
        <svg viewBox="0 0 24 24" aria-hidden="true"><path class="fill" d="M5 5.5v13l9-6.5z" /><path d="M18 5v14" /></svg>
        Skip
      </button>
      <label class="vol">
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path class="fill" d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z" />
          @if (radio.volume() > 0) {
            <path d="M15.5 9.5a3.5 3.5 0 0 1 0 5" />
          }
          @if (radio.volume() > 0.5) {
            <path d="M18 7a7 7 0 0 1 0 10" />
          }
        </svg>
        <input
          type="range"
          aria-label="Volume"
          min="0"
          max="1"
          step="0.01"
          [style.--v]="radio.volume() * 100 + '%'"
          [value]="radio.volume()"
          (input)="radio.volume.set(+$any($event.target).value)"
        />
      </label>
      <label class="live" title="Stations keep running while you're tuned elsewhere">
        <input
          type="checkbox"
          role="switch"
          [checked]="radio.live()"
          (change)="radio.live.set($any($event.target).checked)"
        />
        <span class="switch" aria-hidden="true"></span>
        Live
      </label>
    </div>

    @if (radio.current(); as st) {
      @if (st.shows?.length) {
        <details class="list">
          <summary>
            <svg class="chev" viewBox="0 0 24 24" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
            Shows on {{ st.name }}
            <span class="count">{{ st.shows!.length }}</span>
          </summary>
          <p class="sub">Episodes rotate between shows, with ad breaks between parts.</p>
          <ol>
            @for (s of st.shows; track s.id) {
              <li>
                <span class="t">{{ s.name }}</span>
                <span class="by">{{ s.host }} · {{ s.episodes.length }} episode{{ s.episodes.length === 1 ? '' : 's' }}</span>
              </li>
            }
          </ol>
        </details>
      } @else if (radio.credits()[st.slug]; as list) {
        <details class="list">
          <summary>
            <svg class="chev" viewBox="0 0 24 24" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
            Songs on {{ st.name }}
            <span class="count">{{ list.songs.length }}</span>
            <span class="src">from the game credits</span>
          </summary>
          <ol>
            @for (s of list.songs; track $index) {
              <li [class.now]="isNow(s.title)">
                <span class="t">{{ s.title }}</span>
                <span class="by">{{ s.artist }}</span>
              </li>
            }
          </ol>
        </details>
      }
    }

    <p class="hint">
      <span><kbd>←</kbd><kbd>→</kbd> station</span>
      <span><kbd>↑</kbd><kbd>↓</kbd> Radio / On demand</span>
      <span><kbd>Enter</kbd> tune in</span>
      <span><kbd>M</kbd> mute</span>
    </p>
  `,
  styleUrl: './now-playing.scss',
})
export class NowPlaying {
  protected readonly radio = inject(RadioService);
  protected readonly elapsed = computed(() => fmt(Math.min(this.radio.elapsed(), this.radio.duration())));
  protected readonly total = computed(() => fmt(this.radio.duration()));
  protected readonly playing = computed(() => !!this.radio.onAir() && !this.radio.tuning());
  protected readonly logo = computed(() => this.radio.current()?.logo ?? this.radio.show()?.logo ?? null);

  /** Songs come as "Title — ARTIST": show them on two lines. */
  private readonly parts = computed(() => {
    const t = this.radio.onAir() ? this.radio.title() : 'Pick a station';
    const i = t.lastIndexOf(' — ');
    return i > 0 ? [t.slice(0, i), t.slice(i + 3)] : [t, ''];
  });
  protected readonly song = computed(() => this.parts()[0]);
  protected readonly artist = computed(() => this.parts()[1]);

  protected isNow(title: string) {
    return !!this.artist() && title.toLowerCase() === this.song().toLowerCase();
  }

  /** Click on the bar seeks within a podcast episode. */
  protected seek(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    this.radio.seek((e.clientX - r.left) / r.width);
  }

  protected readonly windowsPct = computed(() => {
    const d = this.radio.duration();
    return d ? this.radio.windows().map(([a, b]) => [(a / d) * 100, ((b - a) / d) * 100]) : [];
  });
}
