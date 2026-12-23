// SPDX-License-Identifier: GPL-3.0-or-later
// X7 Game Scraper's window: the X7 Game frontend's Games page (the
// carousel of 3D consoles, then of the system's cartridges with their
// stickers) with scraping added, and the Card and Settings pages, all in
// the frontend's look and at its 640x480 coordinates (x7-frontend main.c).

import {
  api,
  errText,
  onScrape,
  type AppInfo,
  type Card,
  type CardView,
  type Finished,
  type Game,
  type GameId,
  type Progress,
  type ScrapeRequest,
  type SearchHit,
  type Settings,
  type SystemView,
  type UserInfo,
} from "./api";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { Input, type Btn, type Source } from "./input";
import { Labels } from "./labels";
import { systemModel } from "./models";
import { R3D, fit, type Cam, type Item } from "./r3d";
import * as U from "./ui";

type Page = "games" | "card" | "settings";
type GState = "home" | "toGame" | "game" | "toHome";

type Panel =
  | { kind: "options"; home: boolean; sel: number }
  // what START scrapes: the whole card (home), or the open system
  | { kind: "scrape"; home: boolean; sel: number }
  | { kind: "remove"; sel: number }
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
      focus: "field" | "list";
      busy: boolean;
      note: string;
    };

interface Job {
  total: number;
  done: number;
  name: string;
  folder: string;
  /** getting ready (the databases' downloads), until the first game */
  status?: string;
  /** STOP was pressed */
  stopping?: boolean;
}

/** the page's pieces, from the bottom up, and those that are only looked at */
const LAYERS = ["head", "text", "page", "panel", "job", "drag", "toast", "hints"] as const;
const LOOKS = ["text", "job", "drag", "toast"] as const;

const READING = "Reading the card…";

const PAGES: Page[] = ["games", "card", "settings"];
const PAGE_NAMES: Record<Page, string> = { games: "Games", card: "Card", settings: "Settings" };

const STICKERS: [Settings["sticker"], string][] = [
  ["label-box", "Label, then box front"],
  ["label", "Label only"],
  ["box-label", "Box front, then label"],
];
const HASH_LIMITS = [32, 64, 128, 256, 512, 1024, 4096];
/** the interface sizes (percent of 640x480; 0: fit the window) */
const UI_SCALES = [100, 125, 150, 175, 200, 0];

/** a system that takes longer than this to open says so */
const OPENING_MS = 250;

/** the button hints: [button, what it does] */
type Hints = [string, string][];

/** a page's hints while a scrape runs: Y stops it (once), START can't start another */
function whileScraping(hints: Hints, stopping: boolean): Hints {
  if (!hints.length) return hints; // between two pages
  const rest = hints.filter(([b]) => b !== "START" && b !== "Y");
  return stopping ? rest : [["Y", "STOP"], ...rest];
}

const clamp01 = (f: number) => Math.min(1, Math.max(0, f));
const easeIn = (f: number) => clamp01(f) ** 2;
const easeOut = (f: number) => 1 - (1 - clamp01(f)) ** 2;

function bytes(n: number): string {
  if (n >= 1e9) return `${(n / 1073741824).toFixed(1)} GB`;
  if (n >= 1048576) return `${(n / 1048576).toFixed(1)} MB`;
  return `${Math.ceil(n / 1024)} KB`;
}

const num = (n: number) => n.toLocaleString("en-US");

/** the letter group of a name, as the console's L2/R2 jumps use it */
function letter(name: string): string {
  const c = name.charAt(0).toUpperCase();
  return c >= "A" && c <= "Z" ? c : "#";
}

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
  private account: UserInfo | null = null;
  private accountErr = "";
  private cards: Card[] = [];
  private card: CardView | null = null;
  private systems: SystemView[] = [];
  private games: Game[] = [];
  private gamesFolder = "";
  private lastStatus = new Map<string, string>();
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
  /** a scrape's message, waiting for the open panel to be closed */
  private waiting: Panel | null = null;
  private messageAt = 0;
  private cardSel = 0;
  private setSel = 0;
  private toast = "";
  private toastUntil = 0;
  private badge = "";
  private badgeUntil = 0;
  private job: Job | null = null;
  /** what the scrape was asked for */
  private asked: ScrapeRequest | null = null;
  /** "Every game again", stopped before its end: where to go on */
  private goOn: { card: string; folders: string[]; from: GameId; left: number } | null = null;
  /** a file dragged over the window: may it be dropped, is it over the cartridge */
  private drag: { ok: boolean; over: boolean } | null = null;
  /** a card is being opened, and how many were: the last one asked for counts */
  private loading = false;
  private opened = 0;
  /** the cards are being looked for; they were, once */
  private listing = false;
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
  private scrubbing = false;
  /** the button the mouse was pressed on, where it was, and over what */
  private down: { act: string; box: DOMRect; place: unknown[] } | null = null;
  private typingFor: Panel | null = null;
  private zoomAt = 0;
  private gameCams = new Map<string, Cam>();

  constructor() {
    const canvas = document.getElementById("lo") as HTMLCanvasElement;
    this.layers = new U.Layers(document.getElementById("ui")!, LAYERS, LOOKS);
    this.r = new R3D(canvas);
    this.labels = new Labels(this.r);
    const stage = document.getElementById("stage")!;
    this.stage = stage;
    this.input = new Input((b, src) => this.press(b, src), stage);
    stage.addEventListener("mousemove", (e) => this.mouseMove(e));
    stage.addEventListener("mousedown", (e) => this.mouseDown(e));
    window.addEventListener("mouseup", (e) => this.mouseUp(e));
    window.addEventListener("blur", () => (this.down = null));
    stage.addEventListener("contextmenu", () => this.rightClick());
    window.addEventListener("resize", () => this.fitStage());
    window.addEventListener("keydown", (e) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      const d = e.key === "+" || e.key === "=" ? 1 : e.key === "-" || e.key === "_" ? -1 : e.key === "0" ? 0 : null;
      if (d === null) return;
      e.preventDefault();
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
        this.zoom(e.deltaY < 0 ? 1 : -1);
      },
      { passive: false, capture: true },
    );
    this.fitStage();
  }

  async start() {
    await onScrape({
      started: (t) => this.onStarted(t),
      status: (m) => {
        if (!this.job || this.job.status === m) return;
        this.job.status = m;
        this.dirty = true;
      },
      progress: (p) => this.onProgress(p),
      finished: (f) => this.onFinished(f),
    });
    // a picture dropped on the cartridge: its sticker (positions come in
    // physical pixels)
    getCurrentWebview()
      .onDragDropEvent((e) => {
        const d = e.payload;
        const at: [number, number] | null =
          d.type === "leave" ? null : [d.position.x / window.devicePixelRatio, d.position.y / window.devicePixelRatio];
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

  /**
   * The stage at the chosen interface size, centred; shrunk when the
   * window is smaller than that. "Fit window" fills the window.
   */
  private fitStage() {
    const stage = document.getElementById("stage")!;
    const fitS = Math.min(window.innerWidth / 640, window.innerHeight / 480);
    const want = this.settings?.uiScale ?? 100;
    const s = want > 0 ? Math.min(fitS, want / 100) : fitS;
    const x = Math.round((window.innerWidth - 640 * s) / 2), y = Math.round((window.innerHeight - 480 * s) / 2);
    stage.style.transform = `translate(${x}px, ${y}px) scale(${s})`;
    // the 3D view fills the window around the stage, in whole console
    // pixels, so the carousel runs on past the stage's edges
    const px = 2 * s;
    const ox = Math.ceil(x / px), oy = Math.ceil(y / px);
    this.r.resize(ox, oy);
    const lo = this.r.gl.canvas as HTMLCanvasElement;
    lo.style.left = `${x - ox * px}px`;
    lo.style.top = `${y - oy * px}px`;
    lo.style.width = `${this.r.w * px}px`;
    lo.style.height = `${this.r.h * px}px`;
  }

  /** how far the carousels reach: past the stage when the window is wider */
  private reach(step: number): number {
    return 1.75 + this.r.ox / step;
  }

  /** how far items slide in and out: off the whole window */
  private slide(): number {
    return 200 + this.r.oy;
  }

  /** Ctrl +, Ctrl -, Ctrl 0 and Ctrl + wheel: the interface size */
  private zoom(d: number) {
    const s = this.settings;
    if (!s) return;
    const sizes = UI_SCALES.filter((v) => v > 0);
    let next: number;
    if (d === 0) next = 100;
    else {
      // from "fit window", step from the size the window shows now
      const cur = s.uiScale || Math.round((100 * Math.min(window.innerWidth / 640, window.innerHeight / 480)) / 25) * 25;
      const i = sizes.findIndex((v) => v >= cur);
      const at = i < 0 ? sizes.length - 1 : i;
      next = sizes[Math.max(0, Math.min(sizes.length - 1, sizes[at] === cur ? at + d : d > 0 ? at : at - 1))];
    }
    if (next === s.uiScale) return;
    this.setUiScale(next);
    this.say(`Interface size ${next}%`, 1200);
  }

  private async setUiScale(v: number) {
    if (!this.settings) return;
    this.settings.uiScale = v;
    this.fitStage();
    this.dirty = true;
    try {
      this.settings = await api.setSettings({ uiScale: v });
    } catch (e) {
      this.say(errText(e));
    }
    this.fitStage();
  }

  private say(t: string, ms = 2600) {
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
    // a slow card reader: one look at a time
    if (this.listing) return;
    this.listing = true;
    let cards: Card[];
    try {
      cards = await api.listCards();
    } catch {
      return;
    } finally {
      this.listing = false;
      this.looked = true;
      this.dirty ||= first;
    }
    const changed = JSON.stringify(cards.map((c) => c.path)) !== JSON.stringify(this.cards.map((c) => c.path));
    this.cards = cards;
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
      else if (first && last) await this.openCard(last, true);
    }
  }

  private closeCard() {
    this.card = null;
    this.opening = "";
    this.systems = [];
    this.games = [];
    this.gamesFolder = "";
    this.labels.clear();
    this.g = "home";
    this.panel = this.panel?.kind === "signin" ? this.panel : null;
    this.dirty = true;
  }

  /**
   * Open a card, or read the open one again: that goes on in the background,
   * the window stays usable. quiet: say nothing about it, not even an error.
   */
  private async openCard(path: string, quiet: boolean) {
    const turn = ++this.opened;
    this.loading = true;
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
        this.labels.clear();
        this.selSys = 0;
        this.scroll = this.scrollTarget = 0;
        this.g = "home";
        this.games = [];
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
      if (!quiet) this.say(errText(e));
    } finally {
      if (turn === this.opened) this.loading = false;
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
      this.games = games;
      this.gamesFolder = s.folder;
      const rem = this.remembered.get(s.folder);
      this.selGame = Math.max(0, games.findIndex((g) => g.key === rem));
      this.gscroll = this.gscrollTarget = this.selGame;
      if (games.length) {
        this.g = "toGame";
        this.transT = 0;
        this.floatA = 0;
      }
    } catch (e) {
      this.say(errText(e));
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
      const key = this.games[this.selGame]?.key;
      this.games = games;
      const i = games.findIndex((g) => g.key === key);
      const sel = i >= 0 ? i : Math.max(0, Math.min(this.selGame, games.length - 1));
      if (sel !== this.selGame) this.selGame = this.gscroll = this.gscrollTarget = sel;
      if (!games.length && (this.g === "game" || this.g === "toGame")) this.g = "home";
    } catch {
      /* the card went away: the poll handles it */
    }
    this.dirty = true;
  }

  // ------------------------------------------------------------ scraping

  private async scrape(what: ScrapeRequest) {
    if (!this.card) return;
    if (this.job) {
      this.say("A scrape is running already");
      return;
    }
    // its events can come before the answer to the call
    const job: Job = { total: 0, done: 0, name: "", folder: what.folders[0] ?? "" };
    this.job = job;
    this.asked = what;
    this.dirty = true;
    this.waiting = null; // the last scrape's message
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

  private onStarted(total: number) {
    if (!this.job) this.job = { total, done: 0, name: "", folder: "" };
    this.job.total = total;
    this.dirty = true;
  }

  private onProgress(p: Progress) {
    if (!this.job) this.job = { total: p.total, done: 0, name: "", folder: p.folder };
    this.job.total = p.total;
    this.job.done = p.done;
    this.job.name = p.name;
    this.job.folder = p.folder;
    this.job.status = undefined;
    const id = `${p.folder}/${p.key}`;
    const from = `Sticker from ${p.source ?? "ScreenScraper"}`;
    const status: Record<Progress["status"], string> = {
      sticker: p.byName ? `${from} (found by name: check it)` : from,
      nopicture: "Found, but no source has a picture",
      notfound: "Not found in the picture sources",
      own: "The cart is its own picture",
      error: p.message ?? "Error",
    };
    this.lastStatus.set(id, status[p.status]);
    const sys = this.systems.find((s) => s.folder === p.folder);
    if (p.folder === this.gamesFolder) {
      const i = this.games.findIndex((g) => g.key === p.key);
      const g = this.games[i];
      if (g) {
        if (p.status === "sticker") {
          if (!g.hasLabel && !g.ownPicture && sys) sys.labels++;
          g.hasLabel = true;
        }
        if ((p.status === "sticker" || p.status === "nopicture" || p.status === "own") && (this.settings?.replaceNames || g.name === g.fileNameTitle))
          g.name = p.name;
        // follow the scrape while the user leaves the carousel alone
        if (this.g === "game" && !this.panel && performance.now() - this.lastInput > 3000 && this.job.total > 1) {
          this.selGame = i;
          this.gscrollTarget = i;
        }
      }
    } else if (p.status === "sticker" && sys) {
      // counted when the list is read again
    }
    if (p.status === "sticker") this.labels.put(p.folder, p.key, p.label);
    this.dirty = true;
  }

  private onFinished(f: Finished) {
    this.job = null;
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
    if (f.noPicture) lines.push(`${num(f.noPicture)} found without a picture`);
    if (f.own) lines.push(`${num(f.own)} PICO-8 cart${f.own === 1 ? " is its" : "s are their"} own picture: no sticker needed`);
    if (f.notFound) lines.push(`${num(f.notFound)} not found in the picture sources`);
    if (f.errors) lines.push(`${num(f.errors)} could not be scraped (see the game for why)`);
    if (f.skipped) lines.push(`${num(f.skipped)} skipped: they have a sticker already`);
    const what = this.asked;
    this.asked = null;
    if (f.left) {
      const names = f.leftSystems;
      const where = names.length > 4 ? `${names.slice(0, 3).join(", ")} and ${names.length - 3} more systems` : names.join(", ");
      lines.push(`${num(f.left)} not reached: ${where}`);
      if (what?.missingOnly) lines.push("Scrape the missing stickers again to go on from there.");
    }
    if (what && !what.missingOnly && !what.keys && this.card) {
      // every game again: the ones that are left have stickers too, so only
      // START's panel can go on with them
      this.goOn = f.left && f.next ? { card: this.card.card.path, folders: what.folders, from: f.next, left: f.left } : null;
      if (this.goOn) lines.push("START offers to go on where it stopped.");
    }
    for (const w of f.warnings.slice(0, 2)) lines.push(w);
    const title = f.total === 0 ? "Nothing to scrape" : f.cancelled ? "Scraping stopped" : "Scraping finished";
    if (!lines.length) lines.push("Nothing changed");
    this.waiting = { kind: "message", title, lines, accent };
    if (this.panel) this.say(title); // the message comes after that panel
    // the card's counts and the names from the new gamelist.xml
    if (this.card) this.openCard(this.card.card.path, true).then(() => this.reloadGames());
    this.refreshAccount();
    this.dirty = true;
  }

  // ------------------------------------------------------------ the buttons

  /** the button an event happened on */
  private buttonOf(t: EventTarget | null): HTMLElement | null {
    return t instanceof Element ? (t.closest("[data-act]") as HTMLElement | null) : null;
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
        else this.press(Number(a) < 0 ? "LEFT" : "RIGHT", "mouse");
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
      case "search":
        if (this.panel?.kind === "search") {
          this.panel.focus = "field";
          this.runSearch();
        }
        break;
    }
  }

  /** a click beside a panel closes it, like B */
  private closePanel() {
    const p = this.panel;
    if (!p || p.kind === "search" || (p.kind === "signin" && p.busy) || this.fresh()) return;
    this.panel = null;
    this.syncTyping();
    this.dirty = true;
  }

  /**
   * A scrape's message comes up by itself, maybe under a click that was meant
   * for something else: for a moment nothing closes it.
   */
  private fresh(): boolean {
    return this.panel?.kind === "message" && performance.now() - this.messageAt < 400;
  }

  /** stage coordinates of a mouse event */
  private stageXY(e: MouseEvent): [number, number] {
    const r = this.stage.getBoundingClientRect();
    return [((e.clientX - r.left) * 640) / r.width, ((e.clientY - r.top) * 480) / r.height];
  }

  private mouseMove(e: MouseEvent) {
    // Chromium repeats a mousemove when the page changes under a still
    // pointer: only a real move counts
    if (e.clientX === this.lastXY[0] && e.clientY === this.lastXY[1]) return;
    this.lastXY = [e.clientX, e.clientY];
    // a hand on the mouse: nothing moves away under it (see onProgress)
    this.lastInput = performance.now();
    if (!this.mouse) {
      this.mouse = true;
      this.dirty = true;
    }
    if (this.scrubbing) {
      this.scrubTo(this.stageXY(e)[0]);
      return;
    }
    const [kind, a] = (this.buttonOf(e.target)?.dataset.act ?? "").split(":");
    if (kind === "row" || kind === "val") this.hoverRow(Number(a));
  }

  /**
   * A click is a press and a release on the same button. The browser has an
   * event for that, but it takes a button that was drawn anew in between for
   * another one, and drops the click: while a scrape runs, that is often.
   * Here a button is what it does, and where it was.
   */
  private mouseDown(e: MouseEvent) {
    if (e.button !== 0) return;
    this.lastInput = performance.now();
    this.down = null;
    const el = this.buttonOf(e.target);
    const act = el?.dataset.act;
    if (!el || !act) return;
    if (act === "scrub") {
      e.preventDefault();
      this.scrubbing = true;
      this.scrubTo(this.stageXY(e)[0]);
      return;
    }
    this.down = { act, box: el.getBoundingClientRect(), place: this.place() };
  }

  /** what the buttons are about: A opens a system on one page, and scrapes a game on another */
  private place(): unknown[] {
    const p = this.panel;
    const system = this.g === "game" || this.g === "toGame" ? this.gamesFolder : "";
    return [this.page, system, p, p?.kind === "search" ? p.hits : null];
  }

  private mouseUp(e: MouseEvent) {
    if (e.button !== 0) return;
    this.scrubbing = false;
    const d = this.down;
    this.down = null;
    if (!d) return;
    // a page or a panel that came or went meanwhile: another button now, but
    // for the tabs, the same everywhere
    const here = this.place();
    if (!d.act.startsWith("tab:") && d.place.some((v, i) => v !== here[i])) return;
    const { left, right, top, bottom } = d.box;
    const there = e.clientX >= left && e.clientX <= right && e.clientY >= top && e.clientY <= bottom;
    if (there || this.buttonOf(document.elementFromPoint(e.clientX, e.clientY))?.dataset.act === d.act) this.click(d.act);
  }

  /** the scrubber under the game page: jump through a long list */
  private scrubTo(x: number) {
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

  /** a right click on the carousel: the options, as X */
  private rightClick() {
    if (this.page === "games" && this.card && !this.panel && (this.g === "home" || this.g === "game")) this.press("X", "mouse");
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
      if (p.busy) return;
      changed = p.focus !== i + 2;
      p.focus = i + 2;
    } else if (p?.kind === "search") {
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
    if (p === this.page) return;
    if (this.panel?.kind !== "message") this.panel = null;
    this.page = p;
    if (p === "settings") this.refreshAccount();
    if (p === "card") this.refreshCards(false);
    this.dirty = true;
  }

  private press(b: Btn, src: Source) {
    this.lastInput = performance.now();
    this.dirty = true;
    if (src === "key" || src === "pad") this.mouse = false;
    if (src === "wheel") {
      // the wheel turns the carousels, and scrolls the search results;
      // never the settings' values
      if (this.panel?.kind === "search") b = b === "LEFT" ? "UP" : "DOWN";
      else if (this.page !== "games" || this.panel) return;
    }
    if (b === "L" || b === "R") {
      if (this.panel && this.panel.kind !== "message") return;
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
      if (b === "Y") this.refreshCards(false);
      return;
    }
    if (this.g === "toGame" || this.g === "toHome") return;
    const n = this.systems.length;
    if (this.g === "home") {
      if (!n) {
        if (b === "Y") this.openCard(this.card.card.path, false);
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
    const games = home ? sum((s) => s.games) : this.games.length;
    const missing = home ? sum((s) => Math.max(0, s.games - s.labels)) : this.games.filter((g) => !g.hasLabel && !g.ownPicture).length;
    const rows: ReturnType<App["scrapeRows"]> = [
      { label: "Only the missing stickers", games: missing, what: { folders, missingOnly: true } },
      { label: "Every game again", games, what: { folders, missingOnly: false } },
    ];
    const on = this.goOn;
    if (on && on.card === this.card?.card.path && (home || on.folders[0] === this.gamesFolder))
      rows.push({ label: "Go on where it stopped", games: on.left, what: { folders: on.folders, missingOnly: false, from: on.from } });
    return rows;
  }

  private optionRows(home: boolean): string[] {
    if (home) return ["Scrape the missing stickers", "Scrape every game again"];
    const g = this.games[this.selGame];
    const rows = ["Scrape this game", "Choose the match by hand", "Use your own picture…"];
    if (g?.hasLabel) rows.push("Remove the sticker");
    return rows;
  }

  private pressPanel(p: Panel, b: Btn) {
    switch (p.kind) {
      case "message":
        if ((b === "A" || b === "B") && !this.fresh()) this.panel = null;
        return;
      case "scrape": {
        const rows = this.scrapeRows(p.home);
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
        else if (b === "A") {
          const s = this.sys();
          const g = this.games[this.selGame];
          this.panel = null;
          if (p.home && s) this.scrape({ folders: [s.folder], missingOnly: p.sel === 0 });
          else if (!p.home && g) {
            if (p.sel === 0) this.scrapeGame(g.key);
            else if (p.sel === 1) this.openSearch(g);
            else if (p.sel === 2) this.chooseOwnPicture();
            else if (p.sel === 3) this.panel = { kind: "remove", sel: 0 };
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
      case "signin":
        return this.pressSignin(p, b);
      case "search":
        return this.pressSearch(p, b);
    }
  }

  /** the file dialog: the user's own picture for the selected game */
  private async chooseOwnPicture() {
    const g = this.games[this.selGame];
    if (!g) return;
    const file = await api.pickImage().catch(() => null);
    if (file) await this.useOwnPicture(g, file);
  }

  /** the picture file as the sticker of game g (of the open system) */
  private async useOwnPicture(g: Game, file: string) {
    if (!this.card) return;
    if (this.job) return this.say("Wait for the scrape to finish");
    const folder = this.gamesFolder;
    try {
      const b64 = await api.setCustomLabel(this.card.card.path, folder, g.key, file);
      if (!g.hasLabel && !g.ownPicture) {
        const s = this.systems.find((x) => x.folder === folder);
        if (s) s.labels++;
      }
      g.hasLabel = true;
      this.labels.put(folder, g.key, b64);
      this.lastStatus.set(`${folder}/${g.key}`, "Your own picture");
      this.say("Sticker made from your picture");
    } catch (e) {
      this.say(errText(e));
    }
    this.dirty = true;
  }

  /**
   * A file dragged over the window (Tauri's drag and drop, with the file's
   * path): dropped on the cartridge in the middle of the Game page, it is
   * that game's sticker. `at`: the pointer in CSS pixels of the window.
   */
  private onDrag(type: "enter" | "over" | "drop" | "leave", at: [number, number] | null, paths: string[]) {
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
      await api.removeLabel(this.card.card.path, this.gamesFolder, g.key);
      if (g.hasLabel && !g.ownPicture) {
        const s = this.systems.find((x) => x.folder === this.gamesFolder);
        if (s) s.labels = Math.max(0, s.labels - 1);
      }
      g.hasLabel = false;
      this.labels.forget(this.gamesFolder, g.key);
      this.lastStatus.delete(`${this.gamesFolder}/${g.key}`);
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
      focus: "field",
      busy: false,
      note: "",
    };
    this.syncTyping();
    this.runSearch();
  }

  private async runSearch() {
    const p = this.panel;
    if (p?.kind !== "search" || !p.text.trim() || p.busy) return;
    p.busy = true;
    p.note = "Searching…";
    this.dirty = true;
    try {
      p.hits = await api.searchGames(p.folder, p.text);
      p.sel = 0;
      p.note = p.hits.length ? `${p.hits.length} game${p.hits.length === 1 ? "" : "s"}` : "No games found";
    } catch (e) {
      p.hits = [];
      p.note = errText(e);
    }
    p.busy = false;
    this.dirty = true;
  }

  private pressSearch(p: Extract<Panel, { kind: "search" }>, b: Btn) {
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
          this.scrape({ folders: [p.folder], missingOnly: false, keys: [p.key], gameId: hit.id });
        }
      }
    }
    if (this.panel !== p) this.syncTyping();
  }

  private signinRows(): string[] {
    const rows = ["Sign in", "Create a free account"];
    if (this.settings?.signedIn) rows.push("Sign out");
    rows.push("Cancel");
    return rows;
  }

  private pressSignin(p: Extract<Panel, { kind: "signin" }>, b: Btn) {
    if (p.busy) return;
    const rows = this.signinRows();
    const n = 2 + rows.length;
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
    try {
      this.account = await api.signIn(p.user, p.pass);
      this.accountErr = "";
      this.settings = await api.getSettings();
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
        type: (ch) => {
          if (p.text.length < 100) p.text += ch;
          p.focus = "field";
          app.dirty = true;
        },
        erase: () => {
          p.focus = "field";
          if (p.text) p.text = [...p.text].slice(0, -1).join("");
          else app.panel = null;
          app.syncTyping();
          app.dirty = true;
        },
        next: () => {
          p.focus = p.focus === "field" && p.hits.length ? "list" : "field";
          app.dirty = true;
        },
      };
    } else if (p?.kind === "signin" && !p.busy) {
      this.input.typing = {
        type: (ch) => {
          if (p.field === 0 && p.user.length < 64) p.user += ch;
          if (p.field === 1 && p.pass.length < 128) p.pass += ch;
          p.focus = p.field;
          app.dirty = true;
        },
        erase: () => {
          if (p.field === 0) p.user = [...p.user].slice(0, -1).join("");
          else p.pass = [...p.pass].slice(0, -1).join("");
          p.focus = p.field;
          app.dirty = true;
        },
        next: (back) => {
          p.focus = Math.max(0, Math.min(1 + app.signinRows().length, p.focus + (back ? -1 : 1)));
          if (p.focus < 2) p.field = p.focus;
          app.dirty = true;
        },
      };
    } else this.input.typing = null;
  }

  private async chooseFolder() {
    const pick = await api.pickFolder().catch(() => null);
    if (pick) await this.openCard(pick, false);
  }

  private pressCard(b: Btn) {
    const n = this.cards.length + 1;
    if (b === "UP") this.cardSel = Math.max(0, this.cardSel - 1);
    else if (b === "DOWN") this.cardSel = Math.min(n - 1, this.cardSel + 1);
    else if (b === "Y") {
      this.refreshCards(false);
      if (this.card) this.openCard(this.card.card.path, false);
    } else if (b === "A") {
      const c = this.cards[this.cardSel];
      if (c) {
        if (c.path === this.card?.card.path) {
          this.setPage("games");
          this.openCard(c.path, true);
        } else if (this.job) this.say("Wait for the scrape to finish");
        else
          this.openCard(c.path, false).then(() => {
            if (this.card?.card.path === c.path) this.setPage("games");
          });
      } else if (!this.job) this.chooseFolder().then(() => this.card && this.setPage("games"));
    }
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
      this.settings = await api.setSettings({ sources });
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
    return [
      { label: "ScreenScraper account", value: s.signedIn ? s.ssUser : "Sign in", cycle: false },
      { label: "Picture sources", value: this.sourcesValue(), cycle: false },
      { label: "Preferred region", value: pick(info.regions, s.region), cycle: true },
      { label: "Language of the details", value: pick(info.languages, s.language), cycle: true },
      { label: "Stickers", value: pick(STICKERS, s.sticker), cycle: true },
      { label: "Names already in gamelist.xml", value: s.replaceNames ? "Replace" : "Keep", cycle: true },
      { label: "Details in gamelist.xml", value: s.metadata ? "On" : "Off", cycle: true },
      { label: "Read checksums of files up to", value: s.hashLimitMb >= 1024 ? `${s.hashLimitMb / 1024} GB` : `${s.hashLimitMb} MB`, cycle: true },
      { label: "Threads", value: s.threads ? String(s.threads) : `Auto${this.account ? ` (${this.account.maxThreads})` : ""}`, cycle: true },
      { label: "Interface size", value: s.uiScale ? `${s.uiScale}%` : "Fit window", cycle: true },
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
        patch = { hashLimitMb: step(HASH_LIMITS, HASH_LIMITS.includes(s.hashLimitMb) ? s.hashLimitMb : 128) };
        break;
      case 8:
        patch = { threads: step([0, 1, 2, 3, 4, 5, 6, 7, 8], Math.min(8, s.threads)) };
        break;
      case 9:
        return this.setUiScale(step(UI_SCALES, UI_SCALES.includes(s.uiScale) ? s.uiScale : 100));
    }
    Object.assign(s, patch);
    this.dirty = true;
    try {
      this.settings = await api.setSettings(patch);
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
    // press of the mouse and its release
    if (this.waiting && !this.panel && !this.down) {
      this.panel = this.waiting;
      this.waiting = null;
      this.messageAt = performance.now();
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
    if (Math.abs(o) >= 0.05) return;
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
      const tex = this.labels.get(this.card!.card.path, s.folder, g.key, g.hasLabel || g.ownPicture) ?? this.labels.fallback(m.media.aspect);
      const it: Item = { mesh: m.media, cam, x, y: y + yoff, scale, tilt: [0, 0, 0], tex };
      if (this.g === "game") this.bob(it, o);
      return it;
    });
  }

  private draw3d() {
    this.r.begin();
    if (this.page !== "games" || !this.card || this.panel?.kind === "search") return;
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
    h += `<div class="rr" style="left:606px;top:12px;width:20px;height:26px;background:${U.C.grey};border-radius:2px;clip-path:polygon(0 0,70% 0,100% 22%,100% 100%,0 100%)"></div>`;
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
        h += U.textCenter(320, 220, 20, "black", this.loading ? READING : "Looking for the card…");
        return { body: h, hints: [["A", "CHOOSE FOLDER"]] };
      }
      h += U.textCenter(320, 220, 20, "black", "No X7 Game card found");
      h += U.textCenter(320, 252, 15, "black", "Put the SD card in this computer, or choose its X7DATA drive.");
      h += this.button(320, 292, "Choose the X7DATA drive…", "btn:A");
      return { body: h, hints: [["Y", "RESCAN"], ["A", "CHOOSE FOLDER"]] };
    }
    if (!this.systems.length) {
      h += U.textCenter(320, 220, 20, "black", "No games yet");
      h += U.textCenter(320, 252, 15, "black", "Copy games to X7DATA/roms/<system> on a PC.");
      return { body: h, hints: [["Y", "RESCAN"]] };
    }
    const textvis = this.g === "home" || this.g === "game";
    const covered = !!this.panel;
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
      const hints: Hints = [["START", "SCRAPE"], ["X", "OPTIONS"], ["A", "OPEN"]];
      const room = 630 - Math.max(U.hintsWidth(hints), U.hintsWidth(whileScraping(hints, false))) - 22 - 15;
      const count = this.systems.length;
      const step = count > 1 ? Math.min(12, room / (count - 1)) : 12;
      const r = Math.min(4.5, step * 0.375);
      this.systems.forEach((s, i) => {
        const cx = 15 + step * i;
        if (i === this.selSys) h += U.circle(cx, 465, Math.max(r, 3.5), U.C.black);
        else h += r >= 3 ? U.ring(cx, 465, r, 1, U.C.black) : U.circle(cx, 465, r, U.C.lgrey);
        h += `<div class="hit" data-act="sys:${i}" title="${U.esc(s.name)}" style="left:${cx - step / 2}px;top:453px;width:${step}px;height:24px"></div>`;
      });
      h += `<div class="hit" data-act="slot:-1" style="left:0;top:60px;width:150px;height:290px"></div>`;
      h += `<div class="hit" data-act="slot:0" style="left:150px;top:60px;width:340px;height:290px"></div>`;
      h += `<div class="hit" data-act="slot:1" style="left:490px;top:60px;width:150px;height:290px"></div>`;
      if (this.mouse && textvis && !covered) {
        if (this.selSys > 0) h += U.arrow(30, 220, -1, "arrow:-1");
        if (this.selSys < this.systems.length - 1) h += U.arrow(610, 220, 1, "arrow:1");
      }
      return { text, body: h, hints: textvis ? hints : [] };
    }
    const g = this.games[this.selGame];
    if (g && textvis && !covered) {
      text += U.textCenter(320, 367, 20, "black", g.name);
      const st = this.lastStatus.get(`${this.gamesFolder}/${g.key}`) ?? (g.hasLabel || g.ownPicture ? "" : "No sticker yet");
      if (st) text += U.textCenter(320, 393, 15, "mgrey", st);
      text += U.text(10, 457, 12, "black", `${this.selGame + 1}/${this.games.length}`);
    }
    if (this.badge && now < this.badgeUntil) {
      text += U.rr(288, 208, 64, 64, 12, U.C.trig);
      text += U.textCenter(320, 228, 20, "accent", this.badge);
    }
    h += `<div class="hit" data-act="slot:-1" style="left:0;top:60px;width:190px;height:290px"></div>`;
    h += `<div class="hit" data-act="slot:0" title="Options" style="left:190px;top:60px;width:260px;height:290px"></div>`;
    h += `<div class="hit" data-act="slot:1" style="left:450px;top:60px;width:190px;height:290px"></div>`;
    const hints: Hints = [["START", "SCRAPE ALL"], ["X", "OPTIONS"], ["B", "BACK"], ["A", "SCRAPE"]];
    this.scrub = null;
    if (this.mouse && textvis && !covered) {
      if (this.selGame > 0) h += U.arrow(30, 220, -1, "arrow:-1");
      if (this.selGame < this.games.length - 1) h += U.arrow(610, 220, 1, "arrow:1");
      // a scrubber between the count and the hints
      const n = this.games.length;
      const x0 = 10 + U.textWidth(12, `${n}/${n}`) + 18;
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

  /** a pill button for the mouse, in the frontend's colours */
  private button(cx: number, y: number, label: string, act: string): string {
    const w = U.textWidth(16, label) + 32;
    let h = U.rr(cx - w / 2, y, w, 32, 16, U.C.trig, `data-act="${act}"`);
    h += `<div style="pointer-events:none">${U.textCenter(cx, y + 7, 16, "accent", label)}</div>`;
    return h;
  }

  /** rows like the options panel's: the selected one in C_TRIG */
  private rows(x: number, y: number, w: number, step: number, labels: string[], sel: number, right?: (i: number) => string): string {
    let h = "";
    labels.forEach((l, i) => {
      const ry = y + i * step;
      const on = i === sel;
      if (on) h += U.rr(x, ry, w, 30, x === 40 ? 8 : 10, U.C.trig);
      h += `<div class="hit" data-act="row:${i}" style="left:${x}px;top:${ry}px;width:${w}px;height:30px"></div>`;
      h += U.textFit(x + 12, ry + 7, 16, on ? "accent" : "black", w - 24 - (right ? 200 : 0), l, 'style="pointer-events:none"');
      if (right) {
        const r = right(i);
        if (r) h += U.textRight(x + w - 12, ry + 9, 12, "mgrey", r, 240);
      }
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
      para(15, "black", "No X7 Game card found. Put the SD card in this computer: its X7DATA drive shows up here.");
      y += 6;
    }
    if (this.card) {
      const games = this.systems.reduce((a, s) => a + s.games, 0);
      const stickers = this.systems.reduce((a, s) => a + s.labels, 0);
      para(15, "black", `Using ${this.card.card.label}: ${this.systems.length} systems with games, ${num(games)} games, ${num(stickers)} with stickers.`);
      h += U.textFit(40, y, 12, "mgrey", 560, this.card.card.path, `title="${U.esc(this.card.card.path)}"`);
      y += 20;
      if (!this.card.card.x7) para(12, "mgrey", "A folder you chose: make sure it is the X7DATA drive of an X7 Game card.");
    }
    const sel = this.cards[this.cardSel];
    return { body: h, hints: [["Y", "RESCAN"], ["A", sel ? "USE" : "CHOOSE"]] };
  }

  private settingsPage(): { body: string; hints: Hints } {
    let h = U.text(40, 62, 20, "black", "Settings");
    const rows = this.settingRows();
    this.setSel = Math.min(this.setSel, Math.max(0, rows.length - 1));
    rows.forEach((r, i) => {
      const y = 92 + i * 32;
      const on = i === this.setSel;
      if (on) h += U.rr(40, y, 560, 30, 8, U.C.trig);
      h += `<div class="hit" data-act="row:${i}" style="left:40px;top:${y}px;width:560px;height:30px"></div>`;
      h += U.text(52, y + 7, 16, on ? "accent" : "black", r.label, 'style="pointer-events:none"');
      if (r.cycle) {
        // < value >, the arrows clickable
        const vw = Math.min(220, U.textWidth(16, r.value));
        const col = on ? "accent" : "black";
        h += U.text(576 - vw - 8 - U.textWidth(16, "<"), y + 7, 16, col, "<", `data-act="val:${i}:-1"`);
        h += U.textRight(576, y + 7, 16, col, r.value, 220).replace("<div ", `<div data-act="val:${i}:1" `);
        h += U.text(584, y + 7, 16, col, ">", `data-act="val:${i}:1"`);
      } else {
        h += `<div class="t s16 ${on ? "acc" : ""}" style="right:${640 - 594}px;top:${y + 7}px" data-act="row:${i}">${U.esc(r.value)}</div>`;
      }
    });
    const y = 92 + rows.length * 32 + 8;
    const s = this.settings;
    if (s && !s.sources.length) {
      h += U.textFit(40, y, 15, "accent", 560, "Every picture source is off: turn one on to scrape.");
    } else if (this.info && !this.info.hasDevKey) {
      h += U.textFit(40, y, 15, "accent", 560, "This build has no ScreenScraper developer key: only the free sources are used.");
    } else if (s && !s.sources.includes("ss")) {
      h += U.textFit(40, y, 15, "black", 560, "ScreenScraper is off: no names or details, only pictures from the free sources.");
    } else if (s?.signedIn && this.account) {
      const a = this.account;
      const quota = a.maxRequestsPerDay ? `${num(a.requestsToday)} of ${num(a.maxRequestsPerDay)} requests today` : `${num(a.requestsToday)} requests today`;
      h += U.textFit(40, y, 15, "black", 560, `Signed in as ${s.ssUser}: ${quota}, ${a.maxThreads} thread${a.maxThreads === 1 ? "" : "s"}.`);
    } else if (s?.signedIn) {
      h += U.textFit(40, y, 15, "black", 560, `Signed in as ${s.ssUser}${this.accountErr ? ` (${this.accountErr})` : ""}.`);
    } else if (this.info?.hasDevKey) {
      h += U.textFit(40, y, 15, "black", 560, "Not signed in: ScreenScraper allows fewer requests without a free account.");
    }
    if (this.info) h += U.textFit(10, 457, 12, "mgrey", 500, `X7 Game Scraper ${this.info.version}  ·  Data: ScreenScraper.fr, libretro, LaunchBox, TheGamesDB`);
    const row = rows[this.setSel];
    const a = !row || row.cycle ? "CHANGE" : this.setSel === 1 ? "OPEN" : s?.signedIn ? "ACCOUNT" : "SIGN IN";
    return { body: h, hints: [["A", a]] };
  }

  /** a text field like the search page's: C_TRIG with a white inside */
  /** reserve: room kept free at the right end, for a button */
  private field(x: number, y: number, w: number, hgt: number, size: U.Size, value: string, focus: boolean, placeholder: string, act: string, reserve = 0): string {
    let h = U.rr(x, y, w, hgt, 10, U.C.trig, `data-act="${act}"`);
    h += U.rr(x + 2, y + 2, w - 4, hgt - 4, 8, U.C.white, `data-act="${act}"`);
    const ty = y + Math.round((hgt - size * 1.17) / 2);
    if (value) {
      const tw = U.textWidth(size, value);
      const room = w - 24 - reserve;
      const off = tw > room ? tw - room + 2 : 0;
      h += `<div style="position:absolute;left:${x + 2}px;top:${y + 2}px;width:${w - 4 - reserve}px;height:${hgt - 4}px;overflow:hidden;pointer-events:none">`;
      h += U.text(10 - off, ty - y - 2, size, "black", value);
      if (focus) h += U.fill(10 - off + tw + 2, (hgt - 4) / 2 - size * 0.6, 2, size * 1.2, U.C.accent);
      h += `</div>`;
    } else {
      h += `<div style="pointer-events:none">${U.text(x + 12, ty, size, "mgrey", placeholder)}</div>`;
      if (focus) h += U.fill(x + 12, y + hgt / 2 - size * 0.6, 2, size * 1.2, U.C.accent);
    }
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
          if (!s.listed) info.push("Not on the console yet: X7 Game's next update adds this system");
        } else if (g) {
          title = g.name;
          info.push(`System: ${this.systems.find((x) => x.folder === this.gamesFolder)?.name ?? this.gamesFolder}`);
          info.push(`File: ${g.rel}`);
          info.push(`Size: ${bytes(g.size)}`);
          info.push(`Sticker: ${g.hasLabel ? "yes" : g.ownPicture ? "the cart's own picture" : "none yet"}`);
        }
        const rows = this.optionRows(p.home);
        p.sel = Math.min(p.sel, rows.length - 1);
        const hgt = 70 + 22 * info.length + 34 * rows.length;
        const T = Math.round((480 - hgt) / 2);
        let h = U.panel(90, T, 460, hgt);
        h += U.textFit(110, T + 16, 20, "black", 420, title);
        info.forEach((l, i) => (h += U.textFit(110, T + 48 + i * 22, 15, "black", 420, l)));
        h += this.rows(100, T + 48 + info.length * 22 + 10, 440, 34, rows, p.sel);
        return { body: h, hints: [["B", "CLOSE"], ["A", "SELECT"]] };
      }
      case "scrape": {
        const games = (n: number) => (n === 1 ? "1 game" : `${num(n)} games`);
        const list = this.scrapeRows(p.home);
        const all = list[1].games;
        const title = p.home ? "Scrape the whole card" : `Scrape ${this.systems.find((x) => x.folder === this.gamesFolder)?.name ?? this.gamesFolder}`;
        const info = [`${p.home ? `${this.systems.length} system${this.systems.length === 1 ? "" : "s"}, ` : ""}${games(all)}, ${num(all - list[0].games)} with stickers`];
        info.push(...U.wrap(15, 420, "“Every game again” also replaces the stickers you have, including pictures you chose yourself."));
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
        h += this.rows(100, T + 48 + info.length * 22 + 10, 440, 34, list.map(([, n]) => n), p.sel, (i) => {
          const id = list[i][0];
          const on = !!s?.sources.includes(id);
          return id === "ss" && noKey && on ? "On (no developer key)" : on ? "On" : "Off";
        });
        return { body: h, hints: [["B", "CLOSE"], ["A", "ON / OFF"]] };
      }
      case "message": {
        const lines: [string, boolean][] = [];
        p.lines.forEach((l, i) => U.wrap(15, 420, l).slice(0, 4).forEach((w) => lines.push([w, i < p.accent])));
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
        const hgt = 48 + 30 + 24 + 44 + 24 + 44 + 22 * err.length + 4 + 34 * rows.length + 8;
        const T = Math.round((480 - hgt) / 2);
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
        h += this.field(100, y, 440, 34, 16, "•".repeat([...p.pass].length), !p.busy && p.field === 1, "", "field:1");
        y += 44;
        for (const l of err) {
          h += U.textFit(110, y, 15, "accent", 420, l);
          y += 22;
        }
        h += this.rows(100, y + 4, 440, 34, rows, p.focus - 2);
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
        const win = Math.max(0, Math.min(p.sel - 2, p.hits.length - 5));
        for (let i = win; i < p.hits.length && i < win + 5; i++) {
          const hit = p.hits[i];
          const y = 148 + (i - win) * 32;
          const on = i === p.sel && p.focus === "list";
          if (on) h += U.rr(40, y, 560, 30, 8, U.C.trig);
          const right = [hit.year, hit.system].filter(Boolean).join("  ·  ");
          const maxw = 536 - (right ? U.textWidth(12, right) + 12 : 0);
          h += `<div class="hit" data-act="row:${i}" style="left:40px;top:${y}px;width:560px;height:30px"></div>`;
          h += U.textFit(52, y + 7, 16, on ? "accent" : "black", maxw, hit.name || `#${hit.id}`, 'style="pointer-events:none"');
          if (right) h += U.textRight(588, y + 9, 12, "mgrey", right);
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
      this.syncTyping();
    }
    let page: { text?: string; body: string; hints: Hints } = { body: "", hints: [] };
    if (this.panel?.kind !== "search")
      page = this.page === "games" ? this.gamesPage(now) : this.page === "card" ? this.cardPage() : this.settingsPage();
    let hints = this.job ? whileScraping(page.hints, !!this.job.stopping) : page.hints;
    let panel = "";
    if (this.panel) {
      const p = this.panelHtml(this.panel);
      if (p) {
        if (this.panel.kind !== "search") panel += `<div class="backdrop" data-act="backdrop"></div>`;
        panel += p.body;
        hints = p.hints;
      }
    }
    // the scrape's progress, where the console shows its toasts
    let job = "";
    if (this.job) {
      const j = this.job;
      const label = j.stopping
        ? "Stopping…"
        : j.status && !j.done
          ? j.status
          : j.total
            ? `Scraping ${num(j.done)}/${num(j.total)}${j.name ? `  ·  ${j.name}` : ""}`
            : "Getting ready to scrape…";
      job += U.rr(100, 419, 440, 30, 10, U.C.grey);
      job += U.textCenter(320, 424, 15, "black", label, 410);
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
      const tw = U.textWidth(15, this.toast);
      const w = Math.min(600, tw + 24);
      const y = this.job ? 385 : 419;
      toast += U.rr(320 - w / 2, y, w, 30, 10, U.C.grey);
      toast += U.textCenter(320, y + 6, 15, "black", this.toast, 576);
    }
    this.layers.set("head", this.header());
    this.layers.set("text", page.text ?? "");
    this.layers.set("page", page.body);
    this.layers.set("panel", panel);
    this.layers.set("job", job);
    this.layers.set("drag", drag);
    this.layers.set("toast", toast);
    this.layers.set("hints", U.hints(hints));
  }
}
