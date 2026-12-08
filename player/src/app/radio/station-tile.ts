import { ChangeDetectionStrategy, Component, computed, input, signal } from '@angular/core';

/** Stable 32-bit hash of a string (FNV-1a), so a station always gets the same artwork. */
function hash(s: string) {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 0x01000193);
  // murmur3 finaliser: slugs differ only in a few hex digits, so spread those bits out
  h = Math.imul(h ^ (h >>> 16), 0x85ebca6b);
  h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35);
  return (h ^ (h >>> 16)) >>> 0;
}

const STYLES = ['block', 'badge', 'stripe', 'paper', 'split'] as const;

/**
 * Artwork for a station tile: the station's logo extracted from the game when there is one
 * (written by the extraction, runtime/extract/src/logos), otherwise a typographic card built from its name and folder, with hue,
 * layout and accent all coming from a hash of the slug.
 */
@Component({
  selector: 'app-station-tile',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (logo() && !broken()) {
      <img class="logo" [src]="logo()" alt="" (error)="broken.set(true)" />
    } @else {
    <div class="art" [class]="look().style" [style.--h]="look().hue" [style.--h2]="look().hue2">
      @if (look().style === 'badge') {
        <span class="ring"></span>
      }
      <span class="name" [style.font-size.px]="look().size">
        @for (w of look().words; track $index) {
          <span class="w">{{ w }}</span>
        }
      </span>
      @if (look().tag) {
        <span class="tag">{{ look().tag }}</span>
      }
    </div>
    }
  `,
  styleUrl: './station-tile.scss',
})
export class StationTile {
  readonly name = input.required<string>();
  readonly slug = input.required<string>();
  /** Extracted logo; the generated card is used when there is none or it fails to load. */
  readonly logo = input<string | undefined>();
  protected readonly broken = signal(false);

  protected readonly look = computed(() => {
    const h = hash(this.slug());
    let name = this.name().replace(/\s*\(talk\)\s*$/i, '');
    // Pull a dial frequency ("98.3", "106.6") or a trailing FM/Radio out into a small tag.
    let tag = '';
    const freq = name.match(/\s(\d{2,3}\.\d)$/);
    if (freq) {
      tag = freq[1];
      name = name.slice(0, freq.index);
    } else {
      const suffix = name.match(/\s(FM|Radio)$/i);
      if (suffix && name.split(/\s+/).length > 1) {
        tag = suffix[1].toUpperCase();
        name = name.slice(0, suffix.index);
      }
    }
    const words = name.split(/\s+/).filter(Boolean).slice(0, 4);
    const longest = Math.max(4, ...words.map((w) => w.length));
    const size = Math.min(words.length > 2 ? 19 : 24, 78 / (longest * 0.58));
    const hue = h % 360;
    return {
      style: STYLES[(h >>> 9) % STYLES.length],
      hue,
      hue2: (hue + 140 + ((h >>> 3) % 80)) % 360,
      words,
      size: Math.round(size * 10) / 10,
      tag,
    };
  });
}
