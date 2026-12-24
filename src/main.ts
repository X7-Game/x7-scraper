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
  let app: App;
  try {
    app = new App();
  } catch (e) {
    noWindow(e);
    return;
  }
  await app.start();
}

/** the 3D view can't be drawn: say so, in words that can be copied, and not just an empty window */
function noWindow(e: unknown) {
  const ui = document.getElementById("ui")!;
  ui.textContent = [
    `X7 Game Scraper cannot draw its window: ${e instanceof Error ? e.message : e}.`,
    "Update the driver of your graphics card, then start the app again.",
    "In a virtual machine or over a remote desktop it may not work: start it on the computer itself.",
  ].join("\n\n");
  ui.style.cssText = "padding: 32px; white-space: pre-line; user-select: text; -webkit-user-select: text; cursor: text";
}

boot();
