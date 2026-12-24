// SPDX-License-Identifier: GPL-3.0-or-later
// The console's buttons on a desktop: the keyboard, a gamepad (its letters
// as they are printed on it: like the console's, with B at the bottom and A
// on the right, or like an Xbox pad's), the mouse wheel and the mouse's back
// button.

export type Btn =
  | "A" | "B" | "X" | "Y"
  | "L" | "R" | "L2" | "R2"
  | "START" | "SELECT"
  | "LEFT" | "RIGHT" | "UP" | "DOWN";

/** where a press came from: the mouse shows its controls, the rest hide them */
export type Source = "key" | "pad" | "wheel" | "mouse";

export interface TypingTarget {
  /** the browser's text field that is typed into: it does the rest itself */
  field(): HTMLInputElement;
  /** a key moves or erases in the text: the field is meant, not a row */
  edit(): void;
  /** the keys chose a row: Space presses it */
  row(): boolean;
  /** Tab / Shift+Tab: the next or previous field */
  next(back: boolean): void;
}

// the letters by what is printed on them, wherever this keyboard has them (a
// German one has Y where Z is here)
const LETTERS: Record<string, Btn> = { a: "A", b: "B", x: "X", y: "Y", q: "L", e: "R", l: "L", r: "R" };

// the rest by its place, and the letters of a keyboard that has others
const KEYS: Record<string, Btn> = {
  ArrowLeft: "LEFT",
  ArrowRight: "RIGHT",
  ArrowUp: "UP",
  ArrowDown: "DOWN",
  Enter: "A",
  NumpadEnter: "A",
  Escape: "B",
  Backspace: "B",
  KeyA: "A",
  KeyB: "B",
  KeyX: "X",
  KeyY: "Y",
  KeyQ: "L",
  KeyE: "R",
  KeyL: "L",
  KeyR: "R",
  PageUp: "L2",
  PageDown: "R2",
  Space: "START",
  Tab: "SELECT",
};

// while a text field is typed into only these are buttons, the rest is text
const IN_TEXT: Record<string, Btn> = { Enter: "A", NumpadEnter: "A", Escape: "B", ArrowUp: "UP", ArrowDown: "DOWN" };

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

/** the pads with an Xbox pad's letters: A at the bottom, B on the right (045e: Microsoft) */
const XBOX = /x-?box|xinput|vendor: 045e/i;

const REPEATS: Btn[] = ["LEFT", "RIGHT", "UP", "DOWN"];

export class Input {
  typing: TypingTarget | null = null;
  private held = new Map<string, { since: number; last: number }>();
  private wheelAcc = 0;
  private wheelAt = 0;
  /** another window is in front: the gamepad is for that one */
  private away = false;

  constructor(private press: (b: Btn, src: Source) => void, private layout: () => "auto" | "console" | "xbox") {
    window.addEventListener("blur", () => (this.away = true));
    for (const back of ["focus", "mousedown", "keydown"]) window.addEventListener(back, () => (this.away = false), true);
    window.addEventListener("keydown", (e) => this.key(e));
    // the mouse's back button: B
    window.addEventListener("mouseup", (e) => {
      if (e.button === 3) {
        e.preventDefault();
        this.press("B", "mouse");
      } else if (e.button === 4) e.preventDefault();
    });
    window.addEventListener("paste", (e) => {
      const f = this.typing?.field();
      if (!f || e.target === f) return; // the field takes it
      e.preventDefault();
      // (not the end of a copied line: it would be a space in the password)
      const t = e.clipboardData?.getData("text") ?? "";
      this.insert(f, t.replace(/[\r\n]+$/, "").replace(/[\r\n\t]+/g, " "));
    });
    window.addEventListener(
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
    // an input method is putting letters together: its keys are its own
    if (e.isComposing || e.keyCode === 229) return;
    const ctrl = e.ctrlKey || e.metaKey;
    // F5, Ctrl+R: the page read anew would forget what the scrape was asked for
    if (e.code === "F5" || (ctrl && !e.altKey && (e.code === "KeyR" || e.key.toLowerCase() === "r"))) {
      e.preventDefault();
      return;
    }
    const plain = !ctrl && !e.altKey;
    let b: Btn | undefined;
    if (this.typing) {
      if (plain && e.key === "Tab") {
        this.typing.next(e.shiftKey);
        e.preventDefault();
        return;
      }
      if (plain) b = e.code === "Space" && this.typing.row() ? "A" : IN_TEXT[e.code];
      if (!b) return this.text(e, plain);
    } else {
      if (!plain) return; // let the system shortcuts through
      b = /^[a-z]$/i.test(e.key) ? LETTERS[e.key.toLowerCase()] : KEYS[e.code];
      if (!b) return;
    }
    e.preventDefault();
    // a key that is held presses once, but for those that move
    if (e.repeat && !REPEATS.includes(b) && b !== "L2" && b !== "R2") return;
    this.press(b, "key");
  }

  /** a key for the text */
  private text(e: KeyboardEvent, plain: boolean) {
    const f = this.typing!.field();
    if (/^(ArrowLeft|ArrowRight|Home|End|Backspace|Delete)$/.test(e.key)) this.typing!.edit();
    if (e.target === f) return; // the field takes it
    // something else had the focus
    f.focus({ preventScroll: true });
    if (plain && (e.key.length === 1 || (e.key.length === 2 && e.key.codePointAt(0)! > 0xffff))) {
      e.preventDefault();
      this.insert(f, e.key);
    }
  }

  /** text for the field that did not reach it by itself */
  private insert(f: HTMLInputElement, s: string) {
    const from = f.selectionStart ?? f.value.length, to = f.selectionEnd ?? from;
    if (f.maxLength >= 0) s = s.slice(0, Math.max(0, f.maxLength - f.value.length + to - from));
    f.setRangeText(s, from, to, "end");
    f.dispatchEvent(new Event("input"));
  }

  /** read the gamepads: once per frame */
  poll(now: number) {
    const pads = navigator.getGamepads ? navigator.getGamepads() : [];
    const down = new Set<Btn>();
    for (const p of pads) {
      if (!p || !p.connected) continue;
      const how = this.layout();
      const xbox = how === "xbox" || (how === "auto" && XBOX.test(p.id));
      p.buttons.forEach((b, i) => {
        // (A and B, and X and Y, the other way round)
        const at = xbox && i < 4 ? i ^ 1 : i;
        if (b.pressed && PAD[at]) down.add(PAD[at]);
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
      // (still held when the window is in front again: that is no press)
      if (this.away) this.held.set(b, { since: Infinity, last: Infinity });
      else if (!h) {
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
