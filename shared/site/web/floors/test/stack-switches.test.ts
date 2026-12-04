// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The pin's switch and its persistence (ADR-122 Amendment 1, A7), plus the
// pin's DOM (here-dom.ts). There is no layout switch (Amendment 2, B4).
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  createHereToggle,
  HERE_KEY,
  loadHere,
  saveHere,
  type ChoiceStorage,
} from "../src/stack/switches";
import * as switches from "../src/stack/switches";
import { createHere, HERE_MAX_TITLE_CHARS, hereTitle } from "../src/stack/here-dom";
import { overlaps } from "../src/labels";

function host(): HTMLElement {
  const el = document.createElement("div");
  document.body.append(el);
  return el;
}

afterEach(() => {
  document.body.replaceChildren();
  vi.unstubAllGlobals();
});

describe("no layout switch", () => {
  it("exports nothing that draws or stores a layout", () => {
    const names = Object.keys(switches);
    expect(names.filter((n) => /layout/i.test(n))).toEqual([]);
  });
});

describe("here toggle", () => {
  it("is a switch whose aria-checked follows clicks and set()", () => {
    const p = host();
    const seen: boolean[] = [];
    const t = createHereToggle(p, "es", true, (on) => seen.push(on));
    const b = p.querySelector<HTMLButtonElement>('[role="switch"]')!;
    expect(b.textContent).toBe("Estás aquí");
    expect(b.getAttribute("aria-checked")).toBe("true");
    b.click();
    expect(b.getAttribute("aria-checked")).toBe("false");
    b.click();
    expect(b.getAttribute("aria-checked")).toBe("true");
    expect(seen).toEqual([false, true]);
    t.set(false);
    expect(b.getAttribute("aria-checked")).toBe("false");
    expect(seen).toEqual([false, true]);
    t.destroy();
    expect(p.querySelector('[role="switch"]')).toBeNull();
    b.click();
    expect(seen).toEqual([false, true]);
  });

  it("is named in English for another locale", () => {
    const p = host();
    createHereToggle(p, "en-US", false, () => {});
    const b = p.querySelector('[role="switch"]')!;
    expect(b.textContent).toBe("You are here");
    expect(b.getAttribute("aria-checked")).toBe("false");
  });
});

function memory(): ChoiceStorage & { data: Map<string, string> } {
  const data = new Map<string, string>();
  return {
    data,
    getItem: (k) => data.get(k) ?? null,
    setItem: (k, v) => void data.set(k, v),
  };
}

const throwing: ChoiceStorage = {
  getItem: () => {
    throw new DOMException("denied", "SecurityError");
  },
  setItem: () => {
    throw new DOMException("full", "QuotaExceededError");
  },
};

describe("persistence", () => {
  it("round-trips both pin states under its one key", () => {
    const s = memory();
    for (const on of [true, false]) {
      expect(saveHere(on, s)).toBe(true);
      expect(loadHere(!on, s)).toBe(on);
    }
    expect([...s.data.keys()]).toEqual([HERE_KEY]);
  });

  it("falls back on a missing or invalid stored value", () => {
    const s = memory();
    expect(loadHere(true, s)).toBe(true);
    for (const bad of ["true", "yes", "2", "", " 1", "__proto__"]) {
      s.data.set(HERE_KEY, bad);
      expect(loadHere(false, s)).toBe(false);
      expect(loadHere(true, s)).toBe(true);
    }
  });

  it("never writes an invalid value", () => {
    const s = memory();
    expect(saveHere("1" as unknown as boolean, s)).toBe(false);
    expect(s.data.size).toBe(0);
  });

  it("survives storage that throws, or is absent, without throwing", () => {
    expect(loadHere(true, throwing)).toBe(true);
    expect(saveHere(true, throwing)).toBe(false);
    expect(loadHere(false, null)).toBe(false);
    expect(saveHere(true, null)).toBe(false);
  });

  it("uses window.localStorage by default, and survives it throwing on access", () => {
    window.localStorage.clear();
    expect(saveHere(false)).toBe(true);
    expect(window.localStorage.getItem(HERE_KEY)).toBe("0");
    expect(loadHere(true)).toBe(false);
    window.localStorage.clear();
    // A sandboxed frame throws on merely reading `localStorage`.
    const desc = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
    Object.defineProperty(globalThis, "localStorage", {
      configurable: true,
      get() {
        throw new DOMException("denied", "SecurityError");
      },
    });
    try {
      expect(loadHere(true)).toBe(true);
      expect(saveHere(true)).toBe(false);
    } finally {
      if (desc) Object.defineProperty(globalThis, "localStorage", desc);
    }
    vi.stubGlobal("localStorage", throwing);
    expect(loadHere(false)).toBe(false);
    expect(saveHere(true)).toBe(false);
  });
});

describe("here pin DOM", () => {
  const viewport = { w: 800, h: 600 };
  const pins = (o: ParentNode) => [...o.querySelectorAll<HTMLElement>(".mae-floors-here-label")];
  const rings = (o: ParentNode) => [...o.querySelectorAll<HTMLElement>(".mae-floors-here-ring")];
  const leaders = (o: ParentNode) => [...o.querySelectorAll(".mae-floors-here-leader")];
  const n = (v: string): number => Number.parseFloat(v);

  it("draws one pin per target, in the locale's wording, with the title", () => {
    const o = host();
    const h = createHere(o, "es-ES");
    h.update(
      [
        { x: 100, y: 100, r: 10, title: "Servidor web" },
        { x: 500, y: 400, r: 14, title: "Base de datos" },
      ],
      [],
      viewport,
    );
    expect(pins(o)).toHaveLength(2);
    expect(rings(o)).toHaveLength(2);
    expect(leaders(o)).toHaveLength(2);
    expect(pins(o).map((p) => p.textContent)).toEqual([
      "Estás aquíServidor web",
      "Estás aquíBase de datos",
    ]);
    const en = host();
    createHere(en, "en").update([{ x: 50, y: 50, r: 5, title: "Web" }], [], viewport);
    expect(en.querySelector(".mae-floors-here-text")!.textContent).toBe("You are here");
  });

  it("is decoration only: aria-hidden, marked, no style attribute", () => {
    const o = host();
    createHere(o, "es").update([{ x: 100, y: 100, r: 10, title: "A" }], [], viewport);
    const root = o.querySelector<HTMLElement>(".mae-floors-here")!;
    expect(root.getAttribute("aria-hidden")).toBe("true");
    expect(root.hidden).toBe(false);
    for (const el of root.querySelectorAll("*")) {
      expect(el.hasAttribute("data-floors-here")).toBe(true);
      expect(el.getAttribute("aria-hidden")).toBe("true");
    }
    expect(pins(o)[0]!.getAttribute("aria-hidden")).toBe("true");
  });

  it("puts the ring on the target and the label beside it, then follows an update", () => {
    const o = host();
    const h = createHere(o, "es");
    h.update([{ x: 200, y: 150, r: 12, title: "A" }], [], viewport);
    const ring = rings(o)[0]!;
    expect([n(ring.style.left), n(ring.style.top), n(ring.style.width)]).toEqual([188, 138, 24]);
    const label = pins(o)[0]!;
    expect(label.getAttribute("data-where")).toBe("right");
    expect(n(label.style.left)).toBeGreaterThan(212);
    expect(leaders(o)[0]!.getAttribute("visibility")).toBe("hidden");

    h.update([{ x: 600, y: 300, r: 8, title: "B" }], [], viewport);
    expect(rings(o)).toHaveLength(1);
    expect([n(ring.style.left), n(ring.style.top)]).toEqual([592, 292]);
    expect(n(label.style.left)).toBeGreaterThan(608);
    expect(label.textContent).toBe("Estás aquíB");
  });

  it("keeps labels off obstacles and off each other, and draws a leader when far", () => {
    const o = host();
    const h = createHere(o, "en");
    const wall = { x: 300, y: 200, w: 200, h: 200 };
    h.update(
      [
        { x: 400, y: 300, r: 10, title: "Inside" },
        { x: 100, y: 100, r: 10, title: "Corner" },
      ],
      [wall],
      viewport,
    );
    const boxes = pins(o).map((p) => ({
      x: n(p.style.left),
      y: n(p.style.top),
      w: n(p.style.width),
      h: n(p.style.height),
    }));
    for (const b of boxes) expect(overlaps(b, wall)).toBe(false);
    expect(overlaps(boxes[0]!, boxes[1]!)).toBe(false);
    const line = leaders(o)[0]!;
    expect(line.hasAttribute("visibility")).toBe(false);
    expect(
      Math.hypot(n(line.getAttribute("x1")!) - 400, n(line.getAttribute("y1")!) - 300),
    ).toBeCloseTo(10, 6);
  });

  it("keeps two close pins' labels off each other and off each other's ring", () => {
    const o = host();
    const h = createHere(o, "es");
    // Both would go right, and those two boxes would overlap.
    const a = { x: 200, y: 150, r: 8, title: "Primero" };
    const b = { x: 200, y: 170, r: 8, title: "Segundo" };
    h.update([a, b], [], viewport);
    const boxes = pins(o).map((p) => ({
      x: n(p.style.left),
      y: n(p.style.top),
      w: n(p.style.width),
      h: n(p.style.height),
    }));
    expect(overlaps(boxes[0]!, boxes[1]!)).toBe(false);
    for (const t of [a, b])
      for (const box of boxes)
        expect(overlaps(box, { x: t.x - t.r, y: t.y - t.r, w: 2 * t.r, h: 2 * t.r })).toBe(false);
  });

  it("drops pins with fewer targets, hides, and destroys", () => {
    const o = host();
    const h = createHere(o, "es");
    const t = (x: number) => ({ x, y: 100, r: 6, title: String(x) });
    h.update([t(100), t(300), t(500)], [], viewport);
    expect(pins(o)).toHaveLength(3);
    h.update([t(100)], [], viewport);
    expect(pins(o)).toHaveLength(1);
    expect(leaders(o)).toHaveLength(1);
    const root = o.querySelector<HTMLElement>(".mae-floors-here")!;
    h.hide();
    expect(root.hidden).toBe(true);
    h.update([t(100)], [], viewport);
    expect(root.hidden).toBe(false);
    h.update([], [], viewport);
    expect(root.hidden).toBe(true);
    h.destroy();
    expect(o.querySelector("[data-floors-here]")).toBeNull();
    h.update([t(100)], [], viewport);
    expect(o.querySelector("[data-floors-here]")).toBeNull();
  });

  it("cuts a long title, counting characters", () => {
    const long = "ñ".repeat(HERE_MAX_TITLE_CHARS + 5);
    const cut = hereTitle(long);
    expect([...cut]).toHaveLength(HERE_MAX_TITLE_CHARS);
    expect(cut.endsWith("…")).toBe(true);
    expect(hereTitle("  corto ")).toBe("corto");
  });

  it("puts a hostile title in as text, never markup", () => {
    const o = host();
    createHere(o, "es").update(
      [{ x: 100, y: 100, r: 10, title: "<img src=x onerror=alert(1)>" }],
      [],
      viewport,
    );
    expect(o.querySelector("img")).toBeNull();
    expect(o.querySelector(".mae-floors-here-title")!.textContent).toBe(
      "<img src=x onerror=alert(1)>",
    );
  });
});
