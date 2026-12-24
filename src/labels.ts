// SPDX-License-Identifier: GPL-3.0-or-later
// The label pictures on the cartridges: the .x7l files of the card, and
// the frontend's built-in sunset for a game without one (r3d.c
// label_make()).

import { api, type Game } from "./api";
import { cropRect, type R3D, type Tex } from "./r3d";

const RGB = (r: number, g: number, b: number) => ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3);

function mix565(a: number, b: number, f: number): number {
  const ar = (a >> 11) & 0x1f, ag = (a >> 5) & 0x3f, ab = a & 0x1f;
  const br = (b >> 11) & 0x1f, bg = (b >> 5) & 0x3f, bb = b & 0x1f;
  const rr = Math.min(31, ar + Math.trunc((br - ar) * f + 0.5));
  const rg = Math.min(63, ag + Math.trunc((bg - ag) * f + 0.5));
  const rb = Math.min(31, ab + Math.trunc((bb - ab) * f + 0.5));
  return (rr << 11) | (rg << 5) | rb;
}

/** the sunset's size, and its title bar's pixels in it (edge included) */
const LABEL_W = 128, LABEL_H = 64;
const BAR_X0 = 15, BAR_X1 = 112, BAR_Y0 = 6, BAR_Y1 = 13;

/** sky gradient, sun, two hill layers, light bar (when barOn): 128x64 */
export function defaultLabel(barOn: boolean): { w: number; h: number; px: Uint16Array } {
  const W = LABEL_W, H = LABEL_H;
  const top = RGB(0x2b, 0x1c, 0x4e), mid = RGB(0x6e, 0x3a, 0x78), hor = RGB(0xc9, 0x70, 0x6a);
  const sun = RGB(0xe5, 0xb5, 0x4c), hillB = RGB(0x4b, 0x2b, 0x60), hillF = RGB(0x23, 0x15, 0x33);
  const bar = RGB(0xd8, 0xd4, 0xcc), edge = RGB(0x1a, 0x14, 0x24);
  const sunX = 0.62 * W, sunY = 0.52 * H, sunR = 0.13 * H;
  const px = new Uint16Array(W * H);
  for (let y = 0; y < H; y++) {
    const t = y / (H - 1);
    let sky: number;
    if (t < 0.62) {
      const u = t / 0.62;
      sky = u < 0.5 ? mix565(top, mid, u * 2) : mix565(mid, hor, (u - 0.5) * 2);
    } else sky = hor;
    for (let x = 0; x < W; x++) {
      const u = (x / W) * 6.2831853;
      const hb = 44 - 4 * Math.sin(u * 1.3 + 0.5) - 2 * Math.sin(u * 2.7);
      const hf = 50 - 3 * Math.sin(u * 1.7 + 2.0) - 2 * Math.sin(u * 3.1 + 1.0);
      const ds = Math.hypot(x - sunX, y - sunY);
      let c = sky;
      if (ds < sunR) c = sun;
      if (y >= hb) c = hillB;
      if (y >= hf) c = hillF;
      if (barOn && y >= BAR_Y0 && y <= BAR_Y1 && x >= BAR_X0 && x <= BAR_X1)
        c = x === BAR_X0 || x === BAR_X1 || y === BAR_Y0 || y === BAR_Y1 ? edge : bar;
      px[y * W + x] = c;
    }
  }
  return { w: W, h: H, px };
}

/**
 * r3d_label_bar(): whether the sunset keeps its title bar on a label of this
 * aspect: only where the label shows all of the bar (about 1.53 to 2.46).
 */
export function labelBar(area: number): boolean {
  const [u0, u1, v0, v1] = cropRect(area, LABEL_W, LABEL_H);
  return u0 <= BAR_X0 / LABEL_W && u1 >= (BAR_X1 + 1) / LABEL_W && v0 <= BAR_Y0 / LABEL_H && v1 >= (BAR_Y1 + 1) / LABEL_H;
}

interface Picture {
  w: number;
  h: number;
  px: Uint16Array;
}

/** an .x7l file (base64) as its picture, or null when it is not one */
export function decodeX7l(b64: string): Picture | null {
  const bin = atob(b64);
  if (bin.length < 8 || bin.slice(0, 4) !== "X7L1") return null;
  const w = bin.charCodeAt(4) | (bin.charCodeAt(5) << 8);
  const h = bin.charCodeAt(6) | (bin.charCodeAt(7) << 8);
  if (w < 1 || w > 256 || h < 1 || h > 256 || bin.length !== 8 + w * h * 2) return null;
  const px = new Uint16Array(w * h);
  for (let i = 0; i < w * h; i++) px[i] = bin.charCodeAt(8 + i * 2) | (bin.charCodeAt(9 + i * 2) << 8);
  return { w, h, px };
}

type Slot = { state: "loading" } | { state: "missing" } | { state: "loaded"; tex: Tex; used: number; pic: Picture; url?: string };

/**
 * The picture as a PNG for the page (a data: URL), with 4x4 pixels for each of
 * its own: they stay sharp and even, however large it is shown.
 */
function pngOf({ w, h, px }: Picture): string {
  const c = document.createElement("canvas");
  c.width = w * 4;
  c.height = h * 4;
  const d = new ImageData(c.width, c.height);
  const out = new Uint32Array(d.data.buffer); // ABGR
  for (let i = 0; i < out.length; i++) {
    const v = px[(Math.trunc(i / c.width) >> 2) * w + ((i % c.width) >> 2)];
    const r = v >> 11, g = (v >> 5) & 0x3f, b = v & 0x1f;
    out[i] = 0xff000000 | (((b << 3) | (b >> 2)) << 16) | (((g << 2) | (g >> 4)) << 8) | (r << 3) | (r >> 2);
  }
  c.getContext("2d")!.putImageData(d, 0, 0);
  return c.toDataURL();
}

/** a sticker as it is, not on its cartridge: its size and its picture's URL */
export interface Flat {
  w: number;
  h: number;
  url: string;
}

/**
 * The label cache: the pictures of the games near the carousel's centre,
 * loaded from the card one at a time (as the console loads at most one
 * per frame), the least recently used going first.
 */
export class Labels {
  private slots = new Map<string, Slot>();
  private clock = 0;
  private busy = false;
  /** the sunset with its title bar (true) and without */
  private sunsets = new Map<boolean, Tex>();
  constructor(private r: R3D, private limit = 40) {
    // the textures went with the old context: everything is read again
    r.onRestored = () => {
      this.slots.clear();
      this.sunsets.clear();
    };
  }

  private k(folder: string, key: string) {
    return `${folder}\u0000${key}`;
  }

  /** the sunset, as the frontend shows it on a label of this aspect */
  fallback(area: number): Tex {
    const bar = labelBar(area);
    let t = this.sunsets.get(bar);
    if (!t) {
      const d = defaultLabel(bar);
      t = this.r.texture(d.w, d.h, d.px);
      this.sunsets.set(bar, t);
    }
    return t;
  }

  /** the picture if it is cached; asks for it when it is not */
  get(card: string, folder: string, g: Game): Tex | null {
    const id = this.k(folder, g.key);
    const s = this.slots.get(id);
    if (s?.state === "loaded") {
      s.used = ++this.clock;
      return s.tex;
    }
    if (!(g.hasLabel || g.ownPicture) || s) return null;
    if (!this.busy) {
      this.busy = true;
      const mine: Slot = { state: "loading" };
      this.slots.set(id, mine);
      // a new sticker, or another card, can come first: the answer is old then
      const waits = () => this.slots.get(id) === mine;
      api
        .readLabel(card, folder, g)
        .then((b64) => waits() && this.put(folder, g.key, b64))
        .catch(() => waits() && this.slots.set(id, { state: "missing" }))
        .finally(() => (this.busy = false));
    }
    return null;
  }

  /** the picture get() has on the cartridge, flat. Null: there is none; undefined: not read yet */
  flat(folder: string, key: string): Flat | null | undefined {
    const s = this.slots.get(this.k(folder, key));
    if (s?.state !== "loaded") return s?.state === "missing" ? null : undefined;
    s.url ??= pngOf(s.pic);
    return { w: s.pic.w, h: s.pic.h, url: s.url };
  }

  /** a new picture (or none) for the game, e.g. just scraped */
  put(folder: string, key: string, b64: string | null) {
    const id = this.k(folder, key);
    const old = this.slots.get(id);
    if (old?.state === "loaded") this.r.freeTexture(old.tex);
    const d = b64 ? decodeX7l(b64) : null;
    if (!d) {
      this.slots.set(id, { state: "missing" });
      return;
    }
    this.slots.set(id, { state: "loaded", tex: this.r.texture(d.w, d.h, d.px), used: ++this.clock, pic: d });
    this.evict();
  }

  forget(folder: string, key: string) {
    const id = this.k(folder, key);
    const old = this.slots.get(id);
    if (old?.state === "loaded") this.r.freeTexture(old.tex);
    this.slots.delete(id);
  }

  clear() {
    for (const s of this.slots.values()) if (s.state === "loaded") this.r.freeTexture(s.tex);
    this.slots.clear();
  }

  private evict() {
    const loaded = [...this.slots.entries()].filter(([, s]) => s.state === "loaded") as [string, { state: "loaded"; tex: Tex; used: number }][];
    if (loaded.length <= this.limit) return;
    loaded.sort((a, b) => a[1].used - b[1].used);
    for (const [id, s] of loaded.slice(0, loaded.length - this.limit)) {
      this.r.freeTexture(s.tex);
      this.slots.delete(id);
    }
  }
}
