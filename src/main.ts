// SPDX-License-Identifier: GPL-3.0-or-later
// X7 Game Scraper: the window's start.

import "@fontsource/roboto/400.css";
import "./style.css";
import { App } from "./app";

async function boot() {
  // the layouts measure text: wait for the frontend's font first
  await Promise.all(([12, 15, 16, 20] as const).map((s) => document.fonts.load(`400 ${s}px Roboto`))).catch(() => {});
  // a desktop app: no browser menu on right clicks
  window.addEventListener("contextmenu", (e) => e.preventDefault());
  await new App().start();
}

boot();
