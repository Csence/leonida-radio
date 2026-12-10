import {
  ChangeDetectionStrategy,
  Component,
  DestroyRef,
  ElementRef,
  computed,
  effect,
  inject,
  signal,
  untracked,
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
 * Tiles the strip shows at once (--visible in the stylesheet). A longer list loops: it's drawn three times in a row,
 * so past the last station the strip scrolls on to the first, and it's moved back to the middle copy once it settles.
 */
const VISIBLE = 6;
/** No scroll event for this long (ms): the strip has settled (for browsers without 'scrollend'). */
const SETTLE_MS = 180;

/** Whether `el` can still scroll by `delta` on that axis. */
function canScroll(el: Element, vertical: boolean, delta: number) {
  if (vertical) return delta < 0 ? el.scrollTop > 0 : el.scrollTop + el.clientHeight < el.scrollHeight - 1;
  return delta < 0 ? el.scrollLeft > 0 : el.scrollLeft + el.clientWidth < el.scrollWidth - 1;
}

/**
 * Horizontal station selector: a Radio / On Demand switch, a scrolling strip of station tiles and a
 * Mute tile at the end. Arrow keys or the mouse wheel (anywhere on the page) move along the stations
 * and tune in once the cursor settles. The strip is endless: after the last station comes the first
 * again. Mute takes a click or M; Up/Down switch bands; Enter or a click tunes in at once.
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
  /** Whether the strip loops (the list is longer than the strip shows at once). */
  protected readonly loop = computed(() => this.list().length > VISIBLE);
  /** The tiles drawn: the list three times when it loops (the middle copy is the "real" one), else once. */
  protected readonly tiles = computed(() => {
    const list = this.list();
    const copies = this.loop() ? 3 : 1;
    const out: { ch: Channel; i: number; copy: number; v: number; key: string }[] = [];
    for (let copy = 0; copy < copies; copy++)
      list.forEach((ch, i) => out.push({ ch, i, copy, v: copy * list.length + i, key: copy + ':' + ch.id }));
    return out;
  });
  /** The copy whose tiles carry the ids and the screen-reader roles. */
  protected readonly realCopy = computed(() => (this.loop() ? 1 : 0));
  /** Which drawn tile the cursor is on (an index into tiles()); it runs on past either end of a copy. */
  protected readonly vpos = signal(0);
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
  private settleTimer?: ReturnType<typeof setTimeout>;
  private wheelAcc = 0;

  constructor() {
    // A new list (stations loaded, band switched): start in the middle copy, without scrolling animation.
    effect(() => {
      const n = this.list().length;
      const base = this.loop() ? n : 0;
      untracked(() => {
        const i = this.cursor();
        this.smooth = false;
        this.alignStart = true;
        this.vpos.set(base + (i < n ? i : 0));
      });
    });
    // Keep the cursor tile in view, scrolling by whole tiles so none is ever cut off at the edge.
    effect(() => {
      const v = this.vpos();
      const i = this.cursor();
      const n = this.list().length;
      this.tiles();
      const el = this.strip()?.nativeElement;
      // Mute sits outside the strip: leave the strip where it is
      if (!el || i >= n) return;
      queueMicrotask(() => {
        const tile = el.children[v] as HTMLElement | undefined;
        if (!tile) return;
        const pad = parseFloat(getComputedStyle(el).paddingLeft) || 0;
        const start = tile.offsetLeft - el.offsetLeft - pad;
        const end = tile.offsetLeft - el.offsetLeft + tile.offsetWidth + pad;
        let left = el.scrollLeft;
        if (this.alignStart) left = start; // a fresh list: the cursor tile first, as without the loop
        else if (start < left) left = start;
        else if (end > left + el.clientWidth) left = end - el.clientWidth;
        this.alignStart = false;
        el.scrollTo({ left, behavior: this.smooth ? 'smooth' : 'instant' });
        this.smooth = true;
        this.onScroll();
      });
    });
    // The mouse wheel moves the stations wherever the pointer is on the page (see onPageWheel). Wheel listeners on
    // the document are passive unless asked, and a passive one can't stop the page from scrolling.
    const onWheel = (e: WheelEvent) => this.onPageWheel(e);
    document.addEventListener('wheel', onWheel, { passive: false });
    inject(DestroyRef).onDestroy(() => {
      document.removeEventListener('wheel', onWheel);
      clearTimeout(this.tuneTimer);
      clearTimeout(this.settleTimer);
    });
  }
  private smooth = false;
  private alignStart = false;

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

  /**
   * The wheel anywhere on the page moves the stations, except over something that scrolls by itself, and over an
   * open song or show list, where it scrolls the page so the list can be read.
   */
  private onPageWheel(e: WheelEvent) {
    if (e.ctrlKey || e.defaultPrevented) return; // Ctrl+wheel zooms the page
    const t = e.target instanceof Element ? e.target : null;
    if (t && !t.closest('.bar') && this.scrollsItself(t, e)) return;
    this.onWheel(e);
  }

  private scrollsItself(t: Element, e: WheelEvent) {
    const vertical = Math.abs(e.deltaY) >= Math.abs(e.deltaX);
    const delta = vertical ? e.deltaY : e.deltaX;
    for (let el: Element | null = t; el && el !== document.body && el !== document.documentElement; el = el.parentElement) {
      const overflow = getComputedStyle(el)[vertical ? 'overflowY' : 'overflowX'];
      if ((overflow === 'auto' || overflow === 'scroll') && canScroll(el, vertical, delta)) return true;
    }
    const page = document.scrollingElement;
    return !!t.closest('details[open]') && !!page && canScroll(page, vertical, delta);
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
    clearTimeout(this.settleTimer);
    if (this.loop()) {
      // the thumb shows where in the list the strip is (one copy is the whole list)
      this.settleTimer = setTimeout(() => this.recenter(), SETTLE_MS);
      const span = this.copyWidth(el);
      if (span <= 0) return;
      const width = Math.min(100, (el.clientWidth / span) * 100);
      const at = ((((el.scrollLeft - span) % span) + span) % span) / span;
      this.thumb.set({ left: Math.min(at * 100, 100 - width), width });
      return;
    }
    const width = el.scrollWidth > 0 ? Math.min(100, (el.clientWidth / el.scrollWidth) * 100) : 100;
    const max = el.scrollWidth - el.clientWidth;
    const left = max > 0 ? (el.scrollLeft / max) * (100 - width) : 0;
    this.thumb.set({ left, width });
  }

  /** The width of one copy of the list in the strip (pixels from a tile to the same tile in the next copy). */
  private copyWidth(el: HTMLElement) {
    const n = this.list().length;
    const a = el.children[0] as HTMLElement | undefined,
      b = el.children[n] as HTMLElement | undefined;
    return a && b ? b.offsetLeft - a.offsetLeft : 0;
  }

  /**
   * Once the strip has settled in the first or the last copy, move it to the same place in the middle copy. The
   * tiles there look the same, so nothing visibly changes, and the strip can go on scrolling either way.
   */
  protected recenter(force = false) {
    clearTimeout(this.settleTimer);
    const el = this.strip()?.nativeElement;
    const n = this.list().length;
    const v = this.vpos();
    if (!el || !this.loop() || (!force && v >= n && v < 2 * n)) return;
    const shift = v < n ? n : v >= 2 * n ? -n : 0;
    if (!shift) return;
    const span = this.copyWidth(el);
    el.scrollTo({ left: el.scrollLeft + Math.sign(shift) * span, behavior: 'instant' });
    this.smooth = false;
    this.vpos.set(v + shift);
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
    const base = this.loop() ? n : 0;
    let next: number;
    if (i > last) {
      next = dir > 0 ? 0 : last;
      this.vpos.set(base + next);
    } else if (this.loop()) {
      // a long gesture that runs into the outer copies before the strip settles: move back to the middle first
      const v = this.vpos() + dir;
      if (v < n / 2 || v >= 2.5 * n) this.recenter(true);
      this.vpos.update((x) => x + dir);
      next = ((this.vpos() % n) + n) % n;
    } else {
      next = (((i + dir) % n) + n) % n;
      this.vpos.set(next);
    }
    if (next === i) return;
    this.cursor.set(next);
    this.scheduleTune();
  }

  /** Click on a tile: select and tune in now. `v` is the drawn tile clicked (the list may be drawn more than once). */
  protected choose(i: number, v?: number) {
    if (v !== undefined) this.vpos.set(v);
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
