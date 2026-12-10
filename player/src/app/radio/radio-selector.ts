import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  computed,
  effect,
  inject,
  signal,
  viewChild,
} from '@angular/core';
import { Band, Channel, Episode, Show } from './radio.models';
import { RadioService } from './radio.service';
import { StationTile } from './station-tile';

/** How long the cursor has to rest on a tile before the station is tuned in. */
const TUNE_DELAY = 320;
/**
 * Wheel scrolling needed to move one station. A mouse wheel notch reports 100 or more in one event
 * (more with display scaling) and moves exactly one station; a touchpad reports many small amounts,
 * which add up to this.
 */
const WHEEL_STEP = 60;
/** A pause this long (ms) starts a new gesture, so a leftover from the last one doesn't carry over. */
const WHEEL_IDLE = 250;

/**
 * Horizontal station selector: a Radio / On Demand switch, a scrolling strip of station tiles and a
 * Mute tile at the end. Arrow keys or the mouse wheel move along the stations and tune in once the
 * cursor settles (the list wraps around from the last station to the first; Mute takes a click or M); Up/Down switch bands;
 * Enter or a click tunes in at once.
 */
@Component({
  selector: 'app-radio-selector',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [StationTile],
  templateUrl: './radio-selector.html',
  styleUrl: './radio-selector.scss',
  host: {
    '(document:keydown)': 'onKey($event)',
  },
})
export class RadioSelector {
  protected readonly radio = inject(RadioService);

  protected readonly band = signal<Band>('radio');
  protected readonly list = computed(() => this.radio.channels()[this.band()]);
  /** Index into list(); list().length means the Mute tile. */
  protected readonly cursor = signal(0);
  protected readonly muteIndex = computed(() => this.list().length);
  protected readonly cursorChannel = computed<Channel | null>(() => this.list()[this.cursor()] ?? null);
  /** The show under the cursor, whose episodes are listed under the bar. */
  protected readonly cursorShow = computed<Show | null>(() => this.cursorChannel()?.show ?? null);

  /** Set when the wheel moved the cursor before any click or key press, so audio can't start yet. */
  protected readonly needsGesture = signal(false);
  protected readonly caption = computed(() => {
    const ch = this.cursorChannel();
    if (ch) return ch.name.replace(/\s*\(talk\)\s*$/i, '');
    return this.list().length ? 'Radio off' : '';
  });

  private readonly strip = viewChild<ElementRef<HTMLElement>>('strip');
  protected readonly thumb = signal({ left: 0, width: 100 });
  private tuneTimer?: ReturnType<typeof setTimeout>;
  private wheelAcc = 0;

  constructor() {
    // Keep the cursor tile in view, scrolling by whole tiles so none is ever cut off at the edge.
    effect(() => {
      const i = this.cursor();
      const n = this.list().length;
      const el = this.strip()?.nativeElement;
      // Mute sits outside the strip: leave the strip where it is
      if (!el || i >= n) return;
      queueMicrotask(() => {
        const tile = el.children[i] as HTMLElement | undefined;
        if (!tile) return;
        const pad = parseFloat(getComputedStyle(el).paddingLeft) || 0;
        const start = tile.offsetLeft - el.offsetLeft - pad;
        const end = tile.offsetLeft - el.offsetLeft + tile.offsetWidth + pad;
        let left = el.scrollLeft;
        if (start < left) left = start;
        else if (end > left + el.clientWidth) left = end - el.clientWidth;
        el.scrollTo({ left, behavior: this.smooth ? 'smooth' : 'auto' });
        this.smooth = true;
        this.onScroll();
      });
    });
  }
  private smooth = false;

  // ---- input -------------------------------------------------------------------------------
  protected onKey(e: KeyboardEvent) {
    const t = e.target as HTMLElement | null;
    if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.isContentEditable)) return;
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    switch (e.key) {
      case 'ArrowLeft':
        this.move(-1);
        break;
      case 'ArrowRight':
        this.move(1);
        break;
      case 'ArrowUp':
        this.setBand('radio');
        break;
      case 'ArrowDown':
        this.setBand('demand');
        break;
      case 'Enter':
        if (t?.tagName === 'BUTTON' && !t.closest('.bar')) return;
        this.commit();
        break;
      case 'm':
      case 'M':
        this.choose(this.muteIndex());
        break;
      default:
        return;
    }
    e.preventDefault();
  }

  protected onWheel(e: WheelEvent) {
    e.preventDefault();
    const delta = Math.abs(e.deltaY) > Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
    if (!delta) return;
    const now = performance.now();
    if (now - this.wheelAt > WHEEL_IDLE || Math.sign(delta) !== Math.sign(this.wheelAcc)) this.wheelAcc = 0;
    this.wheelAt = now;
    // A wheel notch (or a line/page scroll): one station per event, however large the amount.
    if (e.deltaMode !== WheelEvent.DOM_DELTA_PIXEL || Math.abs(delta) >= WHEEL_STEP) {
      this.wheelAcc = 0;
      this.move(Math.sign(delta));
      return;
    }
    // A touchpad: add up the small amounts, one station per WHEEL_STEP.
    this.wheelAcc += delta;
    if (Math.abs(this.wheelAcc) >= WHEEL_STEP) {
      this.move(Math.sign(this.wheelAcc));
      this.wheelAcc = 0;
    }
  }
  private wheelAt = 0;

  protected onScroll() {
    const el = this.strip()?.nativeElement;
    if (!el) return;
    const width = el.scrollWidth > 0 ? Math.min(100, (el.clientWidth / el.scrollWidth) * 100) : 100;
    const max = el.scrollWidth - el.clientWidth;
    const left = max > 0 ? (el.scrollLeft / max) * (100 - width) : 0;
    this.thumb.set({ left, width });
  }

  /**
   * Move the cursor along the stations and tune in once it settles. The list is endless: past the
   * last station it starts again from the first, and before the first it wraps to the last. Mute is
   * reached only by a click or the M key, so scrolling never turns the radio off; from Mute, the
   * arrows go to the first or the last station.
   */
  private move(dir: number) {
    const n = this.list().length;
    if (n === 0) return;
    const last = n - 1;
    const i = this.cursor();
    const next = i > last ? (dir > 0 ? 0 : last) : (((i + dir) % n) + n) % n;
    if (next === i) return;
    this.cursor.set(next);
    this.scheduleTune();
  }

  /** Click on a tile: select and tune in now. */
  protected choose(i: number) {
    this.cursor.set(i);
    this.commit();
  }

  /**
   * Switch between Radio and On Demand. If something is playing, the new band's station starts
   * at once (the one last played in that band, else the first), so a station from the other band
   * never keeps playing behind it. With the radio off, only the cursor moves.
   */
  protected setBand(b: Band) {
    if (this.band() === b) return;
    const on = this.radio.onAir();
    if (on) this.lastInBand[this.band()] = on;
    this.band.set(b);
    clearTimeout(this.tuneTimer);
    const list = this.list();
    const inBand = on ? list.findIndex((c) => c.id === on) : -1;
    const last = list.findIndex((c) => c.id === this.lastInBand[b]);
    this.smooth = false;
    this.cursor.set(inBand >= 0 ? inBand : last >= 0 ? last : 0);
    if (on && list.length) this.commit();
  }
  private readonly lastInBand: Partial<Record<Band, string>> = {};

  private scheduleTune() {
    clearTimeout(this.tuneTimer);
    if (!this.radio.canStartAudio()) {
      this.needsGesture.set(true);
      return;
    }
    this.tuneTimer = setTimeout(() => this.commit(), TUNE_DELAY);
  }

  private commit() {
    clearTimeout(this.tuneTimer);
    this.needsGesture.set(false);
    const ch = this.cursorChannel();
    if (ch) this.radio.playChannel(ch);
    else if (this.cursor() === this.muteIndex()) this.radio.off();
  }

  protected tileId(ch: Channel) {
    return 'tile-' + ch.id.replace(/[^\w-]/g, '-');
  }

  protected playEpisode(show: Show, ep: Episode) {
    clearTimeout(this.tuneTimer);
    this.needsGesture.set(false);
    this.radio.playShow(show, ep);
  }

  protected fmt(t: number) {
    const m = Math.round(t / 60);
    return m < 60 ? `${m} min` : `${(m / 60) | 0} h ${m % 60} min`;
  }
}
