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
}

export interface AppInfo {
  version: string;
  hasDevKey: boolean;
  regions: [string, string][];
  languages: [string, string][];
  /** the picture sources: [id, name], in the order they are tried */
  sources: [string, string][];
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
  hashLimitMb: number;
  threads: number;
  /** percent of 640x480; 0: fit the window */
  uiScale: number;
  /** the picture sources turned on (ids of AppInfo.sources) */
  sources: string[];
  lastCard: string | null;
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
  /** X7 Game lists the system today; the others come with its next update */
  listed: boolean;
}

export interface CardView {
  card: Card;
  systems: SystemView[];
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
}

export interface SearchHit {
  id: string;
  name: string;
  year: string | null;
  system: string;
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
  gameId?: string;
  /** go on at this game (Finished.next of a scrape that was stopped) */
  from?: GameId | null;
}

export interface Progress {
  done: number;
  total: number;
  folder: string;
  key: string;
  name: string;
  status: "sticker" | "nopicture" | "notfound" | "error" | "own";
  /** the source of the sticker (its name) */
  source: string | null;
  byName: boolean;
  message: string | null;
  label: string | null;
}

export interface Finished {
  found: number;
  noPicture: number;
  notFound: number;
  errors: number;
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
  /** the first of them */
  next: GameId | null;
  /** the stickers made, by source: [name, count] */
  bySource: [string, number][];
}

/** the error text of a failed command */
export function errText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
}

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  getSettings: () => invoke<Settings>("get_settings"),
  setSettings: (patch: Partial<Settings>) => invoke<Settings>("set_settings", { patch }),
  account: () => invoke<UserInfo>("account"),
  signIn: (user: string, password: string) => invoke<UserInfo>("sign_in", { user, password }),
  signOut: () => invoke<Settings>("sign_out"),
  listCards: () => invoke<Card[]>("list_cards"),
  openCard: (path: string) => invoke<CardView>("open_card", { path }),
  listGames: (path: string, folder: string) => invoke<Game[]>("list_games", { path, folder }),
  readLabel: (path: string, folder: string, key: string) =>
    invoke<string | null>("read_label", { path, folder, key }),
  removeLabel: (path: string, folder: string, key: string) =>
    invoke<void>("remove_label", { path, folder, key }),
  startScrape: (path: string, request: ScrapeRequest) => invoke<void>("start_scrape", { path, request }),
  cancelScrape: () => invoke<void>("cancel_scrape"),
  searchGames: (folder: string, text: string) => invoke<SearchHit[]>("search_games", { folder, text }),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
  setCustomLabel: (path: string, folder: string, key: string, image: string) =>
    invoke<string>("set_custom_label", { path, folder, key, image }),
  pickImage: async (): Promise<string | null> => {
    const r = await open({
      multiple: false,
      directory: false,
      title: "Choose a picture for the sticker",
      filters: [{ name: "Pictures", extensions: ["png", "jpg", "jpeg", "webp", "gif", "bmp"] }],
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
  progress: (p: Progress) => void;
  finished: (f: Finished) => void;
}): Promise<UnlistenFn[]> {
  return Promise.all([
    listen<{ total: number }>("scrape-started", (e) => handlers.started(e.payload.total)),
    listen<{ message: string }>("scrape-status", (e) => handlers.status(e.payload.message)),
    listen<Progress>("scrape-progress", (e) => handlers.progress(e.payload)),
    listen<Finished>("scrape-finished", (e) => handlers.finished(e.payload)),
  ]);
}
