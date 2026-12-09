// SPDX-License-Identifier: GPL-3.0-or-later
// The console's buttons on a desktop: the keyboard, a gamepad (laid out
// like the console's: B at the bottom, A on the right), the mouse wheel
// and the mouse's back button.

export type Btn =
  | "A" | "B" | "X" | "Y"
  | "L" | "R" | "L2" | "R2"
  | "START" | "SELECT"
  | "LEFT" | "RIGHT" | "UP" | "DOWN";

/** where a press came from: the mouse shows its controls, the rest hide them */
export type Source = "key" | "pad" | "wheel" | "mouse";

export interface TypingTarget {
  /** a printable character */
  type(ch: string): void;
  /** Backspace */
  erase(): void;
  /** Tab / Shift+Tab: the next or previous field */
  next(back: boolean): void;
}

const KEYS: Record<string, Btn> = {
  ArrowLeft: "LEFT",
  ArrowRight: "RIGHT",
  ArrowUp: "UP",
  ArrowDown: "DOWN",
  Enter: "A",
  NumpadEnter: "A",
  Escape: "B",
  Backspace: "B",
  KeyX: "X",
  KeyY: "Y",
  KeyQ: "L",
  KeyE: "R",
  PageUp: "L2",
  PageDown: "R2",
  Space: "START",
  Tab: "SELECT",
};

// the standard gamepad mapping: 0 bottom, 1 right, 2 left, 3 top
const PAD: Record<number, Btn> = {
  0: "B",
  1: "A",
  2: "Y",
  3: "X",
  4: "L",
  5: "R",
  6: "L2",
  7: "R2",
  8: "SELECT",
  9: "START",
  12: "UP",
  13: "DOWN",
  14: "LEFT",
  15: "RIGHT",
};

const REPEATS: Btn[] = ["LEFT", "RIGHT", "UP", "DOWN"];

export class Input {
  typing: TypingTarget | null = null;
  private held = new Map<string, { since: number; last: number }>();
  private wheelAcc = 0;
  private wheelAt = 0;

  constructor(private press: (b: Btn, src: Source) => void, stage: HTMLElement) {
    window.addEventListener("keydown", (e) => this.key(e));
    // the mouse's back button: B
    window.addEventListener("mouseup", (e) => {
      if (e.button === 3) {
        e.preventDefault();
        this.press("B", "mouse");
      } else if (e.button === 4) e.preventDefault();
    });
    window.addEventListener("paste", (e) => {
      const t = e.clipboardData?.getData("text") ?? "";
      if (this.typing && t) {
        for (const ch of t.replace(/[\r\n\t]+/g, " ")) this.typing.type(ch);
        e.preventDefault();
      }
    });
    stage.addEventListener(
      "wheel",
      (e) => {
        e.preventDefault();
        if (e.ctrlKey) return; // the interface size
        const now = performance.now();
        if (now - this.wheelAt > 250) this.wheelAcc = 0;
        this.wheelAt = now;
        this.wheelAcc += Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
        while (Math.abs(this.wheelAcc) >= 60) {
          this.press(this.wheelAcc > 0 ? "RIGHT" : "LEFT", "wheel");
          this.wheelAcc -= Math.sign(this.wheelAcc) * 60;
        }
      },
      { passive: false },
    );
  }

  private key(e: KeyboardEvent) {
    if (e.ctrlKey || e.metaKey || e.altKey) {
      // let the system shortcuts through; Ctrl+V reaches the paste handler
      return;
    }
    if (this.typing) {
      if (e.key === "Backspace") {
        this.typing.erase();
        e.preventDefault();
        return;
      }
      if (e.key === "Tab") {
        this.typing.next(e.shiftKey);
        e.preventDefault();
        return;
      }
      if (e.key.length === 1 || (e.key.length === 2 && e.key.codePointAt(0)! > 0xffff)) {
        this.typing.type(e.key);
        e.preventDefault();
        return;
      }
    }
    const b = KEYS[e.code];
    if (!b) return;
    e.preventDefault();
    this.press(b, "key");
  }

  /** read the gamepads: once per frame */
  poll(now: number) {
    const pads = navigator.getGamepads ? navigator.getGamepads() : [];
    const down = new Set<Btn>();
    for (const p of pads) {
      if (!p || !p.connected) continue;
      p.buttons.forEach((b, i) => {
        if (b.pressed && PAD[i]) down.add(PAD[i]);
      });
      // a stick works as the D-pad
      const [ax, ay] = [p.axes[0] ?? 0, p.axes[1] ?? 0];
      if (ax < -0.6) down.add("LEFT");
      if (ax > 0.6) down.add("RIGHT");
      if (ay < -0.6) down.add("UP");
      if (ay > 0.6) down.add("DOWN");
    }
    for (const b of down) {
      const h = this.held.get(b);
      if (!h) {
        this.held.set(b, { since: now, last: now });
        this.press(b, "pad");
      } else if (REPEATS.includes(b) && now - h.since > 320 && now - h.last > 90) {
        h.last = now;
        this.press(b, "pad");
      }
    }
    for (const b of [...this.held.keys()]) if (!down.has(b as Btn)) this.held.delete(b);
  }
}
