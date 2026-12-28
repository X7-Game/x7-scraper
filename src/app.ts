// SPDX-License-Identifier: GPL-3.0-or-later
// X7 Game Scraper's window: the X7 Game frontend's Games page (the
// carousel of 3D consoles, then of the system's cartridges with their
// stickers) with scraping added, and the Card and Settings pages, all in
// the frontend's look and at its 640x480 coordinates (x7-frontend main.c).

import {
  api,
  errText,
  onClosing,
  onScrape,
  type AppInfo,
  type Card,
  type CardView,
  type Finished,
  type Game,
  type Place,
  type Progress,
  type ScrapeRequest,
  type SearchHit,
  type Settings,
  type SystemView,
  type UserInfo,
} from "./api";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { currentMonitor, getCurrentWindow, PhysicalPosition, PhysicalSize } from "@tauri-apps/api/window";
import { Input, type Btn, type Source } from "./input";
import { Labels, type Flat } from "./labels";
import { systemModel } from "./models";
import { R3D, fit, type Cam, type Item } from "./r3d";
import * as U from "./ui";

type Page = "games" | "card" | "settings";
type GState = "home" | "toGame" | "game" | "toHome";

type Panel =
  // rows, pic: as they were when it was opened
  | { kind: "options"; home: boolean; sel: number; rows?: string[]; pic?: Flat | null }
  // what START scrapes: the whole card (home), or the open system
  | { kind: "scrape"; home: boolean; sel: number; rows?: ReturnType<App["scrapeRows"]> }
  | { kind: "remove"; sel: number }
  // the game's sticker, enlarged; then back to its options
  | { kind: "sticker"; back: Panel }
  | { kind: "sources"; sel: number }
  // focus: 0, 1 the fields, 2.. the rows; field: the field typing goes to
  | { kind: "signin"; user: string; pass: string; focus: number; field: number; error: string; busy: boolean }
  | { kind: "message"; title: string; lines: string[]; accent: number }
  | {
      kind: "search";
      folder: string;
      key: string;
      title: string;
      text: string;
      hits: SearchHit[];
      sel: number;
      /** the first result on the page: the keys, the wheel and the bar move the list, never the pointer */
      top: number;
      focus: "field" | "list";
      busy: boolean;
      /** what is being searched for: only its answer counts */
      asked?: { text: string };
      note: string;
    };
type Search = Extract<Panel, { kind: "search" }>;

type Message = Extract<Panel, { kind: "message" }>;

interface Job {
  total: number;
  done: number;
  name: string;
  folder: string;
  /** getting ready (the databases' downloads), until the first game */
  status?: string;
  /** STOP was pressed */
  stopping?: boolean;
  /** a few words that stay next to the progress ("without ScreenScraper") */
  lasting?: string | null;
  /** when the last game was done, and how long each of the last 50 took (ms) */
  doneAt?: number;
  took?: number[];
  /** the games that were matched by a similar name */
  similar?: Set<string>;
  /** it is what was picked for this game while a scrape ran */
  pick?: string;
}

/** picked for a game while a scrape ran: the match, or a picture file. Done after it */
interface Pick {
  folder: string;
  key: string;
  name: string;
  what?: ScrapeRequest;
  own?: { g: Game; file: string };
}

/** the page's pieces, from the bottom up, and those that are only looked at (a click on the message closes it) */
const LAYERS = ["head", "text", "page", "panel", "job", "drag", "toast", "hints"] as const;
const LOOKS = ["text", "job", "drag"] as const;

const READING = "Reading the card…";
const LOOKING = "Looking for the card…";
const CONNECT = "Put the SD card in this computer, or connect the console by USB and choose Transfer files.";
const LATER = "Your pick is done when this scrape is finished";
const OLD_STICKER = "No source has a picture of it. The sticker is still the old one: X can remove it.";
const NEW_CARD = "New card? Start the console with it once first: that makes its X7DATA drive.";

const PAGES: Page[] = ["games", "card", "settings"];
const PAGE_NAMES: Record<Page, string> = { games: "Games", card: "Card", settings: "Settings" };

const STICKERS: [Settings["sticker"], string][] = [
  ["label-box", "Label, then box front"],
  ["label", "Label only"],
  ["box-label", "Box front, then label"],
];
const HASH_LIMITS = [32, 64, 128, 256, 512, 1024, 4096];
/** which letters a gamepad's buttons have (input.ts) */
const PADS: [Settings["gamepad"], string][] = [
  ["auto", "Auto"],
  ["console", "Like the console"],
  ["xbox", "Like an Xbox pad"],
];
/** the interface sizes (percent of 640x480; 0: fit the window) */
const UI_SCALES = [100, 125, 150, 175, 200, 0];

/** the system is set to less motion: the models stand still */
const STILL = window.matchMedia("(prefers-reduced-motion: reduce)");

/** a system that takes longer than this to open says so */
const OPENING_MS = 250;

/** what each row of the settings is for, in one line */
const SETTING_HELP: Record<string, string> = {
  "ScreenScraper account": "ScreenScraper gives names and details. An account at screenscraper.fr is free.",
  "Picture sources": "The websites the stickers come from: turn each one on or off.",
  "Preferred region": "Which country's label, box and name to use, if a game has several.",
  "Language of the details": "The language of the games' descriptions.",
  Stickers: "What to put on a cartridge: its real label, or the front of its box.",
  "Names the games already have": "Keep the names in gamelist.xml, or replace them with ScreenScraper's.",
  "Descriptions and ratings": "Also save each game's description, rating, year and more in gamelist.xml.",
  Cheats: "Also save each game's cheat codes on the card, in cheats/, named after the game file.",
  "Look inside files up to": "The contents tell exactly which game it is. Larger files go by their name.",
  "Games at the same time": "How many games to scrape at once. Auto keeps to what your account allows.",
  "Gamepad buttons": "Which buttons are A and B: as on the console, or as on an Xbox pad.",
  "Interface size": "How large everything in the window is. Ctrl + and Ctrl - change it too.",
};

/** the button hints: [button, what it does] */
type Hints = [string, string][];

/** a page's hints while a scrape runs: Y stops it (once), START can't start another */
function whileScraping(hints: Hints, stopping: boolean): Hints {
  if (!hints.length) return hints; // between two pages
  const rest = hints.filter(([b]) => b !== "START" && b !== "Y");
  return stopping ? rest : [["Y", "STOP"], ...rest];
}

/** which of a system's games the page shows: [which, the options' row, the note above the count] */
type Show = "all" | "none" | "similar";
const SHOW: [Show, string, string][] = [
  ["all", "Show all games", ""],
  ["none", "Show only the games without a sticker", "no sticker"],
  ["similar", "Show only those with a similar name", "similar names"],
];

const clamp01 = (f: number) => Math.min(1, Math.max(0, f));
const easeIn = (f: number) => clamp01(f) ** 2;
const easeOut = (f: number) => 1 - (1 - clamp01(f)) ** 2;

function bytes(n: number): string {
  if (n >= 1e9) return `${(n / 1073741824).toFixed(1)} GB`;
  if (n >= 1048576) return `${(n / 1048576).toFixed(1)} MB`;
  return `${Math.ceil(n / 1024)} KB`;
}

const num = (n: number) => n.toLocaleString("en-US");

/** "nes", "nes and gb", "nes, gb, snes and 2 more" */
function some(names: string[]): string {
  const l = names.length > 3 ? [...names.slice(0, 3), `${num(names.length - 3)} more`] : names;
  return [l.slice(0, -1).join(", "), ...l.slice(-1)].filter(Boolean).join(" and ");
}

/** an error's text ("could not reach ScreenScraper") as a sentence */
const sentence = (t: string) => t.charAt(0).toUpperCase() + t.slice(1).replace(/\.?$/, ".");

/** the letter group of a name, as the console's L2/R2 jumps use it */
function letter(name: string): string {
  const c = name.charAt(0).toUpperCase();
  return c >= "A" && c <= "Z" ? c : "#";
}

/** how long a scrape still takes, by its last games: "1 h 10 min"; "" while nobody can tell */
function timeLeft(j: Job): string {
  if (!j.took || j.done < 20 || j.done >= j.total) return "";
  const each = j.took.reduce((a, t) => a + t, 0) / j.took.length;
  const min = (each * (j.total - j.done)) / 60_000;
  // the longer, the rounder: it should not jump up and down
  const m = min < 20 ? Math.max(1, Math.round(min)) : min < 60 ? 5 * Math.round(min / 5) : 10 * Math.round(min / 10);
  return m < 60 ? `${m} min` : `${Math.floor(m / 60)} h${m % 60 ? ` ${m % 60} min` : ""}`;
}

/** how many lines a message's texts take in its panel */
const rowsOf = (texts: string[]) => texts.reduce((a, t) => a + Math.min(4, U.wrap(15, 420, t).length), 0);

// the slot geometry of the two carousels (main.c home_slot / game_slot):
// native px -> lo px
function homeSlot(o: number): [number, number, number] {
  const t = Math.min(1, Math.abs(o));
  const bw = 336 + (250 - 336) * t, bh = 202 + (132 - 202) * t, cy = 249 + (240 - 249) * t;
  return [(320 + 340 * o) * 0.5, cy * 0.5, Math.min(bw / 336, bh / 202)];
}

function gameSlot(o: number): [number, number, number] {
  const t = Math.min(1, Math.abs(o));
  const bw = 266 + (168 - 266) * t, bh = 198 + (125 - 198) * t, cy = 247 + (240 - 247) * t;
  return [(320 + 261 * o) * 0.5, cy * 0.5, Math.min(bw / 266, bh / 198)];
}

export class App {
  private r: R3D;
  private labels: Labels;
  private input: Input;
  private layers: U.Layers<(typeof LAYERS)[number]>;
  private dirty = true;
  private last = performance.now();
  private lastInput = 0;

  // what the app knows
  private info: AppInfo | null = null;
  private settings: Settings | null = null;
  /** how many changes of them were saved: [save] */
  private changes = 0;
  private account: UserInfo | null = null;
  private accountErr = "";
  private cards: Card[] = [];
  private card: CardView | null = null;
  private systems: SystemView[] = [];
  /** the open system's games, and the ones of them the page shows */
  private allGames: Game[] = [];
  private games: Game[] = [];
  private show: Show = "all";
  private gamesFolder = "";
  private lastStatus = new Map<string, string>();
  /** the games that were matched by a similar name since the card was opened: maybe others */
  private similar = new Set<string>();
  private remembered = new Map<string, string>();

  // the pages
  private page: Page = "games";
  private g: GState = "home";
  private transT = 0;
  private selSys = 0;
  private scroll = 0;
  private scrollTarget = 0;
  private selGame = 0;
  private gscroll = 0;
  private gscrollTarget = 0;
  private floatA = 0;
  private floatT = 0;
  private panel: Panel | null = null;
  /** a message (a scrape's), waiting for the open panel to be closed */
  private waiting: Panel | null = null;
  private messageAt = 0;
  private cardSel = 0;
  private setSel = 0;
  private toast = "";
  private toastUntil = 0;
  /** the last one that was the scrape's own */
  private noticed = "";
  private badge = "";
  private badgeUntil = 0;
  private job: Job | null = null;
  /** what the scrape was asked for */
  private asked: ScrapeRequest | null = null;
  private picks: Pick[] = [];
  /** waits for the end of a pick's scrape */
  private pickDone: ((f: Finished) => void) | null = null;
  /** the page goes along with the scrape, until the user goes to another game than these two */
  private follow = true;
  private shownKey = "";
  private doneKey = "";
  /** a file dragged over the window: may it be dropped, is it over the cartridge */
  private drag: { ok: boolean; over: boolean } | null = null;
  /** a card is being opened (which one), and how many were: the last one asked for counts */
  private loading = false;
  private reading = "";
  private opened = 0;
  /** when the card was read last, and whether a file dialog is open */
  private readAt = 0;
  private dialog = false;
  /** when the file manager was asked for */
  private romsAt = -1e9;
  /** the cards that were there when the one in use was opened */
  private beside: string[] = [];
  /** the cards are being looked for; they were, once */
  private listing: Promise<Card[]> | null = null;
  private looked = false;
  /** the system that is being opened (its games are being read), and since when */
  private opening = "";
  private openingAt = 0;
  private homeCams = new Map<string, Cam>();
  // the mouse: its controls show after it moves, and hide on a key or pad
  private stage: HTMLElement;
  private mouse = true;
  private lastXY: [number, number] = [-1, -1];
  private scrub: { x0: number; x1: number } | null = null;
  /** the scrubber, or the bar beside the search's results, is being dragged; where on its thumb it was taken */
  private scrubbing = false;
  private grip = 0;
  /** the button the mouse was pressed on, where it was, and over what */
  private down: { act: string; box: DOMRect; place: unknown[] } | null = null;
  /** the first press of a double click: its button, if any, over what, and when */
  private first: { act: string; place: unknown[]; at: number } = { act: "", place: [], at: 0 };
  /** the setting that was clicked last, and where on the screen */
  private again: { act: string; x: number; y: number } | null = null;
  private typingFor: Panel | null = null;
  /** the browser's text fields: the search's words or the user name, and the password */
  private fields: HTMLInputElement[];
  /** where the page has them */
  private fieldAt: ({ x: number; y: number; w: number; h: number; size: U.Size; value: string; focus: boolean; placeholder: string } | null)[] = [];
  /** the last press was a key: START's hint names it */
  private keys = false;
  private zoomAt = 0;
  /** Ctrl + is at work, and how often the interface size was chosen: the last one counts */
  private zooming = false;
  private sized = 0;
  private gameCams = new Map<string, Cam>();

  constructor() {
    const canvas = document.getElementById("lo") as HTMLCanvasElement;
    this.layers = new U.Layers(document.getElementById("ui")!, LAYERS, LOOKS);
    this.fields = [U.textField("text", "field:0"), U.textField("password", "field:1")];
    this.fields.forEach((f, n) => f.addEventListener("input", () => this.typed(n)));
    this.layers.over("panel", this.fields);
    this.r = new R3D(canvas);
    this.labels = new Labels(this.r);
    const stage = document.getElementById("stage")!;
    this.stage = stage;
    // a key is for what is open, also before the next frame has drawn it: a
    // page that was busy for a moment gets the letters typed meanwhile at once
    window.addEventListener(
      "keydown",
      () => {
        if (this.dirty) this.renderUI(performance.now());
      },
      true,
    );
    this.input = new Input((b, src) => this.press(b, src), () => this.settings?.gamepad ?? "auto");
    // the whole window: the carousels run on past the stage
    window.addEventListener("mousemove", (e) => this.mouseMove(e));
    window.addEventListener("mousedown", (e) => this.mouseDown(e));
    window.addEventListener("mouseup", (e) => this.mouseUp(e));
    window.addEventListener("blur", () => {
      this.down = null;
      this.scrubbing = false;
    });
    window.addEventListener("contextmenu", (e) => this.rightClick(e));
    // the buttons that go to the window's edges
    window.addEventListener("resize", () => (this.dirty = true));
    window.addEventListener("resize", () => this.fitStage());
    window.addEventListener("focus", () => this.cameBack());
    window.addEventListener("keydown", (e) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      const d = e.key === "+" || e.key === "=" ? 1 : e.key === "-" || e.key === "_" ? -1 : e.key === "0" ? 0 : null;
      if (d === null) return;
      e.preventDefault();
      this.again = null;
      this.zoom(d);
    });
    window.addEventListener(
      "wheel",
      (e) => {
        if (!e.ctrlKey) return;
        e.preventDefault();
        e.stopImmediatePropagation();
        if (performance.now() - this.zoomAt < 150) return;
        this.zoomAt = performance.now();
        this.again = null;
        this.zoom(e.deltaY < 0 ? 1 : -1);
      },
      { passive: false, capture: true },
    );
    this.fitStage();
    this.watchScaling();
  }

  async start() {
    onClosing(() => {
      if (this.job) this.job.stopping = true;
      this.picks = [];
      this.say("Saving what was scraped…", 600_000);
    }).catch(() => {});
    await onScrape({
      started: (t) => this.onStarted(t),
      status: (m) => {
        if (!this.job || this.job.status === m) return;
        this.job.status = m;
        this.dirty = true;
      },
      notice: (n) => {
        if (n.message) this.say((this.noticed = n.message), 6000);
        if (this.job) this.job.lasting = n.lasting;
        this.dirty = true;
      },
      progress: (p) => this.onProgress(p),
      finished: (f) => this.onFinished(f),
    });
    // a picture dropped on the cartridge: its sticker. Tauri says that the
    // position is in physical pixels, but only on Windows it is: wry (0.58.2,
    // to be looked at again when it changes) passes on what macOS and GTK
    // give, the window's own points
    getCurrentWebview()
      .onDragDropEvent((e) => {
        const d = e.payload;
        const px = navigator.userAgent.includes("Windows NT") ? window.devicePixelRatio : 1;
        const at: [number, number] | null = d.type === "leave" ? null : [d.position.x / px, d.position.y / px];
        this.onDrag(d.type, at, d.type === "drop" ? d.paths : []);
      })
      .catch(() => {});
    try {
      [this.info, this.settings] = await Promise.all([api.appInfo(), api.getSettings()]);
    } catch (e) {
      this.say(errText(e));
    }
    this.fitStage();
    // the window is there before a slow card has been read
    requestAnimationFrame((t) => this.frame(t));
    this.refreshAccount();
    await this.refreshCards(true);
    window.setInterval(() => this.refreshCards(false), 3000);
  }

  /** the largest interface size this window has room for (percent) */
  private room(): number {
    return 100 * Math.min(window.innerWidth / 640, window.innerHeight / 480);
  }

  /** the interface size it shows now: the chosen one, or what there is room for */
  private shown(): number {
    const want = this.settings?.uiScale ?? 100;
    return want > 0 ? Math.min(want, this.room()) : this.room();
  }

  /**
   * The stage at the chosen interface size, centred; shrunk when the
   * window is smaller than that. "Fit window" fills the window.
   */
  private fitStage() {
    const stage = document.getElementById("stage")!;
    const s = this.shown() / 100;
    const x = Math.round((window.innerWidth - 640 * s) / 2), y = Math.round((window.innerHeight - 480 * s) / 2);
    stage.style.transform = `translate(${x}px, ${y}px) scale(${s})`;
    // the 3D view fills the window around the stage, in whole console
    // pixels, so the carousel runs on past the stage's edges
    const px = 2 * s;
    const ox = Math.ceil(x / px), oy = Math.ceil(y / px);
    // (the 0.01: 2.5 may come out as 2.5000000001)
    const dpr = window.devicePixelRatio;
    this.r.resize(ox, oy, Math.max(1, Math.ceil(px * dpr - 0.01)));
    const lo = this.r.gl.canvas as HTMLCanvasElement;
    // it starts at a whole pixel of the screen, or all of it is blurred
    lo.style.left = `${Math.round((x - ox * px) * dpr) / dpr}px`;
    lo.style.top = `${Math.round((y - oy * px) * dpr) / dpr}px`;
    lo.style.width = `${this.r.w * px}px`;
    lo.style.height = `${this.r.h * px}px`;
    this.dirty = true;
  }

  /** a screen with another scaling: the window's size may stay the same in the page's pixels */
  private watchScaling() {
    const now = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
    const changed = () => {
      this.fitStage();
      this.watchScaling();
    };
    now.addEventListener("change", changed, { once: true });
  }

  /** the window's edges, in the stage's coordinates */
  private view(): { left: number; top: number; right: number; bottom: number } {
    const r = this.stage.getBoundingClientRect();
    const k = 640 / r.width;
    return { left: -r.left * k, top: -r.top * k, right: (window.innerWidth - r.left) * k, bottom: (window.innerHeight - r.top) * k };
  }

  /** how far the carousels reach: past the stage when the window is wider */
  private reach(step: number): number {
    return 1.75 + this.r.ox / step;
  }

  /** how far items slide in and out: off the whole window */
  private slide(): number {
    return 200 + this.r.oy;
  }

  /**
   * Ctrl +, Ctrl -, Ctrl 0 and Ctrl + wheel: the interface size, the next one
   * from what the window shows now.
   */
  private async zoom(d: number) {
    if (!this.settings || this.zooming) return;
    const had = this.settings.uiScale, was = this.shown();
    const sizes = UI_SCALES.filter((v) => v > 0);
    // after the largest comes "fit window", as in Settings
    const next = d === 0 ? 100 : d > 0 ? (sizes.find((v) => v > was + 0.5) ?? 0) : (sizes.filter((v) => v < was - 0.5).pop() ?? 100);
    this.zooming = true;
    this.toast = "";
    await this.setUiScale(next);
    this.zooming = false;
    if (this.toast) return; // it could not be saved: that is the message
    if (d > 0 && this.shown() < was + 0.5) {
      if (next !== had) this.setUiScale(had);
      this.say("As big as this window allows", 1800);
    } else this.say(`Interface size ${Math.round(this.shown())}%`, 1200);
  }

  /**
   * Save a change of the settings that is shown already. Of several quick ones
   * the last answer counts: the others are from before the next click.
   */
  private async save(patch: Partial<Settings>) {
    const turn = ++this.changes;
    const saved = await api.setSettings(patch);
    if (turn === this.changes) this.settings = saved;
  }

  private async setUiScale(v: number) {
    if (!this.settings) return;
    this.settings.uiScale = v;
    this.fitStage();
    const turn = ++this.sized;
    try {
      await Promise.all([this.save({ uiScale: v }), this.growWindow(v, turn)]);
    } catch (e) {
      this.say(errText(e));
    }
    this.fitStage();
  }

  /**
   * A larger window for a larger interface, as far as the screen goes: only
   * when the user chose one, and not while the window is maximised. It stays
   * where it is unless a part of it would leave the screen.
   */
  private async growWindow(percent: number, turn: number) {
    if (percent <= this.room()) return;
    try {
      const w = getCurrentWindow();
      const [on, maximized, full, inner, outer, at] = await Promise.all([
        currentMonitor(),
        w.isMaximized(),
        w.isFullscreen(),
        w.innerSize(),
        w.outerSize(),
        w.outerPosition(),
      ]);
      if (!on || maximized || full || turn !== this.sized) return;
      // all in the screen's pixels: the room without the taskbar, less the window's frame
      const area = on.workArea;
      const dpr = inner.width / window.innerWidth;
      const roomW = area.size.width - (outer.width - inner.width), roomH = area.size.height - (outer.height - inner.height);
      const s = Math.min(percent / 100, roomW / dpr / 640, roomH / dpr / 480) * dpr;
      const width = Math.max(inner.width, Math.min(roomW, Math.ceil(640 * s)));
      const height = Math.max(inner.height, Math.min(roomH, Math.ceil(480 * s)));
      if (width === inner.width && height === inner.height) return;
      const resized = new Promise((r) => window.addEventListener("resize", r, { once: true }));
      await w.setSize(new PhysicalSize(width, height));
      const x = Math.max(area.position.x, Math.min(at.x, area.position.x + roomW - width));
      const y = Math.max(area.position.y, Math.min(at.y, area.position.y + roomH - height));
      if (x !== at.x || y !== at.y) await w.setPosition(new PhysicalPosition(x, y));
      // the page hears of it a little later (or never, where the system places the windows)
      await Promise.race([resized, new Promise((r) => window.setTimeout(r, 1000))]);
    } catch {
      /* the window stays as it is, and the interface as large as fits */
    }
  }

  /** a message at the bottom, for as long as it takes to read */
  private say(t: string, ms = Math.max(2600, 1500 + 70 * t.length)) {
    this.toast = t;
    this.toastUntil = performance.now() + ms;
    this.dirty = true;
  }

  // ------------------------------------------------------------ the data

  /** says what is going on for as long as it takes */
  private async during<T>(what: string, done: Promise<T>): Promise<T> {
    this.say(what, 600_000);
    try {
      return await done;
    } finally {
      if (this.toast === what) this.toast = "";
      this.dirty = true;
    }
  }

  private async refreshCards(first: boolean) {
    let cards: Card[];
    try {
      // a slow card reader: one look at a time, and what it finds is for all who wait
      cards = await (this.listing ??= api.listCards());
    } catch {
      return;
    } finally {
      this.listing = null;
      this.looked = true;
      this.dirty ||= first;
    }
    const changed = JSON.stringify(cards.map((c) => c.path)) !== JSON.stringify(this.cards.map((c) => c.path));
    // the same row stays selected: this card, or "Choose a folder…" after the last one
    const at = cards.findIndex((c) => c.path === this.cards[this.cardSel]?.path);
    const choose = this.page === "card" && this.cardSel >= this.cards.length;
    this.cardSel = at >= 0 ? at : choose ? cards.length : Math.min(this.cardSel, cards.length);
    this.cards = cards;
    this.beside = this.beside.filter((p) => cards.some((c) => c.path === p));
    if (changed) this.dirty = true;
    if (this.card && this.card.card.x7 && !cards.some((c) => c.path === this.card!.card.path)) {
      if (this.job) return; // the scrape will report the trouble
      this.closeCard();
      this.say("The SD card was removed");
    }
    if (!this.card && !this.loading) {
      const last = this.settings?.lastCard;
      const pick = cards.find((c) => c.path === last) ?? cards[0];
      if (pick) await this.openCard(pick.path, false);
      // (a drive letter that was the card may be another drive by now)
      else if (first && last && !this.settings?.lastCardX7) await this.openCard(last, true);
      return;
    }
    // a folder of the computer was in use, and now the card is there: that
    // is what the user wants to scrape
    const came = cards.find((c) => !this.beside.includes(c.path));
    if (came && this.card && !this.card.card.x7 && this.idle()) {
      await this.openCard(came.path, true);
      if (this.card.card.path === came.path) this.say(`${came.label} found: using it now`, 5000);
    }
  }

  /** RESCAN without a card: it is looked for all the time, but a click wants an answer */
  private async lookAgain() {
    await this.during(LOOKING, this.refreshCards(false));
    // (a card that is there but cannot be read has said so itself)
    if (!this.card && !this.cards.length && !this.loading) this.say("Still no X7 Game card");
  }

  /** nothing goes on that a card read anew would disturb */
  private idle(): boolean {
    return !this.job && !this.panel && !this.loading && !this.dialog;
  }

  /** the card in use as it is now: games may have been copied to it meanwhile */
  private async readAgain(quiet: boolean) {
    if (!this.card || this.job) return;
    // (RESCAN reads it once more: games may have been copied while it was being read)
    if (this.loading && (quiet || this.reading !== this.card.card.path)) return;
    await this.openCard(this.card.card.path, quiet);
    await this.reloadGames();
  }

  /** the window is in front again, maybe after a visit to the file manager */
  private cameBack() {
    if (this.idle() && !this.opening && performance.now() - this.readAt > 2000) this.readAgain(true);
  }

  private closeCard() {
    this.card = null;
    this.opening = "";
    this.systems = [];
    this.allGames = this.games = [];
    this.gamesFolder = "";
    this.labels.clear();
    this.lastStatus.clear();
    this.similar.clear();
    this.remembered.clear();
    this.g = "home";
    // what is not about the card's games stays, a scrape's message too
    if (!["signin", "sources", "message"].includes(this.panel?.kind ?? "")) this.panel = null;
    this.dirty = true;
  }

  /**
   * Open a card, or read the open one again: that goes on in the background,
   * the window stays usable. quiet: say nothing about it, not even an error.
   */
  private async openCard(path: string, quiet: boolean) {
    const turn = ++this.opened;
    this.loading = true;
    this.reading = path;
    this.dirty = true;
    try {
      const reading = api.openCard(path);
      // (the Games page without a card says so itself)
      const view = await (quiet || (!this.card && this.page === "games") ? reading : this.during(READING, reading));
      if (turn !== this.opened) return;
      const same = this.card?.card.path === view.card.path;
      const at = this.sys()?.folder;
      this.card = view;
      this.systems = view.systems;
      if (!same) {
        this.beside = this.cards.map((c) => c.path);
        this.labels.clear();
        this.lastStatus.clear();
        this.similar.clear();
        this.remembered.clear();
        this.selSys = 0;
        this.scroll = this.scrollTarget = 0;
        this.g = "home";
        this.allGames = this.games = [];
        this.gamesFolder = "";
        this.opening = "";
      } else {
        // the same system stays in the middle
        const i = this.systems.findIndex((s) => s.folder === at);
        const sel = i >= 0 ? i : Math.min(this.selSys, Math.max(0, this.systems.length - 1));
        if (sel !== this.selSys) this.selSys = this.scroll = this.scrollTarget = sel;
      }
      if (this.settings) this.settings.lastCard = view.card.path;
    } catch (e) {
      const open = path === this.card?.card.path;
      const known = open || this.cards.some((c) => c.path === path);
      // the folder in use is gone: its games would only look as if they were
      // there (one of the cards is looked after by refreshCards)
      if (open && turn === this.opened && !this.job && !this.cards.some((c) => c.path === path)) {
        const gone = this.card!.card.x7 ? "The SD card was removed" : "The folder with your games is not there any more";
        this.closeCard();
        this.say(gone, 5000);
      } else if (!quiet && known) this.say(errText(e));
      // a folder the user chose: this stays until it is read
      else if (!quiet)
        this.waiting = { kind: "message", title: "Cannot use that folder", lines: [sentence(errText(e)), "Choose the X7DATA drive: the one with the roms folder in it."], accent: 0 };
    } finally {
      if (turn === this.opened) {
        this.loading = false;
        this.readAt = performance.now();
      }
      this.dirty = true;
    }
  }

  private async refreshAccount() {
    if (!this.info?.hasDevKey) return;
    try {
      this.account = await api.account();
      this.accountErr = "";
    } catch (e) {
      this.account = null;
      this.accountErr = errText(e);
    }
    this.dirty = true;
  }

  private sys(): SystemView | undefined {
    return this.systems[this.selSys];
  }

  private async openSystem() {
    const s = this.sys();
    if (!s || !this.card || this.opening === s.folder) return;
    const path = this.card.card.path;
    this.opening = s.folder;
    this.openingAt = performance.now();
    // a slow card: say so
    window.setTimeout(() => (this.dirty = true), OPENING_MS);
    try {
      const games = await api.listGames(path, s.folder);
      // the user went on to something else meanwhile
      if (this.opening !== s.folder || this.card?.card.path !== path || this.g !== "home") return;
      this.allGames = this.games = games;
      this.show = "all";
      this.gamesFolder = s.folder;
      const rem = this.remembered.get(s.folder);
      this.selGame = Math.max(0, games.findIndex((g) => g.key === rem));
      this.gscroll = this.gscrollTarget = this.selGame;
      this.followFrom(games[this.selGame]?.key);
      if (games.length) {
        this.g = "toGame";
        this.transT = 0;
        this.floatA = 0;
      } else {
        this.say(`There are no games in ${s.name} any more`);
        this.readAgain(true);
      }
    } catch (e) {
      this.say(errText(e));
      this.readAgain(true);
    } finally {
      if (this.opening === s.folder) this.opening = "";
      this.dirty = true;
    }
  }

  private async reloadGames() {
    if (!this.card || !this.gamesFolder) return;
    const path = this.card.card.path;
    const folder = this.gamesFolder;
    try {
      const games = await api.listGames(path, folder);
      // another system or card was opened meanwhile
      if (this.gamesFolder !== folder || this.card?.card.path !== path) return;
      const s = this.systems.find((s) => s.folder === folder);
      if (s) [s.games, s.labels] = [games.length, games.filter((g) => g.hasLabel || g.ownPicture).length];
      const key = this.games[this.selGame]?.key;
      // what the page shows stays, also when it has its sticker now
      const there = new Set(this.games.map((g) => g.key));
      this.allGames = games;
      this.games = games.filter((g) => there.has(g.key) || this.shows(this.show, g));
      if (!this.games.length) {
        this.show = "all";
        this.games = games;
      }
      const i = this.games.findIndex((g) => g.key === key);
      const sel = i >= 0 ? i : Math.max(0, Math.min(this.selGame, this.games.length - 1));
      if (sel !== this.selGame) this.selGame = this.gscroll = this.gscrollTarget = sel;
      if (!games.length && (this.g === "game" || this.g === "toGame")) this.g = "home";
    } catch {
      /* the card went away: the poll handles it */
    }
    this.dirty = true;
  }

  private shows(show: Show, g: Game): boolean {
    if (show === "none") return !g.hasLabel && !g.ownPicture;
    return show === "all" || this.similar.has(`${this.gamesFolder}/${g.key}`);
  }

  /** all games, or only some of them (the options' last rows) */
  private showGames(show: Show) {
    const key = this.games[this.selGame]?.key;
    this.show = show;
    this.games = this.allGames.filter((g) => this.shows(show, g));
    this.selGame = this.gscroll = this.gscrollTarget = Math.max(0, this.games.findIndex((g) => g.key === key));
    this.floatA = 0;
    this.dirty = true;
  }

  // ------------------------------------------------------------ scraping

  private async scrape(what: ScrapeRequest) {
    if (!this.card) return;
    if (this.job) {
      const key = what.keys?.[0];
      if (key && what.gameId) this.later({ folder: what.folders[0], key, name: this.allGames.find((g) => g.key === key)?.name ?? key, what });
      else this.say("A scrape is running already");
      return;
    }
    if (this.loading && this.reading !== this.card.card.path) {
      // another card was being opened: the scrape is about the one on the screen
      this.opened++;
      this.loading = false;
      this.say(`Still using ${this.card.card.label}`);
    }
    // its events can come before the answer to the call
    const job: Job = { total: 0, done: 0, name: "", folder: what.folders[0] ?? "" };
    this.job = job;
    this.asked = what;
    this.dirty = true;
    try {
      await api.startScrape(this.card.card.path, what);
      // STOP was pressed before there was anything to stop
      if (job.stopping) api.cancelScrape().catch(() => {});
    } catch (e) {
      if (this.job === job) this.job = null;
      this.panel = { kind: "message", title: "Cannot scrape", lines: [errText(e)], accent: 0 };
    }
    this.dirty = true;
  }

  private stopScrape() {
    if (!this.job || this.job.stopping) return;
    this.job.stopping = true;
    this.dirty = true;
    api.cancelScrape().catch(() => {});
  }

  private followFrom(key = "") {
    this.follow = true;
    this.shownKey = key;
  }

  private onStarted(total: number) {
    if (!this.job) this.job = { total, done: 0, name: "", folder: "" };
    this.job.total = total;
    this.followFrom(this.games[this.selGame]?.key);
    this.dirty = true;
  }

  /** ScreenScraper can be asked for this system's games, so the match can be chosen by hand */
  private byHand(folder: string): boolean {
    return !!this.info?.hasDevKey && !!this.settings?.sources.includes("ss") && this.info.systems.find((s) => s.folder === folder)?.ss !== false;
  }

  private onProgress(p: Progress) {
    if (!this.job) this.job = { total: p.total, done: 0, name: "", folder: p.folder };
    this.job.total = p.total;
    this.job.done = p.done;
    this.job.name = p.name;
    this.job.folder = p.folder;
    this.job.status = undefined;
    // (a computer that slept: that was not the game)
    const now = performance.now();
    const took = (this.job.took ??= []);
    if (this.job.doneAt) took.push(Math.min(30_000, now - this.job.doneAt));
    if (took.length > 50) took.shift();
    this.job.doneAt = now;
    const id = `${p.folder}/${p.key}`;
    const from = `Sticker from ${p.source ?? "ScreenScraper"}`;
    const status: Record<Progress["status"], string> = {
      sticker: p.similar ? `${from}, matched by a similar name. Wrong game? Press X.` : from,
      nopicture: "No picture found. Press X to use your own",
      notfound: `Not found. Press X to ${this.byHand(p.folder) ? "choose it by hand" : "use your own picture"}`,
      own: "The cart is its own picture",
      details: "Names and details added",
      kept: p.message ?? "It kept its sticker",
      error: p.message ?? "Error",
    };
    this.lastStatus.set(id, this.picks.some((o) => o.folder === p.folder && o.key === p.key) ? LATER : status[p.status]);
    const sys = this.systems.find((s) => s.folder === p.folder);
    if (p.isNew && sys) sys.labels++;
    // (a game can come twice: a source that did not answer is asked once more)
    if (p.status === "sticker") {
      for (const games of [this.similar, (this.job.similar ??= new Set())]) {
        if (p.similar) games.add(id);
        else games.delete(id);
      }
    }
    if (p.folder === this.gamesFolder) {
      const g = this.allGames.find((g) => g.key === p.key);
      if (g) {
        const i = this.games.indexOf(g);
        // a match picked by hand is that game, whatever the list called it
        const named = this.asked?.gameId || this.settings?.replaceNames || g.name === g.fileNameTitle;
        // picked by hand, and no source has its picture: the old one is still on the cartridge
        if (p.status === "nopicture" && this.asked?.gameId && g.hasLabel) this.lastStatus.set(id, OLD_STICKER);
        if (p.status === "sticker") g.hasLabel = true;
        if (named && ["sticker", "nopicture", "own", "details"].includes(p.status)) g.name = p.name;
        // the user went to another game: it stays there, unless that is the
        // one the scrape has just done
        const at = this.games[this.selGame]?.key;
        if (at !== this.shownKey) this.follow = at === this.doneKey;
        if (this.follow && i >= 0 && this.g === "game" && !this.panel && now - this.lastInput > 3000 && this.job.total > 1) {
          this.selGame = i;
          this.gscrollTarget = i;
        }
        this.shownKey = this.games[this.selGame]?.key ?? "";
        this.doneKey = p.key;
      }
    }
    if (p.status === "sticker") this.labels.put(p.folder, p.key, p.label);
    this.dirty = true;
  }

  /**
   * The line of a scrape that goes on: the numbers first, then what there is
   * room for. It starts at the left, so that they stand still while the names
   * change.
   */
  private jobLine(j: Job): string {
    const sep = "  ·  ";
    const left = timeLeft(j);
    let line = `${left || j.lasting ? "" : "Scraping "}${num(j.done)}/${num(j.total)}`;
    const add = (t: string) => {
      if (t && U.textWidth(15, line + sep + t) <= 410) line += sep + t;
    };
    if (left) add(`${j.lasting ? "" : "about "}${left} left`);
    if (j.lasting) add(j.lasting);
    // several systems: which one it is at ("Super Nintendo / Super Famicom" is too long)
    if (this.asked?.folders.length !== 1) add((this.systems.find((s) => s.folder === j.folder)?.name ?? "").split(/ \/ | \(/)[0]);
    // the game takes the rest, cut off where it ends
    if (j.name && U.textWidth(15, line + sep) <= 340) line += sep + j.name;
    return line;
  }

  private onFinished(f: Finished) {
    if (this.toast === this.noticed) this.toast = "";
    if (this.pickDone) return this.pickDone(f);
    const what = this.asked;
    const message = this.report(f, what, this.job);
    this.job = null;
    this.asked = null;
    // (START offers it now, not only when the card has been read again)
    if (this.card && what && f.left && f.next && !what.missingOnly && !what.keys && !what.detailsOnly) {
      const others = this.card.goOn.filter((p) => p.folders.join() !== what.folders.join());
      this.card.goOn = [{ folders: what.folders, from: f.next, left: f.left }, ...others];
    }
    // one game changed only the system that is open: to read the whole card
    // again would take a slow one some seconds
    const folder = what?.keys && what.folders[0];
    const one = !!folder && folder === this.gamesFolder && !f.noDetails && !this.systems.find((s) => s.folder === folder)?.noDetails;
    if (this.picks.length) this.doPicks(message);
    else this.finish(message, one);
  }

  /** a scrape, and what was picked while it ran, are over. one: it was about one game of the open system */
  private finish(message: Message, one = false) {
    this.waiting = message;
    if (this.panel) this.say(message.title); // the message comes after that panel
    // the card's counts and the names from the new gamelist.xml
    if (one) this.reloadGames();
    else if (this.card) this.openCard(this.card.card.path, true).then(() => this.reloadGames());
    this.refreshAccount();
    // the lists of pictures may be on this computer now
    api
      .appInfo()
      .then((i) => (this.info = i))
      .catch(() => {});
    this.dirty = true;
  }

  /**
   * The scrape that runs may be about this game too, and would write over
   * it: what was picked is done after it.
   */
  private later(p: Pick) {
    this.picks = this.picks.filter((o) => o.folder !== p.folder || o.key !== p.key).concat(p);
    this.lastStatus.set(`${p.folder}/${p.key}`, LATER);
    this.say(LATER, 4000);
  }

  /** what was picked while a scrape ran, one after the other; its message tells of them too */
  private async doPicks(message: Message) {
    let done = 0;
    const said: string[] = [];
    if (this.toast === LATER) this.toast = "";
    for (let p = this.picks.shift(); p; p = this.picks.shift()) {
      const job: Job = (this.job = { total: 0, done: 0, name: p.name, folder: p.folder, pick: p.name });
      this.dirty = true;
      const id = `${p.folder}/${p.key}`;
      this.lastStatus.delete(id);
      let why = "";
      try {
        why = p.own ? await this.ownSticker(p.folder, p.own.g, p.own.file) : await this.ownMatch(p.what!, id);
      } catch (e) {
        why = errText(e);
      }
      if (!why) done++;
      else if (!job.stopping) {
        this.lastStatus.set(id, why);
        said.push(`Your pick for ${p.name}: ${why}`);
      }
      if (job.stopping) {
        // STOP is for the others too
        const left = this.picks.length + (why ? 1 : 0);
        for (const o of this.picks) this.lastStatus.delete(`${o.folder}/${o.key}`);
        if (left) said.push(`${num(left)} of your picks not done`);
        this.picks = [];
      }
    }
    this.job = null;
    this.asked = null;
    if (done) said.unshift(said.length ? `${num(done)} of your picks done` : done === 1 ? "Your pick is done, too" : `Your ${num(done)} picks are done, too`);
    if (said.length > 4) said.splice(3, said.length, `and ${num(said.length - 3)} more of them not done`);
    message.lines.splice(message.accent, 0, ...said);
    while (rowsOf(message.lines) > 16) message.lines.pop();
    this.finish(message);
  }

  /** a match picked while a scrape ran; "" or why it has no sticker */
  private async ownMatch(what: ScrapeRequest, id: string): Promise<string> {
    this.asked = what;
    try {
      const end = new Promise<Finished>((r) => (this.pickDone = r));
      for (let i = 0; ; i++) {
        try {
          await api.startScrape(this.card!.card.path, what);
          break;
        } catch (e) {
          // the last scrape lets go a moment after it said that it is over
          if (i === 5) throw e;
          await new Promise((r) => window.setTimeout(r, 200));
        }
      }
      if (this.job?.stopping) api.cancelScrape().catch(() => {});
      const f = await end;
      return f.found ? "" : (f.message ?? this.lastStatus.get(id) ?? "nothing was found");
    } finally {
      this.pickDone = null;
    }
  }

  /** a scrape's message: what it did, what it left, and what to do next */
  private report(f: Finished, what: ScrapeRequest | null, job: Job | null): Message {
    // (what the hints below call it)
    const start = this.keys ? "SPACE" : "START";
    const lines: string[] = [];
    let accent = 0;
    if (f.message) {
      lines.push(f.message);
      accent = 1;
    }
    if (f.found) {
      const by = f.bySource.length > 1 ? ` (${f.bySource.map(([n, c]) => `${n} ${num(c)}`).join(", ")})` : f.bySource.length ? ` from ${f.bySource[0][0]}` : "";
      lines.push(`${num(f.found)} sticker${f.found === 1 ? "" : "s"} made${by}`);
    }
    const similar = job?.similar?.size ?? 0;
    if (similar && !what?.keys) lines.push(`${num(similar)} matched by a similar name: ${similar === 1 ? "it" : "some"} may be the wrong game`);
    const details = `Names and details added for ${num(f.details)} game${f.details === 1 ? "" : "s"}`;
    if (f.details) lines.push(details);
    if (f.cheats) lines.push(`Cheat files added for ${num(f.cheats)} game${f.cheats === 1 ? "" : "s"}`);
    if (f.kept) lines.push(`${num(f.kept)} kept ${f.kept === 1 ? "its sticker" : "their stickers"}: a source did not answer`);
    if (f.noPicture && what?.gameId && this.lastStatus.get(`${what.folders[0]}/${what.keys?.[0]}`) === OLD_STICKER)
      lines.push(`No source has a picture of ${job?.name}. The sticker you see is still the old one: X can remove it.`);
    else if (f.noPicture) lines.push(`${num(f.noPicture)} found without a picture`);
    const own = `${num(f.own)} PICO-8 cart${f.own === 1 ? " is its" : "s are their"} own picture: no sticker needed`;
    if (f.own) lines.push(own);
    if (f.notFound) lines.push(`${num(f.notFound)} not found ${what?.detailsOnly ? "on ScreenScraper" : "in the picture sources"}`);
    // a card that is locked or full is one reason for all of them
    let errors = f.errors;
    let why = "";
    for (const [text, n] of f.reasons.slice(0, 2)) {
      lines.push((why = `${num(n)} could not be scraped: ${text}`));
      errors -= n;
    }
    const others = `${num(errors)} ${f.reasons.length ? "more " : ""}could not be scraped (see the game for why)`;
    if (errors > 0) lines.push(others);
    const skipped = `${num(f.skipped)} skipped: ${f.skipped === 1 ? "it has" : "they have"} a sticker already`;
    if (f.skipped) lines.push(skipped);
    if (f.noDetails) lines.push(`${num(f.noDetails)} ${f.noDetails === 1 ? "is" : "are"} without names and details${f.noted ? `: ${start} can get them later` : ""}`);
    if (f.left) {
      const names = f.leftSystems;
      const where = names.length > 4 ? `${names.slice(0, 3).join(", ")} and ${names.length - 3} more systems` : names.join(", ");
      lines.push(`${num(f.left)} not reached: ${where}`);
      if (what?.missingOnly) lines.push("Scrape the missing stickers again to go on from there.");
      else if (what?.detailsOnly) lines.push(`${start} can get the rest later.`);
      // (the ones that are left have stickers too, so only START's panel can go on with them)
      else if (what && !what.keys && f.next) lines.push(`${start} offers to go on where it stopped.`);
    }
    // a system or the whole card, to its end: what to do next
    const next: string[] = [];
    if (what && !what.keys && !what.detailsOnly && !f.left) {
      const show = [f.noPicture + f.notFound && "the games without a sticker", similar && "those matched by a similar name"].filter(Boolean);
      if (show.length) next.push(`${f.noPicture + f.notFound ? "For the others" : "To check"}: in a system, X can show only ${show.join(", or ")}.`);
      if (f.found && this.card?.card.x7) next.push(`Now eject ${this.card.card.label} and put the card back in the console.`);
    }
    // the panel has room for 16 lines: for the problems before what comes next,
    // and for the first of them before the numbers that matter least
    while (next.length && rowsOf([...lines, ...f.warnings, ...next]) > 16) next.shift();
    const first = rowsOf(f.warnings.slice(0, 1)) + (f.warnings.length > 1 ? 1 : 0);
    for (const l of [own, skipped, others, details, f.reasons.length > 1 ? why : ""]) {
      if (first && rowsOf(lines) + first > 16 && lines.includes(l)) lines.splice(lines.indexOf(l), 1);
    }
    for (const [i, w] of f.warnings.entries()) {
      const more = f.warnings.length - i;
      if (rowsOf([...lines, w]) + (more > 1 ? 1 : 0) > 16) {
        lines.push(`and ${more} more problem${more === 1 ? "" : "s"}`);
        break;
      }
      lines.push(w);
    }
    lines.push(...next);
    if (!lines.length) lines.push("Nothing changed");
    const title = f.cancelled || f.left ? "Scraping stopped" : f.total === 0 && !f.cheats ? "Nothing to scrape" : "Scraping finished";
    return { kind: "message", title, lines, accent };
  }

  // ------------------------------------------------------------ the buttons

  /** the button at a point of the window */
  private buttonAt(x: number, y: number): HTMLElement | null {
    const at = (y: number) => {
      // a cut-off text takes the mouse only to say all of it: not from a button under it
      const el = document.elementsFromPoint(x, y).find((e) => !e.matches(".t:not([data-act])"));
      return (el?.closest("[data-act]") as HTMLElement | null) ?? null;
    };
    // the rows of a list stand a little apart: between two of them it is the nearer one
    const gap = (2 * this.stage.getBoundingClientRect().width) / 640;
    return at(y) ?? [at(y - gap), at(y + gap)].find((e) => /^(row|val):/.test(e?.dataset.act ?? "")) ?? null;
  }

  /** a click on a button, by what it does (data-act) */
  private click(act: string) {
    const [kind, a, b] = act.split(":");
    this.lastInput = performance.now();
    switch (kind) {
      case "btn":
        this.press(a as Btn, "mouse");
        break;
      case "tab":
        this.setPage(a as Page);
        break;
      case "slot":
        // the centre: open a system; a game's options (scraping costs
        // requests, so not on a click)
        if (a === "0") this.press(this.g === "game" ? "X" : "A", "mouse");
        // the others: go there, however many steps away it is
        for (let n = Math.abs(Number(a)); n > 0; n--) this.press(Number(a) < 0 ? "LEFT" : "RIGHT", "mouse");
        break;
      case "arrow":
        this.press(Number(a) < 0 ? "LEFT" : "RIGHT", "mouse");
        break;
      case "sys":
        if (this.g === "home" && !this.panel) this.goSystem(Number(a));
        break;
      case "row":
        this.clickRow(Number(a));
        break;
      case "val":
        this.setSel = Number(a);
        this.changeSetting(Number(b));
        break;
      case "field":
        if (this.panel?.kind === "signin" && !this.panel.busy) this.panel.focus = this.panel.field = Number(a);
        if (this.panel?.kind === "search") this.panel.focus = "field";
        this.syncTyping();
        this.dirty = true;
        break;
      case "backdrop":
        this.closePanel();
        break;
      case "toast":
        this.toast = "";
        this.dirty = true;
        break;
      case "search":
        if (this.panel?.kind === "search") {
          this.panel.focus = "field";
          this.press("A", "mouse");
        }
        break;
    }
  }

  /** a click beside a panel closes it, like B */
  private closePanel() {
    const p = this.panel;
    if (!p || p.kind === "search" || this.fresh()) return;
    this.panel = null;
    this.syncTyping();
    this.dirty = true;
  }

  /**
   * A message comes up by itself, maybe under a click that was meant for
   * something else: for a moment nothing closes it.
   */
  private fresh(): boolean {
    // (a new one is not on the screen before the next frame: see renderUI)
    return this.panel?.kind === "message" && (this.panel !== this.typingFor || performance.now() - this.messageAt < 700);
  }

  /** stage coordinates of a mouse event */
  private stageXY(e: MouseEvent): [number, number] {
    const r = this.stage.getBoundingClientRect();
    return [((e.clientX - r.left) * 640) / r.width, ((e.clientY - r.top) * 480) / r.height];
  }

  private mouseMove(e: MouseEvent) {
    // Chromium repeats a mousemove when the page changes under a still
    // pointer (or the window moves): only a real move counts
    if (e.screenX === this.lastXY[0] && e.screenY === this.lastXY[1]) return;
    this.lastXY = [e.screenX, e.screenY];
    // a hand on the mouse: nothing moves away under it (see onProgress)
    this.lastInput = performance.now();
    if (!this.mouse) {
      this.mouse = true;
      this.keys = false;
      this.dirty = true;
    }
    // released where the page did not hear of it
    if (!(e.buttons & 1)) this.scrubbing = false;
    if (this.scrubbing) {
      this.scrubTo(this.stageXY(e));
      return;
    }
    if (this.still(e)) return;
    this.again = null;
    if (e.buttons & 1) return; // marking a field's text, across the rows
    const [kind, a] = (this.buttonAt(e.clientX, e.clientY)?.dataset.act ?? "").split(":");
    if (kind === "row" || kind === "val") this.hoverRow(Number(a));
  }

  /**
   * The mouse is where it clicked a setting (a hand never holds it quite
   * still). A click moves things: the '<' stands beside its value, whatever
   * its width, and the interface size moves the whole page. The next click
   * there means the same button, not the one that came under the pointer.
   */
  private still(e: MouseEvent): boolean {
    const a = this.again;
    return !!a && this.page === "settings" && !this.panel && Math.hypot(e.screenX - a.x, e.screenY - a.y) <= 4;
  }

  /**
   * A click is a press and a release on the same button. The browser has an
   * event for that, but it takes a button that was drawn anew in between for
   * another one, and drops the click: while a scrape runs, that is often.
   * Here a button is what it does, and where it was.
   */
  private mouseDown(e: MouseEvent) {
    // the text field keeps the keyboard, whatever is clicked
    if (this.input.typing && !(e.target instanceof HTMLInputElement)) e.preventDefault();
    if (e.button !== 0) return;
    this.lastInput = performance.now();
    this.down = null;
    const again = this.still(e) ? this.again : null;
    const el = this.buttonAt(e.clientX, e.clientY);
    const act = again?.act ?? el?.dataset.act ?? "";
    const place = this.place(act);
    // the second click of a double click does nothing when the first one
    // brought up something else there: a panel's row under a cartridge
    const now = this.lastInput;
    if (e.detail <= 1) this.first = { act, place, at: now };
    else if (act !== this.first.act || this.moved(this.first)) {
      if (e.detail === 2 || now - this.first.at < 500) return e.preventDefault();
      // clicked on and on: that means what is there now
      this.first = { act, place, at: now };
    }
    if (!act) return;
    if (act === "scrub" || act === "track") {
      e.preventDefault();
      const bar = this.panel?.kind === "search" ? this.hitBar(this.panel) : null;
      const y = this.stageXY(e)[1] - (bar?.y ?? 0);
      // (beside the thumb: its middle goes there)
      if (bar) this.grip = y >= 0 && y <= bar.h ? y : bar.h / 2;
      this.scrubbing = true;
      this.scrubTo(this.stageXY(e));
      return;
    }
    // a text field is in use from the press on: the text can be marked
    if (act.startsWith("field:")) return this.click(act);
    const box = el && !again ? el.getBoundingClientRect() : new DOMRect(e.clientX - 17, e.clientY - 15, 34, 30);
    this.down = { act, box, place };
  }

  /** what a button is about: A opens a system on one page, and scrapes a game on another */
  private place(act: string): unknown[] {
    // the header's buttons are the same everywhere
    if (/^(tab:|btn:[LR]$)/.test(act)) return [];
    const p = this.panel;
    const system = this.g === "game" || this.g === "toGame" ? this.gamesFolder : "";
    const row = act.startsWith("row:");
    const card = row && this.page === "card" && !p ? this.cards[Number(act.slice(4))] : this.card?.card;
    return [this.page, system, p, row && p?.kind === "search" ? p.hits : null, card?.path];
  }

  /** a page or a panel came or went since the button was pressed: it is another one now */
  private moved(d: { act: string; place: unknown[] }): boolean {
    const here = this.place(d.act);
    return d.place.some((v, i) => v !== here[i]);
  }

  private mouseUp(e: MouseEvent) {
    if (e.button !== 0) return;
    this.scrubbing = false;
    const d = this.down;
    this.down = null;
    if (!d || this.moved(d)) return;
    const { left, right, top, bottom } = d.box;
    // (what is beside a panel is under it too, and does not count there)
    const there = d.act !== "backdrop" && e.clientX >= left && e.clientX <= right && e.clientY >= top && e.clientY <= bottom;
    if (!there && this.buttonAt(e.clientX, e.clientY)?.dataset.act !== d.act) return;
    const setting = this.page === "settings" && !this.panel && /^(row|val):/.test(d.act);
    this.click(d.act);
    this.again = setting && !this.panel ? { act: d.act, x: e.screenX, y: e.screenY } : null;
  }

  /** the scrubber under the game page: jump through a long list; the bar beside the search's results */
  private scrubTo([x, y]: [number, number]) {
    const p = this.panel;
    if (p?.kind === "search") {
      if (p.hits.length <= this.hitRows()) return;
      const bar = this.hitBar(p);
      return this.showHits(p, Math.round(((y - this.grip - 148) / (bar.room - bar.h)) * (p.hits.length - this.hitRows())));
    }
    const s = this.scrub;
    const n = this.games.length;
    if (!s || n < 2 || this.g !== "game" || this.panel) return;
    const i = Math.round(clamp01((x - s.x0) / (s.x1 - s.x0)) * (n - 1));
    this.lastInput = performance.now();
    if (i !== this.selGame) {
      this.selGame = i;
      this.gscrollTarget = i;
      this.floatA = 0;
    }
    this.badge = letter(this.games[i]?.name ?? "");
    this.badgeUntil = performance.now() + 700;
    this.dirty = true;
  }

  /** a right click on a console (or its ring) or a cartridge: its options, as X */
  private rightClick(e: MouseEvent) {
    const act = this.buttonAt(e.clientX, e.clientY)?.dataset.act ?? "";
    if (this.panel || !/^(slot|sys):/.test(act)) return;
    if (act !== "slot:0") this.click(act);
    this.press("X", "mouse");
  }

  private goSystem(i: number) {
    if (i < 0 || i >= this.systems.length || i === this.selSys) return;
    this.selSys = i;
    this.scrollTarget = i;
    this.floatA = 0;
    this.opening = "";
    this.dirty = true;
  }

  /** the pointer on a row selects it, as the D-pad would */
  private hoverRow(i: number) {
    const p = this.panel;
    let changed = true;
    if (p?.kind === "options" || p?.kind === "scrape" || p?.kind === "remove" || p?.kind === "sources") {
      changed = p.sel !== i;
      p.sel = i;
    } else if (p?.kind === "signin") {
      changed = p.focus !== i + 2;
      p.focus = i + 2;
    } else if (p?.kind === "search") {
      // (not one of another name's results while the name is being typed: Enter is to search for it)
      if (p.text !== p.asked?.text) return;
      changed = p.sel !== i || p.focus !== "list";
      p.sel = i;
      p.focus = "list";
    } else if (p?.kind === "message") changed = false;
    else if (this.page === "card") {
      changed = this.cardSel !== i;
      this.cardSel = i;
    } else if (this.page === "settings") {
      changed = this.setSel !== i;
      this.setSel = i;
    } else changed = false;
    if (changed) this.dirty = true;
  }

  private clickRow(i: number) {
    const p = this.panel;
    if (p?.kind === "options" || p?.kind === "scrape" || p?.kind === "remove" || p?.kind === "sources") p.sel = i;
    else if (p?.kind === "signin") p.focus = i + 2;
    else if (p?.kind === "search") {
      p.sel = i;
      p.focus = "list";
    } else if (p?.kind === "message") {
      /* the one row: OK */
    } else if (this.page === "card") this.cardSel = i;
    else if (this.page === "settings") this.setSel = i;
    this.press("A", "mouse");
  }

  private setPage(p: Page) {
    if (p === this.page) {
      // the search lies over its page, under the same header
      if (this.panel?.kind === "search") this.panel = null;
      this.dirty = true;
      return;
    }
    if (this.panel?.kind !== "message") this.panel = null;
    this.page = p;
    if (p === "settings") this.refreshAccount();
    if (p === "card") this.refreshCards(false);
    this.dirty = true;
  }

  private press(b: Btn, src: Source) {
    this.lastInput = performance.now();
    this.dirty = true;
    if (src === "key" || src === "pad") {
      this.mouse = false;
      this.keys = src === "key";
      this.again = null;
    }
    if (src === "wheel") {
      // the wheel turns the carousels, and scrolls the search results;
      // never the settings' values
      if (this.panel?.kind === "search") return this.showHits(this.panel, this.panel.top + (b === "LEFT" ? -1 : 1));
      else if (this.page !== "games" || this.panel) return;
    }
    if (b === "L" || b === "R") {
      if (this.panel && this.panel.kind !== "message" && !(src === "mouse" && this.panel.kind === "search")) return;
      const i = PAGES.indexOf(this.page) + (b === "L" ? -1 : 1);
      if (i >= 0 && i < PAGES.length) this.setPage(PAGES[i]);
      return;
    }
    if (b === "Y" && this.job && !(this.panel && this.panel.kind !== "message")) return this.stopScrape();
    if (this.panel) return this.pressPanel(this.panel, b);
    if (this.page === "card") return this.pressCard(b);
    if (this.page === "settings") return this.pressSettings(b);
    this.pressGames(b);
  }

  private pressGames(b: Btn) {
    if (!this.card) {
      if (b === "A") this.chooseFolder();
      if (b === "Y") this.lookAgain();
      return;
    }
    if (this.g === "toGame" || this.g === "toHome") return;
    const n = this.systems.length;
    if (this.g === "home") {
      if (b === "Y") return void this.readAgain(false);
      if (!n) {
        if (b === "A") this.openRoms(this.card.card.path);
        return;
      }
      const move = (d: number) => this.goSystem(Math.max(0, Math.min(n - 1, this.selSys + d)));
      if (b === "LEFT") move(-1);
      else if (b === "RIGHT") move(1);
      else if (b === "L2") move(-5);
      else if (b === "R2") move(5);
      else if (b === "A") this.openSystem();
      else if (b === "X") this.openPanel({ kind: "options", home: true, sel: 0 });
      else if (b === "START") this.askScrape(true);
      return;
    }
    // the Game page
    const gn = this.games.length;
    const go = (t: number) => {
      t = Math.max(0, Math.min(gn - 1, t));
      if (t !== this.selGame) {
        this.selGame = t;
        this.gscrollTarget = t;
        this.floatA = 0;
      }
    };
    if (b === "LEFT") go(this.selGame - 1);
    else if (b === "RIGHT") go(this.selGame + 1);
    else if (b === "UP") go(this.selGame - 10);
    else if (b === "DOWN") go(this.selGame + 10);
    else if (b === "L2" || b === "R2") {
      const cur = letter(this.games[this.selGame]?.name ?? "");
      let t = this.selGame;
      if (b === "R2") {
        while (t < gn - 1 && letter(this.games[t].name) === cur) t++;
      } else {
        // the start of this group, or of the one before when at its start
        if (t > 0 && letter(this.games[t - 1].name) !== cur) t--;
        const grp = letter(this.games[t].name);
        while (t > 0 && letter(this.games[t - 1].name) === grp) t--;
      }
      go(t);
      this.badge = letter(this.games[t]?.name ?? "");
      this.badgeUntil = performance.now() + 700;
    } else if (b === "B") {
      const g = this.games[this.selGame];
      if (g) this.remembered.set(this.gamesFolder, g.key);
      this.g = "toHome";
      this.transT = 0;
      this.floatA = 0;
    } else if (b === "A") {
      const g = this.games[this.selGame];
      if (g) this.scrapeGame(g.key);
    } else if (b === "X") this.openPanel({ kind: "options", home: false, sel: 0 });
    else if (b === "Y") this.readAgain(false);
    else if (b === "START") this.askScrape(false);
  }

  private openPanel(p: Panel) {
    // a system that was being opened stays closed
    this.opening = "";
    this.panel = p;
  }

  /** START: which games to scrape */
  private askScrape(home: boolean) {
    if (this.job) this.say("A scrape is running already");
    else this.openPanel({ kind: "scrape", home, sel: 0 });
  }

  private scrapeGame(key: string, gameId?: string) {
    this.scrape({ folders: [this.gamesFolder], missingOnly: false, keys: [key], gameId });
  }

  /** START's panel: its rows, with the number of games each is about */
  private scrapeRows(home: boolean): { label: string; games: number; what: ScrapeRequest }[] {
    const folders = home ? [] : [this.gamesFolder];
    const sum = (n: (s: SystemView) => number) => this.systems.reduce((a, s) => a + n(s), 0);
    const games = home ? sum((s) => s.games) : this.allGames.length;
    const missing = home ? sum((s) => Math.max(0, s.games - s.labels)) : this.allGames.filter((g) => this.shows("none", g)).length;
    const rows: ReturnType<App["scrapeRows"]> = [
      { label: "Only the missing stickers", games: missing, what: { folders, missingOnly: true } },
      { label: "Every game again", games, what: { folders, missingOnly: false } },
    ];
    // "Every game again" was stopped: about the same thing, and the last time about another
    const places = this.card?.goOn ?? [];
    const here = places.find((p) => p.folders.join() === folders.join());
    const other = places.find((p) => p !== here);
    const goOn = (label: string, p: Place) => rows.push({ label, games: p.left, what: { folders: p.folders, missingOnly: false, from: p.from } });
    if (here) goOn("Go on where it stopped", here);
    if (other) goOn(`Go on with ${other.folders.length ? this.sysName(other.folders[0]) : "the whole card"}`, other);
    const details = home ? sum((s) => s.noDetails) : (this.systems.find((s) => s.folder === this.gamesFolder)?.noDetails ?? 0);
    if (details && this.info?.hasDevKey && this.settings?.sources.includes("ss"))
      rows.push({ label: "Names and details that are missing", games: details, what: { folders, missingOnly: false, detailsOnly: true } });
    return rows;
  }

  private sysName(folder: string): string {
    return this.systems.find((s) => s.folder === folder)?.name ?? folder;
  }

  private optionRows(home: boolean): string[] {
    if (home) return ["Scrape the missing stickers", "Scrape every game again"];
    // as they were when the panel was opened: a scrape changes the game meanwhile
    const p = this.panel?.kind === "options" ? this.panel : null;
    if (p?.rows) return p.rows;
    const g = this.games[this.selGame];
    const rows = ["Scrape this game", "Choose the match by hand"];
    if (g?.picked) rows.push("Forget the match you picked");
    rows.push("Use your own picture…");
    if (g?.hasLabel) rows.push("Remove the sticker");
    for (const [show, label] of SHOW) {
      const n = this.allGames.filter((x) => this.shows(show, x)).length;
      if (show !== this.show && n) rows.push(`${label} (${num(n)})`);
    }
    if (p) p.rows = rows;
    return rows;
  }

  /** the sticker of the game the options are about. Null: there is none; undefined: not read yet */
  private sticker(home: boolean): Flat | null | undefined {
    const g = this.games[this.selGame];
    if (home || !g || !(g.hasLabel || g.ownPicture)) return null;
    return this.labels.flat(this.gamesFolder, g.key);
  }

  private pressPanel(p: Panel, b: Btn) {
    switch (p.kind) {
      case "message":
        if ((b === "A" || b === "B") && !this.fresh()) this.panel = null;
        return;
      case "scrape": {
        const rows = (p.rows ??= this.scrapeRows(p.home));
        if (b === "UP") p.sel = Math.max(0, p.sel - 1);
        else if (b === "DOWN") p.sel = Math.min(rows.length - 1, p.sel + 1);
        else if (b === "B") this.panel = null;
        else if (b === "A" || b === "START") {
          this.panel = null;
          this.scrape(rows[p.sel].what);
        }
        return;
      }
      case "sources": {
        const n = this.info?.sources.length ?? 0;
        if (b === "UP") p.sel = Math.max(0, p.sel - 1);
        else if (b === "DOWN") p.sel = Math.min(n - 1, p.sel + 1);
        else if (b === "B") this.panel = null;
        else if (b === "A" || b === "LEFT" || b === "RIGHT") this.toggleSource(p.sel);
        return;
      }
      case "options": {
        const rows = this.optionRows(p.home);
        if (b === "UP") p.sel = Math.max(0, p.sel - 1);
        else if (b === "DOWN") p.sel = Math.min(rows.length - 1, p.sel + 1);
        else if (b === "B" || b === "X") this.panel = null;
        else if (b === "Y" && this.sticker(p.home)) this.panel = { kind: "sticker", back: p };
        else if (b === "A") {
          const s = this.sys();
          const g = this.games[this.selGame];
          this.panel = null;
          if (p.home && s) this.scrape({ folders: [s.folder], missingOnly: p.sel === 0 });
          else if (!p.home && g) {
            const row = rows[p.sel] ?? "";
            if (row === "Scrape this game") this.scrapeGame(g.key);
            else if (row === "Choose the match by hand") this.openSearch(g);
            else if (row === "Forget the match you picked") this.forgetMatch(g);
            else if (row === "Use your own picture…") this.chooseOwnPicture();
            else if (row === "Remove the sticker") this.panel = { kind: "remove", sel: 0 };
            else this.showGames(SHOW.find(([, label]) => row.startsWith(label))?.[0] ?? "all");
          }
        }
        return;
      }
      case "remove":
        if (b === "UP") p.sel = 0;
        else if (b === "DOWN") p.sel = 1;
        else if (b === "B") this.panel = null;
        else if (b === "A") {
          this.panel = null;
          if (p.sel === 1) this.removeSticker();
        }
        return;
      case "sticker":
        if (["A", "B", "X", "Y"].includes(b)) this.panel = p.back;
        return;
      case "signin":
        return this.pressSignin(p, b);
      case "search":
        return this.pressSearch(p, b);
    }
  }

  private async forgetMatch(g: Game) {
    if (!this.card) return;
    try {
      await api.forgetMatch(this.card.card.path, this.gamesFolder, g.key);
      g.picked = false;
      this.say("Forgotten: the next scrape looks for the game by itself", 4000);
    } catch (e) {
      this.say(errText(e));
    }
  }

  /** the file dialog: the user's own picture for the selected game */
  private async chooseOwnPicture() {
    const g = this.games[this.selGame];
    if (!g) return;
    this.dialog = true;
    const file = await api.pickImage().catch(() => null);
    this.dialog = false;
    if (file) await this.useOwnPicture(g, file);
  }

  /** the picture file as the sticker of game g (of the open system) */
  private async useOwnPicture(g: Game, file: string) {
    if (!this.card) return;
    const folder = this.gamesFolder;
    if (this.job) return this.later({ folder, key: g.key, name: g.name, own: { g, file } });
    try {
      await this.ownSticker(folder, g, file);
      this.say("Sticker made from your picture");
    } catch (e) {
      this.say(errText(e));
    }
    this.dirty = true;
  }

  private async ownSticker(folder: string, of: Game, file: string): Promise<string> {
    const key = of.key;
    const b64 = await api.setCustomLabel(this.card!.card.path, folder, of, file);
    const g = folder === this.gamesFolder ? this.allGames.find((x) => x.key === key) : undefined;
    if (g && !g.hasLabel && !g.ownPicture) {
      const s = this.systems.find((x) => x.folder === folder);
      if (s) s.labels++;
    }
    if (g) g.hasLabel = true;
    this.labels.put(folder, key, b64);
    this.lastStatus.set(`${folder}/${key}`, "Your own picture");
    this.similar.delete(`${folder}/${key}`);
    return "";
  }

  /**
   * A file dragged over the window (Tauri's drag and drop, with the file's
   * path): dropped on the cartridge in the middle of the Game page, it is
   * that game's sticker. `at`: the pointer in CSS pixels of the window.
   */
  private onDrag(type: "enter" | "over" | "drop" | "leave", at: [number, number] | null, paths: string[]) {
    // a hand at work: nothing moves away under it (see onProgress)
    this.lastInput = performance.now();
    const ok = this.page === "games" && this.g === "game" && !this.panel && !!this.games[this.selGame];
    let over = false;
    if (ok && at) {
      const r = this.stage.getBoundingClientRect();
      const x = ((at[0] - r.left) * 640) / r.width;
      const y = ((at[1] - r.top) * 480) / r.height;
      // the centre slot of the game carousel (gameSlot(0): 266 x 198 at 320, 247)
      over = Math.abs(x - 320) <= 133 && Math.abs(y - 247) <= 99;
    }
    if (type === "drop") {
      this.drag = null;
      const g = this.games[this.selGame];
      if (!ok || !g) this.say("Open a game first, then drop the picture on its cartridge");
      else if (!over) this.say("Drop the picture on the cartridge in the middle");
      else if (paths[0]) this.useOwnPicture(g, paths[0]);
    } else if (type === "leave") this.drag = null;
    else this.drag = { ok, over };
    this.dirty = true;
  }

  private async removeSticker() {
    const g = this.games[this.selGame];
    if (!g || !this.card) return;
    try {
      await api.removeLabel(this.card.card.path, this.gamesFolder, g);
      if (g.hasLabel && !g.ownPicture) {
        const s = this.systems.find((x) => x.folder === this.gamesFolder);
        if (s) s.labels = Math.max(0, s.labels - 1);
      }
      g.hasLabel = false;
      this.labels.forget(this.gamesFolder, g.key);
      this.lastStatus.delete(`${this.gamesFolder}/${g.key}`);
      this.similar.delete(`${this.gamesFolder}/${g.key}`);
      this.say("Sticker removed");
    } catch (e) {
      this.say(errText(e));
    }
  }

  // the Search page: picking the right game by hand
  private openSearch(g: Game) {
    this.panel = {
      kind: "search",
      folder: this.gamesFolder,
      key: g.key,
      title: g.name,
      text: g.fileNameTitle,
      hits: [],
      sel: 0,
      top: 0,
      focus: "field",
      busy: false,
      note: "",
    };
    this.syncTyping();
    this.runSearch();
  }

  private async runSearch() {
    const p = this.panel;
    if (p?.kind !== "search" || !p.text.trim() || (p.busy && p.asked?.text === p.text)) return;
    // the games of the search before would stand under the new name
    const asked = (p.asked = { text: p.text });
    p.busy = true;
    p.hits = [];
    p.sel = p.top = 0;
    p.focus = "field";
    p.note = "Searching…";
    this.dirty = true;
    let hits: SearchHit[] = [];
    let note = "";
    try {
      hits = await api.searchGames(p.folder, p.text);
      note = hits.length ? `${hits.length} game${hits.length === 1 ? "" : "s"}` : "No games found";
    } catch (e) {
      note = errText(e);
    }
    if (p.asked !== asked) return;
    p.hits = hits;
    p.note = note;
    p.busy = false;
    this.dirty = true;
  }

  /** how many results the page shows: one less over a scrape's progress */
  private hitRows(): number {
    return this.job ? 8 : 9;
  }

  /** the results from `top` on; the selected one stays on the page */
  private showHits(p: Search, top: number) {
    const n = this.hitRows();
    p.top = Math.max(0, Math.min(top, p.hits.length - n));
    p.sel = Math.max(p.top, Math.min(p.sel, p.top + n - 1));
    this.dirty = true;
  }

  /** the bar beside a long list of results: its height, and its thumb's place in it */
  private hitBar(p: Search): { room: number; y: number; h: number } {
    const n = this.hitRows();
    const room = n * 32 - 2;
    const h = Math.max(24, (room * n) / p.hits.length);
    return { room, y: 148 + (room - h) * clamp01(p.top / (p.hits.length - n)), h };
  }

  private pressSearch(p: Search, b: Btn) {
    if (p.focus === "field") {
      if (b === "A") this.runSearch();
      else if (b === "DOWN" && p.hits.length) p.focus = "list";
      else if (b === "B") this.panel = null;
    } else {
      if (b === "UP") {
        if (p.sel === 0) p.focus = "field";
        else p.sel--;
      } else if (b === "DOWN") p.sel = Math.min(p.hits.length - 1, p.sel + 1);
      else if (b === "B") p.focus = "field";
      else if (b === "A") {
        const hit = p.hits[p.sel];
        if (hit) {
          this.panel = null;
          this.scrape({ folders: [p.folder], missingOnly: false, keys: [p.key], gameId: hit.id, gameSystem: hit.systemId });
        }
      }
    }
    // the list moves just as far as it must (to its top for new results)
    p.top = Math.max(p.sel - this.hitRows() + 1, Math.min(p.top, p.sel));
    if (this.panel !== p) this.syncTyping();
  }

  private signinRows(): string[] {
    const rows = ["Sign in", "Create a free account"];
    if (this.settings?.signedIn) rows.push("Sign out");
    rows.push("Cancel");
    return rows;
  }

  private pressSignin(p: Extract<Panel, { kind: "signin" }>, b: Btn) {
    const rows = this.signinRows();
    const n = 2 + rows.length;
    // while it is busy it can be closed, no more
    if (p.busy && b === "A" && rows[p.focus - 2] !== "Cancel") return;
    if (b === "UP") p.focus = Math.max(0, p.focus - 1);
    else if (b === "DOWN") p.focus = Math.min(n - 1, p.focus + 1);
    else if (b === "B") this.panel = null;
    else if (b === "A") {
      if (p.focus === 0) p.focus = 1;
      else if (p.focus === 1) this.doSignin(p);
      else {
        const row = rows[p.focus - 2];
        if (row === "Sign in") this.doSignin(p);
        else if (row === "Create a free account") api.openUrl("https://www.screenscraper.fr/membreinscription.php").catch(() => {});
        else if (row === "Sign out") {
          api
            .signOut()
            .then((s) => {
              this.settings = s;
              this.panel = null;
              this.say("Signed out");
              this.refreshAccount();
            })
            .catch((e) => this.say(errText(e)));
        } else this.panel = null;
      }
    }
    if (p.focus < 2) p.field = p.focus;
    this.syncTyping();
  }

  private async doSignin(p: Extract<Panel, { kind: "signin" }>) {
    p.busy = true;
    p.error = "";
    this.dirty = true;
    const { user, pass } = p;
    try {
      const account = await api.signIn(user, pass);
      // (closed meanwhile: then it was not meant any more)
      if (this.panel !== p) return;
      this.settings = await api.keepAccount(user, pass);
      this.account = account;
      this.accountErr = "";
      this.panel = null;
      this.say(`Signed in as ${this.settings.ssUser}`);
    } catch (e) {
      p.error = errText(e);
      p.busy = false;
    }
    this.syncTyping();
    this.dirty = true;
  }

  /**
   * The keyboard types into a field: the search page's field whatever is
   * selected, the sign-in panel's last field even while the pointer rests
   * on a row.
   */
  private syncTyping() {
    const p = this.panel;
    const app = this;
    if (p?.kind === "search") {
      this.input.typing = {
        field: () => app.fields[0],
        edit: () => {
          p.focus = "field";
          app.dirty = true;
        },
        row: () => false, // a name has spaces, also while a result is selected
        next: () => {
          p.focus = p.focus === "field" && p.hits.length ? "list" : "field";
          app.dirty = true;
        },
      };
    } else if (p?.kind === "signin" && !p.busy) {
      this.input.typing = {
        field: () => app.fields[p.field],
        edit: () => {
          p.focus = p.field;
          app.dirty = true;
        },
        row: () => p.focus > 1 && !app.mouse,
        next: (back) => {
          p.focus = Math.max(0, Math.min(1 + app.signinRows().length, p.focus + (back ? -1 : 1)));
          if (p.focus < 2) p.field = p.focus;
          app.mouse = false;
          app.dirty = true;
        },
      };
    } else this.input.typing = null;
  }

  /** the text in field n is another one now */
  private typed(n: number) {
    const p = this.panel;
    const v = this.fields[n].value;
    if (p?.kind === "search") {
      p.text = v;
      p.focus = "field";
    } else if (p?.kind === "signin") {
      if (n === 0) p.user = v;
      else p.pass = v;
      p.focus = p.field = n;
    }
    this.dirty = true;
  }

  /** the browser's text fields over the boxes that field() drew, and the keyboard in the right one */
  private placeFields() {
    const typing = this.input.typing?.field();
    this.fields.forEach((f, n) => {
      const at = this.fieldAt[n];
      if (f !== typing) f.blur();
      f.hidden = !at;
      if (!at) return void (f.value = "");
      Object.assign(f.style, { left: `${at.x}px`, top: `${at.y}px`, width: `${at.w}px`, height: `${at.h}px`, fontSize: `${at.size}px` });
      f.maxLength = n ? 128 : this.panel?.kind === "search" ? 100 : 64;
      f.placeholder = at.placeholder;
      f.ariaLabel = at.placeholder || (n ? "Password" : "User name");
      f.readOnly = !typing;
      f.classList.toggle("off", !at.focus);
      if (f.value !== at.value) f.value = at.value;
      if (f !== typing || document.activeElement === f) return;
      // entered by a key, or with its panel: the first letter replaces the text
      f.focus({ preventScroll: true });
      f.select();
    });
  }

  private async chooseFolder() {
    if (this.dialog) return false; // the second click of a double click
    this.dialog = true;
    const pick = await api.pickFolder().catch(() => null);
    this.dialog = false;
    if (!pick) return false;
    if (this.job) {
      this.say("Wait for the scrape to finish");
      return false;
    }
    const before = this.card;
    await this.openCard(pick, false);
    return !!this.card && this.card !== before; // (a folder that is no card is refused)
  }

  /** the empty card's roms folder, in the file manager: once for a double click */
  private async openRoms(path: string) {
    const now = performance.now();
    if (now - this.romsAt < 1000) return;
    this.romsAt = now;
    try {
      await api.openRoms(path);
    } catch (e) {
      this.romsAt = -1e9;
      this.say(errText(e));
    }
  }

  private pressCard(b: Btn) {
    const n = this.cards.length + 1;
    if (b === "UP") this.cardSel = Math.max(0, this.cardSel - 1);
    else if (b === "DOWN") this.cardSel = Math.min(n - 1, this.cardSel + 1);
    else if (b === "Y") {
      if (this.card) {
        this.refreshCards(false);
        this.openCard(this.card.card.path, false);
      } else this.lookAgain();
    } else if (b === "A") {
      const c = this.cards[this.cardSel];
      if (c) {
        if (c.path === this.card?.card.path) {
          this.setPage("games");
          this.openCard(c.path, true);
        } else if (this.job) this.say("Wait for the scrape to finish");
        else
          this.openCard(c.path, false).then(() => {
            if (this.card?.card.path === c.path) this.toGames();
          });
      } else if (this.job) this.say("Wait for the scrape to finish");
      else this.chooseFolder().then((opened) => opened && this.toGames());
    }
  }

  /** a card has been read: to its games, unless the user went on to something else meanwhile */
  private toGames() {
    if (this.page === "card" && !this.panel) this.setPage("games");
  }

  /** the picture sources row: how many are on */
  private sourcesValue(): string {
    const s = this.settings;
    const all = this.info?.sources ?? [];
    if (!s) return "";
    const on = all.filter(([k]) => s.sources.includes(k));
    if (!on.length) return "None";
    if (on.length === all.length) return "All";
    return on.length === 1 ? on[0][1] : `${on.length} of ${all.length}`;
  }

  /** a picture source on or off (the sources panel) */
  private async toggleSource(i: number) {
    const s = this.settings;
    const id = this.info?.sources[i]?.[0];
    if (!s || !id) return;
    const sources = s.sources.includes(id) ? s.sources.filter((k) => k !== id) : [...s.sources, id];
    s.sources = sources;
    this.dirty = true;
    try {
      await this.save({ sources });
    } catch (e) {
      this.say(errText(e));
    }
    this.dirty = true;
  }

  private settingRows(): { label: string; value: string; cycle: boolean }[] {
    const s = this.settings;
    const info = this.info;
    if (!s || !info) return [];
    const pick = (list: [string, string][], v: string) => list.find(([k]) => k === v)?.[1] ?? v;
    // the engine's own number (scrape.rs run): the free sources take four
    const auto = s.sources.some((x) => x !== "ss") ? 4 : this.account && Math.min(8, this.account.maxThreads);
    return [
      { label: "ScreenScraper account", value: s.signedIn ? s.ssUser : "Sign in", cycle: false },
      { label: "Picture sources", value: this.sourcesValue(), cycle: false },
      { label: "Preferred region", value: pick(info.regions, s.region), cycle: true },
      { label: "Language of the details", value: pick(info.languages, s.language), cycle: true },
      { label: "Stickers", value: pick(STICKERS, s.sticker), cycle: true },
      { label: "Names the games already have", value: s.replaceNames ? "Replace" : "Keep", cycle: true },
      { label: "Descriptions and ratings", value: s.metadata ? "On" : "Off", cycle: true },
      { label: "Cheats", value: s.cheats ? "On" : "Off", cycle: true },
      { label: "Look inside files up to", value: s.hashLimitMb >= 1024 ? `${s.hashLimitMb / 1024} GB` : `${s.hashLimitMb} MB`, cycle: true },
      { label: "Games at the same time", value: s.threads ? String(s.threads) : `Auto${auto ? ` (${auto})` : ""}`, cycle: true },
      { label: "Interface size", value: s.uiScale ? `${s.uiScale}%` : "Fit window", cycle: true },
      { label: "Gamepad buttons", value: pick(PADS, s.gamepad), cycle: true },
    ];
  }

  private async changeSetting(d: number) {
    const s = this.settings;
    const info = this.info;
    if (!s || !info) return;
    if (this.setSel === 0) {
      const f = s.ssUser ? 1 : 0;
      this.panel = { kind: "signin", user: s.ssUser, pass: "", focus: f, field: f, error: "", busy: false };
      this.syncTyping();
      this.dirty = true;
      return;
    }
    if (this.setSel === 1) {
      this.panel = { kind: "sources", sel: 0 };
      this.dirty = true;
      return;
    }
    const step = <T>(list: T[], v: T): T => list[(list.indexOf(v) + d + list.length) % list.length];
    let patch: Partial<Settings> = {};
    switch (this.setSel) {
      case 2:
        patch = { region: step(info.regions.map((r) => r[0]), s.region) };
        break;
      case 3:
        patch = { language: step(info.languages.map((r) => r[0]), s.language) };
        break;
      case 4:
        patch = { sticker: step(STICKERS.map((r) => r[0]), s.sticker) };
        break;
      case 5:
        patch = { replaceNames: !s.replaceNames };
        break;
      case 6:
        patch = { metadata: !s.metadata };
        break;
      case 7:
        patch = { cheats: !s.cheats };
        break;
      case 8:
        patch = { hashLimitMb: step(HASH_LIMITS, HASH_LIMITS.includes(s.hashLimitMb) ? s.hashLimitMb : 128) };
        break;
      case 9:
        patch = { threads: step([0, 1, 2, 3, 4, 5, 6, 7, 8], Math.min(8, s.threads)) };
        break;
      case 10:
        return this.setUiScale(step(UI_SCALES, UI_SCALES.includes(s.uiScale) ? s.uiScale : 100));
      case 11:
        patch = { gamepad: step(PADS.map((r) => r[0]), s.gamepad) };
        break;
    }
    Object.assign(s, patch);
    this.dirty = true;
    try {
      await this.save(patch);
    } catch (e) {
      this.say(errText(e));
    }
    this.dirty = true;
  }

  private pressSettings(b: Btn) {
    const rows = this.settingRows();
    const n = rows.length;
    const cycle = rows[this.setSel]?.cycle ?? false;
    if (b === "UP") this.setSel = Math.max(0, this.setSel - 1);
    else if (b === "DOWN") this.setSel = Math.min(n - 1, this.setSel + 1);
    else if (b === "LEFT" && cycle) this.changeSetting(-1);
    else if (b === "RIGHT" && cycle) this.changeSetting(1);
    else if (b === "A") this.changeSetting(1);
  }

  // ------------------------------------------------------------ the frame

  private frame(now: number) {
    const dt = Math.min(0.1, (now - this.last) / 1000);
    this.last = now;
    this.input.poll(now);
    this.update(dt, now);
    this.draw3d();
    // a scrape's message: not over a panel that is in use, nor between a
    // press of the mouse and its release, nor under a file that is dragged
    if (this.waiting && !this.panel && !this.down && !this.scrubbing && !this.drag) {
      this.panel = this.waiting;
      this.waiting = null;
      this.dirty = true;
    }
    if (this.dirty) {
      this.dirty = false;
      this.renderUI(now);
    }
    requestAnimationFrame((t) => this.frame(t));
  }

  private update(dt: number, now: number) {
    this.floatT += dt;
    const k = 1 - Math.exp(-dt / 0.07);
    const ds = this.scrollTarget - this.scroll;
    this.scroll = Math.abs(ds) < 1e-3 ? this.scrollTarget : this.scroll + ds * k;
    const dg = this.gscrollTarget - this.gscroll;
    this.gscroll = Math.abs(dg) < 1e-3 ? this.gscrollTarget : this.gscroll + dg * k;
    const page = this.g === "game" || this.g === "toGame";
    const o = page ? this.selGame - this.gscroll : this.selSys - this.scroll;
    if ((this.g === "home" || this.g === "game") && Math.abs(o) < 0.05) this.floatA = Math.min(1, this.floatA + dt / 0.3);
    else this.floatA = 0;
    if (this.g === "toGame" || this.g === "toHome") {
      this.transT += dt;
      if (this.g === "toGame" && this.transT >= 0.75) {
        this.g = "game";
        this.dirty = true;
      } else if (this.g === "toHome" && this.transT >= 0.65) {
        this.g = "home";
        this.dirty = true;
      }
    }
    if (this.toast && now > this.toastUntil) {
      this.toast = "";
      this.dirty = true;
    }
    if (this.badge && now > this.badgeUntil) {
      this.badge = "";
      this.dirty = true;
    }
  }

  private homeCam(model: string): Cam | null {
    let c = this.homeCams.get(model);
    if (!c) {
      const m = systemModel(model);
      if (!m) return null;
      c = fit(35, 22, m.console.verts, 168, 101);
      this.homeCams.set(model, c);
    }
    return c;
  }

  private gameCam(model: string): Cam | null {
    let c = this.gameCams.get(model);
    if (!c) {
      const m = systemModel(model);
      if (!m) return null;
      c = fit(18, 8, m.media.verts, 133, 99);
      this.gameCams.set(model, c);
    }
    return c;
  }

  /** the floating of the centred item */
  private bob(it: Item, o: number) {
    if (STILL.matches || Math.abs(o) >= 0.05) return;
    const T = this.floatT, a = this.floatA, P = 2 * Math.PI;
    it.tilt = [3 * Math.sin((P * T) / 2.9) * a, 4 * Math.sin((P * T) / 4.3 + 1.7) * a, 2.5 * Math.sin((P * T) / 3.7 + 0.8) * a];
    it.y += 1.5 * Math.sin((P * T) / 2.9 + 0.4) * a;
  }

  private homeItems(yoff: (o: number) => number | null): Item[] {
    const out: Item[] = [];
    this.systems.forEach((s, i) => {
      const o = i - this.scroll;
      if (Math.abs(o) >= this.reach(170)) return;
      const dy = yoff(o);
      if (dy === null) return;
      const m = systemModel(s.model);
      const cam = this.homeCam(s.model);
      if (!m || !cam) return;
      const [x, y, scale] = homeSlot(o);
      const it: Item = { mesh: m.console, cam, x, y: y + dy, scale, tilt: [0, 0, 0], tex: null };
      if (this.g === "home") this.bob(it, o);
      out.push(it);
    });
    return out;
  }

  private gameItems(yoff: number): Item[] {
    const s = this.systems.find((x) => x.folder === this.gamesFolder);
    if (!s || !this.card) return [];
    const m = systemModel(s.model);
    const cam = this.gameCam(s.model);
    if (!m || !cam) return [];
    const near = this.games
      .map((g, i) => ({ g, i, o: i - this.gscroll }))
      .filter((e) => Math.abs(e.o) < this.reach(130))
      .sort((a, b) => Math.abs(a.o) - Math.abs(b.o));
    return near.map(({ g, o }) => {
      const [x, y, scale] = gameSlot(o);
      const tex = this.labels.get(this.card!.card.path, s.folder, g) ?? this.labels.fallback(m.media.aspect);
      const it: Item = { mesh: m.media, cam, x, y: y + yoff, scale, tilt: [0, 0, 0], tex };
      if (this.g === "game") this.bob(it, o);
      return it;
    });
  }

  private draw3d() {
    this.r.begin();
    if (this.page !== "games" || !this.card || this.panel?.kind === "search") return this.r.end();
    const t = this.transT;
    const D = this.slide();
    let items: Item[] = [];
    switch (this.g) {
      case "home":
        items = this.homeItems(() => 0);
        break;
      case "toGame":
        // the consoles slide down (centre first), then the cartridges
        // come down into their slots
        items = this.homeItems((o) => {
          const p = clamp01((t - 0.05 * Math.min(Math.abs(o), 1)) / 0.35);
          return p >= 1 ? null : D * easeIn(p);
        }).concat(this.gameItems(-D * (1 - easeOut(clamp01((t - 0.35) / 0.35)))));
        break;
      case "game":
        items = this.gameItems(0);
        break;
      case "toHome": {
        const up = -D * easeIn(clamp01(t / 0.3));
        items = (up <= -D ? [] : this.gameItems(up)).concat(
          this.homeItems((o) => {
            const p = clamp01((t - 0.3 - 0.05 * (1 - Math.min(Math.abs(o), 1))) / 0.35);
            return p <= 0 ? null : D * (1 - easeOut(p));
          }),
        );
        break;
      }
    }
    for (const it of items) this.r.draw(it);
    this.r.end();
  }

  // ------------------------------------------------------------ the UI

  private header(): string {
    let h = U.rr(10, 10, 30, 30, 10, U.C.trig, 'data-act="btn:L" title="Q"');
    h += `<div style="pointer-events:none">${U.textCenter(25, 13, 20, "accent", "L")}</div>`;
    let x = 50;
    PAGES.forEach((p, i) => {
      const name = PAGE_NAMES[p];
      h += U.text(x, 14, 20, p === this.page ? "accent" : "black", name, `data-act="tab:${p}"`);
      x += U.textWidth(20, name) + (i < PAGES.length - 1 ? U.textWidth(20, "  ") : 0);
    });
    x += 12;
    h += U.rr(x, 10, 30, 30, 10, U.C.trig, 'data-act="btn:R" title="E"');
    h += `<div style="pointer-events:none">${U.textCenter(x + 15, 13, 20, "accent", "R")}</div>`;
    // the card where the console shows the clock and the battery: its
    // name, and an SD card
    const label = this.card ? this.card.card.label : "No card";
    h += U.textRight(594, 16, 16, this.card ? "black" : "mgrey", label, 260);
    if (this.card && !this.card.card.x7) h += U.textRight(594, 36, 12, "mgrey", "A folder on this computer, not the SD card");
    h += `<div class="rr" style="left:606px;top:12px;width:20px;height:26px;background:${U.C.grey};border-radius:2px;clip-path:polygon(0 0,70% 0,100% 22%,100% 100%,0 100%)"></div>`;
    return h;
  }

  /**
   * The items of a carousel as buttons, all that the window shows: the one in
   * the middle is slot:0, the others are so many steps away.
   */
  private slots(step: number, sel: number, count: number, title = ""): string {
    const { left, right } = this.view();
    const reach = Math.ceil((right - left) / 2 / step);
    let h = "";
    for (let n = Math.max(-reach, -sel); n <= Math.min(reach, count - 1 - sel); n++) {
      const x0 = Math.max(left, 320 + (n - 0.5) * step), x1 = Math.min(right, 320 + (n + 0.5) * step);
      if (x1 > x0) h += `<div class="hit" data-act="slot:${n}" ${n ? "" : title} style="left:${x0}px;top:60px;width:${x1 - x0}px;height:290px"></div>`;
    }
    return h;
  }

  /**
   * text: what changes as a scrape goes on, under body with the buttons (they
   * are drawn anew only when they change themselves)
   */
  private gamesPage(now: number): { text?: string; body: string; hints: Hints } {
    let h = "";
    let text = "";
    if (!this.card) {
      if (this.loading || !this.looked) {
        h += U.textCenter(320, 220, 20, "black", this.loading ? READING : LOOKING);
        return { body: h, hints: [["A", "CHOOSE FOLDER"]] };
      }
      h += U.textCenter(320, 200, 20, "black", "No X7 Game card found");
      h += U.textCenter(320, 232, 15, "black", CONNECT);
      h += U.textCenter(320, 254, 15, "black", NEW_CARD);
      h += this.button(320, 294, "Choose the X7DATA drive…", "btn:A");
      return { body: h, hints: [["Y", "RESCAN"], ["A", "CHOOSE FOLDER"]] };
    }
    if (!this.systems.length) {
      h += U.textCenter(320, 160, 20, "black", "No games yet");
      let y = 192;
      for (const t of ["Copy your games into the folder of their console, for example snes or megadrive.", ...this.misplaced()]) {
        for (const l of U.wrap(15, 560, t)) {
          h += U.textCenter(320, y, 15, "black", l, 560);
          y += 22;
        }
        y += 6;
      }
      h += this.button(320, y + 12, "Open the roms folder", "btn:A");
      return { body: h, hints: [["Y", "RESCAN"], ["A", "OPEN FOLDER"]] };
    }
    const textvis = this.g === "home" || this.g === "game";
    const covered = !!this.panel;
    const { left, right } = this.view();
    if (this.g === "home" || this.g === "toHome") {
      const s = this.sys();
      if (s && textvis && !covered) {
        text += U.textCenter(320, 367, 20, "black", s.name);
        const games = s.games === 1 ? "1 Game" : `${num(s.games)} Games`;
        const slow = this.opening === s.folder && now - this.openingAt >= OPENING_MS;
        text += U.textCenter(320, 393, 15, "black", slow ? "Opening…" : `${games}  ·  ${num(s.labels)} with stickers`);
      }
      // one ring per system, the current one filled (a click goes there).
      // The row ends before the hints: on a card with many systems the
      // rings come closer together and smaller, down to dots
      const count = this.systems.length;
      let hints: Hints = [["START", "SCRAPE"], ["X", "OPTIONS"], ["A", "OPEN"]];
      const rescan: Hints = [["Y", "RESCAN"], ...hints];
      if (12 * (count - 1) <= 630 - U.hintsWidth(rescan) - 22 - 15) hints = rescan;
      const room = 630 - Math.max(U.hintsWidth(hints), U.hintsWidth(whileScraping(hints, false))) - 22 - 15;
      const step = count > 1 ? Math.min(12, room / (count - 1)) : 12;
      const r = Math.min(4.5, step * 0.375);
      this.systems.forEach((s, i) => {
        const cx = 15 + step * i;
        if (i === this.selSys) h += U.circle(cx, 465, Math.max(r, 3.5), U.C.black);
        else h += r >= 3 ? U.ring(cx, 465, r, 1, U.C.black) : U.circle(cx, 465, r, U.C.lgrey);
        h += `<div class="hit" data-act="sys:${i}" title="${U.esc(s.name)}" style="left:${cx - step / 2}px;top:453px;width:${step}px;height:24px"></div>`;
      });
      h += this.slots(340, this.selSys, count);
      if (this.mouse && textvis && !covered) {
        if (this.selSys > 0) h += U.arrow(left + 30, 220, -1, "arrow:-1");
        if (this.selSys < this.systems.length - 1) h += U.arrow(right - 30, 220, 1, "arrow:1");
      }
      return { text, body: h, hints: textvis ? hints : [] };
    }
    const g = this.games[this.selGame];
    const note = SHOW.find(([show]) => show === this.show)?.[2] ?? "";
    if (g && textvis && !covered) {
      text += U.textCenter(320, 367, 20, "black", g.name);
      const st = this.lastStatus.get(`${this.gamesFolder}/${g.key}`) ?? (g.hasLabel || g.ownPicture ? "" : "No sticker yet");
      if (st) text += U.textCenter(320, 393, 15, "mgrey", st);
      if (note) text += U.text(10, 435, 12, "mgrey", note);
      text += U.text(10, U.HINT_TOP, U.HINT_TEXT, "black", `${this.selGame + 1}/${this.games.length}`);
    }
    if (this.badge && now < this.badgeUntil) {
      text += U.rr(288, 208, 64, 64, 12, U.C.trig);
      text += U.textCenter(320, 228, 20, "accent", this.badge);
    }
    h += this.slots(261, this.selGame, this.games.length, 'title="Options"');
    const hints: Hints = [["START", "SCRAPE ALL"], ["X", "OPTIONS"], ["B", "BACK"], ["A", "SCRAPE"]];
    this.scrub = null;
    if (this.mouse && textvis && !covered) {
      if (this.selGame > 0) h += U.arrow(left + 30, 220, -1, "arrow:-1");
      if (this.selGame < this.games.length - 1) h += U.arrow(right - 30, 220, 1, "arrow:1");
      // a scrubber between the count and the hints
      const n = this.games.length;
      const x0 = 10 + U.textWidth(U.HINT_TEXT, `${n}/${n}`) + 18;
      const x1 = 630 - U.hintsWidth(this.job ? whileScraping(hints, false) : hints) - 22;
      if (n > 2 && x1 - x0 >= 60) {
        this.scrub = { x0, x1 };
        const hx = x0 + ((x1 - x0) * this.selGame) / (n - 1);
        text += U.rr(x0, 458, x1 - x0, 4, 2, U.C.grey);
        text += U.rr(x0, 458, hx - x0, 4, 2, U.C.trig);
        text += U.circle(hx, 460, 6, U.C.accent);
        h += `<div class="hit" data-act="scrub" title="Drag to go through the games" style="left:${x0 - 8}px;top:446px;width:${x1 - x0 + 16}px;height:28px"></div>`;
      }
    }
    return { text, body: h, hints: textvis ? hints : [] };
  }

  /** the games that are not in the carousel: in a folder that can't be read, or in no system's */
  private misplaced(): string[] {
    const { loose, unknown, unreadable } = this.card ?? { loose: 0, unknown: [], unreadable: [] };
    const out: string[] = [];
    if (unreadable.length) out.push(`The games of ${some(unreadable)} can't be read. The card may be damaged: have this computer check it for errors.`);
    if (loose)
      out.push(
        loose === 1
          ? "1 game lies in the roms folder itself: move it to the folder of its console."
          : `${num(loose)} games lie in the roms folder itself: move each to the folder of its console.`,
      );
    if (unknown.length) {
      const [s, its] = unknown.length === 1 ? ["", "its"] : ["s", "their"];
      out.push(`X7 Game does not know the folder${s} ${some(unknown.map((n) => `“${n}”`))}: move ${its} games to the right one, for example gb or psx.`);
    }
    return out;
  }

  /** a pill button for the mouse, in the frontend's colours */
  private button(cx: number, y: number, label: string, act: string): string {
    const w = U.textWidth(16, label) + 32;
    let h = U.rr(cx - w / 2, y, w, 32, 16, U.C.trig, `data-act="${act}"`);
    h += `<div style="pointer-events:none">${U.textCenter(cx, y + 7, 16, "accent", label)}</div>`;
    return h;
  }

  /** rows like the options panel's: the selected one in C_TRIG; size: of the text at the right */
  private rows(x: number, y: number, w: number, step: number, labels: string[], sel: number, right?: (i: number) => string, size: U.Size = 12): string {
    let h = "";
    labels.forEach((l, i) => {
      const ry = y + i * step;
      const on = i === sel;
      if (on) h += U.rr(x, ry, w, 30, x === 40 ? 8 : 10, U.C.trig);
      const r = right?.(i) ?? "";
      const room = w - 24 - (r ? U.textWidth(size, r) + 12 : 0);
      h += `<div class="hit" data-act="row:${i}" ${U.tip(16, room, l)} style="left:${x}px;top:${ry}px;width:${w}px;height:30px"></div>`;
      h += U.textFit(x + 12, ry + 7, 16, on ? "accent" : "black", room, l, 'style="pointer-events:none"');
      if (r) h += U.textRight(x + w - 12, ry + (size === 16 ? 7 : 9), size, on ? "accent" : "mgrey", r, 240);
    });
    return h;
  }

  private cardPage(): { body: string; hints: Hints } {
    let h = U.text(40, 62, 20, "black", "SD card");
    const labels = this.cards.map((c) => c.label).concat(["Choose a folder…"]);
    this.cardSel = Math.min(this.cardSel, labels.length - 1);
    h += this.rows(40, 100, 560, 34, labels, this.cardSel, (i) => {
      const c = this.cards[i];
      if (!c) return "";
      const inUse = this.card?.card.path === c.path ? "In use  ·  " : "";
      return `${inUse}${bytes(c.free)} free of ${bytes(c.total)}`;
    });
    let y = 100 + labels.length * 34 + 16;
    const para = (size: U.Size, colour: U.Colour, t: string) => {
      for (const l of U.wrap(size, 560, t)) {
        h += U.textFit(40, y, size, colour, 560, l);
        y += size === 12 ? 18 : 22;
      }
    };
    if (!this.cards.length) {
      para(15, "black", `No X7 Game card found. ${CONNECT}`);
      para(15, "black", NEW_CARD);
      y += 6;
    }
    if (this.card) {
      const games = this.systems.reduce((a, s) => a + s.games, 0);
      const stickers = this.systems.reduce((a, s) => a + s.labels, 0);
      const n = this.systems.length;
      const counts = `${n} system${n === 1 ? "" : "s"} with games, ${num(games)} game${games === 1 ? "" : "s"}, ${num(stickers)} with stickers`;
      para(15, "black", `Using ${this.card.card.label}: ${counts}.`);
      h += U.textFit(40, y, 12, "mgrey", 560, this.card.card.path, `title="${U.esc(this.card.card.path)}"`);
      y += 20;
      if (!this.card.card.x7) para(12, "mgrey", "A folder you chose: make sure it is the X7DATA drive of an X7 Game card.");
      for (const t of this.misplaced()) para(15, "black", t);
    }
    const sel = this.cards[this.cardSel];
    return { body: h, hints: [["Y", "RESCAN"], ["A", sel ? "USE" : "CHOOSE"]] };
  }

  private settingsPage(): { body: string; hints: Hints } {
    let h = U.text(40, 62, 20, "black", "Settings");
    const rows = this.settingRows();
    this.setSel = Math.min(this.setSel, Math.max(0, rows.length - 1));
    // the rows and the lines under them end above the scrape's progress
    const step = Math.min(28, Math.floor(286 / rows.length)), hgt = step - 1, ty = Math.round((hgt - 19) / 2);
    rows.forEach((r, i) => {
      const y = 90 + i * step;
      const on = i === this.setSel;
      if (on) h += U.rr(40, y, 560, hgt, 8, U.C.trig);
      h += `<div class="hit" data-act="row:${i}" style="left:40px;top:${y}px;width:560px;height:${hgt}px"></div>`;
      h += U.text(52, y + ty, 16, on ? "accent" : "black", r.label, 'style="pointer-events:none"');
      if (r.cycle) {
        // < value >, the arrows clickable
        const vw = Math.min(220, U.textWidth(16, r.value));
        // they are small: a click just beside one counts too
        const beside = (d: number, x: number) => `<div class="hit" data-act="val:${i}:${d}" style="left:${x}px;top:${y}px;width:34px;height:${hgt}px"></div>`;
        h += beside(-1, 548 - vw - U.textWidth(16, "<")) + beside(1, 578);
        const col = on ? "accent" : "black";
        h += U.text(576 - vw - 8 - U.textWidth(16, "<"), y + ty, 16, col, "<", `data-act="val:${i}:-1"`);
        h += U.textRight(576, y + ty, 16, col, r.value, 220).replace("<div ", `<div data-act="val:${i}:1" `);
        h += U.text(584, y + ty, 16, col, ">", `data-act="val:${i}:1"`);
      } else {
        h += `<div class="t s16 ${on ? "acc" : ""}" style="right:${640 - 594}px;top:${y + ty}px" data-act="row:${i}">${U.esc(r.value)}</div>`;
      }
    });
    const y = 90 + rows.length * step + 3;
    const s = this.settings;
    const row = rows[this.setSel];
    // what is wrong, whichever row is selected; else how the account stands
    let wrong = "", state = "";
    if (s && !s.sources.length) wrong = "Every picture source is off: turn one on to scrape.";
    else if (this.info && !this.info.hasDevKey) wrong = "This build has no ScreenScraper developer key: only the free sources are used.";
    else if (s && !s.sources.includes("ss")) wrong = "ScreenScraper is off: no names or details, only pictures from the free sources.";
    else if (s?.signedIn && this.accountErr) wrong = sentence(this.accountErr);
    else if (s?.signedIn && this.account) {
      const a = this.account;
      const quota = a.maxRequestsPerDay ? `${num(a.requestsToday)} of ${num(a.maxRequestsPerDay)} requests today` : `${num(a.requestsToday)} requests today`;
      state = `Signed in as ${s.ssUser}: ${quota}, ${a.maxThreads} at a time.`;
    } else if (s?.signedIn) state = `Signed in as ${s.ssUser}.`;
    else if (this.info?.hasDevKey) state = "Not signed in: ScreenScraper allows fewer requests without a free account.";
    // what the selected row is for
    let help = SETTING_HELP[row?.label] ?? "";
    if (row?.label === "Interface size" && s && s.uiScale > this.shown() + 0.5)
      help = `The window is too small for ${s.uiScale}%: it shows ${Math.round(this.shown())}%.`;
    // two lines; a long trouble takes both
    let lines: [U.Size, U.Colour, string][] = [[15, "black", help], [12, "mgrey", state]];
    if (wrong && U.textWidth(15, wrong) <= 560) lines = [[15, "accent", wrong], [12, "mgrey", help]];
    else if (wrong) lines = [...U.wrapTo(2, 12, 560, wrong).map((l): [U.Size, U.Colour, string] => [12, "accent", l]), [12, "mgrey", help]];
    lines.slice(0, 2).forEach(([size, colour, l], i) => (h += U.textFit(40, y + i * (lines[0][0] === 15 ? 20 : 15), size, colour, 560, l)));
    if (this.info) h += U.textFit(10, 457, 12, "mgrey", 500, `X7 Game Scraper ${this.info.version}  ·  Data: ScreenScraper.fr, libretro, LaunchBox, TheGamesDB`);
    const a = !row || row.cycle ? "CHANGE" : this.setSel === 1 ? "OPEN" : s?.signedIn ? "ACCOUNT" : "SIGN IN";
    return { body: h, hints: [["A", a]] };
  }

  /** a text field like the search page's: C_TRIG with a white inside */
  /** reserve: room kept free at the right end, for a button */
  private field(x: number, y: number, w: number, hgt: number, size: U.Size, value: string, focus: boolean, placeholder: string, act: string, reserve = 0): string {
    // (the text in it: placeFields)
    this.fieldAt[Number(act.split(":")[1])] = { x: x + 2, y: y + 2, w: w - 4 - reserve, h: hgt - 4, size, value, focus, placeholder };
    let h = U.rr(x, y, w, hgt, 10, U.C.trig, `data-act="${act}"`);
    h += U.rr(x + 2, y + 2, w - 4, hgt - 4, 8, U.C.white, `data-act="${act}"`);
    return h;
  }

  private panelHtml(p: Panel): { body: string; hints: Hints } | null {
    switch (p.kind) {
      case "options": {
        const s = this.sys();
        const g = this.games[this.selGame];
        const info: string[] = [];
        let title = "";
        if (p.home && s) {
          title = s.name;
          info.push(`${num(s.games)} game${s.games === 1 ? "" : "s"}, ${num(s.labels)} with stickers`);
          if (!s.listed) info.push("Not on the console: X7 Game has no emulator for it");
        } else if (g) {
          title = g.name;
          info.push(`System: ${this.systems.find((x) => x.folder === this.gamesFolder)?.name ?? this.gamesFolder}`);
          info.push(`File: ${g.rel}`);
          info.push(`Size: ${bytes(g.size)}`);
          info.push(`Sticker: ${g.hasLabel ? "yes" : g.ownPicture ? "the cart's own picture" : "none yet"}`);
        }
        // the game's sticker as it is, at the right. The 3D view, which goes
        // on under the panel, has it read
        if (p.pic === undefined) p.pic = this.sticker(p.home);
        const pic = p.pic;
        if (pic === undefined) this.dirty = true;
        const k = pic ? 128 / Math.max(pic.w, pic.h) : 0;
        const pw = pic ? Math.round(pic.w * k) : 0, ph = pic ? Math.round(pic.h * k) : 0;
        // the text beside it has less room, but may take two lines
        const maxw = pic ? 412 - pw : 420;
        const lines = (size: U.Size, t: string) => (pic ? U.wrapTo(2, size, maxw, t) : [t]);
        const head = lines(20, title), text = info.flatMap((l) => lines(15, l));
        const rows = this.optionRows(p.home);
        p.sel = Math.min(p.sel, rows.length - 1);
        const at = 24 + 24 * head.length;
        const list = Math.max(at + 22 * text.length, 16 + ph) + 10;
        // (above the scrape's progress; many rows are closer together)
        const step = Math.min(34, Math.floor((395 - list) / rows.length));
        const hgt = list + step * rows.length + 12;
        const T = Math.min(Math.round((480 - hgt) / 2), 415 - hgt);
        let h = U.panel(90, T, 460, hgt);
        head.forEach((l, i) => (h += U.textFit(110, T + 16 + i * 24, 20, "black", maxw, l)));
        text.forEach((l, i) => (h += U.textFit(110, T + at + i * 22, 15, "black", maxw, l)));
        if (pic) h += U.picture(534 - pw, T + 16, pw, ph, pic.url, 'data-act="btn:Y" title="Larger"');
        h += this.rows(100, T + list, 440, step, rows, p.sel);
        return { body: h, hints: [...(pic ? ([["Y", "LARGER"]] as Hints) : []), ["B", "CLOSE"], ["A", "SELECT"]] };
      }
      case "scrape": {
        const games = (n: number) => (n === 1 ? "1 game" : `${num(n)} games`);
        const list = (p.rows ??= this.scrapeRows(p.home));
        const all = list[1].games;
        const title = p.home ? "Scrape the whole card" : `Scrape ${this.sysName(this.gamesFolder)}`;
        const stickers = all - list[0].games;
        const info = ["Finds a picture for each game and puts it on its cartridge."];
        info.push(`${p.home ? `${this.systems.length} system${this.systems.length === 1 ? "" : "s"}, ` : ""}${games(all)}, ${num(stickers)} with stickers`);
        if (stickers) info.push(...U.wrap(15, 420, "“Every game again” also replaces the stickers you have, including pictures you chose yourself."));
        // the sources that look their pictures up on this computer
        const mb = (this.info?.downloads ?? []).reduce((a, [id, n]) => a + (this.settings?.sources.includes(id) ? n : 0), 0);
        if (mb) info.push(`The first time, about ${num(mb)} MB of picture lists are downloaded.`);
        p.sel = Math.min(p.sel, list.length - 1);
        const hgt = 70 + 22 * info.length + 34 * list.length;
        const T = Math.round((480 - hgt) / 2);
        let h = U.panel(90, T, 460, hgt);
        h += U.textFit(110, T + 16, 20, "black", 420, title);
        info.forEach((l, i) => (h += U.textFit(110, T + 48 + i * 22, 15, "black", 420, l)));
        h += this.rows(100, T + 48 + info.length * 22 + 10, 440, 34, list.map((r) => r.label), p.sel, (i) => (list[i].games ? games(list[i].games) : "None"));
        return { body: h, hints: [["B", "CLOSE"], ["A", "SCRAPE"]] };
      }
      case "remove": {
        const g = this.games[this.selGame];
        const hgt = 70 + 22 * 3 + 34 * 2;
        const T = Math.round((480 - hgt) / 2);
        let h = U.panel(90, T, 460, hgt);
        h += U.text(110, T + 16, 20, "black", "Remove this sticker?");
        h += U.textFit(110, T + 48, 15, "black", 420, `"${g?.name ?? ""}"`);
        h += U.textFit(110, T + 70, 15, "black", 420, "Its label file is removed from X7DATA.");
        h += U.textFit(110, T + 92, 15, "black", 420, "The game and its gamelist.xml entry stay.");
        h += this.rows(100, T + 124, 440, 34, ["Cancel", "Remove"], p.sel);
        return { body: h, hints: [["B", "CANCEL"], ["A", "SELECT"]] };
      }
      case "sticker": {
        const pic = this.sticker(false);
        if (pic === null) this.panel = p.back; // gone meanwhile
        if (!pic) return this.panelHtml(p.back);
        // as many times its size as there is room for
        const k = Math.max(1, Math.floor(Math.min(420 / pic.w, 256 / pic.h)));
        let h = U.panel(90, 76, 460, 328);
        h += U.textFit(110, 92, 20, "black", 420, this.games[this.selGame].name);
        h += U.picture(320 - (k * pic.w) / 2, 258 - (k * pic.h) / 2, k * pic.w, k * pic.h, pic.url);
        return { body: h, hints: [["B", "BACK"]] };
      }
      case "sources": {
        const s = this.settings;
        const list = this.info?.sources ?? [];
        const noKey = !this.info?.hasDevKey;
        const info = [
          "A sticker comes from the first of these that has a picture.",
          "LaunchBox and ScreenScraper have the cartridges' labels,",
          "the others box fronts. Names and details always come from",
          "ScreenScraper. LaunchBox and TheGamesDB download about",
          "110 and 40 MB once a month.",
        ];
        p.sel = Math.min(p.sel, list.length - 1);
        const hgt = 70 + 22 * info.length + 34 * list.length;
        const T = Math.round((480 - hgt) / 2);
        let h = U.panel(90, T, 460, hgt);
        h += U.text(110, T + 16, 20, "black", "Picture sources");
        info.forEach((l, i) => (h += U.textFit(110, T + 48 + i * 22, 15, "black", 420, l)));
        const state = (i: number) => {
          const id = list[i][0];
          const on = !!s?.sources.includes(id);
          return id === "ss" && noKey && on ? "On (no developer key)" : on ? "On" : "Off";
        };
        h += this.rows(100, T + 48 + info.length * 22 + 10, 440, 34, list.map(([, n]) => n), p.sel, state, 16);
        return { body: h, hints: [["B", "CLOSE"], ["A", "ON / OFF"]] };
      }
      case "message": {
        const lines: [string, boolean][] = [];
        p.lines.forEach((l, i) => U.wrapTo(4, 15, 420, l).forEach((w) => lines.push([w, i < p.accent])));
        lines.splice(16);
        const hgt = 70 + 22 * lines.length + 34;
        const T = Math.round((480 - hgt) / 2);
        let h = U.panel(90, T, 460, hgt);
        h += U.textFit(110, T + 16, 20, "black", 420, p.title);
        lines.forEach(([l, acc], i) => (h += U.textFit(110, T + 48 + i * 22, 15, acc ? "accent" : "black", 420, l)));
        h += this.rows(100, T + 48 + lines.length * 22 + 10, 440, 34, ["OK"], 0);
        return { body: h, hints: [["A", "OK"]] };
      }
      case "signin": {
        const rows = this.signinRows();
        const err = p.error ? U.wrap(15, 420, p.error).slice(0, 3) : [];
        const list = 48 + 30 + 24 + 44 + 24 + 44 + 22 * err.length + 4;
        // (above the scrape's progress, like the options)
        const step = Math.min(34, Math.floor((395 - list) / rows.length));
        const hgt = list + step * rows.length + 8;
        const T = Math.min(Math.round((480 - hgt) / 2), 415 - hgt);
        let h = U.panel(90, T, 460, hgt);
        h += U.text(110, T + 16, 20, "black", "ScreenScraper account");
        let y = T + 48;
        h += U.textFit(110, y, 15, "black", 420, p.busy ? "Signing in…" : "Your free account at screenscraper.fr: more requests a day.");
        y += 30;
        h += U.text(110, y, 15, "black", "User name");
        y += 24;
        h += this.field(100, y, 440, 34, 16, p.user, !p.busy && p.field === 0, "", "field:0");
        y += 44;
        h += U.text(110, y, 15, "black", "Password");
        y += 24;
        h += this.field(100, y, 440, 34, 16, p.pass, !p.busy && p.field === 1, "", "field:1");
        y += 44;
        for (const l of err) {
          h += U.textFit(110, y, 15, "accent", 420, l);
          y += 22;
        }
        h += this.rows(100, y + 4, 440, step, rows, p.focus - 2);
        return { body: h, hints: [["B", "CLOSE"], ["A", p.focus < 2 ? "NEXT" : "SELECT"]] };
      }
      case "search": {
        let h = "";
        // the count beside the title; anything else (searching, nothing
        // found, an error) under the field
        const count = p.hits.length ? p.note : "";
        const countW = count ? U.textWidth(12, count) + 12 : 0;
        h += U.textFit(40, 62, 20, "black", 560 - countW, `Find on ScreenScraper: ${p.title}`);
        if (count) h += U.textRight(600, 69, 12, "mgrey", count, 200);
        h += this.field(40, 96, 560, 40, 20, p.text, p.focus === "field", "Type a name", "field:0", 96);
        h += U.rr(510, 100, 86, 32, 16, U.C.trig, 'data-act="search" title="Enter"');
        h += `<div style="pointer-events:none">${U.textCenter(553, 107, 16, "accent", p.busy ? "…" : "Search")}</div>`;
        if (!p.hits.length && p.note) U.wrap(15, 560, p.note).slice(0, 4).forEach((l, i) => (h += U.textFit(40, 152 + i * 22, 15, "black", 560, l)));
        // the system only when it tells them apart
        const several = p.hits.some((hit) => hit.systemId !== p.hits[0].systemId);
        const n = this.hitRows();
        for (let i = p.top; i < p.hits.length && i < p.top + n; i++) {
          const hit = p.hits[i];
          const y = 148 + (i - p.top) * 32;
          const on = i === p.sel && p.focus === "list";
          if (on) h += U.rr(40, y, 560, 30, 8, U.C.trig);
          const right = [hit.year, several ? hit.system : ""].filter(Boolean).join("  ·  ");
          const maxw = 536 - (right ? U.textWidth(12, right) + 12 : 0);
          h += `<div class="hit" data-act="row:${i}" ${U.tip(16, maxw, hit.name)} style="left:40px;top:${y}px;width:560px;height:30px"></div>`;
          h += U.textFit(52, y + 7, 16, on ? "accent" : "black", maxw, hit.name || `#${hit.id}`, 'style="pointer-events:none"');
          if (right) h += U.textRight(588, y + 9, 12, on ? "accent" : "mgrey", right);
        }
        if (p.hits.length > n) {
          const bar = this.hitBar(p);
          h += U.rr(606, 148, 4, bar.room, 2, U.C.grey) + U.rr(606, bar.y, 4, bar.h, 2, U.C.accent);
          h += `<div class="hit" data-act="track" title="Drag to go through the games" style="left:600px;top:148px;width:16px;height:${bar.room}px"></div>`;
        }
        const hints: Hints = p.focus === "field" ? [["B", "BACK"], ["A", "SEARCH"]] : [["B", "TYPE"], ["A", "USE THIS GAME"]];
        return { body: h, hints };
      }
    }
  }

  private renderUI(now: number) {
    // the keyboard follows the panel, however it changed
    if (this.typingFor !== this.panel) {
      this.typingFor = this.panel;
      this.messageAt = performance.now();
      this.syncTyping();
    }
    this.fieldAt = [];
    let page: { text?: string; body: string; hints: Hints } = { body: "", hints: [] };
    if (this.panel?.kind !== "search")
      page = this.page === "games" ? this.gamesPage(now) : this.page === "card" ? this.cardPage() : this.settingsPage();
    let hints = this.job ? whileScraping(page.hints, !!this.job.stopping) : page.hints;
    let panel = "";
    if (this.panel) {
      const p = this.panelHtml(this.panel);
      if (p) {
        const { left, top, right, bottom } = this.view();
        if (this.panel.kind !== "search") panel += `<div class="backdrop" data-act="backdrop" style="left:${left}px;top:${top}px;width:${right - left}px;height:${bottom - top}px"></div>`;
        panel += p.body;
        hints = p.hints;
      }
    }
    // the scrape's progress, where the console shows its toasts
    let job = "";
    if (this.job) {
      const j = this.job;
      const label = j.stopping ? "Stopping…" : j.pick ? `Your pick for ${j.pick}` : j.status && !j.done ? j.status : j.total ? "" : "Getting ready to scrape…";
      job += U.rr(100, 419, 440, 30, 10, U.C.grey);
      job += label ? U.textCenter(320, 424, 15, "black", label, 410) : U.textFit(115, 424, 15, "black", 410, this.jobLine(j));
      if (j.total) job += `<div class="bar" style="left:110px;top:444px;width:${Math.round((420 * j.done) / j.total)}px"></div>`;
    }
    let drag = "";
    if (this.drag) {
      const m = !this.drag.ok
        ? "Open a game to drop a picture on its cartridge"
        : this.drag.over
          ? "Drop to make this picture the sticker"
          : "Drop the picture on the cartridge in the middle";
      // the drop target: the centre slot, outlined (solid while over it)
      if (this.drag.ok)
        drag += `<div style="position:absolute;left:187px;top:148px;width:266px;height:198px;border-radius:12px;border:3px ${this.drag.over ? "solid" : "dashed"} ${U.C.accent};box-sizing:border-box"></div>`;
      const w = Math.min(600, U.textWidth(15, m) + 24);
      drag += U.rr(320 - w / 2, 100, w, 30, 10, U.C.grey);
      drag += U.textCenter(320, 106, 15, "black", m, 576);
    }
    let toast = "";
    if (this.toast) {
      const lines = U.wrap(15, 560, this.toast);
      const w = Math.min(584, Math.max(...lines.map((l) => U.textWidth(15, l))) + 24);
      const hgt = 9 + 21 * lines.length;
      // where the scrape's progress is, or above it; on a page with a list, at the top
      const y = !this.job ? 449 - hgt : this.page === "games" && this.panel?.kind !== "search" ? 415 - hgt : 52;
      toast += U.rr(320 - w / 2, y, w, hgt, 10, U.C.grey, 'data-act="toast"');
      lines.forEach((l, i) => (toast += U.textCenter(320, y + 6 + i * 21, 15, "black", l, 560)));
    }
    this.layers.set("head", this.header());
    this.layers.set("text", page.text ?? "");
    this.layers.set("page", page.body);
    this.layers.set("panel", panel);
    this.layers.set("job", job);
    this.layers.set("drag", drag);
    this.layers.set("toast", toast);
    this.layers.set("hints", U.hints(hints, this.keys));
    this.placeFields();
  }
}
