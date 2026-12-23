// SPDX-License-Identifier: GPL-3.0-or-later
// HTML pieces at the frontend's 640x480 coordinates, named after the
// x7-frontend drawing calls they copy (gfx_text, gfx_round_rect, ...).

export type Size = 12 | 15 | 16 | 20;
export type Colour = "black" | "accent" | "mgrey" | "white";

const COLOURS: Record<string, string> = {
  black: "",
  accent: "acc",
  mgrey: "mg",
  white: "",
};

export function esc(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

/** gfx_text: (x, top) */
export function text(x: number, y: number, size: Size, colour: Colour, s: string, extra = ""): string {
  return `<div class="t s${size} ${COLOURS[colour]}" style="left:${x}px;top:${y}px" ${extra}>${esc(s)}</div>`;
}

/** gfx_text_fit + gfx_text: cut with an ellipsis at maxw */
export function textFit(x: number, y: number, size: Size, colour: Colour, maxw: number, s: string, extra = ""): string {
  return `<div class="t fit s${size} ${COLOURS[colour]}" style="left:${x}px;top:${y}px;max-width:${maxw}px" ${extra}>${esc(s)}</div>`;
}

/** gfx_text_center */
export function textCenter(cx: number, y: number, size: Size, colour: Colour, s: string, maxw = 600): string {
  return `<div class="t c fit s${size} ${COLOURS[colour]}" style="left:${cx}px;top:${y}px;max-width:${maxw}px">${esc(s)}</div>`;
}

/** gfx_text_right */
export function textRight(rx: number, y: number, size: Size, colour: Colour, s: string, maxw = 600): string {
  return `<div class="t fit s${size} ${COLOURS[colour]}" style="right:${640 - rx}px;top:${y}px;max-width:${maxw}px;text-align:right">${esc(s)}</div>`;
}

/** gfx_round_rect */
export function rr(x: number, y: number, w: number, h: number, r: number, colour: string, extra = ""): string {
  return `<div class="rr" style="left:${x}px;top:${y}px;width:${w}px;height:${h}px;border-radius:${r}px;background:${colour}" ${extra}></div>`;
}

/** gfx_fill */
export function fill(x: number, y: number, w: number, h: number, colour: string): string {
  return rr(x, y, w, h, 0, colour);
}

/** gfx_circle */
export function circle(cx: number, cy: number, r: number, colour: string, extra = ""): string {
  return rr(cx - r, cy - r, 2 * r, 2 * r, r, colour, extra);
}

/** gfx_ring */
export function ring(cx: number, cy: number, r: number, w: number, colour: string): string {
  return `<div class="rr" style="left:${cx - r}px;top:${cy - r}px;width:${2 * r}px;height:${2 * r}px;border-radius:${r}px;border:${w}px solid ${colour}"></div>`;
}

/** draw_panel_chrome */
export function panel(x: number, y: number, w: number, h: number): string {
  return `<div class="panel" style="left:${x}px;top:${y}px;width:${w}px;height:${h}px"></div>`;
}

export const C = {
  white: "#ffffff",
  black: "#000000",
  accent: "#4a41ad",
  trig: "#b5b6e7",
  grey: "#dedbde",
  lgrey: "#9c9a9c",
  mgrey: "#737173",
};

// text widths with the page's font, for the layouts that need them
// (gfx_text_width)
const measure = document.createElement("canvas").getContext("2d")!;
export function textWidth(size: Size, s: string): number {
  measure.font = `400 ${size}px Roboto`;
  return Math.ceil(measure.measureText(s).width);
}

/** the keys a button stands for, shown when the pointer rests on a hint */
export const KEY_OF: Record<string, string> = {
  A: "Enter",
  B: "Esc",
  X: "X",
  Y: "Y",
  START: "Space",
  SELECT: "Tab",
  L: "Q",
  R: "E",
};

function hintW(btn: string, label: string): [number, number] {
  const bw = btn.length > 1 ? textWidth(12, btn) + 16 : 20;
  return [bw, bw + 5 + textWidth(12, label)];
}

/** the width the hints take, from their left end to x=630 */
export function hintsWidth(list: [string, string][]): number {
  return list.reduce((w, [b, l], i) => w + hintW(b, l)[1] + (i ? 10 : 0), 0);
}

/**
 * draw_hints: the hint groups, right-aligned ending at x=630, 10 px apart;
 * a one-letter button in a 20 px circle, a word (START, SELECT) in a pill.
 * On the desktop each group is a button (taller than it looks, for the
 * mouse).
 */
export function hints(list: [string, string][]): string {
  let cursor = 630;
  let out = "";
  for (let i = list.length - 1; i >= 0; i--) {
    const [btn, label] = list[i];
    const [bw, gw] = hintW(btn, label);
    const gx = cursor - gw;
    const title = `title="${esc(KEY_OF[btn] ?? btn)}"`;
    out += `<div class="hint" data-act="btn:${btn}" ${title} style="left:${gx - 4}px;top:444px;width:${gw + 8}px;height:32px">`;
    out += `<div class="bub" style="left:4px;top:6px;width:${bw}px"></div>`;
    out += `<div class="t c s12" style="left:${4 + bw / 2}px;top:${btn.length > 1 ? 9 : 8}px">${esc(btn)}</div>`;
    out += `<div class="t s12 lab" style="left:${4 + bw + 5}px;top:9px">${esc(label)}</div>`;
    out += `</div>`;
    cursor = gx - 10;
  }
  return out;
}

/** a round arrow button beside a carousel, for the mouse */
export function arrow(cx: number, cy: number, dir: -1 | 1, act: string): string {
  const d = dir < 0 ? "M14.5 6 L8.5 12 L14.5 18" : "M9.5 6 L15.5 12 L9.5 18";
  return (
    `<div class="arrow" data-act="${act}" title="${dir < 0 ? "Previous" : "Next"}" style="left:${cx - 18}px;top:${cy - 18}px">` +
    `<svg width="36" height="36" viewBox="0 0 24 24"><path d="${d}" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/></svg></div>`
  );
}

/**
 * The page's pieces, each in an element of its own, the later ones on top.
 * A piece is written again only when it changed: writing it makes new
 * elements, and the progress of a scrape, many times a second, must not take
 * away the button the mouse is on.
 */
export class Layers<Name extends string> {
  private els = new Map<Name, HTMLElement>();
  private html = new Map<Name, string>();

  /** looks: the pieces that are only looked at. The mouse goes through them */
  constructor(root: HTMLElement, names: readonly Name[], looks: readonly Name[]) {
    for (const n of names) {
      const el = document.createElement("div");
      el.className = looks.includes(n) ? "layer look" : "layer";
      root.append(el);
      this.els.set(n, el);
    }
  }

  set(name: Name, html: string) {
    if (this.html.get(name) === html) return;
    this.html.set(name, html);
    this.els.get(name)!.innerHTML = html;
  }
}

/** the lines of s, broken between words to fit maxw */
export function wrap(size: Size, maxw: number, s: string): string[] {
  const out: string[] = [];
  let line = "";
  for (const w of s.split(" ")) {
    const t = line ? `${line} ${w}` : w;
    if (!line || textWidth(size, t) <= maxw) line = t;
    else {
      out.push(line);
      line = w;
    }
  }
  if (line) out.push(line);
  return out;
}
