// SPDX-License-Identifier: GPL-3.0-or-later
// The Rust commands (src-tauri/src/lib.rs) and events (scrape.rs).

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

export interface SystemInfo {
  folder: string;
  name: string;
  model: string;
  aspect: number;
  /** ScreenScraper has the system: its games can be looked for there by hand */
  ss: boolean;
}

export interface AppInfo {
  version: string;
  hasDevKey: boolean;
  regions: [string, string][];
  languages: [string, string][];
  /** the picture sources: [id, name], in the order they are tried */
  sources: [string, string][];
  /** the sources whose list of pictures is not on this computer yet: [id, MB to download] */
  downloads: [string, number][];
  systems: SystemInfo[];
}

export interface Settings {
  ssUser: string;
  signedIn: boolean;
  region: string;
  language: string;
  sticker: "label-box" | "label" | "box-label";
  replaceNames: boolean;
  metadata: boolean;
  /** copy the games' cheat files from libretro into cheats/<system>/ on the card */
  cheats: boolean;
  hashLimitMb: number;
  threads: number;
  /** percent of 640x480; 0: fit the window */
  uiScale: number;
  /** the picture sources turned on (ids of AppInfo.sources) */
  sources: string[];
  /** which buttons a gamepad's are: "console" has A on the right, "xbox" at the bottom */
  gamepad: "auto" | "console" | "xbox";
  lastCard: string | null;
  /** it was a drive labelled X7DATA, not a folder of the computer */
  lastCardX7: boolean;
}

export interface UserInfo {
  id: string;
  level: number;
  maxThreads: number;
  requestsToday: number;
  maxRequestsPerDay: number;
  maxRequestsPerMin: number;
}

export interface Card {
  path: string;
  label: string;
  total: number;
  free: number;
  removable: boolean;
  x7: boolean;
  hasRoms: boolean;
}

export interface SystemView {
  folder: string;
  name: string;
  model: string;
  games: number;
  /** the games with a picture on the cartridge (a sticker, or a cart that is its own) */
  labels: number;
  /** the games without names and details because ScreenScraper could not be asked */
  noDetails: number;
  /** X7 Game lists the system today; the others come with its next update */
  listed: boolean;
}

/** "Every game again", stopped before its end */
export interface Place {
  /** what it was about: these systems; none: the whole card */
  folders: string[];
  /** where to go on (ScrapeRequest.from) */
  from: GameId;
  /** how many games were left */
  left: number;
}

export interface CardView {
  card: Card;
  systems: SystemView[];
  /** where "Every game again" was stopped, the last one first */
  goOn: Place[];
  /** the games that lie in roms/ itself, where the console does not look */
  loose: number;
  /** the folders with files in roms/ that no system of X7 Game has */
  unknown: string[];
  /** the systems whose folders can't be read, by name */
  unreadable: string[];
}

export interface Game {
  key: string;
  rel: string;
  name: string;
  fileNameTitle: string;
  size: number;
  hasLabel: boolean;
  subFolder: boolean;
  /** a PICO-8 cart stored as a picture: the console shows the file itself */
  ownPicture: boolean;
  /** the user picked its match by hand: scrapes use it until it is forgotten */
  picked: boolean;
  /** its second key: the folder it was the one game of, before the console looked into folders */
  legacy: string | null;
}

export interface SearchHit {
  id: string;
  name: string;
  year: string | null;
  system: string;
  /** ScreenScraper's number for that system (ScrapeRequest.gameSystem) */
  systemId: number;
}

/** a game of the card: its system's folder and its key there */
export interface GameId {
  folder: string;
  key: string;
}

export interface ScrapeRequest {
  /** the systems; none: every system of the card */
  folders: string[];
  keys?: string[];
  missingOnly: boolean;
  /** only the names and details that are missing (SystemView.noDetails) */
  detailsOnly?: boolean;
  /** the match picked by hand: SearchHit.id and .systemId */
  gameId?: string;
  gameSystem?: number;
  /** go on at this game (of [CardView.goOn]) */
  from?: GameId | null;
}

export interface Progress {
  done: number;
  total: number;
  folder: string;
  key: string;
  name: string;
  /**
   * own: the cart is its own picture; details: only names and details were
   * asked for; kept: a source did not answer, the sticker it had stays
   * (message says why)
   */
  status: "sticker" | "nopicture" | "notfound" | "error" | "own" | "details" | "kept";
  /** the source of the sticker (its name) */
  source: string | null;
  /** matched by a name that is only like the file's */
  similar: boolean;
  /** the first picture on this cartridge: it had none before */
  isNew: boolean;
  message: string | null;
  label: string | null;
}

/** something to tell while the scrape goes on */
export interface Notice {
  /** to be said once, for some seconds */
  message: string | null;
  /** a few words to show next to the progress from now on; null: nothing any more */
  lasting: string | null;
}

export interface Finished {
  found: number;
  noPicture: number;
  notFound: number;
  errors: number;
  /** the errors' texts, the most frequent first: [text, count] */
  reasons: [string, number][];
  /** kept the sticker they had: a source did not answer */
  kept: number;
  /** only names and details were asked for, and found */
  details: number;
  /** left without names and details: ScreenScraper could not be asked */
  noDetails: number;
  /** games that got new cheat files (cheats/<system>/<game>.cht) */
  cheats: number;
  /** PICO-8 carts that are their own picture: no sticker made */
  own: number;
  skipped: number;
  total: number;
  cancelled: boolean;
  message: string | null;
  warnings: string[];
  /** stopped early: the games not reached, and their systems */
  left: number;
  leftSystems: string[];
  /** where START can go on */
  next: GameId | null;
  /** what is left is noted on the card (it may be gone, or full) */
  noted: boolean;
  /** the stickers made, by source: [name, count] */
  bySource: [string, number][];
}

/** the error text of a failed command */
export function errText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
}

const gameRef = (folder: string, g: Game) => ({ folder, key: g.key, rel: g.rel, legacy: g.legacy });

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  getSettings: () => invoke<Settings>("get_settings"),
  setSettings: (patch: Partial<Settings>) => invoke<Settings>("set_settings", { patch }),
  account: () => invoke<UserInfo>("account"),
  /** whether ScreenScraper takes the account; keepAccount() then uses it */
  signIn: (user: string, password: string) => invoke<UserInfo>("sign_in", { user, password }),
  keepAccount: (user: string, password: string) => invoke<Settings>("keep_account", { user, password }),
  signOut: () => invoke<Settings>("sign_out"),
  listCards: () => invoke<Card[]>("list_cards"),
  openCard: (path: string) => invoke<CardView>("open_card", { path }),
  listGames: (path: string, folder: string) => invoke<Game[]>("list_games", { path, folder }),
  readLabel: (path: string, folder: string, g: Game) =>
    invoke<string | null>("read_label", { path, game: gameRef(folder, g) }),
  removeLabel: (path: string, folder: string, g: Game) =>
    invoke<void>("remove_label", { path, game: gameRef(folder, g) }),
  startScrape: (path: string, request: ScrapeRequest) => invoke<void>("start_scrape", { path, request }),
  cancelScrape: () => invoke<void>("cancel_scrape"),
  searchGames: (folder: string, text: string) => invoke<SearchHit[]>("search_games", { folder, text }),
  /** the next scrape looks for the game by itself again */
  forgetMatch: (path: string, folder: string, key: string) => invoke<void>("forget_match", { path, folder, key }),
  /** the card's roms folder in the computer's file manager */
  openRoms: (path: string) => invoke<void>("open_roms", { path }),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
  setCustomLabel: (path: string, folder: string, g: Game, image: string) =>
    invoke<string>("set_custom_label", { path, game: gameRef(folder, g), image }),
  pickImage: async (): Promise<string | null> => {
    const r = await open({
      multiple: false,
      directory: false,
      title: "Choose a picture for the sticker",
      filters: [{ name: "Pictures", extensions: ["png", "jpg", "jpeg", "jfif", "jpe", "pjpeg", "webp", "gif", "bmp"] }],
    });
    return typeof r === "string" ? r : null;
  },
  pickFolder: async (): Promise<string | null> => {
    const r = await open({ directory: true, multiple: false, title: "Choose the X7DATA drive of the SD card" });
    return typeof r === "string" ? r : null;
  },
};

export function onScrape(handlers: {
  started: (total: number) => void;
  /** getting ready: the free sources' database downloads */
  status: (message: string) => void;
  notice: (n: Notice) => void;
  progress: (p: Progress) => void;
  finished: (f: Finished) => void;
}): Promise<UnlistenFn[]> {
  return Promise.all([
    listen<{ total: number }>("scrape-started", (e) => handlers.started(e.payload.total)),
    listen<{ message: string }>("scrape-status", (e) => handlers.status(e.payload.message)),
    listen<Notice>("scrape-notice", (e) => handlers.notice(e.payload)),
    listen<Progress>("scrape-progress", (e) => handlers.progress(e.payload)),
    listen<Finished>("scrape-finished", (e) => handlers.finished(e.payload)),
  ]);
}

/** the window was closed while a scrape runs: it ends first (some seconds at most) */
export const onClosing = (closing: () => void): Promise<UnlistenFn> => listen("app-closing", closing);
