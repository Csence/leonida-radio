import { ChangeDetectionStrategy, Component, computed, inject } from '@angular/core';
import { RadioService } from './radio.service';

const fmt = (t: number) => {
  t = Math.max(0, t | 0);
  return ((t / 60) | 0) + ':' + String(t % 60).padStart(2, '0');
};

/** What's on air: item kind and title, progress with the DJ talk-over windows, and the controls. */
@Component({
  selector: 'app-now-playing',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="kind">
      @if (radio.onAirName(); as name) {
        <span class="station">{{ name }}</span> ·
      }
      {{ radio.tuning() ? 'Tuning…' : radio.kind() }}
    </div>
    <div class="title">{{ radio.onAir() ? radio.title() : 'Pick a station' }}</div>
    <div class="detail">{{ radio.detail() }}</div>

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
      <span>{{ elapsed() }}</span><span>{{ total() }}</span>
    </div>

    <div class="controls">
      <button type="button" (click)="radio.skip()" [disabled]="!radio.onAir()">Skip</button>
      <label class="vol">
        Volume
        <input
          type="range"
          min="0"
          max="1"
          step="0.01"
          [value]="radio.volume()"
          (input)="radio.volume.set(+$any($event.target).value)"
        />
      </label>
      <label class="live" title="Stations keep running while you're tuned elsewhere">
        <input type="checkbox" [checked]="radio.live()" (change)="radio.live.set($any($event.target).checked)" />
        Live
      </label>
    </div>
    @if (radio.current(); as st) {
      @if (st.shows?.length) {
        <details class="list">
          <summary>Shows on {{ st.name }} ({{ st.shows!.length }})</summary>
          <p class="sub">Episodes rotate between shows, with ad breaks between parts.</p>
          <ol>
            @for (s of st.shows; track s.id) {
              <li>
                {{ s.name }}
                <span class="by">— {{ s.host }} · {{ s.episodes.length }} episode{{ s.episodes.length === 1 ? '' : 's' }}</span>
              </li>
            }
          </ol>
        </details>
      } @else if (radio.credits()[st.slug]; as list) {
        <details class="list">
          <summary>Songs on {{ st.name }} ({{ list.songs.length }}, from the game credits)</summary>
          <ol>
            @for (s of list.songs; track $index) {
              <li>{{ s.title }} <span class="by">— {{ s.artist }}</span></li>
            }
          </ol>
        </details>
      }
    }
    <p class="hint">← → change station · ↑ ↓ Radio / On demand · Enter tune in · M mute</p>
  `,
  styleUrl: './now-playing.scss',
})
export class NowPlaying {
  protected readonly radio = inject(RadioService);
  protected readonly elapsed = computed(() => fmt(Math.min(this.radio.elapsed(), this.radio.duration())));
  protected readonly total = computed(() => fmt(this.radio.duration()));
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
